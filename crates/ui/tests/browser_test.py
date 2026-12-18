"""UI-only browser regression. Requires playwright; no real provider credentials.

FORGE_UI_TEST_SITE points at a built UI directory (default: .delivery/site).
All native data below is an explicitly injected test double, never production glue.
"""
import json
import os
from pathlib import Path
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
import unittest
from playwright.sync_api import sync_playwright, expect

ROOT = Path(__file__).resolve().parents[1]
SITE = Path(os.environ.get("FORGE_UI_TEST_SITE", ROOT / ".delivery/site"))
ARTIFACTS = Path(os.environ.get("FORGE_UI_TEST_ARTIFACTS", ROOT / ".delivery"))

NATIVE = r"""
window.testCalls = [];
window.deltaCallback = () => {};
window.cancelActive = null;
const provider = {id:'p1',name:'测试模型',protocol:'Chat',base_url:'https://test.invalid/v1',model:'test-a',models:['test-a','test-b'],path:'',auth:'auto',stream:true,timeout_secs:90,max_tokens:2048,has_key:true};
let providers = [provider];
let history = [{id:1,input:'旧想法',output:'旧结果',favorite:false,updated_at:1700000000,versions:['第一版','旧结果']}];
window.__TAURI__ = {
  event: {listen: async (name, cb) => { window.deltaCallback=cb; return () => {}; }},
  core: { invoke: async (cmd, args) => {
    window.testCalls.push({cmd,args});
    const data=args.data;
    switch(cmd) {
      case 'get_settings': return {theme:'light',history:true,active_id:'p1',model:'test-a'};
      case 'save_settings': return;
      case 'list_providers': return providers;
      case 'generate_prompt': case 'refine_prompt': return await new Promise((resolve,reject)=>{
        let cancelled=false;
        window.cancelActive=()=>{cancelled=true; reject('生成已取消');};
        window.deltaCallback({payload:{request_id:'unrelated',text:'不应该出现'}});
        window.deltaCallback({payload:{request_id:data.request_id,text:'正在打磨'}});
        setTimeout(()=>{if(cancelled)return;
          const text='# 最终版本 '+data.action+'\n\n清晰的任务与输出要求。';
          let entry=history.find(e=>e.id===data.history_id);
          if(entry){entry.output=text;entry.versions.push(text);}else{entry={id:2,input:data.input,output:text,favorite:false,updated_at:1700000100,versions:[text]};history.unshift(entry);}
          resolve({text,history_id:entry.id,warning:null});
        },180);
      });
      case 'cancel_generation': window.cancelActive?.(); return;
      case 'list_history': return history.filter(e=>!data || e.input.includes(data)||e.output.includes(data));
      case 'toggle_favorite': { const e=history.find(e=>e.id===data); e.favorite=!e.favorite;return e.favorite; }
      case 'restore_version': {const e=history.find(e=>e.id===data[0]);e.output=e.versions[data[1]];e.versions.push(e.output);return e;}
      case 'delete_history': history=history.filter(e=>e.id!==data);return;
      case 'clear_history': history=history.filter(e=>e.favorite);return;
      case 'copy_text': window.lastCopied=data;return;
      case 'list_models': return ['test-a','test-b','test-c'];
      case 'test_connection': return '测试连接成功';
      case 'save_provider': { const p={...data.provider,id:data.provider.id||'p2',has_key:!!data.secrets?.key||data.provider.has_key};providers=providers.filter(x=>x.id!==p.id);providers.push(p);return p; }
      case 'delete_provider': providers=providers.filter(p=>p.id!==data);return;
      default: throw '未注册的测试命令 '+cmd;
    }
  }}};
"""

class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

class BrowserTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), partial(QuietHandler, directory=str(SITE)))
        Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.url = f"http://127.0.0.1:{cls.server.server_port}"
        cls.playwright = sync_playwright().start()
        cls.browser = cls.playwright.chromium.launch(channel="msedge", headless=True)

    @classmethod
    def tearDownClass(cls):
        cls.browser.close()
        cls.playwright.stop()
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self):
        self.page = self.browser.new_page(viewport={"width":1280,"height":900}, device_scale_factor=1)
        self.errors = []
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))
        self.page.on("dialog", lambda dialog: dialog.accept())

    def tearDown(self):
        self.page.close()
        self.assertEqual(self.errors, [], "Unexpected browser exception")

    def native(self):
        self.page.add_init_script(NATIVE)
        self.page.goto(self.url)
        self.page.locator(".option-toggle").click()
        expect(self.page.get_by_label("切换模型", exact=True)).to_have_value("test-a")
        self.page.locator(".option-toggle").click()

    def generate(self):
        self.page.locator(".option-toggle").click()
        self.page.locator(".example-card").first.click()
        self.page.get_by_role("button", name="生成提示词").click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")

    def test_01_preview_examples_and_desktop_layout(self):
        self.page.goto(self.url)
        expect(self.page.locator("h1")).to_have_text("PromptForge")
        expect(self.page.locator(".result-card")).to_have_count(0)
        expect(self.page.locator(".options")).to_be_hidden()
        expect(self.page.locator(".refine-section")).to_have_count(0)
        ARTIFACTS.mkdir(parents=True,exist_ok=True)
        self.page.screenshot(path=str(ARTIFACTS/"desktop.png"))
        self.page.locator(".option-toggle").click()
        self.page.locator(".example-card").first.click()
        expect(self.page.locator("#prompt-input")).to_contain_text("", use_inner_text=False)
        self.assertIn("自由职业者", self.page.locator("#prompt-input").input_value())
        self.page.get_by_role("button", name="生成提示词").click()
        expect(self.page.get_by_role("dialog")).to_be_visible()
        self.page.get_by_role("button", name="深色", exact=True).click()
        expect(self.page.locator("html")).to_have_attribute("data-theme", "dark")
        self.page.get_by_role("button", name="浅色", exact=True).click()
        self.page.keyboard.press("Escape")

    def test_02_mobile_no_overflow_and_accessible_navigation(self):
        self.page.set_viewport_size({"width":390,"height":844})
        self.page.goto(self.url)
        expect(self.page.locator(".topbar")).to_be_visible()
        self.assertLessEqual(self.page.evaluate("document.documentElement.scrollWidth"),390)
        self.page.screenshot(path=str(ARTIFACTS/"mobile.png"))
        self.page.locator(".topbar").get_by_role("button", name="设置与偏好").click()
        expect(self.page.get_by_role("dialog")).to_be_visible()
        self.assertLessEqual(self.page.evaluate("document.documentElement.scrollWidth"),390)
        self.page.keyboard.press("Tab")
        self.assertTrue(self.page.evaluate("document.querySelector('[role=dialog]').contains(document.activeElement)"))

    def test_03_stream_terminal_shortcuts_and_model_switch(self):
        self.native(); self.generate()
        expect(self.page.locator(".rendered-prompt")).not_to_contain_text("正在打磨")
        expect(self.page.locator(".rendered-prompt")).not_to_contain_text("不应该出现")
        self.page.keyboard.press("Control+Shift+C")
        self.page.wait_for_function("window.lastCopied?.includes('最终版本 Generate')")
        self.page.locator(".option-toggle").click()
        self.page.get_by_label("切换模型", exact=True).select_option("test-b")
        self.page.locator(".option-toggle").click()
        self.page.keyboard.press("Control+Enter")
        expect(self.page.get_by_role("button", name="停止生成")).to_be_visible()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")
        calls=self.page.evaluate("window.testCalls.filter(x=>x.cmd==='generate_prompt')")
        self.assertEqual(calls[-1]["args"]["data"]["model"],"test-b")
        self.assertNotEqual(calls[0]["args"]["data"]["request_id"],calls[1]["args"]["data"]["request_id"])

    def test_04_refine_actions_versions_and_favorites(self):
        self.native(); self.generate()
        self.page.locator(".refine-toggle").click()
        for label, action in [("优化表达","Optimize"),("补全细节","Complete"),("精简内容","Shorten"),("增强效果","Enhance")]:
            self.page.get_by_role("button",name=label,exact=True).click()
            expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 "+action)
        self.page.get_by_label("自定义修改要求").fill("增加输出格式")
        self.page.get_by_role("button",name="修改",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Revise")
        self.page.get_by_label("收藏提示词",exact=True).click()
        expect(self.page.get_by_label("收藏提示词",exact=True)).to_have_class("icon-button small selected")
        self.page.get_by_label("查看版本").click()
        expect(self.page.get_by_role("dialog")).to_be_visible()
        self.page.get_by_role("button",name="恢复此版本").last.click()
        expect(self.page.get_by_role("dialog")).not_to_be_visible()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")

    def test_05_cancel_releases_single_request_lock(self):
        self.native(); self.page.locator("#prompt-input").fill("测试取消")
        self.page.keyboard.press("Control+Enter")
        self.page.get_by_role("button",name="停止生成").click()
        expect(self.page.locator(".toast")).to_contain_text("生成已取消")
        expect(self.page.get_by_role("button",name="生成提示词")).to_be_enabled()
        self.page.keyboard.press("Control+Enter")
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")

    def test_06_provider_form_preserves_secrets_then_replaces_them(self):
        self.native(); self.page.get_by_role("button",name="设置与偏好",exact=True).click()
        self.page.get_by_role("button",name="测试连接",exact=True).click()
        expect(self.page.locator(".form-status")).to_contain_text("测试连接成功")
        self.assertIsNone(self.page.evaluate("window.testCalls.find(x=>x.cmd==='test_connection').args.data.secrets"))
        self.page.get_by_label("API Key",exact=True).fill("test-write-only-key")
        self.page.get_by_role("button",name="获取模型",exact=True).click()
        expect(self.page.locator(".form-status")).to_contain_text("3 个模型")
        self.page.get_by_label("模型名称",exact=True).fill("test-c")
        self.page.get_by_role("button",name="保存并使用",exact=True).click()
        expect(self.page.locator(".form-status")).to_contain_text("配置已保存")
        expect(self.page.get_by_label("API Key",exact=True)).to_have_value("")
        self.assertEqual(self.page.evaluate("window.testCalls.find(x=>x.cmd==='save_provider').args.data.secrets.key"), "test-write-only-key")
        self.page.keyboard.press("Escape")
        self.page.locator(".option-toggle").click()
        expect(self.page.get_by_label("切换模型",exact=True)).to_have_value("test-c")

    def test_07_history_search_load_delete_and_clear(self):
        self.native(); self.page.get_by_role("button",name="历史记录",exact=False).first.click()
        expect(self.page.locator(".history-card")).to_have_count(1)
        self.page.get_by_label("搜索历史记录").fill("不存在")
        expect(self.page.locator(".empty-history")).to_contain_text("没有找到")
        self.page.get_by_label("搜索历史记录").fill("旧想法")
        expect(self.page.locator(".history-card")).to_have_count(1)
        self.page.locator(".history-open").click()
        expect(self.page.locator("#prompt-input")).to_have_value("旧想法")
        self.page.get_by_role("button",name="历史记录",exact=False).first.click()
        self.page.get_by_label("删除历史记录",exact=True).click()
        expect(self.page.locator(".history-card")).to_have_count(0)
        self.page.get_by_role("button",name="清空历史",exact=True).click()
        self.page.wait_for_function("window.testCalls.some(x=>x.cmd==='clear_history')")

    def test_08_direct_optimize_undo_and_new_input_isolation(self):
        self.native()
        self.page.locator("#prompt-input").fill("请帮我写一个专业的项目总结。")
        self.page.locator(".refine-toggle").click()
        self.page.get_by_role("button",name="优化表达",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Optimize")
        request=self.page.evaluate("window.testCalls.find(x=>x.cmd==='refine_prompt').args.data")
        self.assertEqual(request["current"],"请帮我写一个专业的项目总结。")
        self.assertFalse(self.page.evaluate("window.testCalls.some(x=>x.cmd==='generate_prompt')"))
        self.page.get_by_role("button",name="增强效果",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Enhance")
        self.page.get_by_role("button",name="撤销编辑",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Optimize")
        self.page.get_by_role("button",name="复制",exact=True).click()
        self.page.wait_for_function("window.lastCopied?.startsWith('# 最终版本 Optimize')")
        self.assertNotIn("Tokens",self.page.evaluate("window.lastCopied"))
        self.page.locator("#prompt-input").fill("这是一个完全不同的新需求。")
        expect(self.page.locator(".result-card")).to_have_count(0)
        self.page.get_by_role("button",name="生成提示词").click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")
        fresh=self.page.evaluate("window.testCalls.filter(x=>x.cmd==='generate_prompt').at(-1).args.data")
        self.assertEqual(fresh["current"],"")
        self.assertIsNone(fresh["history_id"])

    def test_09_raw_edit_copy_and_undo(self):
        self.native(); self.generate()
        self.page.get_by_label("切换预览和源码",exact=True).click()
        self.page.get_by_label("编辑提示词正文").fill("这是手动修改后的纯正文。")
        self.page.get_by_role("button",name="复制",exact=True).click()
        self.page.wait_for_function("window.lastCopied === '这是手动修改后的纯正文。'")
        self.page.get_by_role("button",name="撤销编辑",exact=True).click()
        expect(self.page.get_by_label("编辑提示词正文")).to_contain_text("",use_inner_text=False)
        self.assertIn("最终版本 Generate",self.page.get_by_label("编辑提示词正文").input_value())

    def test_10_previous_version_button(self):
        self.native(); self.generate()
        self.page.locator(".refine-toggle").click()
        self.page.get_by_role("button",name="优化表达",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Optimize")
        self.page.get_by_role("button",name="上个版本",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")

    def test_11_all_scene_labels_and_request_values(self):
        self.native()
        self.page.locator(".option-toggle").click()
        expected = ["自动识别", "通用任务", "编程开发", "游戏开发", "AI 智能体", "文案写作", "图像生成", "视频生成", "分析研究"]
        self.assertEqual(self.page.locator("#prompt-scene option").all_text_contents(), expected)
        expect(self.page.locator("#prompt-scene")).to_have_value("自动识别")
        self.page.locator("#prompt-input").fill("请优化这段已有的提示词。")
        self.page.locator(".refine-toggle").click()
        for scene in expected:
            self.page.get_by_label("使用场景",exact=True).select_option(scene)
            before = self.page.evaluate("window.testCalls.filter(x=>x.cmd==='refine_prompt').length")
            self.page.get_by_role("button",name="优化表达",exact=True).click()
            self.page.wait_for_function("n => window.testCalls.filter(x=>x.cmd==='refine_prompt').length > n",arg=before)
            expect(self.page.locator(".refine-section")).to_be_visible()
            request = self.page.evaluate("window.testCalls.filter(x=>x.cmd==='refine_prompt').at(-1).args.data")
            self.assertEqual(request["scene"],scene)
            self.assertEqual(request["length"],"标准")

    def test_12_length_presets_custom_boundaries_and_invalid_submission(self):
        self.native()
        self.page.locator(".option-toggle").click()
        self.assertEqual(self.page.locator("#prompt-length option").all_text_contents(), ["极简（100～200 字）", "标准（200～500 字）", "专业（500～1000 字）", "自定义"])
        expect(self.page.get_by_label("内容长度",exact=True)).to_have_value("标准")
        self.page.locator("#prompt-input").fill("请优化已有提示词，并保留我的约束。")
        self.page.locator(".refine-toggle").click()
        lengths = [("极简",None,"极简"),("标准",None,"标准"),("专业",None,"专业"),("自定义","50","50字"),("自定义","350","350字"),("自定义","5000","5000字")]
        for preset,count,expected_length in lengths:
            self.page.get_by_label("内容长度",exact=True).select_option(preset)
            if count:
                self.page.get_by_label("自定义字数",exact=True).fill(count)
            self.page.get_by_role("button",name="优化表达",exact=True).click()
            expect(self.page.locator(".refine-section")).to_be_visible()
            request = self.page.evaluate("window.testCalls.filter(x=>x.cmd==='refine_prompt').at(-1).args.data")
            self.assertEqual(request["length"],expected_length)
        for invalid in ["", "49", "5001", "350.5"]:
            self.page.get_by_label("自定义字数",exact=True).fill(invalid)
            expect(self.page.get_by_label("自定义字数",exact=True)).to_have_attribute("aria-invalid","true")
            before = self.page.evaluate("window.testCalls.filter(x=>x.cmd==='refine_prompt'||x.cmd==='generate_prompt').length")
            self.page.get_by_role("button",name="优化表达",exact=True).click()
            expect(self.page.locator(".toast-error")).to_contain_text("50～5000")
            self.page.keyboard.press("Control+Enter")
            after = self.page.evaluate("window.testCalls.filter(x=>x.cmd==='refine_prompt'||x.cmd==='generate_prompt').length")
            self.assertEqual(before,after)
        self.page.get_by_label("内容长度",exact=True).select_option("标准")
        expect(self.page.get_by_label("自定义字数",exact=True)).not_to_be_visible()

    def test_13_protocol_change_requires_fresh_credentials(self):
        self.native()
        self.page.get_by_role("button",name="设置与偏好",exact=True).click()
        self.page.get_by_label("API Key",exact=True).fill("key-entered-for-old-protocol")
        self.page.locator(".advanced-settings").evaluate("e => e.open = true")
        self.page.get_by_label("附加请求头（JSON）",exact=True).fill('{"X-Previous":"old"}')
        self.page.get_by_label("API 协议",exact=True).select_option("Claude")
        expect(self.page.get_by_label("API Key",exact=True)).to_have_value("")
        expect(self.page.get_by_label("附加请求头（JSON）",exact=True)).to_have_value("")
        for label in ["测试连接", "获取模型", "保存并使用"]:
            self.page.get_by_role("button",name=label,exact=True).click()
            expect(self.page.locator(".form-status.error")).to_contain_text("重新输入")
        self.assertFalse(self.page.evaluate("window.testCalls.some(x=>['save_provider','test_connection','list_models'].includes(x.cmd))"))
        self.page.get_by_label("更新凭据",exact=False).check()
        self.page.get_by_role("button",name="测试连接",exact=True).click()
        expect(self.page.locator(".form-status.error")).to_contain_text("重新输入")
        self.page.get_by_label("API Key",exact=True).fill("fresh-claude-key")
        self.page.get_by_role("button",name="测试连接",exact=True).click()
        expect(self.page.locator(".form-status")).to_contain_text("测试连接成功")
        self.page.get_by_role("button",name="保存并使用",exact=True).click()
        expect(self.page.locator(".form-status")).to_contain_text("配置已保存")
        saved = self.page.evaluate("window.testCalls.find(x=>x.cmd==='save_provider').args.data")
        self.assertEqual(saved["provider"]["protocol"],"Claude")
        self.assertEqual(saved["secrets"],{"key":"fresh-claude-key","headers":{}})

    def test_14_compact_default_window_and_expanded_options(self):
        self.page.set_viewport_size({"width":680,"height":540})
        self.native()
        self.page.locator("#prompt-input").fill("直接优化这段已有提示词。")
        expect(self.page.locator(".options")).to_be_hidden()
        expect(self.page.locator(".refine-section")).to_have_count(0)
        for action in ("生成选项", "打磨", "生成提示词"):
            expect(self.page.get_by_role("button",name=action,exact=True)).to_be_in_viewport(ratio=1)
        self.page.locator(".option-toggle").click()
        self.page.get_by_label("内容长度",exact=True).select_option("自定义")
        expect(self.page.locator("#custom-length")).to_be_visible()
        self.page.locator(".option-toggle").click()
        self.page.locator(".refine-toggle").click()
        for action in ("优化表达", "补全细节", "精简内容", "增强效果", "修改"):
            expect(self.page.get_by_role("button",name=action,exact=True)).to_be_in_viewport(ratio=1)
        self.page.get_by_role("button",name="优化表达",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Optimize")
        expect(self.page.locator(".result-tools")).to_be_in_viewport(ratio=1)
        self.assertLessEqual(self.page.evaluate("document.documentElement.scrollWidth"),680)

    def test_15_clear_result_preserves_input_history_options_and_undo(self):
        self.native();self.generate()
        prompt=self.page.locator("#prompt-input").input_value()
        self.page.locator(".option-toggle").click()
        self.page.locator("#prompt-scene").select_option("游戏开发")
        self.page.locator(".option-toggle").click()
        self.page.locator(".edit-toggle").click()
        self.page.locator(".result-source").fill("保留这份手改的正文。")
        self.page.locator(".clear-result").click()
        expect(self.page.locator(".result-card")).to_have_count(0)
        expect(self.page.locator("#prompt-input")).to_have_value(prompt)
        self.page.keyboard.press("Control+Shift+C")
        self.assertFalse(self.page.evaluate("testCalls.some(c=>['delete_history','clear_history','copy_text'].includes(c.cmd))"))
        self.page.get_by_label("撤销编辑",exact=True).click()
        expect(self.page.locator(".rendered-prompt")).to_have_text("保留这份手改的正文。")
        self.page.locator(".clear-result").click()
        self.page.get_by_role("button",name="历史记录",exact=True).click()
        expect(self.page.locator(".history-open").filter(has_text="最终版本 Generate")).to_have_count(1)
        self.page.keyboard.press("Escape")
        self.page.locator(".generate-button").click()
        expect(self.page.locator(".rendered-prompt")).to_contain_text("最终版本 Generate")
        req=self.page.evaluate("testCalls.filter(c=>c.cmd==='generate_prompt').at(-1).args.data")
        self.assertEqual((req['input'],req['scene'],req['current'],req['history_id']),(prompt,'游戏开发','',None))

    def test_16_clear_is_disabled_while_streaming(self):
        self.native();self.generate()
        self.page.evaluate("""() => {
            const call=window.__TAURI__.core.invoke;
            window.__TAURI__.core.invoke=(cmd,args)=>cmd!=='generate_prompt'?call(cmd,args):new Promise((_,reject)=>{
                window.cancelActive=()=>reject('已停止生成');
                window.deltaCallback({payload:{request_id:args.data.request_id,text:'流式片段'}});
            });
        }""")
        self.page.locator('.generate-button').click()
        expect(self.page.locator('.rendered-prompt')).to_have_text('流式片段')
        expect(self.page.locator('.clear-result')).to_be_disabled()
        self.page.locator('.cancel-button').click()
        expect(self.page.locator('.rendered-prompt')).to_contain_text('最终版本 Generate')
        expect(self.page.locator('.clear-result')).to_be_enabled()

if __name__ == "__main__":
    unittest.main(verbosity=2)

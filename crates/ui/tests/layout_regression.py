"""Geometry, hit testing and real clicks in the compiled Leptos UI; no live keys."""
import unittest
import browser_test as fixture
from playwright.sync_api import expect


class LayoutRegression(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        fixture.BrowserTests.setUpClass()
        cls.addClassCleanup(fixture.BrowserTests.tearDownClass)

    def setUp(self):
        case = fixture.BrowserTests()
        case.setUp()
        self.addCleanup(case.tearDown)
        self.page = case.page
        self.page.set_default_timeout(4000)
        case.native()

    def size(self, w, h):
        self.page.set_viewport_size({'width': w, 'height': h})
        self.page.evaluate('window.scrollTo(0,0)')

    def button(self, text):
        return self.page.get_by_role('button', name=text, exact=True)

    def reachable(self, locator):
        # Playwright's click can scroll a covered element into view. Check all
        # corners and the centre BEFORE letting it perform any such scrolling.
        self.assertTrue(locator.evaluate('''el => {
            const r = el.getBoundingClientRect();
            // Rounded switches have transparent corners; their enclosing label is
            // also a native hit target. Keep all nine probes for every control.
            const target = el.matches('input[type=checkbox]') ? el.closest('label') : el;
            return r.width > 0 && r.height > 0 && [.1, .5, .9].every(x =>
                [.1, .5, .9].every(y => target.contains(document.elementFromPoint(
                    r.left + x*r.width, r.top + y*r.height))));
        }'''), f'{locator} covered at {self.page.viewport_size}: {locator.bounding_box()}')

    def fits(self, selectors):
        for selector in selectors:
            self.assertLessEqual(self.page.locator(selector).first.evaluate('el => el.scrollWidth-el.clientWidth'), 1,
                                 f'{selector} at {self.page.viewport_size}')

    def test_responsive_actions_and_generated_copy(self):
        for w,h in [(1440,900),(1200,800),(1024,640),(1001,570),(900,680),(761,570),
                    (760,570),(680,540),(390,360),(390,844),(360,640),(320,568)]:
            with self.subTest(size=(w,h)):
                self.size(w,h)
                self.page.locator('#prompt-input').fill(f'为 {w} 宽的界面写说明。')
                self.page.evaluate('window.scrollTo(0,0)')
                self.page.locator('.option-toggle').click()
                self.fits(['html','.input-card','.preference-grid','.model-bar'])
                self.page.locator('.option-toggle').click()
                self.page.evaluate('window.scrollTo(0,0)')
                self.reachable(self.page.locator('.generate-button'))
                self.reachable(self.button('设置与偏好'))
                self.page.locator('.generate-button').click()
                expect(self.page.locator('.rendered-prompt')).to_contain_text('最终版本 Generate')
                self.page.evaluate('() => new Promise(r => requestAnimationFrame(()=>requestAnimationFrame(r)))')
                self.reachable(self.button('复制'))
                self.reachable(self.button('清空'))
                self.button('复制').click()
                self.assertTrue(self.page.evaluate("window.lastCopied.startsWith('# 最终版本 Generate')"))
                self.page.get_by_label('关闭通知').click()

    def test_dialog_internals_and_keyboard_height(self):
        self.page.keyboard.press('Control+,')
        self.page.locator('summary').click()
        for w,h in [(1200,800),(761,570),(390,844),(360,640),(320,568),(390,318),(680,330)]:
            with self.subTest(size=(w,h)):
                self.size(w,h)
                self.fits(['.modal','.settings-body','.provider-fields','.settings-actions','.advanced-settings'])
                toggle=self.page.locator('.toggle-row input')
                box=toggle.bounding_box()
                self.assertTrue(32<=box['width']<=52 and 18<=box['height']<=32,box)
                toggle.scroll_into_view_if_needed(); self.reachable(toggle)
                old=toggle.is_checked(); toggle.click();self.assertNotEqual(old,toggle.is_checked())
                self.reachable(self.button('保存并使用'));self.reachable(self.button('测试连接'))
                self.button('测试连接').click()
                expect(self.page.locator('.form-status')).to_contain_text('成功')
                self.reachable(self.button('保存并使用'))

    def test_small_screen_new_and_history(self):
        self.size(320,568)
        self.page.locator('#prompt-input').fill('手机初稿')
        self.button('新建提示词').click()
        expect(self.page.locator('#prompt-input')).to_have_value('')
        self.button('历史记录').click()
        self.fits(['.history-toolbar','.history-list','.history-card'])
        self.reachable(self.button('清空历史'))
        self.page.locator('.history-open').click()
        expect(self.page.locator('.rendered-prompt')).to_have_text('旧结果')
        self.page.get_by_label('查看版本').click()
        self.fits(['.version-list','.version-card'])
        self.page.keyboard.press('Escape')
        self.button('新建提示词').click()
        expect(self.page.locator('#prompt-input')).to_be_focused()

    def test_empty_edit_remains_editable(self):
        self.page.locator('#prompt-input').fill('测试编辑')
        self.page.locator('.generate-button').click()
        expect(self.page.locator('.rendered-prompt')).to_contain_text('最终版本')
        self.page.locator('.edit-toggle').click()
        editor=self.page.get_by_label('编辑提示词正文')
        editor.fill('');expect(editor).to_be_focused();expect(self.button('复制')).to_be_disabled()
        editor.fill('新的正文');self.button('复制').click()
        self.page.wait_for_function("window.lastCopied==='新的正文'")

    def test_model_select_manual_fallback_and_long_identifiers(self):
        self.size(360,640);self.button('设置与偏好').click()
        model=self.page.get_by_label('模型名称',exact=True)
        model.fill('');self.button('保存并使用').click()
        expect(self.page.locator('.form-status.error')).to_contain_text('模型名称')
        self.button('获取模型').click()
        self.page.get_by_label('可用模型',exact=True).select_option('test-b')
        expect(model).to_have_value('test-b')
        long_id='organization/'+'very-long-model-'*24
        model.fill(long_id);self.page.get_by_label('配置名称',exact=True).fill('工作站'*40)
        self.button('保存并使用').click();expect(self.page.locator('.form-status')).to_contain_text('配置已保存')
        self.fits(['.settings-body','.provider-fields','.model-input-row'])
        self.page.keyboard.press('Escape');expect(self.page.get_by_label('切换模型',exact=True)).to_have_value(long_id)
        self.page.locator('.option-toggle').click()
        self.fits(['html','.model-bar','.model-picker'])

    def test_dark_mode_history_and_stream_controls_are_distinct(self):
        self.page.keyboard.press('Control+,');self.button('深色').click()
        toggle=self.page.locator('.toggle-row input');self.assertTrue(toggle.is_checked());toggle.click()
        self.page.locator('summary').click();stream=self.page.get_by_label('启用流式输出')
        self.assertTrue(stream.is_checked());stream.click();self.button('保存并使用').click()
        expect(self.page.locator('.form-status')).to_contain_text('配置已保存')
        self.page.keyboard.press('Escape');self.page.keyboard.press('Control+,')
        self.assertFalse(toggle.is_checked());self.assertFalse(stream.is_checked());expect(self.page.locator('html')).to_have_attribute('data-theme','dark')

if __name__ == '__main__':
    unittest.main(verbosity=2)

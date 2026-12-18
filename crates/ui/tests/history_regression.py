"""State regressions against an existing dist, with browser_test's loopback server and NATIVE.

From the repository root (PowerShell, no build):
  $env:PYTHONPATH = (Resolve-Path .work/pylibs).Path
  $env:FORGE_UI_TEST_SITE = (Resolve-Path crates/ui/dist).Path
  python -B crates/ui/tests/history_regression.py -v
"""
import re
import unittest

import browser_test as fixture
from playwright.sync_api import expect


# Only the first refine is held. The real fixture handles cancellation, subsequent
# requests and history. No timer races against the user's click on Stop.
HOLD_REFINE = """() => {
    const core = window.__TAURI__.core, invoke = core.invoke;
    core.invoke = (cmd, args) => {
        if (cmd !== 'refine_prompt') return invoke(cmd, args);
        core.invoke = invoke;
        window.testCalls.push({cmd, args});
        const request_id = args.data.request_id;
        return new Promise((_, reject) => {
            window.cancelActive = () => reject('生成已取消');
            window.interrupt = () => reject('流式响应意外中断');
            window.deltaCallback({payload: {request_id, text: '非完整片段'}});
        });
    };
}"""

# Simulate a successful commit whose IPC response arrives after navigation.
HOLD_RESTORE = """() => {
    const core = window.__TAURI__.core, invoke = core.invoke;
    core.invoke = async (cmd, args) => {
        const value = await invoke(cmd, args);
        if (cmd === 'restore_version') {
            core.invoke = invoke;
            await new Promise(resolve => window.releaseRestore = resolve);
        }
        return value;
    };
}"""


class HistoryRegression(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Compose rather than subclass: don't also collect the layout/config tests.
        fixture.BrowserTests.setUpClass()
        cls.addClassCleanup(fixture.BrowserTests.tearDownClass)

    def loaded(self):
        case = fixture.BrowserTests()
        case.setUp()
        self.addCleanup(case.tearDown)
        case.native()
        self.page = case.page
        self.page.set_default_timeout(5000)
        self.open_history()
        self.page.locator('.history-open').click()
        self.result = self.page.locator('.rendered-prompt')
        self.star = self.page.get_by_label('收藏提示词', exact=True)
        self.previous = self.button('上个版本')
        expect(self.result).to_have_text('旧结果')
        expect(self.previous).to_be_enabled()

    def button(self, name):
        return self.page.get_by_role('button', name=name, exact=True)

    def open_history(self):
        self.page.get_by_role('button', name='历史记录').first.click()
        expect(self.page.locator('.history-open').filter(has_text='旧想法')).to_be_visible()

    def close_history(self):
        self.page.keyboard.press('Escape')
        expect(self.page.get_by_role('dialog')).to_be_hidden()

    def filter_out_favorite(self):
        self.star.click()
        expect(self.star).to_have_class(re.compile(r'\bselected\b'))
        self.open_history()
        self.page.get_by_label('搜索历史记录').fill('绝不匹配的关键词')
        expect(self.page.locator('.empty-history')).to_be_visible()

    def last_data(self, cmd):
        self.page.wait_for_function('cmd => testCalls.some(c => c.cmd === cmd)', arg=cmd)
        return self.page.evaluate('cmd => testCalls.filter(c => c.cmd === cmd).at(-1).args.data', cmd)

    def test_search_is_not_the_active_draft(self):
        self.loaded()
        self.filter_out_favorite()
        self.close_history()
        expect(self.result).to_have_text('旧结果')
        expect(self.star).to_have_class(re.compile(r'\bselected\b'))
        expect(self.previous).to_be_enabled()
        self.previous.click()
        expect(self.result).to_have_text('第一版')
        self.assertEqual(self.last_data('restore_version'), [1, 0])
        expect(self.star).to_have_class(re.compile(r'\bselected\b'))

    def test_filtered_clear_preserves_favorite_binding(self):
        self.loaded()
        self.filter_out_favorite()
        self.button('清空历史').click()
        self.page.wait_for_function("testCalls.some(c => c.cmd === 'clear_history')")
        self.close_history()
        self.open_history()
        self.page.get_by_role('dialog').get_by_role('button', name='我的收藏', exact=True).click()
        expect(self.page.locator('.history-open')).to_have_count(1)
        expect(self.page.locator('.history-open')).to_contain_text('旧结果')
        self.close_history()
        expect(self.star).to_be_enabled()
        expect(self.previous).to_be_enabled()
        self.button('打磨').click()
        self.button('优化表达').click()
        self.page.locator('.refine-toggle').click()
        self.assertEqual(self.last_data('refine_prompt')['history_id'], 1)

    def test_undo_after_removal_never_reuses_deleted_id(self):
        for command in ('delete_history', 'clear_history'):
            with self.subTest(command=command):
                self.loaded()
                self.page.get_by_role('button', name='新建提示词').click()
                self.open_history()
                if command == 'delete_history':
                    self.page.get_by_label('删除历史记录', exact=True).click()
                else:
                    self.button('清空历史').click()
                expect(self.page.locator('.empty-history')).to_be_visible()
                self.close_history()
                # A product may purge deleted snapshots altogether. If it keeps
                # the text undoable, only a detached draft may come back.
                undo = self.button('撤销编辑')
                if not undo.is_visible() or undo.is_disabled():
                    expect(self.page.locator('#prompt-input')).to_have_value('')
                    self.page.locator('#prompt-input').fill('旧结果')
                else:
                    undo.click()
                    expect(self.result).to_have_text('旧结果')
                self.button('打磨').click()
                self.button('优化表达').click()
                data = self.last_data('refine_prompt')
                self.assertEqual(data['current'], '旧结果')
                self.assertIsNone(data['history_id'], '撤销可保留草稿，但不能向已删除记录追加版本')

    def test_late_restore_cannot_overwrite_a_new_draft(self):
        self.loaded()
        self.page.evaluate(HOLD_RESTORE)
        self.page.get_by_label('查看版本').click()
        self.page.locator('.version-card').filter(has_text='第一版').get_by_role(
            'button', name='恢复此版本').click()
        self.page.wait_for_function('typeof window.releaseRestore === "function"')
        self.assertEqual(self.last_data('restore_version'), [1, 0])
        self.page.keyboard.press('Escape')
        new = self.page.get_by_role('button', name='新建提示词').first
        field = self.page.locator('#prompt-input')
        switched = self.page.get_by_role('dialog').is_hidden() and new.is_enabled()
        if switched:
            new.click()
            field.fill('绝不能被覆盖的新草稿')
        # Wait through the promise continuation and UI paint before asserting
        # that the already-visible draft has NOT changed.
        self.page.evaluate('''async () => {
            window.releaseRestore();
            await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        }''')
        if switched:
            self.assertEqual(field.input_value(), '绝不能被覆盖的新草稿')
            expect(self.page.locator('.result-card')).to_have_count(0)
        else:
            expect(new).to_be_enabled()
            self.close_history()
        self.open_history()
        self.page.locator('.history-open').click()
        expect(self.result).to_have_text('第一版')
        self.page.get_by_label('查看版本').click()
        expect(self.page.locator('.version-card pre')).to_have_text(['第一版', '旧结果', '第一版'])

    def test_failed_refine_keeps_complete_material_for_retry(self):
        for reason in ('取消', '中断'):
            with self.subTest(reason=reason):
                self.loaded()
                self.button('打磨').click()
                self.page.evaluate(HOLD_REFINE)
                self.button('优化表达').click()
                expect(self.result).to_have_text('非完整片段')
                first = self.last_data('refine_prompt')
                if reason == '取消':
                    self.page.get_by_role('button', name='停止生成').click()
                    self.assertEqual(self.last_data('cancel_generation'), first['request_id'])
                else:
                    self.page.evaluate('window.interrupt()')
                expect(self.page.locator('.toast')).to_contain_text(reason)
                expect(self.button('优化表达')).to_be_enabled()
                self.page.evaluate("id => window.deltaCallback({payload:{request_id:id,text:'迟到片段'}})",
                                   first['request_id'])
                self.button('优化表达').click()
                self.page.wait_for_function("testCalls.filter(c => c.cmd === 'refine_prompt').length === 2")
                retry = self.last_data('refine_prompt')
                self.assertNotEqual(retry['request_id'], first['request_id'])
                self.assertEqual(retry['history_id'], 1)
                self.assertEqual(retry['current'], '旧结果', '不能用取消或中断后的残片继续打磨')
                expect(self.result).to_contain_text('最终版本 Optimize')
                self.page.get_by_label('查看版本').click()
                expect(self.page.locator('.version-card')).to_have_count(3)


if __name__ == '__main__':
    unittest.main(verbosity=2)

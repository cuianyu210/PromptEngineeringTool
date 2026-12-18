# Prompt Forge UI

Leptos **0.8 CSR** + Trunk。只依赖 `forge-core` 的共享类型；所有模型、存储、系统剪贴板操作走既有 IPC。

## 界面与交互

- 桌面与手机使用单列编辑器，选项和打磨工具按需展开。结果支持清空及撤销，不删除历史。支持浅色 / 深色 / 跟随系统。
- 三个可直接填入输入框的真实需求示例。没有模拟生成结果或网络素材。
- 生成，以及直接优化输入、补全、精简、增强、自定义修改；不必先 Generate。
- 输入发生变更会清除旧输出、修改要求和历史关联。Generate 不携带旧 `current`；改写以当前正文为素材。
- 本地撤销（最多 40 个编辑快照）、可编辑正文、上个历史版本、版本列表恢复、历史搜索/收藏/删除/清空（保留收藏）。
- 字数和粗略 Token 预估（非真实 tokenizer，不作为计费依据）。复制只传正文，不包含状态、标题或字数。
- 多配置与模型切换，四种协议，API URL、路径、认证方式、附加 Header、超时、输出上限、流式开关；测试连接与获取模型。
- API Key 和 Header 不回显、不进入浏览器存储。未选择更新凭据时传 `secrets: null`；更新时同时替换 Key 和 Header。
- 键盘：`Ctrl/⌘+Enter` 生成，`Ctrl/⌘+Shift+C` 复制，`Ctrl/⌘+,` 设置，非编辑区 `N` 新建，`Esc` 关闭面板；弹窗焦点约束、恢复和减少动画偏好。

## IPC

`src/ipc.js` 只使用 `window.__TAURI__.core.invoke` / `event.listen`。无参数 `{}`，一个参数 `{ data: value }`，恢复版本 `{ data: [id, index] }`。中文拒绝原因直接显示。

只有一个生成请求可在途。先订阅 `prompt-delta`，严格匹配 `request_id`；终态完整文本覆盖临时增量，不重复拼接。取消等待原 Promise 结束再释放生成锁。

无 Tauri 的浏览器模式仅用于界面预览：示例、主题和布局可用；生成、模型配置持久化等明确报错，不伪造成功。主题偏好是唯一允许的浏览器持久化。

## 构建与测试

最终 Trunk 打包由主集成人员执行；入口 `crates/ui/index.html`，二进制 `forge-ui`。无需 npm 前端依赖。

```powershell
# 在仓库根目录；只检查/测试 UI，不格式化整个工作区
powershell -File crates/ui/tests/verify.ps1 -Offline
node --test crates/ui/tests/ipc.test.mjs

# 主集成人员最终构建（本 Agent 不写根 dist 或 Trunk 配置）
.work/tools/trunk.exe build crates/ui/index.html --dist dist
```

`verify.ps1` 在本包 `.delivery/check` 建立独立验证清单，并只复制 core 类型用于编译。Cargo 缓存、锁和输出均在 `.delivery`；不改根 `Cargo.lock`。首次无缓存运行时省略 `-Offline`。

可选真实浏览器回归（测试自行注入 native test double，绝不进入产品）：

```powershell
$env:FORGE_UI_TEST_SITE = '绝对路径/到/已构建UI'
python -B -m unittest discover -s crates/ui/tests -p "*.py" -v
```

需要 Python Playwright 和本机 Edge。覆盖桌面/手机、焦点、流式终态、取消、模型/凭据、历史/收藏/恢复、直接优化/撤销、新输入隔离以及纯正文复制。

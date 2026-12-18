# PromptForge · 提示词工坊 0.1.2

用一句需求或已有提示词，生成可直接粘贴到另一段 AI 对话中的成稿。界面使用 Leptos / WebAssembly，Tauri 2 的 Rust 原生端负责网络、提示词组装、历史与密钥。无需账号、同步服务或自建后端。

## 首次使用

- **Windows x64**：双击 `PromptForge.exe` 直接使用，或运行 `PromptForge-Setup.exe` 安装。需要 WebView2 Runtime。此构建未做商业 Authenticode 签名。
- **Android ARM64**：将 `PromptForge.apk` 传到手机后使用系统安装器安装。要求 API 24+、支持 WASM 的新版 Android System WebView。安装包是本地签名的侧载版本，不是应用商店版本。
- 首次点击 **配置模型**，也可点右上角的齿轮。填写配置名称、协议、可信中转站的 HTTPS Base URL 和 API Key。点击 **获取模型**，从 **可用模型** 列表选择，或者直接手填该站实际提供的模型 ID。**测试连接**会向所选服务发出短生成请求，可能产生少量费用。点击 **保存并使用**，关闭设置面板。
- 在工作台输入需求，点击 **生成提示词**。已有成稿可点击 **打磨 → 优化表达**；也可以补全、精简、增强、按修改要求迭代。切换到编辑模式可以手改，复制只取原文，不附加状态、标题和字数。复制后可在另一个 AI 的全新会话中粘贴。
- Windows 快捷键：`Ctrl+Enter` 生成，`Ctrl+Shift+C` 复制，`Ctrl+,` 设置，`Esc` 关闭弹窗。修改原始需求会清除关联的旧输出。点结果区「清空」可只清除工作结果，保留输入、偏好和历史；可通过「撤销」恢复。

取消或中断打磨后，程序会恢复前一份完整正文；搜索历史不会更改工作台当前记录或收藏状态。顶部的「＋」开始新草稿，时钟打开历史和收藏。「选项」中可切换站点、模型、场景、长度、语言及示例。结果旁的「清空」只清除本次结果和关联的修改要求，不清空原始需求、选项和历史。误点后可点顶部的撤销箭头恢复；生成中不能清空。

主界面只有输入框和生成结果；使用场景、长度和语言藏在「选项」，优化、精简等操作在「打磨」。历史、模型设置和版本记录按需从顶部按钮打开。

## 接入说明

| 中转协议 | 典型 Base URL 后缀 | 自动认证 | 生成路径（相对 API 根） |
|---|---|---|---|
| OpenAI Chat Completions | `/v1` | Bearer | `chat/completions` |
| OpenAI Responses | `/v1` | Bearer | `responses` |
| Claude Messages | `/v1` | `x-api-key` | `messages` |
| Gemini 原生 | `/v1beta` | `x-goog-api-key` | `models/{model}:generateContent` 或流式对应路径 |

按中转站对外提供的**协议**而非模型品牌选择。例如通过兼容 Chat 接口调用其他品牌模型，仍选第一项。高级设置可填同源完整路径或相对路径、认证请求头名、附加请求头 JSON（如 `{"X-Project":"work"}`）、超时、输出上限与流式开关。不支持完全自定义的请求体/响应结构，也不会跨站跟随重定向。仅本机回环允许 HTTP，其余地址要求 HTTPS。中转服务必须可直接访问，程序不读取系统 HTTP 代理。

- 无权限列举模型时直接手填。出现 401/403 检查 Key 和认证头；404 检查路径和协议；429 检查额度和限流；流式协议不兼容可关闭流式再试。连接测试使用非流式短请求，不能保证长任务或流式能力。
- 八场景：通用任务、编程开发、游戏开发、AI 智能体、文案写作、图像生成、视频生成、分析研究。也可以自动识别。生图和视频场景仅生成文本提示词。
- 极简 100～200 字、默认标准 200～500 字、专业 500～1000 字，或自定义 50～5000 字。长度是目标而非硬裁剪；Token 为估算，并非计费数据。缺失的必要条件会提示模型使用待补充标记，模型未必完全遵守要求。

## 隐私和存储

请求由本机直接发往选定站点，包含本次素材、当前稿和修改要求，不上传整个历史。只有你信任的站点才应接收凭据和内容。不要把真实 Key 写入配置名称、模型名、URL、提示词或调试日志。

- Windows 数据库 `%LOCALAPPDATA%\com.promptforge.app\promptforge.sqlite3`；Android 使用应用本地目录。凭据和附加请求头一起加密（Windows 当前用户 DPAPI；Android Keystore AES-GCM）。更换地址、协议、认证方式或路径时重新输入凭据。更新时 Key 和附加头整体替换；解密失败不会降级到明文。
- 站点元数据、设置、需求与结果使用本地 SQLite，不是整库加密。最近 100 条非收藏记录及全部收藏，每条最多 10 个版本。可以关闭历史；关闭不自动删除已有内容。清空历史保留收藏，收藏需要单独删除。手动编辑不会自动写入新的历史版本。系统剪贴板由系统及其他应用管理。

## 从源码构建（Windows）

在解压后的源码根目录打开 PowerShell。需要 Git、Rust stable MSVC、Visual Studio C++ Build Tools 与 Windows SDK、Node.js 及 npm。本次使用 Rust 1.100.0、Node 24.19、Trunk 0.22.2、wasm-bindgen 0.2.130。以下命令在依赖未安装时执行；两个脚本会自动安装锁定的 Tauri CLI 并构建前端。

```powershell
rustup target add wasm32-unknown-unknown aarch64-linux-android
cargo install trunk --version 0.22.2 --locked
cargo install wasm-bindgen-cli --version 0.2.130 --locked
./scripts/build-windows.ps1
./scripts/build-android.ps1
```

Android 还需 Android Studio JBR/JDK（本次为 25）、SDK 平台 36 和 37.0、Build Tools 37.0.0、NDK 27.2.12479018，安装位置不标准时设置 `JAVA_HOME`、`ANDROID_HOME`、`NDK_HOME`。Rust ARM64 库与 APK 按 16 KiB 页对齐。已包含 Gradle 工程，不要重新运行 `tauri android init` 覆盖它。发布构建脚本自动重映射 Rust 编译路径，避免将开发者用户名或 checkout 路径写入程序调试符号或 panic 信息。Windows 需允许创建符号链接。首次构建要能访问 Rust、npm、Gradle、Google Maven 等依赖仓库。

产物在 `dist/`。Android 脚本首次运行时在 `%LOCALAPPDATA%\PromptForge-Signing` 创建独立 `release.p12` 和当前用户 DPAPI 保护的口令文件。签名身份不随源码发布。后续覆盖安装必须沿用原签名并提升版本；妥善保留原机器和账户的签名资料，不要将密钥提交源码库。另一台机器首次构建会生成不同签名。

## 验证

```powershell
cargo fmt --all -- --check
cargo test --workspace --release --locked
cargo test --manifest-path tests/Cargo.toml --locked
node --test crates/ui/tests/ipc.test.mjs
# 先构建一次前端。浏览器验证使用本机 Edge 和模拟 IPC。
python -m pip install playwright
$env:FORGE_UI_TEST_SITE = (Resolve-Path crates/ui/dist).Path
python -B -m unittest discover -s crates/ui/tests -p "*.py" -v
```

离线演示可按 `tests/README.md` 启动回环模拟服务（仅固定样例，不是真实模型）。真机验收步骤见 `tests/ACCEPTANCE.md`。`crates/core/CONTRACT.md` 说明 IPC 及模块接口。正式交付的 `VERIFICATION.txt` 分开记录实际测试、模拟测试与尚未执行的测试。

## 源码差异及回滚

本版 `DIFF.patch` 相对于 v0.1.2（`0.1.2`）。在一份独立的旧版源码副本中运行 `git apply /path/to/DIFF.patch` 即可重建新版。回滚时将 `ROLLBACK.sh` 和补丁放在同一个目录，用 Git Bash 执行 `bash /path/to/ROLLBACK.sh /path/to/新版源码副本` 检查，追加 `--apply` 才实际恢复旧源码。不会更改应用数据、Git 历史或签名材料。

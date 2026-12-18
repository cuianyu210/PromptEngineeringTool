# Agent 06 独立黑盒 QA

最近一次实测：[RESULTS.md](RESULTS.md)（2026-12-18：60 passed，0 failed；含新旧菜单映射兼容测试）。

仅使用 `crates/core/CONTRACT.md`、`forge_core` 类型与模块公开函数；不导入任何私有解析器、不修改生产模块、不提交 Git。`Cargo.toml` 的空 `[workspace]` 与 `../crates/...` 路径依赖使这里成为独立集成测试 crate，不需要修改根 workspace。

## 一键运行

在项目根目录执行（Windows PowerShell）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File ./tests/run.ps1
```

或直接运行：

```powershell
$env:CARGO_TARGET_DIR = "$PWD/tests/target"
$env:NO_PROXY = '127.0.0.1,localhost,::1'
cargo test --manifest-path tests/Cargo.toml --locked -- --test-threads=4
```

首次尚无 `Cargo.lock` 时去掉 `--locked`；生成的锁文件只在 `tests/`。Cargo 首次解析/下载依赖可能访问包注册表；**所有被测 HTTP 请求仅发往动态分配的 `127.0.0.1` 端口**。不读取环境变量中的真实 Key，不使用真实账号，不访问任何实际模型服务。`run.ps1` 在独立进程临时禁用代理并恢复原值，防止回环测试经过环境代理。

单独验证已就绪模块：

```powershell
cargo test --manifest-path tests/Cargo.toml --test protocol_http
cargo test --manifest-path tests/Cargo.toml --test storage_restart
cargo test --manifest-path tests/Cargo.toml --test prompt_contract
cargo test --manifest-path tests/Cargo.toml --test schema_security
cargo fmt --manifest-path tests/Cargo.toml -- --check
python -m unittest discover -s tests -p manual_mock_test.py -v
```

这些命令仍会解析声明的路径依赖；模块目录/manifest 尚未出现时会先报依赖错误。**不以临时桩替代生产模块，不把编译失败改成跳过。** 空库缺少公开函数时，应等待对应 Agent 提供 API 后重跑，不调整生产代码来让 QA 通过。

## 覆盖与判定

| 文件 | 黑盒覆盖 |
|---|---|
| `integration/protocol_http.rs` | 四协议各自的非流式完整结果、真实 chunked HTTP/SSE 流、中文 UTF-8 跨字节分片、仅增量回调、完整终态不重复、标准路由/鉴权/消息完整性 |
| 同上 | 预取消无请求、等待响应头取消、首个 delta 后取消、非流式 body 卡住取消、干净 EOF 缺终态、chunked 响应强制断连、401/429/500、SSE 内错误、坏 JSON/错误 Content-Type、长度截断、模型列表/连接测试 |
| `integration/storage_restart.rs` | `Store: Send`、共享引用 API、设置/Provider/不透明密文字节、中文查询、输出查询、版本追加/恢复、收藏、清空保留收藏、删除/更新、时间戳/排序、重新打开与真实子进程重启 |
| 同上 | 子进程成功写入后直接退出、不运行析构，再打开检查已提交记录；不是断电或任意写入时刻 kill 的证明 |
| `integration/prompt_contract.rs` | 六动作材料与约束保留、自包含规则、禁止编造/未知信息处理、原文不提升为 system 指令、路由元数据不混入模型材料、默认选项、Unicode/确定性 |
| `integration/schema_security.rs` | PascalCase 枚举、snake_case 字段、默认值、公开响应无 credential 字段、`secrets: None` 与显式替换区分、JSON Unicode 往返 |
| `integration/workflow.rs` | 四协议×两种输出模式串联真实 builder → provider → Store，检查消息传递、完整文本入库、修订版本与重新打开 |
| `ACCEPTANCE.md` | 原生宿主 IPC、真实 OS 凭据保护、桌面/手机 UI、安装/升级/卸载、跨应用剪贴板人工验收 |

`schema_security` 中 JSON envelope/delta 检查是**数据契约测试**，不声称已调用原生宿主 IPC。凭据保护/更换 endpoint 后失效规则属于宿主，不能仅凭 `Store` 接收不透明字节证明。模型输出的实际语义质量不能由固定 HTTP fixture 证明；自动测试检查发给模型的要求，人工清单另验最终提示词。

### 固定假数据与隔离

- API key：`qa06-NOT-A-REAL-KEY-93e4c1`；附加 header 也是固定假数据。
- 临时数据库仅位于 `tests/.tmp/qa06-*`，正常结束自动移除；进程退出测试也只操作这个路径。
- 每个 HTTP 用例独占动态端口，无硬编码可冲突端口；所有等待有 deadline，mock 在 Drop 时终止。
- 默认路由验收基线：`/v1/chat/completions`、`/v1/responses`、`/v1/messages`、`/v1beta/models/qa-model:generateContent` / `:streamGenerateContent?alt=sse`。如产品正式改变公开路由约定，需记录决策后更新用例，而不是偷偷跟随私有实现。
- `prompt_contract` 对自包含/不得编造用一组同义关键词检查，不绑定整段提示词快照。这是明确的产品语义基线；如使用完全不同措辞，人工确认等价后再改关键词。
- `restart_child_process` 是唯一显式 `#[ignore]` 的内部子进程入口，由正常测试 `database_reopens_in_a_new_process_and_recovers_a_committed_write` 自动执行两次；不是跳过数据库重启覆盖。

## 人工 UI 回环服务

```powershell
python ./tests/manual_mock.py --port 8765 --scenario normal
```

模型填 `qa-model`，四协议 Base URL 分别为 `http://127.0.0.1:8765/v1`（Chat/Responses/Claude）和 `http://127.0.0.1:8765/v1beta`（Gemini）。填上面的假 key，严禁真实 Key。分别打开/关闭流式，比较 UI 与 `manual_mock.py` 的 `TEXT` 常量。支持 `--scenario rate-limit`、`interrupt`、`slow`；切换场景前 Ctrl+C 停止旧进程。此服务仅用于 UI 状态/复制验收，静态输出不代表模型理解了用户任务。

Android 真机可通过 `adb reverse tcp:8765 tcp:8765` 将设备回环映射到开发机服务；结束时执行 `adb reverse --remove tcp:8765`。其它设备使用其本机回环服务或平台提供的端口转发；不要为方便而把服务开放到 `0.0.0.0`。

## 交付记录

`.delivery/VERIFICATION.txt` 和日志记录真实执行结果；未跑项目标为 `NOT RUN`。`.delivery/MODIFIED.json` 记录本轮变更及前后 SHA-256，`.delivery/DIFF.patch` 重现本轮修改，`.delivery/ROLLBACK.ps1` 仅在当前 hash 匹配交付内容时恢复原有文件或删除本轮新增文件，不覆盖他人后续修改、不涉及其它模块。旧交付记录保留在本轮备份目录。回滚与补丁重建只在 `tests/.delivery/` 沙箱副本上验证。

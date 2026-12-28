# 24 RPC 兼容与能力缺口台账

> 用途：记录 desktop-gpui 与用户自装 omp 之间的版本兼容基线、启动参数探测降级、RPC 能力缺口与解决路径。
> 维护：缺口新增或关闭时同步本表；版本基线变更时同步 `omp-recommended.json`。

## 1. 版本基线

- omp 由用户自行安装（PATH 扫描），本仓库不打包 omp，因此用「内嵌推荐版本 + 最低版本」做版本跟踪。
- 唯一来源：`omp-recommended.json`
  - `recommendedOmpVersion`：19.8.0
  - `minimumOmpVersion`：18.12.0
  - `updatedAt`：2026-12-18
- 判定逻辑：`omp-core/src/omp_env.rs`
  - `version_tuple(raw)` 从探测输出提取三段版本号（兼容 `omp/19.8.11（退出码 Some(0)）`、`v19.8.0`、`19.8.0-beta.1`）。
  - `classify_version(probe)` → `OmpVersionSupport { Current, UpdateAvailable, TooOld, Unknown }`：低于 `minimumOmpVersion` 为 `TooOld`，低于 `recommendedOmpVersion` 为 `UpdateAvailable`，否则 `Current`；探测失败/无法解析为 `Unknown`。
- 展示位置：
  - 状态页「版本支持」行（`desktop-gpui/src/workbench.rs`，取 `StatusSnapshot::support_text()`）。
  - 诊断抽屉「版本支持」行（`desktop-gpui/src/dialogs.rs`）。

## 2. 启动参数探测与降级

探测：`omp-core/src/engine_caps.rs` 首次调用时执行 `omp --help`（15s 超时，进程内缓存一次），`supports_flag(flag)` 按字面量匹配；`supports_rpc_ui()` / `supports_add_dir()` 保留原语义。

`omp-core/src/agent.rs::start_agent_process` 对不支持的参数直接跳过并记入降级列表，启动成功后通过 `AgentObservers.on_notice` 上报（`session_actor` 转为 `Update::ReliabilityNotice` 显示在会话失败条）。

| 能力 | 参数 / 判定 | 不支持时行为 | 降级文案 |
| --- | --- | --- | --- |
| 提问 UI 模式 | `--mode rpc-ui`（`supports_rpc_ui`） | 退回 `--mode rpc` | rpc-ui 提问能力（退回 rpc 模式） |
| 附加目录 | `--add-dir`（`supports_add_dir`） | 跳过，不传目录 | （仅忽略 extra_dirs） |
| 会话恢复 | `--resume`（`supports_flag`） | 跳过，开新会话 | --resume 恢复会话 |
| 思考等级 | `--thinking`（`supports_flag`） | 跳过 | --thinking 思考等级 |
| 费用上限 | `--max-cost`（`supports_flag`，仅配置了值时） | 跳过 | --max-cost 费用上限 |
| 审批档位 / 记忆与扩展开关 overlay | `--config`（`supports_flag`） | 不写 overlay、不传参数 | --config 审批档位/记忆与扩展开关 |
| 系统提示词注入 | `--append-system-prompt`（`supports_flag`，仅本地） | 不落盘、不传参数 | --append-system-prompt 系统提示词注入 |

远端会话（`remote_host.is_some()`）不探测本地 `omp --help`，参数照旧透传。

## 3. RPC 协商与初始化降级

- 连接就绪后 `session_actor::mark_ready` 依次发 `get_available_models`、`negotiate_protocol { protocolVersion: 2 }`、`set_ask_dialog { enabled: true }`、`set_event_filter`、`get_state`。
- 协商成功：从响应读取 `protocolVersion`（兼容 `protocol_version`），写入 `protocol_versions[tab_id]`。
- 初始化命令失败或发送失败：不再当致命错误，记入 `init_degraded[tab_id]` 并发 notice。
- 结果汇总为 `Update::RpcDiagnostics { protocol_version, degraded }` → `UiEvent::RpcDiagnostics` → `Dialogs::set_rpc_info`，诊断抽屉展示：
  - 「RPC 协议版本」：`v2` 或「未协商」。
  - 「RPC 降级项」：逐条失败命令，无则「无」。

## 4. RPC 能力缺口台账

口径：状态来自 `docs/gpui-feature-status.json`；解决路径按 配置/CLI → 官方扩展点 → 上游 PR → 锁定版本最小 patch 逐级升级，不改 omp 源码为默认。

| 缺口 | 现状 | 来源 | 解决路径 |
| --- | --- | --- | --- |
| `extension_ui_request` 全类型弹窗（select / confirm / input / editor / ask / form） | 已实现（`desktop-gpui/src/ui_request.rs`、`desktop-gpui/src/workbench.rs` 六类弹窗；`desktop-gpui/src/session_actor.rs` 回传与失败回队） | `docs/gpui-feature-status.json` | 宿主侧 UI 实现，协议已支持 |
| 侧栏浏览器预览桥 | 仅本地端口提示/外部打开（degraded，docs/23 §6） | `BrowserPreviewPanel.vue` | 宿主本地能力，无 RPC 需求 |
| 工作流 DAG 开发（列表/图形编辑器/编译/运行/导出/删除） | 已实现（`omp-core/src/workflow_dag.rs` 分析诊断/分层布局/脚本编译/参数与待执行脚本，`omp-core/src/flow_library.rs` 文件读写，`desktop-gpui/src/flow_panel.rs` 图形/JSON 双模式编辑器、编译预览与 `/workflows exec` 启动）；保存/运行记录页与运行参数弹窗未迁移 | `WorkflowPanel.vue`、`WorkflowGraphEditor.vue`、`workflow-compile.ts`、`docs/22-gpui-session-baseline.md`、`docs/gpui-feature-status.json` | 文件读写与脚本编译由宿主完成，运行走当前会话 slash 命令 |
| 系统语音听写 | 按纯 GPUI 降级登记（degraded） | `use-dictation.ts`、`use-welcome-dictation.ts` | 宿主本地能力；omp 侧 dictation/live_voice 事件已订阅 |
| 主窗动作宿主（`app-control-ui-request` → `app_control_ui_resolve` / `app_control_ui_cancel`） | 已实现（`omp-core/src/app_control.rs` 请求队列、`desktop-gpui/src/app_control_dialog.rs` confirm/secret/activeSessions/uiAction、`desktop-gpui/src/lib.rs` SessionAttachments 注入扩展 env）；`app-ui-actions` 白名单 48 项已实现，未接通动作返回「主窗动作 … 尚未在 GPUI 接通」 | `AppControlDialog.vue`、`app-ui-actions.ts` | 宿主侧 UI + 本地动作分发，协议已支持 |
| 上下文压缩 / 交接（`compact` / `handoff`） | 已实现（`omp-core/src/context_guard.rs` 越界守卫与 no-op 判定、`desktop-gpui/src/workbench.rs` 经 `Command::Rpc` 发 RPC、`session_panels.rs` 上下文面板按钮） | `context-guard.ts`、`useAutoCompact.ts` | RPC 协议已支持 |
| 跨项目协作会话（`cross-session://started` / `awaiting-ui`） | 已实现（`omp-core/src/cross_session.rs` 配置同步与事件解析、`session_actor.rs` 事件转发、`app.rs` 通知可打开会话） | `cross-session.ts` | 宿主侧扩展 env + 事件桥，协议已支持 |
| 远程项目 / 远程会话流程 | 降级（degraded，docs/23 §6）：GPUI 未接通 relay，`remote_access.rs` 仅只读配置；远程项目键前缀已在 `sidebar_state.rs` 保留 | `use-workbench-remote.ts`、`remote-*.ts` | 已有 `remote_host.rs` SSH 通道，按专项迁移 |

> 说明：上表只登记「功能层尚未迁移」或「协议明确无对应 RPC」的项；RPC 协议本身缺失且宿主必须依赖的能力，按解决路径升级到上游 PR 后再登记。

## 5. 新增缺口条目的规则

1. 先在 `omp --help` / `docs/rpc.md` 确认协议是否已有对应命令或事件；有则记为迁移项，不记协议缺口。
2. 确认无对应 RPC 时，写明「为什么宿主侧做不到」以及按 §4 路径的下一步。
3. 涉及启动参数时同步补 `engine_caps` 探测、`agent.rs` 降级分支与本文 §2 表格。

# 24 · RPC 兼容与能力缺口台账

> 用途：记录 desktop-gpui 与用户自装 omp 之间的版本兼容基线、启动参数探测降级、RPC 能力缺口与解决路径。
> 维护：缺口新增或关闭时同步本表；版本基线变更时同步 `omp-recommended.json`。

## 1. 版本基线

- omp 由用户自行安装（PATH 扫描），本仓库不打包 omp，因此用「内嵌推荐版本 + 最低版本」做版本跟踪。
- 唯一来源：`omp-recommended.json`
  - `recommendedOmpVersion`：19.9.0
  - `minimumOmpVersion`：18.12.0
  - `liveMcpReloadMinVersion`：19.9.0（MCP 会话级热重载门槛，`omp_env::live_mcp_reload_min_version()`）
  - `updatedAt`：2026-12-31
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
| 主窗动作宿主（统一应用控制接口） | 已实现（`omp-core/src/control.rs` 能力目录/鉴权/审计/服务发现、`omp-core/src/control_http.rs` 127.0.0.1 HTTP + Bearer、`desktop-gpui/src/control.rs` 统一执行入口/作业/批量/回收站、`desktop-gpui/src/app_control_dialog.rs` 确认弹窗、`desktop-gpui/src/main.rs` 隐藏 `control` 子命令与冷启动转发）；既有 48 动作与模型/定时/流程能力共用入口，契约见 `docs/25-app-control-contract.md` | `AppControlDialog.vue`、`app-ui-actions.ts` | 宿主侧统一控制层，旧 JS 扩展队列已删除 |
| 上下文压缩 / 交接（`compact` / `handoff`） | 已实现（`omp-core/src/context_guard.rs` 越界守卫与 no-op 判定、`desktop-gpui/src/workbench.rs` 经 `Command::Rpc` 发 RPC、`session_panels.rs` 上下文面板按钮） | `context-guard.ts`、`useAutoCompact.ts` | RPC 协议已支持 |
| 跨项目协作会话（`cross-session://started` / `awaiting-ui`） | 已实现（`omp-core/src/cross_session_bridge.rs` loopback HTTP 桥与独占进程、`omp-core/src/ompdesktop_cross_session.js` 扩展、`session_actor.rs` 有序帧路由、`workbench.rs` 会话绑定与 `app.rs` 可点击通知）；点击复用原进程，原进程不可访问时提示且不新建，未影子验收 | `cross-session.ts` | 宿主侧扩展 env + 事件桥，协议已支持 |
| 远程项目 / 远程会话流程 | 降级（degraded，docs/23 §6）：GPUI 未接通 relay，`remote_access.rs` 仅只读配置；远程项目键前缀已在 `sidebar_state.rs` 保留 | `use-workbench-remote.ts`、`remote-*.ts` | 已有 `remote_host.rs` SSH 通道，按专项迁移 |
| `get_context_breakdown` / `compactionBoundaries` / `get_state` 模型预设（omp 19.9.0 新增） | 已集成：`Transcript` 解析 `modelPresets`/`planModeEnabled`/`compactionBoundaries`（`session_transcript.rs::apply_state_snapshot`）；上下文面板发 `get_context_breakdown` 渲染分类（`session_panels.rs`、`workbench.rs::refresh_context_sources`）；状态条标压缩边界；模型选择器展示/切换预设 | `docs/26-omp-feature-integration.md` §12、omp 19.9.0 CHANGELOG | — |
| `liveMcpReloadMinVersion` | 已集成：`omp-recommended.json` 补键 `19.9.0`，`omp_env::live_mcp_reload_min_version()` 暴露；`workbench::drain_pending_mcp` 满足门槛时向空闲会话发 `/mcp reload`，否则沿用 `--resume` 重启 | `desktop-gpui/src/mcp_pending.rs` | — |
| 19.9.0 `media.*` 工具 | 已集成：`tool_category_of` 将 `media.*` 归 `ToolCategory::Media`（`transcript_view.rs`） | `docs/26-omp-feature-integration.md` §12 | — |
| `sessions.sync.*` / `sessions.active.branch` / `sessions.active.fork` 主窗动作 | 已集成：`app_ui_actions.rs` 接通（`branch`/`fork` 走 RPC 并刷新状态；`sync.configure/remote_list/push_project/pull` 调 `session_sync`；`configure` 仅持久化自动同步开关/间隔/项目配置，无后台定时推送） | `docs/25-app-control-contract.md`、`docs/26-omp-feature-integration.md` §8 | — |
| `dictation_*` RPC / omp 听写 | 系统语音降级（docs/23 §6） | omp 19.9.0 RPC | 宿主能力，按需专项 |
| 插件/技能安装卸载（CLI `omp plugin install\|uninstall`、`omp skill install`） | 已集成：`settings/extensions_view.rs` 后台调用 `omp_env::omp_cli_run_sync`；`plugin doctor`、技能发布/搜索未接 | `docs/26-omp-feature-integration.md` §6 | — |
| 导出 HTML（RPC `export_html`） | 已集成：应用控制 `sessions.active.export_html` + 命令面板「导出会话 HTML」（`workbench.rs::export_active_session_html`） | `docs/26-omp-feature-integration.md` §3 | — |
| `omp auth` / `omp secrets`（凭据导出导入、加密密钥） | 宿主层已封装（`omp_env::omp_auth_*` / `omp_secrets_*`，stdin 通道 + 解析测试）；UI 弹窗写入被 CC Safety Net 拦截，未接入口 | `docs/26-omp-feature-integration.md` §9 | 需要用户决定命名/放行后再接 UI |
| P1-B 剩余项（分享专用按钮 / 听写 `dictation_*` / 远程 relay） | 未集成，见 `docs/26-omp-feature-integration.md` §13 P1-B（`--from-*` 为终端交互选择器，桌面不适用） | docs/26 §13 | 后续批次专项 |

> 说明：上表只登记「功能层尚未迁移」或「协议明确无对应 RPC」的项；RPC 协议本身缺失且宿主必须依赖的能力，按解决路径升级到上游 PR 后再登记。

## 5. 新增缺口条目的规则

1. 先在 `omp --help` / `docs/rpc.md` 确认协议是否已有对应命令或事件；有则记为迁移项，不记协议缺口。
2. 确认无对应 RPC 时，写明「为什么宿主侧做不到」以及按 §4 路径的下一步。
3. 涉及启动参数时同步补 `engine_caps` 探测、`agent.rs` 降级分支与本文 §2 表格。

# ADR-0005 · 远程能力范围

> 状态：已采纳（2027-01-02）
> 相关：`omp-core/src/remote_host.rs`、`omp-core/src/session_sync.rs`、`desktop-gpui/src/remote_access.rs`

## 背景

Tauri 版包含远程访问 relay、Hermes 网关、手机端远程控制、内嵌浏览器预览等能力。GPUI 版迁移时只迁移了
SSH 远程主机管理与会话同步，relay/Hermes 未接通；设置页若展示「已启用」但实际不工作的开关会误导用户。

## 决策

1. **已实现且可用**：
   - SSH 远程主机配置与连接（`omp-core/src/remote_host.rs`，连接/文件操作走系统 OpenSSH）；
   - 会话同步（`omp-core/src/session_sync.rs`，UI 在 `app_ui_actions.rs`、`sidebar_view*.rs`、`settings/workspace_view.rs` 调用）；
   - 远程项目登记与打开（`sidebar_state.rs`、`home_dialogs.rs`）。
2. **不接入（冻结）**：远程访问 relay、Hermes 网关、手机端远程控制、浏览器预览（保留外部浏览器打开）。
3. **UI 如实说明**：`desktop-gpui/src/remote_access.rs` 只读 relay 配置并说明「GPUI 版尚未接通远程访问服务」，
   不显示假的启用开关。
4. 远程能力不阻塞 GPUI 主线；如产品需要，单独开 ADR 并单独立项（relay/Hermes 预计各 8–12 人日）。

## 后果

- 设置页与文档不再宣称支持手机远程控制。
- 相关特性状态保持 `degraded`（见 `docs/gpui-feature-status.json` 的 remote/hermes 条目）。

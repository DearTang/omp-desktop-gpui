# 31 · 生产段错误面与文件行数基线

> 生成日期：2027-01-02
> 口径执行脚本：`scripts/check-rust-structure.mjs`，预算：`scripts/rust-structure-budget.json`
> 复现：`node scripts/check-rust-structure.mjs`（超预算即失败）；`--update` 重写基线。

## 1. 统计口径

- 扫描范围：`omp-core/src/**/*.rs` 与 `desktop-gpui/src/**/*.rs`。
- **生产段** = 全文排除 `#[cfg(test)]` 修饰的 item（`mod tests { … }`、`#[cfg(test)] fn …`），并排除注释、字符串、字符字面量。此前按「首个 `#[cfg(test)]` 之前的行」截断会把测试辅助代码算进生产段，已废弃。
- 错误面统计 `\.unwrap\(\)`、`\.expect\(`、`panic!\(` 三类在生产段内的出现次数。
- 被父模块以 `#[cfg(test)] #[path = "…"] mod x;` 引入的独立测试文件（`*_tests*.rs`）不计入生产段错误面，只计行数。
- 文件行数按物理行（含测试）统计，`wc -l` 一致。

## 2. 基线（2026-12-31 采购前 → 2027-01-02 清零后）

| 指标 | 清零前（精确口径） | 清零后 | 说明 |
|---|---:|---:|---|
| 生产段 `unwrap()` | 50 | 0 | 全量收口（2027-01-02，见 §4） |
| 生产段 `expect()` | 68 | 0 | 全量收口（2027-01-02，见 §4） |
| 生产段 `panic!()` | 1 | 0 | `workbench::blocking_task` 改返回 `Option<T>` |
| 有错误面的文件数 | 38 | 0 | 预算 `errorSurface` 已清空 |
| 单文件 > 2000 行的文件数 | 26 | 22 | 4 个巨型文件已拆分为 `#[path]` 子模块（见 §3 与 §6） |

> 注：任务书里的「210 unwrap / 97 expect / 1 panic」是旧口径（含测试与旧截断方式）数字；本表按可复现的精确口径重算。

## 3. P0 路径定义与清零结果（本轮完成）

P0 路径 = 进程启动 / PTY / 原子写 / 配置保存 / 更新 / RPC 数据边界。

| 文件 | 清零前 | 清零后 | 处理方式 |
|---|---|---|---|
| `omp-core/src/session_process.rs` | 6 expect | 0 | `ok_or_else(|| "…后子进程句柄/管道缺失")?` |
| `omp-core/src/pty.rs` | 1 expect | 0 | `ok_or_else(|| "终端子进程句柄缺失")?` |
| `omp-core/src/app_state.rs` | 3 unwrap + 2 expect | 0 | 缺字段/非对象返回中文 `Err`；默认状态序列化失败记日志 |
| `omp-core/src/host.rs` | 2 expect | 0 | `from_env` 返回 `Result`；`host()` 未初始化回退空宿主并 `log::error!` |
| `omp-core/src/omp_config.rs` | 1 expect | 0 | `set_path` 异常路径直接返回 |
| `omp-core/src/mcp_config.rs` | 2 expect | 0 | 根节点/`mcpServers` 非对象返回中文 `Err` |
| `omp-core/src/session_transcript.rs` | 1 expect | 0 | 缺失目标消息返回 `false` |
| `omp-core/src/prompt_data.rs` | 24 unwrap | 0 | `list_mut`/`map_mut` 改 `Option`，调用方 `ok_or_else(|| "…数据无效")?` |
| `omp-core/src/desktop_transfer.rs` | 6 unwrap | 0 | `ensure_object`/`ensure_array` 改 `Option`，失败跳过该批 |
| `omp-core/src/flow_library.rs` | 2 unwrap | 0 | `indegree` 查询改 `if let Some` |
| `omp-core/src/plugin_market.rs` | 3 expect | 0 | 锁文件非对象返回中文 `Err` |
| `omp-core/src/webview_storage.rs` | 3 unwrap | 0 | 切片长度已在 prior check 保证，改为 `let Ok(..) = try_into() else` 早退 |
| `desktop-gpui/src/settings/store.rs` | 5 expect | 0 | 序列化结果非对象/缺 `reliability` 返回 `Err`；运行时 `OnceLock<Result<…>>` |
| `desktop-gpui/src/management.rs` | 2 unwrap + 2 expect | 0 | `to_value` 失败返回 `Err`；默认流程库解析失败记日志回落 `Default` |
| `desktop-gpui/src/main.rs` | 1 expect | 0 | 密钥路径写入失败返回 `Err` |
| `desktop-gpui/src/app.rs` | 13 expect | 0 | `render` 返回 `AnyElement` 并做 Option 守卫；闭包内 `if let Some`；托盘图标解码失败返回 `None` |
| `desktop-gpui/src/workbench.rs` | 1 unwrap + 1 expect + 1 panic | 0 | `blocking_task` 返回 `Option<T>`（14 个调用点处理）；缺会话 id / 队列项提前返回 |

## 4. 全量收口（2027-01-02，含非 P0 剩余错误面）

P0 清零后剩余 22 个文件 38 处（9 unwrap + 29 expect），以及并行功能新增的 `file_tree_panel.rs` 2 处 expect，已全部清零，`errorSurface` 预算为空：

- UI 控件 `Option<Entity<…>>`：改 `let Some(…) = … else { return div().into_any_element(); };`（`sidebar_view_drawer.rs`、`sidebar_view_schedule_views.rs`、`extensions_view.rs`、`welcome_view.rs`）；`extensions_view` 渲染返回 `AnyElement`。
- 静态正则：`OnceLock<Option<Regex>>` + `.ok()` + `is_some_and(|re| re.is_match(…))`（`session_changes.rs`、`workflow_dag.rs`）；`reliability.rs` 解析函数用 `Regex::new(...).ok()?`。
- 运行时单例：`LazyLock<Result<Runtime, String>>`，`block_on` 返回 `Result` 并同步调用点（`local_models.rs`、`model_discovery.rs`、`quota/mod.rs`）。
- 编译期内嵌 JSON 解析失败记 `log::error!` 并回退空目录（`control.rs`、`settings/model.rs`）；字段查找改 `Option`（`settings/view.rs`）。
- 正则捕获组/日期/argv/序列解析：`let Some(…) else { continue/return }`（`model_health.rs`、`plan_detect.rs`、`usage_view.rs`、`omp_env.rs`、`welcome_state.rs`、`ui_request_dialog.rs`、`worktree_owners.rs`、`session_ui_state.rs`、`reliability.rs`）。
- 测试代码 `dialogs.rs::append_output_caps_scrollback_on_utf8_boundary` 改用 `omp_core::lock_util::lock`。
- `file_tree_panel.rs` 编辑器/Diff 状态守卫改为 `if let Some` 返回缓存实体。

## 5. 防回归

- 预算文件 `scripts/rust-structure-budget.json`：`grandfathered` 登记超 2000 行的文件上限（只允许降、不允许涨）；`errorSurface` 登记每个文件的生产段上限（未登记或超预算即失败）。
- CI：`.github/workflows/ci.yml` 的 `verify` job 已加入 `node scripts/check-rust-structure.mjs`。
- 脚本测试：`scripts/check-rust-structure.test.mjs`（`pnpm test:scripts` 包含）。
- 巨型文件拆分过程中每拆完一个文件，重新 `--update` 收紧预算（`grandfathered` 中移除已达标文件）。

## 6. 巨型文件拆分结果（2027-01-02）

4 个上帝文件均降到 2000 行以内（父文件 + `#[path]` 子模块，全部位于 `desktop-gpui/src/`）：

| 原文件 | 拆分前行数 | 拆分后文件与行数 |
| --- | ---: | --- |
| `workbench.rs` | 14,471 | `workbench.rs` 1,595；`workbench_impl_1..8.rs`（1,320/1,179/1,135/962/781/815/622/951）；`workbench_fns*.rs`（447/716/306）；`workbench_tests_a/b.rs`（1,900/1,938） |
| `sidebar_view.rs` | 10,869 | `sidebar_view.rs` 582；`sidebar_view_impl_a.rs` 1,380、`events` 1,208、`schedule` 852、`helpers` 242、`helpers2` 107、`helpers3` 395、`render` 834、`usage_panels` 1,058、`panels` 1,053、`schedule_views` 1,217、`drawer` 411；`tests` 1,704 |
| `transcript_view.rs` | 6,732 | `transcript_view.rs` 1,264；`messages` 897、`tools` 1,203、`tool_args` 227、`turn_plan` 696、`markdown` 721；`tests` 1,785 |
| `session_actor.rs` | 6,682 | `session_actor.rs` 1,126；`reliability` 571、`rpc` 671、`history` 426、`commands` 606、`events` 1,063；`tests_a/b`（1,058/1,196） |

拆分约定：

- 父模块用 `#[path = "…"] mod xxx;` 挂子模块；子模块 `use super::*;` 共享父模块作用域。
- 移入子模块的 `impl` 方法与自由函数按需要改为 `pub(super)`（workbench 拆分为 `pub(crate)` + 父级 `pub(crate) use` 以保持 `crate::workbench::*` 外部路径）。
- 测试模块拆成 `*_tests_a/b.rs`，父模块以 `#[cfg(test)] #[path = "…"] mod tests_a;` 引入；A 中帮助函数为 `pub(super)` 供 B `use super::tests_a::*;`。

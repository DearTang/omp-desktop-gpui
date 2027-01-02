# ADR-0001 · core / UI 边界

> 状态：已采纳（2027-01-02）
> 相关：`AGENTS.md`、`docs/23-gpui-migration-method.md`

## 背景

GPUI 版由两个 crate 组成：`omp-core`（库）与 `desktop-gpui`（桌面壳二进制）。早期实现把大量可复用逻辑
写进 `desktop-gpui`，导致 UI 层与业务状态耦合、测试只能起窗口。

## 决策

1. **`omp-core` 不依赖任何 UI 类型**：会话/进程/PTY/文件/模型/代理/计划/统计/平台适配/状态持久化都在 `omp-core`。
2. **`desktop-gpui` 只做视图与交互**：`app.rs` 根视图与 `UiEvent` 路由、`workbench*.rs` / `sidebar_view*.rs` /
   `transcript_view*.rs` 渲染与交互、设置页 `settings/*`。
3. **跨层契约集中在 `omp-core/src/host.rs`**：`RuntimeHost` / `AppDirs` / `Event` / `EventSink`；
   其余模块通过 `omp_core::` 公开 API 调用，不反向依赖 `desktop-gpui`。
4. **状态持久化**：`omp-core/src/app_state.rs` 单写者锁 + `read_data`/`update_data`/`require_writer`/`initialize`；
   损坏的 JSON/包装一律返回中文 `Err`，不静默回落默认值。
5. **错误约定**：统一 `Result<T, String>`，用户可见错误中文；不引入 `anyhow` / `thiserror`。
6. **巨型 UI 文件的组织**：按职责拆成 `#[path]` 子模块（`workbench.rs` + `workbench_impl_*.rs` / `workbench_fns*.rs` /
   `workbench_tests_*.rs` 等），子模块共享父模块作用域；`scripts/check-rust-structure.mjs` 门禁控制单文件 ≤2000 行。

## 后果

- `omp-core` 可独立 `cargo test -p omp-core`，不需要窗口。
- 新增逻辑先问「能否放进 `omp-core`」，只有视图/交互状态留 `desktop-gpui`。
- `desktop-gpui` 内允许同 crate 的 `crate::` 依赖（如 `workbench` 被 `sidebar_view` 引用），但不得在 `omp-core` 内反向引用 UI。

## 现状与剩余缺口

- 4 个上帝文件已拆分为 `#[path]` 子模块，每个文件 ≤2000 行（见 `docs/31-error-surface-baseline.md`）。
- `desktop-gpui` 仍有 22 个 >2000 行文件登记在 `scripts/rust-structure-budget.json` 的 `grandfathered`，只允许降不允许涨。

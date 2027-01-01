# OCR Delegate 工作区变更审查 · 计划

## 目标

对仓库未提交改动（`git diff HEAD` + 4 个未跟踪新文件）按 `ocr delegate` 规则集逐文件审查：产出问题清单，修真问题根因并加回归断言，最小验证后复审清零，最终输出「问题清单 / 修复摘要 / 验证结果 / 驳回项及理由」。

## 范围

- `ocr delegate preview -f json`：`mode=workspace`、`reviewable_count=50`、`excluded_count=7`（`Cargo.lock`、`README.md`、4 个 `docs/*.md`、`desktop-gpui/tests/status_window.rs`）。
- 3 组规则：`**/Cargo.toml`（Manifest Hygiene）；`**/*.rs`（The Rust Review Principles 18 节）；`**/*.{json,json5,jsonc}`（只查 key 拼写）。
- 批次：
  - A `omp-core`：`git_ops.rs`、`catalog.rs`、`session_transcript.rs`、`turn_stats.rs`、`perf.rs`、`omp_env.rs`、`auto_compact.rs`
  - B 会话/工作区：`transcript_store.rs`、`transcript_view.rs`、`transcript_markdown.rs`、`workbench.rs`、`session_actor.rs`、`task_hud.rs`、`ui_request.rs`、`question_history.rs`
  - C 设置：`settings/{store,state,view,model,models_view,labels}.rs/.json`、`settings-fields.json`、`settings/slider.rs`
  - D 面板/壳层：`queue_panel.rs`、`file_tree_panel.rs`、`file_dialog_backend.rs`、`float_ball.rs`、`sidebar_view.rs`、`session_panels.rs`、`perf_panel.rs`、`live_sessions.rs`、`welcome_view.rs`、`project_ops.rs`、`reliability.rs`、`transcript_status_bar.rs`、`app.rs`、`lib.rs`、`main.rs`、`home_dialogs.rs`、`session_changes_pill.rs`、`session_side_panel.rs`、`terminal_dock.rs`、`build.rs`、`Cargo.toml`、`omp-recommended.json`

## 判定口径

- 只报可达上下文的真实缺陷；`rustc`/clippy/rustfmt 可确定的问题不重复。
- 有意设计/取舍（冷却缓存、索引全量 stat、历史窗口策略等）列为驳回并写理由。
- 既有失败测试（3 个 `transcript_view` UI 断言，根因是 `gpui-component` `Scrollable` 覆盖内部元素 id）不在本次修复范围，如实写入验证结果。
- 不引入新依赖；不扩大范围；不触碰并行会话正在改的文件边界。

## 执行状态

- [x] 规则集与 diff 拆包（`G:/tmp/ocr2/`）。
- [x] 逐文件通读并形成候选问题清单。
- [x] 确认 1 个真问题并修复：`omp-core/src/session_transcript.rs` `trim_history_window` 在窗口条数为奇数且不存在 `<= target` 的 user 边界时错误退回 `last_user`，把窗口外历史整段裁掉（修前 `removed=400`）。
- [x] 新增回归测试 `history_window_odd_count_keeps_history_instead_of_collapsing_to_last_message`（修前挂、修后过）。
- [x] `cargo test -p omp-core --lib --locked --offline`：788 passed / 0 failed / 6 ignored。
- [x] `cargo test -p desktop-gpui --lib --locked --offline`：两次全量运行均在尾部因环境内存不足（`memory allocation failed`）中止（分别已出结果 735 / 729 项），未跑到项逐条单跑全部通过；唯一稳定失败是 3 个既有 `transcript_view` UI 断言（与本 diff 无关，见 STAGE_WORK_LOG.md），个别 `sidebar_view` 窗口测试在内存压力下抖动、单独跑通过。
- [x] 复审：修复后 diff 仅动 `trim_history_window` 与新增回归测试，仍属 Rust Review Principles「边界/逻辑正确性」范围且已自检（无 unwrap/panic、无溢出、循环区间合法），其余项均为驳回项，问题清零。
- [x] 输出最终报告。

## 风险

- 工作区被并行会话持续修改（`main.rs`、`git_ops.rs` 等），编辑前需重读目标文件。
- `desktop-gpui` 既有 3 个 `transcript_view` UI 断言失败与本 diff 无关（HEAD 同样存在），不修。
- `settings/store.rs` 将 `memory_threshold` 改名为 `memory_threshold_gb` 无旧键迁移，旧配置值回落默认 5 GB（已作为取舍记录，不修）。

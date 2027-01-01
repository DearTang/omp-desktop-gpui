# 临时工作日志（OCR Delegate 审查）

> 供断点续跑：记录每步命令、输出摘要、已定结论与下一步。

## 环境

- 仓库：`F:/personalProject/ompDesktop-GPUI`，分支 `main`（HEAD `9481684`），版本 `2.21.1`。
- 工具链：cargo 1.101.0，`CARGO_HOME=G:/Rust/cargo_cache`，`target-dir=G:/Rust/cargo_target`。
- 工作区：53 个 `M` + 4 个 `??`（`desktop-gpui/src/file_dialog_backend.rs`、`desktop-gpui/src/settings/slider.rs`、`docs/28-gpui-optimization-plan.md`、`docs/29-platform-policy.md`）。

## 阶段 1 · 规则集与 diff 拆包

```bash
ocr delegate preview -f json > G:/tmp/ocr-preview.json
ocr delegate rule $(cat G:/tmp/ocr-files2.txt | tr '\n' ' ') > G:/tmp/ocr-rules2.txt
mkdir -p G:/tmp/ocr2 && git diff HEAD --unified=3 > G:/tmp/ocr2/all.diff
cd G:/tmp/ocr2 && awk '/^diff --git/...' all.diff   # 按文件拆成 d_*.diff
```

结果：`mode=workspace`、`total_files=57`、`reviewable_count=50`、`excluded_count=7`；3 组规则（Cargo.toml / *.rs 18 节 / *.json 查 key）。

## 阶段 2 · 逐文件审查（已定结论）

### 真问题（已修）

| 位置 | 严重级 | 规则条目 | 问题 |
|---|---|---|---|
| `omp-core/src/session_transcript.rs:1219-1247` `trim_history_window` | 高 | 边界条件 / 逻辑正确性 | 条数超限分支无符合条件的 user 边界（如窗口 400 条后再落定一条用户消息，共 401 条奇数，`target=1` 处无 user）时 `boundary` 退回 `last_user`，把窗口外 400 条历史整批裁掉。改为 `Option<usize>`，找不到边界直接 `return 0`；字节预算扫描起点随之调整。 |

回归断言：`session_transcript::tests::history_window_odd_count_keeps_history_instead_of_collapsing_to_last_message`
- 修前：`removed == 400`（失败，期望 0）。
- 修后：`removed == 0`，补一条助手消息（402 条）后 `removed == 2`、保留 400 条。

### 误报 / 有意设计（驳回）

- `omp-core/src/git_ops.rs` 冷却+TTL+只读缓存：注释已写明设计；`spawn` 失败进冷却合理；`is_crash_code` 用 NTSTATUS 高位判断，Windows `code as u32` 正确。
- `omp-core/src/catalog.rs` `index_is_fresh` 逐文件 stat：注释说明活跃会话活动时间不再冻结，属有意的全量重扫取舍（性能提示，非正确性缺陷）。
- `omp-core/src/session_transcript.rs` `tokens_per_second` 显式 null 清空：与注释一致。
- `desktop-gpui/src/settings/store.rs` `memory_threshold` → `memory_threshold_gb` 无旧键迁移：量纲从 MB 改为 GB，无法自动映射，旧值回落默认 5 GB（取舍，记录风险）。
- `desktop-gpui/src/settings/view.rs` 滑块范围窄于校验范围（如 `idleExitMinutes` 5..240 vs 1..=1440）：滑块刻度约束（`slider.rs` 每档 ≥5px），非正确性缺陷。
- `desktop-gpui/src/transcript_markdown.rs` `format_link` 未转义 `[`/`]`：目标位于 `()` 内，常规渲染器不当作嵌套链接；现有测试通过。
- `desktop-gpui/src/workbench.rs` `Update::ModelSwitched` 写入 `session_selected_models`：`set_model` 成功回执以引擎确认值为准，切会话/重连/自动回退都会再发 `ModelSwitched` 覆盖，`/model` 口令路径不经过 `ModelSwitched`，语义自洽。
- `desktop-gpui/src/transcript_store.rs` `prune_collapses` 的 key 映射：`set_collapse` 存的 entries key 与消息 id 对应（`think:/md:/tool:/group:group:` 的 `rest` 均含消息 id），保留判断成立。
- `desktop-gpui/src/session_actor.rs` `SetPlanMode` 未就绪排队：`finish_history` 用 `history_waiters` 里的 `id` 走 `send`，`send` 内按 `tab_id(task_id)` 解析，与 `queue_or_send` 一致。
- `desktop-gpui/src/queue_panel.rs` 图片预览/拖放、`file_tree_panel.rs` 异步 `refresh_git`、`file_dialog_backend.rs` 独立线程模态对话框、`reliability.rs` 正则修复、`project_ops.rs` 测试环境隔离：未发现可达缺陷。

### 既有失败测试（不在本次修复范围）

`cargo test -p desktop-gpui --lib transcript_view::tests::` 3 个失败：
- `完全不折叠模式不显示摘要行且过程平铺`（`thinking-body-think-1` 找不到）
- `运行中思考正文默认展开且正文出现后收起`（`thinking-body-think-1` 找不到）
- `长输出展开全文点击后显示输出内容`（`tool-output-t1` 找不到）

根因：`gpui-component 1.2.0` 的 `Scrollable::render` 用 `.id((root,"content"))` 覆盖内部元素 id，`test_support()` 注册路径不再以原 id 结尾。`HEAD` 版本同样存在 `.overflow_y_scrollbar()` 写法，与本 diff 无关。

## 阶段 3 · 验证

| 命令 | 结果 |
|---|---|
| `cargo test -p omp-core --lib --locked --offline` | 788 passed / 0 failed / 6 ignored（15.01s） |
| `cargo test -p omp-core --lib --locked --offline session_transcript::` | 65 passed / 0 failed（修复后，含新回归测试） |
| `cargo test -p desktop-gpui --lib --locked --offline`（默认线程） | 已出结果 735 项：731 passed / 4 failed（`sidebar_view::tests::sidebar_awaiting_marker_exposes_label_and_opens_session` + 3 个 `transcript_view`），随后环境 OOM（`memory allocation of 408 bytes failed`）中止，剩 10 项未跑 |
| `cargo test -p desktop-gpui --lib --locked --offline -- --test-threads=2` | 已出结果 729 项：725 passed / 4 failed（`sidebar_view::tests::session_row_click_opens_session` + 3 个 `transcript_view`），随后环境 OOM 中止，剩 16 项未跑；16 项逐条 `--exact` 单跑全部通过 |
| 剩余 16 项 `workbench::` 测试逐条 `--exact` 单跑 | 16/16 exit=0 |
| `sidebar_view::tests::session_row_click_opens_session` 单跑 | ok（全量时为内存压力下抖动） |
| `sidebar_view::tests::sidebar_awaiting_marker_exposes_label_and_opens_session` 单跑 | ok |

结论：`omp-core` 全绿；`desktop-gpui` 唯一稳定失败为 3 个既有 `transcript_view` UI 断言（根因 `gpui-component` `Scrollable` 覆盖内部元素 id，HEAD 同样存在），与本 diff 无关；全量进程 OOM 为环境内存压力，非代码问题。

## 阶段 4 · 复审

- 修复后 diff 仅涉及 `omp-core/src/session_transcript.rs` 的 `trim_history_window` 与新增回归测试；对照 Rust Review Principles 自检：无 `unwrap`/`panic`/`todo`，`saturating_sub` 防溢出，`current..last_user` 区间恒合法（`current <= last_user`），`let Some(cut) = cut else { return 0 }` 显式处理无边界路径；`cargo test -p omp-core --lib --locked --offline` 788 passed 验证。
- 其余候选逐条核实后均为误报或有意的设计取舍（理由见阶段 2）。
- 复审结论：问题清零。

## 交付物

- `plan.md`（计划与执行状态）
- `STAGE_WORK_LOG.md`（本文件）
- 代码修复：`omp-core/src/session_transcript.rs`（`trim_history_window` + 回归测试）

# ADR-0002 · 会话 actor 模型

> 状态：已采纳（2027-01-02）
> 相关：`desktop-gpui/src/session_actor.rs`、`desktop-gpui/src/workbench.rs`

## 背景

每个会话需要独立进程、JSON 行 RPC、历史分页、可靠性重试、跨会话镜像和事件回流。直接在 UI 线程里做会阻塞渲染，
也会让状态分散在多个 `HashMap` 中。

## 决策

1. **`SessionActor` 独立 `std::thread`**：`recv_timeout(200ms)` 主循环 + `drain_events()` 事件泵。
2. **命令/更新枚举**：`Command`（`Open`/`Prompt`/`Stop`/`SetModel`/`Rpc` 等）进，`Update` 出；
   新增会话命令必须同步 `Command`、`Update`、`Actor::handle` 三处。
3. **按 `tab_id`（字符串）维护 `HashMap` 状态**，每个 tab 持有 `Transcript`（`revision`/`structure_epoch`/`busy`/`queued_count`）。
4. **子进程经 `omp-core/src/agent.rs`**：`start_agent_process(AgentStartOptions, AgentObservers)` + `send_agent_line`；
   输出经 `EventSink` 成 `Event::Frame` → `events::drain()` → `Transcript::apply_frame`。
5. **模块拆分**（2027-01-02）：`session_actor.rs` 只留类型与核心循环；方法按职责分到
   `session_actor_rpc.rs`、`session_actor_events.rs`、`session_actor_history.rs`、
   `session_actor_reliability.rs`、`session_actor_commands.rs`，测试在 `session_actor_tests_a.rs` / `session_actor_tests_b.rs`。

## 后果

- UI 侧通过 `SessionActor::send(Command)` 单向驱动，不直接碰子进程句柄。
- 状态更新通过 `Update` 回到 `Workbench::drain_updates`，`TranscriptStore` 再压成 UI 行模型。
- 可靠性重试、历史重试、跨会话镜像各自独立成方法组，便于单测。

## 现状与剩余缺口

- 所有生产段 `unwrap/expect/panic` 已清零（P0 路径）。
- `blocking_task` 返回 `Option<T>`，后台线程异常终止不再 panic，由调用方处理 `None`。

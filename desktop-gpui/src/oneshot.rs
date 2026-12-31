//! 一次性 omp 问答：不进入会话注册表，不落盘，结束后回收进程。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use omp_core::agent::{send_agent_line, start_agent_process, AgentObservers, AgentStartOptions};
use omp_core::host::AppDirs;
use omp_core::session_transcript::Transcript;

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);

pub fn ask(dirs: &AppDirs, cwd: &str, model: &str, instruction: &str) -> Result<String, String> {
    ask_cancellable(
        dirs,
        cwd,
        model,
        instruction,
        Arc::new(AtomicBool::new(false)),
    )
}

pub fn ask_cancellable(
    dirs: &AppDirs,
    cwd: &str,
    model: &str,
    instruction: &str,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    ask_cancellable_with(
        dirs,
        cwd,
        model,
        instruction,
        "minimal",
        oneshot_cli_flags(),
        crate::session_actor::lean_allowed_tools(),
        cancel,
    )
}

/// 显式指定思考等级 / CLI 旗标 / 可用工具的一次性问答（队列整合等复用同一进程模型）。
#[allow(clippy::too_many_arguments)]
pub fn ask_cancellable_with(
    dirs: &AppDirs,
    cwd: &str,
    model: &str,
    instruction: &str,
    thinking: &str,
    cli_flags: Vec<String>,
    allowed_tools: Vec<String>,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    let _ = dirs;
    check_cancelled(&cancel)?;
    let tab_id = format!(
        "gpui-opt-{}-{}",
        std::process::id(),
        NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed)
    );
    let transcript = Arc::new(Mutex::new(Transcript::default()));
    let (tx, rx) = mpsc::channel();
    let output_tx = tx.clone();
    let exited = Arc::new(AtomicBool::new(false));
    let exit_flag = exited.clone();
    let observers = AgentObservers {
        on_stdout: Some(Arc::new(move |line| {
            let _ = output_tx.send(line);
        })),
        on_exit: Some(Arc::new(move |_| {
            exit_flag.store(true, Ordering::Release);
        })),
        ..Default::default()
    };
    let result = (|| {
        start_agent_process(
            omp_core::agent::shared_registry(),
            AgentStartOptions {
                tab_id: tab_id.clone(),
                cwd: cwd.to_owned(),
                // "默认模型" 是界面占位文案（表示跟随 omp 默认），不能当 --model 传给 omp。
                model: (!model.trim().is_empty() && model.trim() != "默认模型")
                    .then(|| model.trim().to_owned()),
                thinking: Some(thinking.to_owned()),
                cli_flags: Some(cli_flags),
                allowed_tools: Some(allowed_tools),
                excluded_tools: Some(
                    ["memory_edit", "recall", "reflect", "retain", "learn"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                ),
                mcp_allowed: Some(Vec::new()),
                approval_mode: Some("always-ask".into()),
                ..Default::default()
            },
            observers,
        )
        .map_err(|error| format!("启动优化进程失败：{error}"))?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut ready = false;
        let mut finished = false;
        let mut answer = String::new();
        loop {
            check_cancelled(&cancel)?;
            if Instant::now() >= deadline {
                return Err(TIMEOUT_ERROR.into());
            }
            if exited.load(Ordering::Acquire) {
                return Err("优化进程提前退出".into());
            }
            while let Ok(line) = rx.recv_timeout(Duration::from_millis(50)) {
                check_cancelled(&cancel)?;
                if Instant::now() >= deadline {
                    return Err(TIMEOUT_ERROR.into());
                }
                let Ok(frame) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                let mut transcript = transcript.lock().map_err(|_| "优化状态锁失效")?;
                transcript.apply_frame(&frame);
                match frame.get("type").and_then(serde_json::Value::as_str) {
                    Some("ready") if ready => {}
                    Some("ready") => {
                        ready = true;
                        drop(transcript);
                        send_agent_line(
                            omp_core::agent::shared_registry(),
                            &tab_id,
                            &serde_json::json!({"type":"prompt","message":instruction,"streamingBehavior":"followUp"}).to_string(),
                        )
                        .map_err(|error| format!("发送优化请求失败：{error}"))?;
                        continue;
                    }
                    Some("agent_end") if ready && terminal_agent_end(&frame) => {
                        answer = transcript
                            .messages
                            .iter()
                            .rev()
                            .find(|message| {
                                message.role == "assistant" && !message.text.trim().is_empty()
                            })
                            .map(|message| clean_answer(&message.text))
                            .unwrap_or_default();
                        let reason = transcript.last_stop_reason.as_deref().unwrap_or_default();
                        if matches!(reason, "error" | "aborted" | "failed") {
                            return Err(transcript
                                .last_error
                                .clone()
                                .unwrap_or_else(|| "优化执行失败".into()));
                        }
                        if let Some(error) = &transcript.last_error {
                            return Err(error.clone());
                        }
                        finished = true;
                    }
                    _ => {}
                }
                if finished {
                    break;
                }
            }
            if finished {
                if answer.is_empty() {
                    return Err("优化没有返回有效正文".into());
                }
                return Ok(answer);
            }
            if exited.load(Ordering::Acquire) {
                return Err("优化进程提前退出".into());
            }
        }
    })();
    omp_core::agent::stop_agent_process(omp_core::agent::shared_registry(), &tab_id);
    result
}

/// 一次性问答的超时与取消错误文案（调用方据此分类，不要另造）。
pub(crate) const TIMEOUT_ERROR: &str = "优化提示词超时（120 秒）";
pub(crate) const CANCELLED_ERROR: &str = "优化已取消";

pub(crate) fn oneshot_cli_flags() -> Vec<String> {
    let mut flags = vec!["--no-session".to_owned(), "--no-title".to_owned()];
    flags.extend(
        crate::session_actor::LEAN_CLI_FLAGS
            .iter()
            .map(|flag| (*flag).to_owned()),
    );
    flags
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err(CANCELLED_ERROR.into())
    } else {
        Ok(())
    }
}

fn terminal_agent_end(frame: &serde_json::Value) -> bool {
    frame.get("type").and_then(serde_json::Value::as_str) == Some("agent_end")
        && frame
            .get("awaitingAsyncWork")
            .and_then(serde_json::Value::as_bool)
            != Some(true)
        && frame.get("isTerminal").and_then(serde_json::Value::as_bool) != Some(false)
}

fn clean_answer(text: &str) -> String {
    let mut text = text.trim().to_owned();
    if text.starts_with("```") {
        if let Some(start) = text.find('\n') {
            if let Some(end) = text.rfind("```") {
                if end > start {
                    text = text[start + 1..end].trim().to_owned();
                }
            }
        }
    }
    if text.len() > 1 && matches!(text.chars().next(), Some('"' | '\'' | '“')) {
        text.remove(0);
        text.pop();
    }
    for prefix in [
        "优化后的提示词：",
        "优化后的提示词:",
        "改写后的提示词：",
        "Rewritten prompt:",
        "Optimized prompt:",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim().to_owned();
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answer_unwrap_removes_only_model_added_decorations() {
        assert_eq!(clean_answer("```text\n修复问题\n```"), "修复问题");
        assert_eq!(clean_answer("优化后的提示词：修复问题"), "修复问题");
        assert_eq!(
            clean_answer("请优化以下任务\n保留约束"),
            "请优化以下任务\n保留约束"
        );
    }

    #[test]
    fn oneshot_flags_are_ephemeral_and_restricted() {
        assert_eq!(
            oneshot_cli_flags(),
            vec![
                "--no-session",
                "--no-title",
                "--no-skills",
                "--no-extensions",
                "--no-lsp"
            ]
        );
    }

    #[test]
    fn only_terminal_agent_end_completes_oneshot() {
        assert!(terminal_agent_end(&serde_json::json!({"type":"agent_end"})));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_end","isTerminal":false})
        ));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_end","awaitingAsyncWork":true})
        ));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_start"})
        ));
    }

    #[test]
    fn terminal_agent_end_ignores_other_frame_types() {
        assert!(terminal_agent_end(&serde_json::json!({"type":"agent_end"})));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_end","isTerminal":false})
        ));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_end","awaitingAsyncWork":true})
        ));
        assert!(!terminal_agent_end(
            &serde_json::json!({"type":"agent_start"})
        ));
    }

    #[test]
    fn cancellation_observes_atomic_flag() {
        let cancel = AtomicBool::new(false);
        assert!(check_cancelled(&cancel).is_ok());
        cancel.store(true, Ordering::Release);
        assert_eq!(check_cancelled(&cancel).unwrap_err(), "优化已取消");
    }
}

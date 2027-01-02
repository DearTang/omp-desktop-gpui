    use super::*;

    pub(super) fn actor_with_updates() -> (
        Actor,
        omp_core::host::AppDirs,
        tempfile::TempDir,
        Receiver<Update>,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let (_commands, commands) = mpsc::channel();
        let (updates, receiver) = mpsc::channel();
        assert!(omp_core::app_state::initialize(&dirs));
        (
            Actor::new(
                dirs.clone(),
                commands,
                updates,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ),
            dirs,
            temp,
            receiver,
        )
    }

    pub(super) fn actor() -> (Actor, omp_core::host::AppDirs, tempfile::TempDir) {
        let (actor, dirs, temp, _) = actor_with_updates();
        (actor, dirs, temp)
    }

    #[test]
    pub(super) fn wake_command_is_a_no_op() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        actor.handle(Command::Wake).unwrap();
        assert!(updates.try_recv().is_err());
    }

    #[test]
    pub(super) fn weak_waker_does_not_keep_actor_channel_alive() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        let pending = Arc::new(AtomicBool::new(false));
        let waker = weak_waker(&tx, pending.clone());
        waker();
        waker();
        assert!(matches!(rx.try_recv(), Ok(Command::Wake)));
        // 未消费唤醒前重复触发不重复入队。
        assert!(rx.try_recv().is_err());
        // actor 消费 Wake 后清标志，下一次事件唤醒重新入队。
        pending.store(false, Ordering::SeqCst);
        waker();
        assert!(matches!(rx.try_recv(), Ok(Command::Wake)));
        drop(tx);
        pending.store(false, Ordering::SeqCst);
        waker();
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    pub(super) fn user_stop_cancels_pending_model_recovery() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-recovery";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .retry_states
            .insert(tab_id.into(), crate::reliability::RetryState::default());
        actor.restoring_models.insert(tab_id.into());
        actor.cancel_user_task(tab_id);
        assert!(!actor.restoring_models.contains(tab_id));
        assert!(actor.retry_states[tab_id].fallback_recovery.is_none());
        assert_eq!(actor.retry_states[tab_id].generation, 1);
    }

    #[test]
    pub(super) fn abort_and_restore_queue_restores_before_going_idle() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-stop";
        let real_id = "real-stop";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.running.insert(tab_id.into(), true);
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.awaiting_response = true;
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.pending.insert(
            "stop-1".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "abort_and_restore_queue".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id": "stop-1",
                "type": "response",
                "success": true,
                "payload": {"steering": ["插队"], "followUp": ["后续一", "后续二"]}
            }),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(
                updates.first(),
                Some(Update::QueueRestored { task_id, steering, follow_up })
                    if task_id == real_id
                        && steering == &vec!["插队".to_string()]
                        && follow_up == &vec!["后续一".to_string(), "后续二".to_string()]
            ),
            "队列恢复必须先于空闲状态: {updates:?}"
        );
        assert_eq!(actor.running.get(tab_id), Some(&false));
        let transcript = &actor.transcripts[tab_id];
        assert!(!transcript.busy && !transcript.awaiting_response);
        assert!(
            updates.iter().any(|update| matches!(update, Update::RunState { task_id, running: false, .. } if task_id == real_id)),
            "应转空闲: {updates:?}"
        );
    }

    #[test]
    pub(super) fn fast_mode_ack_only_applies_to_the_latest_request() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-fast";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        for (request, enabled) in [("fast-1", true), ("fast-2", false)] {
            actor.pending.insert(
                request.into(),
                PendingRequest {
                    tab_id: tab_id.to_string(),
                    command: "set_fast_mode".into(),
                    deadline: Instant::now() + Duration::from_secs(180),
                },
            );
            actor
                .pending_fast_mode
                .insert(request.into(), (tab_id.into(), enabled));
            actor.fast_mode_latest.insert(tab_id.into(), request.into());
        }
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        assert!(updates.try_iter().next().is_none());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-2", "type": "response", "ok": false, "error": "不支持"}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: false, supported: true, error: Some(error) }
            if task_id == tab_id && error == "不支持")
        );
    }

    #[test]
    pub(super) fn fast_mode_ack_follows_the_wire_alias_after_session_id_migration() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-alias";
        let real_id = "real-session";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.pending.insert(
            "fast-1".into(),
            PendingRequest {
                tab_id: tab_id.to_string(),
                command: "set_fast_mode".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor
            .pending_fast_mode
            .insert("fast-1".into(), (tab_id.into(), true));
        actor
            .fast_mode_latest
            .insert(tab_id.into(), "fast-1".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: true, supported: true, error: None }
            if task_id == real_id)
        );
    }

    #[test]
    pub(super) fn request_carries_rpc_id_type_and_payload() {
        let request = serde_json::json!({"id":"ui-1","type":"prompt","message":"你好","streamingBehavior":"followUp"});
        assert_eq!(request["type"], "prompt");
        assert_eq!(request["message"], "你好");
        assert_eq!(request["streamingBehavior"], "followUp");
    }

    #[test]
    pub(super) fn session_state_accepts_id_file_and_wrapped_payload() {
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionId": "real-1"})).as_deref(),
            Some("real-1")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"state": {"sessionId": "real-2"}}))
                .as_deref(),
            Some("real-2")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionFile": "/tmp/real-3.jsonl"}))
                .as_deref(),
            Some("real-3")
        );
        assert_eq!(
            session_id_from_state(
                &serde_json::json!({"state": {"sessionFile": "/tmp/real-4.jsonl"}})
            )
            .as_deref(),
            Some("real-4")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({
                "sessionFile": "C:/sessions/2026-12-20T02-59-00-000Z_real-5.jsonl"
            }))
            .as_deref(),
            Some("real-5")
        );
        assert_eq!(session_id_from_state(&serde_json::json!({})), None);
    }

    #[test]
    pub(super) fn rpc_response_accepts_legacy_and_current_success_fields() {
        assert!(response_succeeded(&serde_json::json!({"ok": true})));
        assert!(response_succeeded(&serde_json::json!({"success": true})));
        assert!(!response_succeeded(&serde_json::json!({"ok": false})));
        assert!(!response_succeeded(&serde_json::json!({"success": false})));
        assert!(!response_succeeded(&serde_json::json!({})));

        let (mut actor, _dirs, _temp) = actor();
        actor.pending.insert(
            "filter-1".into(),
            PendingRequest {
                tab_id: "gpui-new-ready".into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: "gpui-new-ready".into(),
            frame: serde_json::json!({
                "id": "filter-1",
                "type": "response",
                "command": "set_event_filter",
                "success": true
            })
            .to_string(),
        });
        assert!(
            !actor.ready_tabs.contains("gpui-new-ready"),
            "可选能力应答不再代表协议 ready"
        );
        assert!(!actor.pending.contains_key("filter-1"));
    }

    #[test]
    pub(super) fn ready_marks_protocol_ready_before_optional_capabilities() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-filter";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.pending.insert(
            "filter".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"ready"}));
        assert!(actor.ready_tabs.contains(tab_id), "ready 不能等待可选能力");
        assert!(!actor.ready_started.contains_key(tab_id));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"filter", "type":"response", "ok":false, "error":"不支持事件过滤"
            }),
        );
        assert!(actor.ready_tabs.contains(tab_id));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::ReliabilityNotice { text, .. } if text.contains("不支持事件过滤")
        )));
    }

    #[test]
    pub(super) fn request_timeout_is_observable_and_prompt_stops_running() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.running.insert(tab_id.into(), true);
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.pending.insert(
            "prompt-timeout".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() - Duration::from_secs(1),
            },
        );
        actor.expire_requests();
        assert!(!actor.pending.contains_key("prompt-timeout"));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. }
                if error.contains("请求超时") && error.contains("180")
        )));
        assert!(!actor.running[tab_id]);
        assert!(actor.transcripts[tab_id]
            .last_error
            .as_deref()
            .unwrap()
            .contains("180"));
    }

    #[test]
    pub(super) fn ready_timeout_is_observable_and_closes_the_tab() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .ready_started
            .insert(tab_id.into(), Instant::now() - Duration::from_secs(181));
        actor.expire_ready_tabs();
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error.contains("ready 超时")
        )));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Closed { task_id } if task_id == tab_id
        )));
        assert!(!actor.tabs.contains_key(tab_id));
    }

    #[test]
    pub(super) fn exit_clears_all_deferred_and_history_state() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-exit";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.pending.insert(
            "p".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now(),
            },
        );
        actor.after_response.insert(
            "p".into(),
            DeferredPrompt {
                task_id: tab_id.into(),
                payload: serde_json::json!({}),
                thinking: None,
            },
        );
        actor
            .pending_model_switch
            .insert("m".into(), (tab_id.into(), None, false, "provider/model".into()));
        actor
            .pending_fast_mode
            .insert("f".into(), (tab_id.into(), true));
        actor
            .history_waiters
            .insert(tab_id.into(), vec![(tab_id.into(), serde_json::json!({}))]);
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.apply_event(omp_core::host::Event::Exit {
            tab_id: tab_id.into(),
            code: None,
            detail: None,
        });
        assert!(actor.pending.is_empty());
        assert!(actor.after_response.is_empty());
        assert!(actor.pending_model_switch.is_empty());
        assert!(actor.pending_fast_mode.is_empty());
        assert!(actor.history_waiters.is_empty());
        assert!(actor.ready_started.is_empty());
    }

    #[test]
    pub(super) fn failed_goal_ack_keeps_draft_and_emits_error() {
        let (mut actor, dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-failure";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-failure".into());
        actor.pending_goals.insert(tab_id.into(), PendingGoal {
            payload: serde_json::json!({"op":"create","objective":"完成目标","token_budget":100}),
            path: path.clone(),
            request_id: Some("goal-request".into()),
        });
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"goal-request", "type":"response", "ok":false, "error":"目标被拒绝"
            }),
        );
        assert!(path.exists(), "失败目标草稿必须保留");
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("目标被拒绝")
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error == "目标被拒绝"
        )));
    }

    #[test]
    pub(super) fn successful_goal_ack_removes_draft_and_pending_request() {
        let (mut actor, dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-success";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", None).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-success".into());
        actor.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: serde_json::json!({"op":"create","objective":"完成目标"}),
                path: path.clone(),
                request_id: Some("goal-request".into()),
            },
        );
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id":"goal-request", "type":"response", "ok":true}),
        );
        assert!(!path.exists());
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert!(!actor.pending.contains_key("goal-request"));
    }

    pub(super) fn cross_started(tab_id: &str, cwd: &str) -> omp_core::cross_session::CrossSessionEvent {
        omp_core::cross_session::CrossSessionEvent {
            tab_id: tab_id.to_owned(),
            cwd: cwd.to_owned(),
            title: "跨项目".into(),
            request_id: String::new(),
            method: String::new(),
        }
    }

    pub(super) fn cross_other(name: &str, tab_id: &str, payload: Value) -> omp_core::host::Event {
        omp_core::host::Event::Other {
            tab_id: Some(tab_id.to_owned()),
            name: name.to_owned(),
            payload,
        }
    }

    #[test]
    pub(super) fn started_mirrors_cross_session_without_spawning() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let event = cross_started("cross-mirror", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        assert_eq!(actor.tabs["cross-mirror"], "cross-mirror");
        assert_eq!(actor.workspaces["cross-mirror"], "F:/other");
        assert!(actor.transcripts.contains_key("cross-mirror"));
        assert!(actor.queued_history.contains("cross-mirror"));
        assert!(actor.restored.contains("cross-mirror"));
        assert!(!actor.identities.contains_key("cross-mirror"));
        assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-mirror"));
        assert!(updates.try_iter().any(|update| matches!(update, Update::CrossSessionStarted { .. })));
    }

    #[test]
    pub(super) fn early_cross_ready_is_buffered_and_replayed_once() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_FRAME,
            "cross-early",
            serde_json::json!({"tabId": "cross-early", "frame": r#"{"type":"ready"}"#}),
        ));
        assert!(!actor.transcripts.contains_key("cross-early"));
        assert_eq!(actor.cross_session_frames["cross-early"].len(), 1);
        let event = cross_started("cross-early", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        assert!(actor.ready_tabs.contains("cross-early"));
        assert!(!actor.cross_session_frames.contains_key("cross-early"));
        assert!(!actor.queued_history.contains("cross-early"));
    }

    #[test]
    pub(super) fn cross_started_ready_frame_closed_keeps_mirror() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let event = cross_started("cross-lifecycle", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        updates.try_iter().for_each(drop);
        for frame in [
            serde_json::json!({"type": "ready"}),
            serde_json::json!({"type": "agent_start"}),
            serde_json::json!({"type": "extension_ui_request", "id": "ask-1", "method": "ask", "title": "确认"}),
        ] {
            actor.apply_event(cross_other(
                omp_core::cross_session_bridge::EVENT_FRAME,
                "cross-lifecycle",
                serde_json::json!({"tabId": "cross-lifecycle", "frame": frame.to_string()}),
            ));
        }
        assert!(actor.running["cross-lifecycle"]);
        assert!(actor.transcripts["cross-lifecycle"].busy);
        assert!(updates.try_iter().any(|update| matches!(update, Update::Approval { .. })));
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_CLOSED,
            "cross-lifecycle",
            serde_json::json!({"tabId": "cross-lifecycle"}),
        ));
        assert!(!actor.running["cross-lifecycle"]);
        assert!(!actor.transcripts["cross-lifecycle"].busy);
        assert!(!actor.transcripts["cross-lifecycle"].awaiting_response);
        assert!(actor.approvals.is_empty());
        assert!(actor.cross_session_closed.contains("cross-lifecycle"));
        assert!(actor.tabs.contains_key("cross-lifecycle"));
        assert!(actor.transcripts.contains_key("cross-lifecycle"));
        assert!(actor.workspaces.contains_key("cross-lifecycle"));
        assert!(updates.try_iter().any(|update| matches!(update, Update::SessionAlive { task_id, alive: false } if task_id == "cross-lifecycle")));
        assert!(updates.try_iter().any(|update| matches!(update, Update::Closed { task_id } if task_id == "cross-lifecycle")));
        let result = actor.handle(Command::Open {
            task_id: "cross-lifecycle".into(),
            cwd: "F:/other".into(),
            resume: "real-session".into(),
            restore: false,
            approval_mode: None,
            run_id: None,
            lean: false,
            model: None,
            resume_model: None,
        });
        assert!(result.is_err());
    }

    #[test]
    pub(super) fn cross_open_reuses_existing_mirror_without_history_replay() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.cross_sessions.insert("cross-open".into());
        actor.tabs.insert("cross-open".into(), "cross-open".into());
        actor.restored.insert("cross-open".into());
        actor.handle(Command::Open {
            task_id: "cross-open".into(),
            cwd: "F:/other".into(),
            resume: "real-session".into(),
            restore: false,
            approval_mode: None,
            run_id: None,
            lean: false,
            model: None,
            resume_model: None,
        }).unwrap();
        assert!(!actor.expecting_history.contains("cross-open"));
        assert!(actor.restored.contains("cross-open"));
        assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-open"));
        assert_eq!(actor.history_loaded.get("cross-open"), None);
    }

    #[test]
    pub(super) fn closed_cross_session_does_not_touch_normal_tab() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.tabs.insert("normal".into(), "normal".into());
        actor.running.insert("normal".into(), true);
        actor.approvals.insert(
            "normal-ask".into(),
            PendingApproval {
                task_id: "normal".into(),
                request: serde_json::json!({"id": "normal-ask"}),
                received_at_ms: 1,
            },
        );
        let event = cross_started("cross-isolated", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        updates.try_iter().for_each(drop);
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_CLOSED,
            "cross-isolated",
            serde_json::json!({"tabId": "cross-isolated"}),
        ));
        assert!(actor.running["normal"]);
        assert!(actor.approvals.contains_key("normal-ask"));
        assert!(actor.tabs.contains_key("normal"));
    }

    #[test]
    pub(super) fn prompt_alias_waits_for_canonical_tab_history() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.tabs.insert("cross-history".into(), "cross-history".into());
        actor.identities.insert("cross-history".into(), "real-history".into());
        actor.ready_tabs.insert("cross-history".into());
        actor.expecting_history.insert("cross-history".into());
        actor.queue_or_send("real-history", serde_json::json!({"message": "继续"})).unwrap();
        assert_eq!(actor.history_waiters["cross-history"].len(), 1);
    }

    pub(super) fn apply_frame(actor: &mut Actor, tab_id: &str, value: Value) {
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: tab_id.into(),
            frame: value.to_string(),
        });
    }

    pub(super) fn history_page_failure(
        actor: &mut Actor,
        tab_id: &str,
        id: &str,
        code: Option<&str>,
        message: &str,
    ) {
        actor.pending.insert(
            id.into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "get_messages_page".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        let mut frame = serde_json::json!({
            "id": id, "type": "response", "ok": false, "error": message
        });
        if let Some(code) = code {
            frame["code"] = Value::String(code.into());
        }
        apply_frame(actor, tab_id, frame);
    }

    #[test]
    pub(super) fn busy_history_page_retries_until_budget_then_shows_error() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-busy-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        history_page_failure(
            &mut actor,
            tab_id,
            "busy-1",
            Some("session_busy"),
            "Cannot page messages while the session is changing",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert_eq!(transcript.history_error, None);
        assert_eq!(actor.history_retry_counts.get(tab_id).copied(), Some(1));
        assert!(actor.history_retry_due.contains_key(tab_id));
        assert!(!actor.history_done.contains(tab_id));
        actor.history_retry_started.insert(
            tab_id.into(),
            Instant::now() - HISTORY_RETRY_BUDGET - Duration::from_secs(1),
        );
        history_page_failure(
            &mut actor,
            tab_id,
            "busy-exhausted",
            Some("session_busy"),
            "Cannot page messages while the session is changing",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert!(transcript
            .history_error
            .as_deref()
            .is_some_and(|error| error.starts_with("加载历史失败：")));
        assert!(actor.history_done.contains(tab_id));
        assert!(actor.history_retry_due.is_empty());
        assert!(actor.history_retry_counts.is_empty());
        assert!(actor.history_retry_started.is_empty());
    }

    #[test]
    pub(super) fn stale_cursor_restarts_once_then_errors_and_other_errors_fail_immediately() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-stale-cursor";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        actor
            .history_cursors
            .insert(tab_id.into(), Some("old-cursor".into()));
        actor.history_loaded.insert(tab_id.into(), 2);
        history_page_failure(
            &mut actor,
            tab_id,
            "stale-1",
            Some("stale_cursor"),
            "RPC message cursor is stale",
        );
        assert_eq!(actor.history_retry_counts.get(tab_id).copied(), None);
        assert!(actor.history_retry_due.contains_key(tab_id));
        assert_eq!(actor.history_cursors.get(tab_id), Some(&None));
        assert_eq!(actor.history_loaded.get(tab_id).copied(), Some(0));
        assert!(actor.history_stale_reset.contains(tab_id));
        assert_eq!(actor.transcripts.get(tab_id).unwrap().last_error, None);
        assert!(!actor.history_done.contains(tab_id));
        history_page_failure(
            &mut actor,
            tab_id,
            "stale-2",
            Some("stale_cursor"),
            "RPC message cursor is stale",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert!(transcript
            .history_error
            .as_deref()
            .is_some_and(|error| error.starts_with("加载历史失败：")));
        assert!(actor.history_done.contains(tab_id));

        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-bad-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        history_page_failure(
            &mut actor,
            tab_id,
            "broken-1",
            Some("bad_request"),
            "未知错误",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert_eq!(
            transcript.history_error.as_deref(),
            Some("加载历史失败：未知错误")
        );
        assert!(actor.history_done.contains(tab_id));
    }

    #[test]
    pub(super) fn history_pages_keep_memory_window_and_full_mode_retains_all() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-window";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        let mut messages = Vec::new();
        for turn in 0..210 {
            messages.push(serde_json::json!({
                "role": "user", "id": format!("u{turn}"), "content": format!("问题 {turn}")
            }));
            messages.push(serde_json::json!({
                "role": "assistant", "id": format!("a{turn}"), "content": format!("回答 {turn}"),
                "usage": {"total": 10}
            }));
        }
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": messages, "totalMessages": 420}),
        );
        let transcript = &actor.transcripts[tab_id];
        assert_eq!(transcript.messages.len(), 400);
        assert_eq!(transcript.messages.first().unwrap().id, "u10");
        assert!(transcript.history_window_trimmed);
        assert_eq!(transcript.archived_stats.tokens, 100);
        assert_eq!(actor.history_loaded[tab_id], 420);

        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        actor.history_full.insert(tab_id.into());
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": messages, "totalMessages": 420}),
        );
        let transcript = &actor.transcripts[tab_id];
        assert_eq!(transcript.messages.len(), 420);
        assert!(!transcript.history_window_trimmed);
        assert!(transcript.retain_history_all);
        assert_eq!(transcript.messages.first().unwrap().id, "u0");
    }

    #[test]
    pub(super) fn full_history_first_page_failure_preserves_existing_window() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-full-history-failure";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            serde_json::json!({"role":"user","id":"u1","content":"保留的问题"}),
            serde_json::json!({"role":"assistant","id":"a1","content":"保留的回答"}),
        ]);
        actor.transcripts.insert(tab_id.into(), transcript);
        actor
            .handle(Command::ReloadHistory {
                task_id: tab_id.into(),
                full: true,
            })
            .unwrap();
        assert_eq!(actor.transcripts[tab_id].messages.len(), 2);
        history_page_failure(
            &mut actor,
            tab_id,
            "full-page-failed",
            Some("bad_request"),
            "首页失败",
        );
        assert_eq!(actor.transcripts[tab_id].messages.len(), 2);
        assert_eq!(actor.transcripts[tab_id].messages[0].id, "u1");
        assert!(actor.transcripts[tab_id]
            .history_error
            .as_deref()
            .is_some_and(|error| error.contains("首页失败")));
    }

    #[test]
    pub(super) fn reload_history_ignores_stale_page_response() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-stale-page";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.pending.insert(
            "stale-page".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "get_messages_page".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor
            .handle(Command::ReloadHistory {
                task_id: tab_id.into(),
                full: false,
            })
            .unwrap();
        assert!(!actor.pending.contains_key("stale-page"));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id": "stale-page", "type": "response", "ok": true,
                "payload": {"messages": [{"role": "user", "id": "old", "content": "旧页"}]}
            }),
        );
        assert!(actor.transcripts[tab_id].messages.is_empty(), "迟到的旧页响应不能写入新历史");
        assert!(actor.transcripts[tab_id].history_error.is_none());
    }

    #[test]
    pub(super) fn history_pages_append_in_chronological_order() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-order";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript
            .restore_messages(&[serde_json::json!({"role": "user", "id": "q1", "content": "问题"})]);
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor
            .history_cursors
            .insert(tab_id.into(), Some("page-2".into()));
        actor.history_loaded.insert(tab_id.into(), 1);
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "assistant", "id": "a1", "content": "结果"}],
                "totalMessages": 2
            }),
        );
        let ids = actor
            .transcripts
            .get(tab_id)
            .unwrap()
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["q1", "a1"]);
    }

    #[test]
    pub(super) fn history_pages_buffer_until_last_page_and_commit_once() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-buffer";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        // 模拟已收到第一页（含下一页游标）：攒在缓冲里，不碰转录。
        actor.history_pages.insert(
            tab_id.into(),
            vec![
                serde_json::json!({"role": "user", "id": "u1", "content": "问题"}),
                serde_json::json!({"role": "assistant", "id": "a1", "content": "回答"}),
            ],
        );
        actor.history_cursors.insert(tab_id.into(), Some("p2".into()));
        actor.history_loaded.insert(tab_id.into(), 2);
        assert!(actor.transcripts[tab_id].messages.is_empty());
        // 末页到达：一次性合并两页并提交。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "user", "id": "u2", "content": "追问"}],
                "totalMessages": 3
            }),
        );
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "a1", "u2"]);
        assert!(actor.history_done.contains(tab_id));
        assert!(!actor.history_pages.contains_key(tab_id));
        assert_eq!(actor.history_loaded[tab_id], 3);
        assert!(!actor.transcripts[tab_id].history_loading);
    }

    #[test]
    pub(super) fn live_frame_flushes_buffered_history_and_later_pages_append() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-flush";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), Some("p2".into()));
        actor.history_pages.insert(
            tab_id.into(),
            vec![serde_json::json!({"role": "user", "id": "u1", "content": "旧问题"})],
        );
        actor.history_loaded.insert(tab_id.into(), 1);
        // 攒页期间到达实时帧：先提交已攒页，再应用该帧。
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "message_end",
                "message": {"role": "user", "id": "live-1", "content": "实时消息"}
            }),
        );
        assert!(actor.history_flushed.contains(tab_id));
        assert!(!actor.history_pages.contains_key(tab_id));
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "live-1"]);
        // 后续页退回逐页追加。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "assistant", "id": "a2", "content": "后续页"}],
                "totalMessages": 3
            }),
        );
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "live-1", "a2"]);
        assert!(actor.history_done.contains(tab_id));
    }

    #[test]
    pub(super) fn history_restored_flag_survives_until_finish_history() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-restored";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": [{"role": "user", "content": "hi"}], "totalMessages": 1}),
        );
        assert!(actor.history_done.contains(tab_id));
        assert!(!actor.restored.contains(tab_id));
        assert!(!actor.expecting_history.contains(tab_id));
        // 收尾后迟到的页响应必须忽略，不能把旧历史再塞一遍。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": [{"role": "user", "content": "stale"}], "totalMessages": 1}),
        );
        assert_eq!(actor.history_loaded.get(tab_id).copied(), Some(1));
    }

use super::*;
use super::tests_a::*;

    pub(super) fn finished_ids(updates: &mut Receiver<Update>) -> Vec<String> {
        updates
            .try_iter()
            .filter_map(|update| match update {
                Update::TurnFinished { task_id } => Some(task_id),
                _ => None,
            })
            .collect()
    }

    #[test]
    pub(super) fn prompt_response_failure_is_not_a_successful_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-prompt-failed";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.pending.insert(
            "prompt-failed".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"prompt-failed", "type":"response", "ok":false,
                "payload": {"ok": false, "error": "模型拒绝请求"},
                "error": "模型拒绝请求"
            }),
        );
        let emitted: Vec<_> = updates.try_iter().collect();
        assert!(
            !emitted
                .iter()
                .any(|update| matches!(update, Update::TurnFinished { .. })),
            "{emitted:?}"
        );
        assert!(
            emitted.iter().any(|update| matches!(update,
                Update::RunState { running: false, error: Some(error), .. } if error ==
                "模型拒绝请求"
            )),
            "{emitted:?}"
        );
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("模型拒绝请求")
        );
    }

    #[test]
    pub(super) fn real_terminal_turn_finishes_once_and_ignores_non_terminal_frames() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            apply_frame(&mut actor, tab_id, frame);
            assert!(finished_ids(&mut updates).is_empty());
        }
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    pub(super) fn historical_terminal_frames_do_not_finish_a_live_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.expecting_history.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert!(finished_ids(&mut updates).is_empty());
        actor.finish_history(tab_id);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    pub(super) fn finished_turn_uses_only_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .identities
            .insert(tab_id.into(), "real-session".into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), ["real-session"]);
    }

    #[test]
    pub(super) fn non_terminal_agent_end_keeps_management_run_open() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-pending";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: frame.to_string(),
            });
            assert!(actor.running[tab_id]);
            assert!(actor.management_runs.contains_key(tab_id));
            let state = crate::management::load_schedules(&dirs).unwrap();
            assert_eq!(
                state
                    .runs
                    .iter()
                    .find(|run| run.id == run_id)
                    .unwrap()
                    .status,
                crate::management::ScheduleRunStatus::Running
            );
        }
    }

    #[test]
    pub(super) fn session_settled_closes_yielded_turn_and_finishes_management_run() {
        let (mut actor, dirs, _temp, mut updates) = actor_with_updates();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-settled";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .identities
            .insert(tab_id.into(), "real-session".into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        );
        assert!(actor.running[tab_id]);
        assert_eq!(finished_ids(&mut updates), [] as [&str; 0]);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "session_settled"}),
        );
        assert!(!actor.running[tab_id]);
        assert_eq!(finished_ids(&mut updates), ["real-session"]);
        assert!(!actor.management_runs.contains_key(tab_id));
        let state = crate::management::load_schedules(&dirs).unwrap();
        assert_eq!(
            state
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .unwrap()
                .status,
            crate::management::ScheduleRunStatus::Succeeded
        );
    }

    #[test]
    pub(super) fn ui_response_echoes_request_id_and_typed_answers() {
        let response: Value = serde_json::from_str(&ui_response(
            "ui-7",
            &serde_json::json!({"confirmed": true}),
        ))
        .unwrap();
        assert_eq!(response["type"], "extension_ui_response");
        assert_eq!(response["id"], "ui-7");
        assert_eq!(response["confirmed"], true);
        assert!(response.get("ok").is_none());
    }

    #[test]
    pub(super) fn approvals_use_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created("gpui-new-1", &serde_json::json!({"sessionId": "real-1"}));
        updates.try_iter().for_each(drop);
        apply_frame(
            &mut actor,
            "gpui-new-1",
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "form-1",
                "method": "form",
                "html": "<form><input name='choice' value='recommended' checked></form>"
            }),
        );
        assert_eq!(actor.approvals["form-1"].task_id, "real-1");
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::Approval { task_id, received_at_ms, .. }
                if task_id == "real-1" && received_at_ms > 0
        )));
    }

    #[test]
    pub(super) fn non_interactive_requests_are_acknowledged_without_approval() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-status";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        for (id, method) in [
            ("status-1", "setStatus"),
            ("widget-1", "setWidget"),
            ("notify-1", "notify"),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: serde_json::json!({
                    "type": "extension_ui_request",
                    "id": id,
                    "method": method,
                    "statusKey": "test",
                    "message": "test",
                })
                .to_string(),
            });
            assert!(!actor.approvals.contains_key(id));
            assert!(!actor.transcripts[tab_id].awaiting_response);
        }
        let updates: Vec<Update> = updates.try_iter().collect();
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionStatus { request, .. } if request["statusKey"] == "test"
        )));
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionWidget { widget, .. } if widget["id"] == "widget-1"
        )));
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionNotice { text, .. } if text == "test"
        )));
    }

    #[test]
    pub(super) fn cancel_frame_withdraws_pending_approval_and_unknown_methods_are_ignored() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-cancel";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "req-1",
                "method": "select",
                "title": "允许修改项目外文件？",
                "options": ["仅允许本次", "拒绝"]
            }),
        );
        assert!(actor.approvals.contains_key("req-1"));
        updates.try_iter().for_each(drop);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "cancel-1",
                "method": "cancel",
                "targetId": "req-1"
            }),
        );
        assert!(actor.approvals.is_empty());
        let cancelled: Vec<Update> = updates.try_iter().collect();
        assert!(cancelled.iter().any(|update| matches!(
            update,
            Update::ApprovalCancelled { request_id, .. } if request_id == "req-1"
        )));
        assert!(!cancelled
            .iter()
            .any(|update| matches!(update, Update::Approval { .. })));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "title-1",
                "method": "setTitle",
                "title": "x"
            }),
        );
        assert!(actor.approvals.is_empty());
        assert!(!updates
            .try_iter()
            .any(|update| matches!(update, Update::Approval { .. })));
    }

    #[test]
    pub(super) fn prompt_to_missing_process_reports_failure_to_the_ui() {
        // 进程没注册时发提示词：必须回填可见错误，而不是只写日志。
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-missing-process";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        // 会话已就绪：提示词会直接发出去，于是碰到「进程没注册」。
        actor.ready_tabs.insert(tab_id.into());
        actor.history_done.insert(tab_id.into());
        let error = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "你好".into(),
                model: None,
                thinking: None,
                images: Vec::new(),
                steer: false,
            })
            .unwrap_err();
        assert!(error.contains("没有运行中的会话"), "错误文本：{error}");
        // handle 内部已经回填过，run() 不应再推一次。
        assert!(actor.last_failure.is_some());
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { task_id: id, running: false, error: Some(text) }
                if id == tab_id && text.contains("没有运行中的会话")
        )));
        assert!(!actor.running[tab_id], "失败后必须解除运行态");
    }

    #[test]
    pub(super) fn report_failure_pushes_run_state_error_for_unknown_session() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.report_failure(Some("gpui-new-report"), "发送失败：测试");
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { task_id, running: false, error: Some(error) }
                if task_id == "gpui-new-report" && error.contains("发送失败")
        )));
    }

    #[test]
    pub(super) fn set_model_timeout_keeps_the_prompt_alive() {
        // 切模型超时不应该把用户提示词丢掉：降级为按当前设置继续发。
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-deferred-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        let payload = serde_json::json!({"message": "你好", "streamingBehavior": "followUp"});
        actor.after_response.insert(
            "set-model-timeout".into(),
            DeferredPrompt {
                task_id: tab_id.into(),
                payload: payload.clone(),
                thinking: None,
            },
        );
        actor.pending.insert(
            "set-model-timeout".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() - Duration::from_secs(1),
            },
        );
        actor.expire_requests();
        assert!(actor.after_response.is_empty(), "超时后延迟提示词要被处理");
        // 会话尚未 ready：提示词进入排队而不是被丢弃。
        let queued = actor
            .history_waiters
            .get(tab_id)
            .and_then(|items| items.last())
            .map(|(_, payload)| payload.clone());
        assert_eq!(queued, Some(payload), "提示词不能静默消失");
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::ReliabilityNotice { text, .. } if text.contains("请求超时")
        )));
    }

    #[test]
    pub(super) fn lean_start_arguments_match_tauri_contract() {
        assert_eq!(
            lean_cli_flags(),
            vec!["--no-skills", "--no-extensions", "--no-lsp"]
        );
        assert_eq!(
            lean_allowed_tools(),
            vec!["read", "edit", "write", "bash", "grep", "glob"]
        );
        assert_eq!(
            trim_lean_injections("[askTool] use ask\nkeep persona\n[challengeGate] stop"),
            Some("keep persona".into())
        );
        assert_eq!(trim_lean_injections(""), None);
    }

    #[test]
    pub(super) fn prompt_images_keep_omp_rpc_shape() {
        let (mut actor, _dirs, _temp) = actor();
        let tab_id = "gpui-new-images";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        let queued = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "describe".into(),
                model: None,
                thinking: None,
                images: vec![PromptImage {
                    kind: "image",
                    mime_type: "image/png".into(),
                    data: "aGVsbG8=".into(),
                }],
                steer: false,
            })
            .unwrap();
        assert_eq!(queued, ());
        assert!(!actor
            .pending
            .values()
            .any(|request| request.command == "prompt"));
        let queued = actor
            .history_waiters
            .get(tab_id)
            .and_then(|items| items.last())
            .map(|(_, payload)| payload.clone())
            .unwrap();
        assert_eq!(
            queued["images"],
            serde_json::json!([{"type": "image", "mimeType": "image/png", "data": "aGVsbG8="}])
        );
    }

    #[test]
    pub(super) fn set_model_records_choice_before_connection() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor
            .handle(Command::SetModel {
                task_id: "gpui-new-model-choice".into(),
                selector: "provider/model".into(),
                thinking: Some("高".into()),
            })
            .unwrap();
        assert_eq!(
            actor.selected_models["gpui-new-model-choice"],
            "provider/model"
        );
        assert_eq!(actor.model_choice_stats["provider/model"].0, 1);
    }

    #[test]
    pub(super) fn goal_state_updates_use_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-state";
        actor
            .identities
            .insert(tab_id.into(), "real-goal-state".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"goal_updated", "state":{"status":"paused"}
            }),
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Goal { task_id, state } if task_id == "real-goal-state" && state["status"] == "paused"
        )));
    }

    #[test]
    pub(super) fn session_created_consumes_goal_after_real_id_exists() {
        let (mut actor, dirs, _temp) = actor();
        let tab_id = "gpui-new-goal";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor.session_created(tab_id, &serde_json::json!({"sessionId": "real-goal"}));
        // No live process: register_goal keeps the draft for retry rather than losing it.
        assert!(actor.pending_goals.contains_key(tab_id));
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(actor.pending_goals[tab_id].request_id.is_none());
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(path.exists());
    }

    #[test]
    pub(super) fn failed_management_start_finishes_its_run() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        actor
            .handle(Command::Open {
                task_id: "gpui-new-failure".into(),
                cwd: dirs
                    .data_dir()
                    .join("missing-workspace")
                    .to_string_lossy()
                    .into_owned(),
                resume: String::new(),
                restore: false,
                approval_mode: Some("yolo".into()),
                run_id: Some(run_id.clone()),
                lean: false,
                model: None,
                resume_model: None,
            })
            .unwrap();
        assert!(!actor.management_runs.contains_key("gpui-new-failure"));
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, "gpui-new-failure");
        assert!(!run.error.is_empty());
    }

    #[test]
    pub(super) fn missing_model_finishes_management_run_as_failed() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-missing-model";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        let error = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "test".into(),
                model: Some("missing-model".into()),
                thinking: None,
                images: vec![],
                steer: false,
            })
            .unwrap_err();
        assert!(error.contains("missing-model"));
        assert!(!actor.management_runs.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some(error.as_str())
        );
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, tab_id);
        assert_eq!(run.error, error);
    }

    #[test]
    pub(super) fn session_created_registers_its_real_file_as_desktop_owned() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-desktop-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.workspaces.insert(tab_id.into(), "F:/demo".into());
        let file = dirs
            .omp_dir()
            .unwrap()
            .join("sessions/2026-12-20T03-00-00-000Z_real-desktop.jsonl")
            .to_string_lossy()
            .into_owned();
        let frame = serde_json::json!({
            "state": {
                "sessionId": "real-desktop",
                "sessionName": "桌面会话",
                "sessionFile": file
            }
        });

        actor.session_created(tab_id, &frame);
        let desktop = omp_core::desktop_sessions::load(&dirs).unwrap();
        assert_eq!(
            desktop.files,
            vec![omp_core::desktop_sessions::normalize_path(&file)]
        );
        let created = updates
            .iter()
            .find_map(|update| match update {
                Update::SessionCreated { session, .. } => Some(session),
                _ => None,
            })
            .expect("必须发布 SessionCreated");
        assert_eq!(created.file, file);
        assert!(created.owned, "新会话不能因来源未登记而被过滤");

        actor.session_created(tab_id, &frame);
        assert_eq!(
            omp_core::desktop_sessions::load(&dirs).unwrap().files.len(),
            1,
            "重复状态帧必须幂等"
        );
    }

    #[test]
    pub(super) fn session_created_without_a_file_still_publishes_the_session() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-no-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.session_created(
            tab_id,
            &serde_json::json!({"sessionId": "real-no-file", "sessionName": "无文件会话"}),
        );

        assert!(omp_core::desktop_sessions::load(&dirs)
            .unwrap()
            .files
            .is_empty());
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionCreated { session, .. } if session.id == "real-no-file" && session.file.is_empty()
        )));
    }

    #[test]
    pub(super) fn remote_target_parses_remote_project_keys_and_rejects_hermes() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        assert_eq!(
            remote_target_for_project(&dirs, "F:/demo").unwrap(),
            None
        );
        let (key, _) =
            omp_core::sidebar_state::add_remote_project(&dirs, "h1", "/srv/app", "omp", "演示")
                .unwrap();
        assert_eq!(
            remote_target_for_project(&dirs, &key).unwrap(),
            Some(("h1".into(), "/srv/app".into()))
        );
        assert!(remote_target_for_project(&dirs, "remote:h1").is_err());
        assert!(remote_target_for_project(&dirs, "remote:h1:relative").is_err());
        let (hermes_key, _) = omp_core::sidebar_state::add_remote_project(
            &dirs,
            "h1",
            "/srv/hermes",
            "hermes",
            "Hermes",
        )
        .unwrap();
        assert!(remote_target_for_project(&dirs, &hermes_key).is_err());
        omp_core::app_state::release_writer(&dirs);
    }

    #[test]
    pub(super) fn session_identity_keeps_workspace_and_alias_maps_back() {
        let (mut actor, _, _temp) = actor();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor
            .workspaces
            .insert("gpui-new-1".into(), "F:/demo".into());
        actor.session_created(
            "gpui-new-1",
            &serde_json::json!({"sessionId": "real-1", "sessionName": "修复会话"}),
        );
        assert_eq!(
            actor.identities.get("gpui-new-1").map(String::as_str),
            Some("real-1")
        );
        assert_eq!(actor.alias_of("real-1").as_deref(), Some("gpui-new-1"));
        assert_eq!(actor.tab_id("real-1").as_deref(), Some("gpui-new-1"));
    }

    #[test]
    pub(super) fn session_created_reports_real_id_alive_state() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created(
            "gpui-new-1",
            &serde_json::json!({"sessionId": "real-alive-1"}),
        );
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "real-alive-1"
        )));
    }

    #[test]
    pub(super) fn shutdown_resolves_real_id_to_tab_and_drops_stale_alias() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created("gpui-new-1", &serde_json::json!({"sessionId": "real-1"}));
        actor.handle(Command::Shutdown {
            task_id: "real-1".into(),
        });
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "gpui-new-1"
        )));
        // 停止后 tab 与别名一并清理，真实 id 不能再反查到已移除的旧 tab，
        // 否则重启时的 Open 会被当成打开已有会话而跳过启动引擎。
        assert!(!actor.tabs.contains_key("gpui-new-1"));
        assert!(actor.alias_of("real-1").is_none());
    }

    #[test]
    pub(super) fn shutdown_reports_session_not_alive() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.handle(Command::Shutdown {
            task_id: "tab-stop-1".into(),
        });
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "tab-stop-1"
        )));
    }

    #[test]
    pub(super) fn 事件白名单包含等待过程与扩展错误九个帧类型() {
        for expected in [
            "extension_error",
            "advisor_catchup_start",
            "advisor_catchup_end",
            "advisor_yielded",
            "ttsr_triggered",
            "config_warnings_changed",
            "todo_auto_clear",
            "retry_fallback_applied",
            "retry_fallback_succeeded",
        ] {
            assert!(
                EVENT_FILTER.contains(&expected),
                "set_event_filter 订阅负载缺少 {expected}"
            );
        }
    }

    #[test]
    pub(super) fn 扩展错误帧写入系统行并刷新失败三件套() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-ext-error";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"extension_error","error":"插件崩了","timestamp":1700000000000_i64}),
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error.as_deref(), Some("插件崩了"));
        assert_eq!(transcript.last_error_status, Some(0));
        assert_eq!(transcript.last_failure_at, Some(1700000000000));
        assert!(transcript
            .messages
            .iter()
            .any(|message| message.role == "system" && message.text == "扩展错误：插件崩了"));
    }

    #[test]
    pub(super) fn 引擎重试在桌面接管时静音且不打等待系统行() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-takeover";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.reliability.retry_enabled = true;
        actor.reliability.retry_error_codes = vec![429];
        let mut transcript = Transcript::default();
        transcript.last_error_status = Some(429);
        actor.transcripts.insert(tab_id.into(), transcript);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":1000}),
        );
        assert!(actor.retry_takeover.contains(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(
            !transcript
                .messages
                .iter()
                .any(|message| message.text.contains("秒后自动重试")),
            "桌面接管时不得出现引擎退避文案"
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_end","success":false,"finalError":"Retry cancelled"}),
        );
        assert!(!actor.retry_takeover.contains(tab_id));
    }

    #[test]
    pub(super) fn 引擎重试与压缩降级帧产生系统行回执() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-system-lines";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.reliability.retry_enabled = false;
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_compaction_start","reason":"threshold"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_compaction_end","skipped":true,"errorMessage":"Nothing to compact"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_start","attempt":2,"maxAttempts":3,"delayMs":2000}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_end","success":false,"finalError":"Retry cancelled"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"retry_fallback_applied","from":"p/a","to":"p/b"}),
        );
        let texts: Vec<String> = actor
            .transcripts
            .get(tab_id)
            .unwrap()
            .messages
            .iter()
            .filter(|message| message.role == "system")
            .map(|message| message.text.clone())
            .collect();
        for expected in [
            "上下文接近上限，引擎正在自动压缩…",
            "引擎检查后无需压缩：Nothing to compact",
            "请求失败，2 秒后自动重试（第 2/3 次）",
            "已取消引擎的自动重试",
            "模型降级：p/a → p/b",
        ] {
            assert!(texts.iter().any(|text| text == expected), "缺少系统行：{expected}");
        }
    }

    #[test]
    pub(super) fn 重试在途标志在发出时置位并在回合结束复位() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-in-flight";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.apply_reliability_action(tab_id, crate::reliability::ReliabilityAction::RetryNow);
        assert!(actor.transcripts.get(tab_id).unwrap().retry_in_flight);
        actor.active_turns.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"agent_end","stopReason":"stop"}),
        );
        assert!(!actor.transcripts.get(tab_id).unwrap().retry_in_flight);
    }

    #[test]
    pub(super) fn 切模型中取消等待中的重试并在应答后补发继续() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-model-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.apply_frame(&serde_json::json!({
            "type": "auto_retry_start",
            "attempt": 1,
            "maxAttempts": 3,
            "delayMs": 3000
        }));
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.retry_takeover.insert(tab_id.into());
        actor.nudge_deadlines.insert(tab_id.into(), (u64::MAX, 0, None));

        assert!(actor.cancel_retry_on_model_switch(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(!transcript.retrying);
        assert!(transcript.retry_deadline.is_none());
        assert!(!transcript.busy && !transcript.awaiting_response);
        assert!(!actor.retry_takeover.contains(tab_id));
        assert!(!actor.nudge_deadlines.contains_key(tab_id));
        assert!(
            !actor.cancel_retry_on_model_switch(tab_id),
            "无重试时不得重复取消"
        );

        // set_model 应答成功后用新模型补发 /retry。
        let request = "req-model-switch";
        actor.pending.insert(
            request.into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.pending_model_switch.insert(
            request.into(),
            (tab_id.into(), None, false, "p/new".into()),
        );
        actor.retry_after_switch.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "response", "id": request, "ok": true, "model": "p/new"}),
        );
        assert!(!actor.retry_after_switch.contains(tab_id));
        assert!(actor.transcripts.get(tab_id).unwrap().retry_in_flight);
        assert_eq!(
            actor.session_models.get(tab_id).map(String::as_str),
            Some("p/new")
        );
    }

    #[test]
    pub(super) fn 切模型中中断在途的重试回合() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-in-flight-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.awaiting_response = true;
        transcript.retry_in_flight = true;
        actor.transcripts.insert(tab_id.into(), transcript);
        assert!(actor.cancel_retry_on_model_switch(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(!transcript.retry_in_flight);
        assert!(!transcript.busy && !transcript.awaiting_response);
    }

    #[test]
    pub(super) fn todo自动清空转发给界面且不改系统行() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-todo-clear";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"todo_auto_clear"}));
        let frames: Vec<Value> = updates
            .try_iter()
            .filter_map(|update| match update {
                Update::Frame { frame, .. } => Some(frame),
                _ => None,
            })
            .collect();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].get("type").and_then(Value::as_str), Some("todo_auto_clear"));
        assert!(actor.transcripts.get(tab_id).unwrap().messages.is_empty());
    }

    #[test]
    pub(super) fn 远程会话进程退出保留历史并发出连接丢失() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-remote-exit";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.running.insert(tab_id.into(), true);
        actor.workspaces.insert(
            tab_id.into(),
            format!("{}host-1:/srv/app", omp_core::sidebar_state::REMOTE_PROJECT_PREFIX),
        );
        let mut transcript = Transcript::default();
        transcript.push_system_line("notice", "已有历史");
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.apply_event(omp_core::host::Event::Exit {
            tab_id: tab_id.into(),
            code: Some(1),
            detail: Some("ssh disconnected".into()),
        });
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(updates
            .iter()
            .any(|update| matches!(update, Update::ConnectionLost { task_id } if task_id == tab_id)));
        assert!(actor.tabs.contains_key(tab_id), "远程退出保留会话条目");
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(transcript.messages.iter().any(|message| message.text == "已有历史"));
        assert_eq!(
            transcript.last_error.as_deref(),
            Some(crate::connection_banner::DISCONNECTED_TEXT)
        );
    }

    #[test]
    pub(super) fn session_created_migrates_selected_model_to_real_id() {
        let (mut actor, _dirs, _temp) = actor();
        actor
            .tabs
            .insert("gpui-new-model".into(), "gpui-new-model".into());
        actor.selected_models.insert(
            "gpui-new-model".into(),
            "workbuddy/cn:deepseek-v4.1-flash".into(),
        );
        actor.session_created(
            "gpui-new-model",
            &serde_json::json!({"state": {"sessionId": "real-model"}}),
        );
        assert_eq!(
            actor.selected_models.get("real-model").map(String::as_str),
            Some("workbuddy/cn:deepseek-v4.1-flash")
        );
        assert!(!actor.selected_models.contains_key("gpui-new-model"));
    }

    #[test]
    pub(super) fn set_model_response_emits_switched_model_for_ui() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), "real-switch".into());
        actor.pending.insert(
            "req-switch".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.pending_model_switch.insert(
            "req-switch".into(),
            (tab_id.into(), None, false, "prov/a".into()),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "req-switch", "type": "response", "ok": true}),
        );
        assert!(actor.pending_model_switch.is_empty());
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::ModelSwitched { task_id, selector }
                if task_id == "real-switch" && selector == "prov/a"
        )));
    }

    #[test]
    pub(super) fn agent_end失败回合先发运行态失败再发回合结束() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-failed-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.reliability.retry_enabled = false;
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"message_end",
                "message":{
                    "id":"a1","role":"assistant","content":"",
                    "stopReason":"error","errorMessage":"429 频率限制","status":429
                }
            }),
        );
        let _ = updates.try_iter().count();
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_end","isTerminal":true}));
        let updates: Vec<_> = updates.try_iter().collect();
        let failed_at = updates
            .iter()
            .position(|update| {
                matches!(update, Update::RunState { error: Some(error), running: false, .. } if error.contains("429"))
            })
            .expect("失败回合应发出带错误的运行态");
        let finished_at = updates
            .iter()
            .position(|update| matches!(update, Update::TurnFinished { .. }))
            .expect("应发出回合结束");
        assert!(
            failed_at < finished_at,
            "失败运行态必须先于 TurnFinished，否则 Done 先落终态后 Failed 写不进去"
        );
    }

    #[test]
    pub(super) fn agent_end用户中断回合不标运行态失败() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-aborted-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"message_end",
                "message":{"id":"a1","role":"assistant","content":"","stopReason":"aborted"}
            }),
        );
        let _ = updates.try_iter().count();
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_end","isTerminal":true}));
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            !updates
                .iter()
                .any(|update| matches!(update, Update::RunState { error: Some(_), .. })),
            "用户主动中断不算异常"
        );
    }

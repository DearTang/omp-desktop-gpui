
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::AnyWindowHandle;

    #[my_gpui_kit::test]
    pub(crate) fn branch_entry_for_text_matches_normalized_text_in_order(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _cx| {
            wb.branch_messages.insert(
                "s1".into(),
                vec![
                    ("e1".into(), format!("[{DIRECTIVE_FULL}]\n重复问题")),
                    ("e2".into(), "其他问题".into()),
                    ("e3".into(), "  重复问题  ".into()),
                ],
            );
            assert_eq!(wb.branch_entry_for_text("s1", "重复问题").as_deref(), Some("e1"));
            assert_eq!(wb.branch_entry_for_text("s1", "其他问题").as_deref(), Some("e2"));
            assert_eq!(wb.branch_entry_for_text("s1", "不存在").as_deref(), None);
            assert_eq!(wb.branch_entry_for_text("s2", "重复问题").as_deref(), None);
        });
    }

    #[test]
    pub(crate) fn is_unknown_command_detects_legacy_omp() {
        assert!(is_unknown_command("Unknown command: navigate_tree"));
        assert!(!is_unknown_command("session_busy"));
    }

    #[my_gpui_kit::test]
    pub(crate) fn plan_annotations_roundtrip(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some("C:/work".into());
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                cwd: "C:/work".into(),
                ..Default::default()
            });
            let mut transcript = Transcript::default();
            transcript.session_id = "s1".into();
            transcript.messages = vec![
                TranscriptMessage {
                    id: "u1".into(),
                    role: "user".into(),
                    text: "帮我做个计划".into(),
                    ..Default::default()
                },
                TranscriptMessage {
                    id: "a1".into(),
                    role: "assistant".into(),
                    text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                    ..Default::default()
                },
            ];
            wb.transcripts.insert("s1".into(), transcript);
            wb.attachments.push(std::path::PathBuf::from("C:/work/note.txt"));

            wb.add_plan_note("s1", "a1", 2, "- 第二步", cx);
            wb.add_plan_note("s1", "a1", 2, "- 第二步", cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .unwrap();
            assert_eq!(draft.blocks.len(), 1, "重复点同一块不重复建条目");
            assert_eq!(draft.blocks.get(&2).unwrap().excerpt, "- 第二步");

            wb.set_plan_note_text("s1", "a1", 2, "拆成两步".into(), cx);
            wb.set_plan_global_note("s1", "a1", "整体再简练".into(), cx);
            wb.send_plan_annotations("s1", "a1", cx);

            let sent = wb.sent_prompts.get("s1").cloned().unwrap_or_default();
            assert_eq!(sent.len(), 1);
            assert!(
                sent[0].0.contains("1. 关于「- 第二步」：拆成两步"),
                "{}",
                sent[0].0
            );
            assert!(
                sent[0].0.contains("整份计划的补充意见：整体再简练"),
                "{}",
                sent[0].0
            );
            assert!(
                !sent[0].0.contains("附件："),
                "批注反馈不带输入框附件: {}",
                sent[0].0
            );
            assert_eq!(wb.attachments.len(), 1, "发送后输入框附件原样恢复");
            assert!(
                wb.session_ui
                    .peek("s1")
                    .map_or(true, |state| state.plan_notes.get("a1").is_none()),
                "发送后草稿清空"
            );
        });
    }

    pub(crate) fn last_toast(
        cx: &my_gpui_kit::App,
    ) -> Option<(String, my_gpui_kit::services::FeedbackKind)> {
        my_gpui_kit::services::overlay_state(cx)
            .read(cx)
            .toasts
            .last()
            .map(|toast| (toast.message.clone(), toast.kind))
    }

    #[my_gpui_kit::test]
    pub(crate) fn idle_exit_skips_closed_sessions_with_stale_frame_time(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let dirs = cx.update(|cx| entity.read(cx).dirs.clone());
        let mut values = crate::settings::store::SettingsValues {
            idle_exit: true,
            ..Default::default()
        };
        values.ask_timeout_minutes = 1;
        values.sidebar_width = 300.0;
        values.terminal_font_size = 13.0;
        values.terminal_line_height = 1.2;
        values.terminal_bg_opacity = 1.0;
        values.side_window_split = 50.0;
        values.terminal_dock_height = 332.0;
        values.output_language = "auto".into();
        values.accent = "teal".into();
        values.gc_scope = "all".into();
        values.log_retention = "7d".into();
        values.language = "zh".into();
        values.chat_mode = "full".into();
        values.usage_theme = "compact".into();
        values.terminal_cursor_style = "block".into();
        crate::settings::store::save(&dirs, &values).unwrap();
        entity.update(cx, |wb, _| {
            wb.running.insert("closed-idle".into(), false);
            wb.last_frame_at
                .insert("closed-idle".into(), now_unix_ms() - 120 * 60_000);
        });
        entity.update(cx, |wb, cx| wb.run_auto_compact(cx));
        cx.update(|cx| {
            assert!(last_toast(cx).is_none(), "已关闭会话不应再弹出空闲退出卡片");
        });
        entity.update(cx, |wb, _| wb.alive.insert("closed-idle".into()));
        entity.update(cx, |wb, cx| wb.run_auto_compact(cx));
        cx.update(|cx| {
            assert_eq!(
                last_toast(cx).map(|(message, _)| message),
                Some("会话「closed-idle」空闲 30 分钟，已退出".to_string())
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn idle_save_from_history_and_transcript_shows_confirm_and_saves(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        // 关闭动效：弹窗入场动画会平移面板，导致测试按布局坐标点击错位。
        cx.update(|cx| cx.set_reduce_motion(true));
        let dirs = cx.update(|cx| entity.read(cx).dirs.clone());
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s-idle".into());
            workbench.active_cwd = Some("F:/demo".into());
            workbench.sessions.push(omp_core::catalog::SessionMeta {
                id: "s-idle".into(),
                title: "闲时测试".into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            });
            let mut transcript = omp_core::session_transcript::Transcript::default();
            transcript.session_id = "s-idle".into();
            transcript
                .messages
                .push(omp_core::session_transcript::TranscriptMessage {
                    id: "u1".into(),
                    role: "user".into(),
                    text: "把这个任务保存为闲时".into(),
                    created_at: 100,
                    ..Default::default()
                });
            workbench.transcripts.insert("s-idle".into(), transcript);
            workbench.running.insert("s-idle".into(), true);
        });
        cx.run_until_parked();
        // 1) 会话内用户消息的最新一条：忙碌时弹「停止并撤回 / 仅保存（不撤回）」；
        // 测试宿主没有活 omp 子进程，撤回链路会退化为纯保存，确认弹窗随之关闭。
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-u1").is_some());
            window.click("idle-save-u1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(
                wb.idle_save_confirm.is_some(),
                "会话内消息按钮应设置确认状态"
            );
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-confirm-dialog").is_some());
            window.click("dialog-confirm-idle-save-confirm-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        // 测试宿主无活 omp，撤回链路失败后确认弹窗降级为纯保存；手动抽干 actor 回包。
        entity.update(cx, |wb, cx| {
            wb.tick(cx);
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            if window.try_find("idle-save-confirm-dialog").is_some() {
                window.click("dialog-cancel-idle-save-confirm-dialog", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        // 2) 历史问题面板：点击图标同样弹确认，收起历史面板，选择「仅保存」不停止会话
        entity.update(cx, |workbench, _| {
            workbench.running.insert("s-idle".into(), true);
            workbench.history_open = true;
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("history-dialog").is_some());
            assert!(window.try_find("history-idle-u1-100").is_some());
            window.click("history-idle-u1-100", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(!wb.history_open, "从历史面板点保存为闲时后应收起历史面板");
            assert!(wb.idle_save_confirm.is_some(), "忙碌会话应弹出停止确认");
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-confirm-dialog").is_some());
            assert!(
                window.try_find("idle-save-only").is_none(),
                "「仅保存」应位于底部按钮区而非正文中间"
            );
            window.click("dialog-cancel-idle-save-confirm-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(wb.idle_save_confirm.is_none());
            assert!(wb.is_session_busy("s-idle"), "仅保存不应停止会话");
        });
        let state = crate::management::load_schedules(&dirs).unwrap();
        assert_eq!(state.idle_tasks.len(), 2);
        assert_eq!(state.idle_tasks[1].prompt, "把这个任务保存为闲时");
        // 3) 空闲会话直接保存，不弹确认
        entity.update(cx, |workbench, cx| {
            workbench.running.insert("s-idle".into(), false);
            workbench.request_save_idle("空闲直接保存".into(), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(entity.read(cx).idle_save_confirm.is_none());
            assert_eq!(
                last_toast(cx).map(|(message, _)| message),
                Some("已保存为闲时任务".to_string())
            );
        });
        assert_eq!(
            crate::management::load_schedules(&dirs)
                .unwrap()
                .idle_tasks
                .len(),
            3
        );
    }

    pub(crate) fn awaiting_test_workbench(cx: &mut my_gpui_kit::TestAppContext) -> my_gpui_kit::Entity<Workbench> {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity
    }

    pub(crate) fn plan_messages(anchor: &str) -> Vec<omp_core::session_transcript::TranscriptMessage> {
        vec![
            omp_core::session_transcript::TranscriptMessage {
                id: "user-plan".into(),
                role: "user".into(),
                text: "做方案".into(),
                ..Default::default()
            },
            omp_core::session_transcript::TranscriptMessage {
                id: anchor.into(),
                role: "assistant".into(),
                text: "## 实施计划\n1. 改 A".into(),
                ..Default::default()
            },
        ]
    }

    pub(crate) fn add_pending_plan(workbench: &mut Workbench, id: &str, anchor: &str) {
        workbench.transcripts.insert(
            id.to_owned(),
            Transcript {
                messages: plan_messages(anchor),
                ..Default::default()
            },
        );
    }

    pub(crate) fn add_approval(workbench: &mut Workbench, id: &str, received_at_ms: i64) {
        workbench.approvals.push(crate::session_actor::PendingApproval {
            task_id: id.to_owned(),
            request: serde_json::json!({"id": format!("request-{id}"), "method": "ask"}),
            received_at_ms,
        });
    }

    pub(crate) fn add_confirmation_request(workbench: &mut Workbench, id: &str, anchor: &str) {
        workbench.transcripts.insert(
            id.to_owned(),
            Transcript {
                messages: vec![
                    omp_core::session_transcript::TranscriptMessage {
                        id: "user-confirm".into(),
                        role: "user".into(),
                        text: "改一下".into(),
                        ..Default::default()
                    },
                    omp_core::session_transcript::TranscriptMessage {
                        id: anchor.into(),
                        role: "assistant".into(),
                        text: "# 最终方案\n改 A\n确认后开始实施。".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn live_limit_protects_active_across_alias_and_clears_evicted_alive(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("real-active".into());
            workbench
                .session_id_aliases
                .insert("temp-active".into(), "real-active".into());
            workbench
                .session_id_aliases
                .insert("temp-old".into(), "real-old".into());
            workbench.alive.insert("temp-active".into());
            workbench.alive.insert("temp-old".into());
            let evicted = crate::live_sessions::enforce_live_limit(workbench, 1, true);
            assert_eq!(evicted, vec!["temp-old".to_owned()]);
            assert!(workbench.alive.contains("temp-active"));
            assert!(!workbench.alive.contains("temp-old"));
            assert!(!workbench.alive.contains("real-old"));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn shutdown_marks_stopped_so_closed_is_not_abnormal(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.alive.insert("temp-run".into());
            workbench.running.insert("temp-run".into(), true);
            workbench.pending_sessions.insert(
                "temp-run".into(),
                omp_core::catalog::SessionMeta {
                    id: "temp-run".into(),
                    ..Default::default()
                },
            );
            workbench.run_state.transition(
                "temp-run",
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            );
            workbench.shutdown_session("temp-run");
            assert!(!workbench.alive.contains("temp-run"));
            assert!(!workbench.pending_sessions.contains_key("temp-run"));
            assert!(!workbench.running.get("temp-run").copied().unwrap_or(false));
            // 主动停止后再来的 Closed 不能把会话判成 Crashed（红点）。
            assert!(!workbench.run_state.transition(
                "temp-run",
                omp_core::session_run_state::RunPhase::Crashed,
                omp_core::session_run_state::INTERRUPTED_REASON,
                0,
                now_unix_ms(),
            ));
            assert!(!workbench.is_abnormal_session("temp-run"));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn shutdown_of_untracked_session_does_not_create_stopped_record(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.shutdown_session("never-run");
            assert!(!workbench.run_state.is_unfinished("never-run"));
            assert!(
                workbench.run_state.transition(
                    "never-run",
                    omp_core::session_run_state::RunPhase::Running,
                    "",
                    0,
                    now_unix_ms(),
                ),
                "无运行记录的会话不应被写成永久 Stopped"
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn apply_run_state_resolves_temp_tab_alias(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench
                .session_id_aliases
                .insert("temp-run".into(), "real-run".into());
            workbench.run_state.transition(
                "real-run",
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            );
            workbench.apply_run_state("temp-run", true, None);
            assert!(
                !workbench.run_state.is_unfinished("temp-run"),
                "临时 tab id 不得在 run_state 里新建孤儿记录"
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn cross_session_created_replaces_temp_entry_in_sessions(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.sessions.push(SessionMeta {
                id: "cross-1".into(),
                ..Default::default()
            });
            workbench.apply_session_created(
                "cross-1",
                &SessionMeta {
                    id: "real-1".into(),
                    ..Default::default()
                },
                cx,
            );
            let ids: Vec<&str> = workbench
                .sessions
                .iter()
                .map(|session| session.id.as_str())
                .collect();
            assert!(ids.contains(&"real-1"));
            assert!(!ids.contains(&"cross-1"), "临时跨项目条目应在真实会话到达后移除");
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn approval_reminder_expires_at_one_hour_but_approval_remains(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_approval(workbench, "approval", 10_000);
            assert!(workbench.is_awaiting_input("approval", 10_000 + 60 * 60_000 - 1));
            assert!(!workbench.is_awaiting_input("approval", 10_000 + 60 * 60_000));
            assert_eq!(workbench.approvals.len(), 1);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn approval_reminder_ignores_busy_and_follows_id_aliases(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.sessions.push(SessionMeta {
                id: "real-approval".into(),
                ..Default::default()
            });
            add_approval(workbench, "real-approval", 100);
            workbench
                .transcripts
                .insert("real-approval".into(), Transcript { busy: true, ..Default::default() });
            workbench.session_id_aliases.insert("temp-approval".into(), "real-approval".into());
            assert!(workbench.is_session_busy("real-approval"));
            assert!(workbench.is_awaiting_input("temp-approval", 101));
            workbench.respond_approval(
                "real-approval".into(),
                "request-real-approval".into(),
                serde_json::json!({}),
            );
            assert!(!workbench.is_awaiting_input("temp-approval", 101));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn plan_reminder_uses_anchor_and_reappears_for_new_plan(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_pending_plan(workbench, "plan", "anchor-1");
            let plan = omp_core::plan_detect::pending_plan(
                &workbench.transcripts["plan"].messages,
                false,
            )
            .unwrap();
            assert_eq!(plan.anchor_id, "anchor-1");
            assert!(workbench.is_awaiting_input("plan", 0));
            workbench.mark_current_plan_viewed("plan");
            assert!(!workbench.is_awaiting_input("plan", 0));
            add_pending_plan(workbench, "plan", "anchor-2");
            assert!(workbench.is_awaiting_input("plan", 0));
            workbench.transcripts.get_mut("plan").unwrap().busy = true;
            assert!(!workbench.is_awaiting_input("plan", 0));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn confirmation_request_counts_as_awaiting_input_until_viewed(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_confirmation_request(workbench, "confirm", "anchor-confirm");
            assert!(workbench.is_awaiting_input("confirm", 0));
            workbench.mark_current_plan_viewed("confirm");
            assert!(!workbench.is_awaiting_input("confirm", 0));
            add_confirmation_request(workbench, "confirm-busy", "anchor-busy");
            workbench.transcripts.get_mut("confirm-busy").unwrap().busy = true;
            assert!(!workbench.is_awaiting_input("confirm-busy", 0));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn plan_viewed_state_migrates_with_session_id(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            add_pending_plan(workbench, "temp-plan", "anchor-1");
            workbench.mark_current_plan_viewed("temp-plan");
            workbench.apply_session_created(
                "temp-plan",
                &SessionMeta {
                    id: "real-plan".into(),
                    cwd: "F:/plan".into(),
                    ..Default::default()
                },
                cx,
            );
            assert!(!workbench.is_awaiting_input("real-plan", 0));
            assert!(!workbench.is_awaiting_input("temp-plan", 0));
            assert!(workbench.viewed_plans.contains_key("real-plan"));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn opening_session_marks_current_plan_viewed(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.sessions.push(SessionMeta {
                id: "open-plan".into(),
                cwd: "F:/plan".into(),
                ..Default::default()
            });
            add_pending_plan(workbench, "open-plan", "anchor-open");
            workbench.open_session_by_id("open-plan", cx);
            assert!(workbench.viewed_plans["open-plan"].contains("anchor-open"));
            assert!(!workbench.is_awaiting_input("open-plan", 0));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn cross_session_started_and_plan_notice_deduplicate(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<(String, String, String, String)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::CrossSessionAwaitingUi {
                    tab_id,
                    request_id,
                    method,
                    message,
                    ..
                } = event
                {
                    captured.borrow_mut().push((
                        tab_id.clone(),
                        request_id.clone(),
                        method.clone(),
                        message.clone(),
                    ));
                }
            })
        });
        entity.update(cx, |workbench, _| {
            add_pending_plan(workbench, "cross-plan", "anchor-cross");
            workbench.apply_cross_session_started(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-plan".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: String::new(),
                    method: String::new(),
                },
            );
            assert!(workbench.cross_sessions.contains("cross-plan"));
            add_pending_plan(workbench, "normal-plan", "anchor-normal");
        });
        entity.update(cx, |workbench, cx| {
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1);
        assert_eq!(events.borrow()[0].0, "cross-plan");
        assert_eq!(events.borrow()[0].2, "plan");
        assert!(events.borrow()[0].3.contains("待确认计划"));
        assert!(!events.borrow().iter().any(|event| event.0 == "normal-plan"));

        entity.update(cx, |workbench, cx| {
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1, "同一计划不能重复提醒");
        entity.update(cx, |workbench, cx| {
            workbench.mark_current_plan_viewed("cross-plan");
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1, "已查看计划不能再次提醒");

        entity.update(cx, |workbench, cx| {
            add_pending_plan(workbench, "cross-plan", "anchor-cross-2");
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 2, "新计划必须重新提醒");
        assert_eq!(events.borrow()[1].1, "anchor-cross-2");
    }

    #[my_gpui_kit::test]
    pub(crate) fn opening_unknown_cross_session_never_spawns(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.open_cross_session("cross-unknown", cx);
            assert!(!workbench.sessions.iter().any(|session| session.id == "cross-unknown"));
            assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-unknown"));
            assert!(last_toast(cx).is_some());
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn cross_session_awaiting_toast_deduplicates_by_request_edge(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<(String, String, String, String)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::CrossSessionAwaitingUi {
                    tab_id,
                    request_id,
                    method,
                    message,
                    ..
                } = event
                {
                    captured.borrow_mut().push((
                        tab_id.clone(),
                        request_id.clone(),
                        method.clone(),
                        message.clone(),
                    ));
                }
            })
        });
        entity.update(cx, |workbench, cx| {
            add_approval(workbench, "cross-1", 0);
            let event = omp_core::cross_session::CrossSessionEvent {
                tab_id: "cross-1".into(),
                cwd: "F:/other".into(),
                title: "其他项目".into(),
                request_id: "request-1".into(),
                method: "ask".into(),
            };
            workbench.apply_cross_session_awaiting(event.clone(), cx);
            workbench.apply_cross_session_awaiting(event.clone(), cx);
        });
        assert_eq!(events.borrow().len(), 1);
        entity.update(cx, |workbench, cx| {
            workbench.apply_cross_session_awaiting(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-1".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: "request-2".into(),
                    method: "ask".into(),
                },
                cx,
            );
        });
        assert_eq!(events.borrow().len(), 2, "不同 request id 必须产生新通知");
        entity.update(cx, |workbench, cx| {
            workbench.apply_cross_session_awaiting(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-1".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: "request-1".into(),
                    method: "ask".into(),
                },
                cx,
            );
        });
        assert_eq!(events.borrow().len(), 2, "重复请求边沿不能再次通知");
    }

    pub(crate) fn stats_test_session(workbench: &mut Workbench, busy: bool) {
        let session = SessionMeta {
            id: "stats-session".into(),
            title: "统计".into(),
            cwd: "F:/demo".into(),
            owned: true,
            ..Default::default()
        };
        workbench.sessions.push(session.clone());
        workbench
            .transcripts
            .insert(session.id.clone(), Transcript { busy, ..Default::default() });
        workbench.active_id = Some(session.id);
    }

    #[my_gpui_kit::test]
    pub(crate) fn auto_compaction_toggle_is_optimistic_and_rolls_back_on_failure(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            workbench.auto_compaction = false;
            workbench.set_auto_compaction(true, cx);
            assert!(workbench.auto_compaction, "乐观更新");
            assert_eq!(workbench.auto_compaction_pending, Some((1, false)));
            // 连点两次：旧请求的失败回执不能碰新请求的回滚槽。
            workbench.set_auto_compaction(false, cx);
            workbench.apply_stats_rpc_result("auto-compaction:1", &Err("engine 不支持".into()), cx);
            assert!(!workbench.auto_compaction, "旧请求失败不回滚");
            assert_eq!(workbench.auto_compaction_pending, Some((2, true)));
            assert!(last_toast(cx).is_none());
            workbench.apply_stats_rpc_result("auto-compaction:2", &Err("engine 不支持".into()), cx);
            assert!(workbench.auto_compaction, "最新请求失败回滚");
            assert!(workbench.auto_compaction_pending.is_none());
            assert_eq!(
                last_toast(cx),
                Some((
                    "动作失败：engine 不支持".into(),
                    my_gpui_kit::services::FeedbackKind::Error
                ))
            );
            workbench.set_auto_compaction(true, cx);
            workbench.apply_stats_rpc_result("auto-compaction:3", &Ok(serde_json::json!({})), cx);
            assert!(workbench.auto_compaction, "成功保持新值");
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn leave_plan_mode_restores_previous_or_edit_mode(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.status.omp_version = "omp/19.9.0".into();
            assert!(workbench.engine_plan_supported());
            workbench.active_id = Some("plan-session".into());
            workbench.mode = "规划".into();
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            workbench
                .plan_prev_modes
                .insert("plan-session".into(), "confirm".into());
            // 自动进入规划后审批：恢复原档位并清掉记录。
            assert!(workbench.leave_plan_mode("plan-session", true));
            assert_eq!(workbench.mode, "确认");
            assert_eq!(
                workbench.session_modes.get("plan-session").map(String::as_str),
                Some("confirm")
            );
            assert!(workbench.plan_prev_modes.is_empty());
            // 手动停在规划档且无记录：审批后回到编辑档。
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            assert!(workbench.leave_plan_mode("plan-session", false));
            assert_eq!(workbench.mode, "编辑");
            // 非规划档且无记录：无操作。
            assert!(!workbench.leave_plan_mode("plan-session", false));
            // 旧引擎版本：不支持引擎 plan mode，规划档退回提示词前缀。
            workbench.status.omp_version = "omp/19.8.2".into();
            assert!(!workbench.engine_plan_supported());
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn mode_label_normalizes_stored_labels_and_codes(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.active_id = Some("mode-session".into());
            for (stored, expected) in [("规划", "规划"), ("plan", "规划"), ("完全", "完全"), ("full", "完全")] {
                workbench
                    .session_modes
                    .insert("mode-session".into(), stored.into());
                assert_eq!(workbench.mode_label(), expected, "stored={stored}");
            }
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn leave_plan_mode_accepts_label_previous_mode(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.active_id = Some("plan-session".into());
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            workbench
                .plan_prev_modes
                .insert("plan-session".into(), "确认".into());
            assert!(workbench.leave_plan_mode("plan-session", false));
            assert_eq!(workbench.mode, "确认");
            assert_eq!(
                workbench.session_modes.get("plan-session").map(String::as_str),
                Some("confirm")
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn clear_context_goes_through_parent_confirm_and_reports_failure(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, true);
            assert!(
                !workbench.clear_context_supported(),
                "omp 版本未知（< 19.4.1）不开放清空上下文"
            );
            workbench.status.omp_version = "omp/19.8.0".into();
            workbench.request_clear_context(cx);
            assert!(!workbench.clear_context_confirm, "运行中不弹确认");
            workbench.transcripts.get_mut("stats-session").unwrap().busy = false;
            workbench.request_clear_context(cx);
            assert!(workbench.clear_context_confirm, "先交父级确认");
            workbench.cancel_clear_context(cx);
            assert!(!workbench.clear_context_confirm);
            workbench.request_clear_context(cx);
            workbench.confirm_clear_context(cx);
            assert!(!workbench.clear_context_confirm && workbench.clear_context_busy);
            workbench.apply_stats_rpc_result("clear-context", &Err("不支持".into()), cx);
            assert!(!workbench.clear_context_busy, "失败也清 busy");
            assert_eq!(
                last_toast(cx),
                Some((
                    "动作失败：不支持".into(),
                    my_gpui_kit::services::FeedbackKind::Error
                ))
            );
            workbench.apply_stats_rpc_result(
                "session-stats",
                &Ok(serde_json::json!({ "toolCalls": 3 })),
                cx,
            );
            assert_eq!(workbench.session_stats.as_ref().map(|stats| stats.tool_calls), Some(3));
            assert_eq!((ledger_interval_ms(true), ledger_interval_ms(false)), (1_000, 30_000));
            assert_eq!(STATS_DEBOUNCE_MS, 400);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn sidebar_project_stats_opens_for_non_active_project(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.open_stats_for(Some("F:/other".into()), cx);
            assert!(workbench.stats_open);
            assert_eq!(workbench.stats_project.as_deref(), Some("F:/other"));
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-stats-dialog").is_some());
            assert!(window.try_find("session-stats-project").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn topbar_stats_follows_active_project_and_resets_on_switch(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            // 侧栏看过项目 X 之后，顶栏入口（None）必须回到当前会话所在项目。
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.close_stats(cx);
            assert_eq!(workbench.stats_project, None, "关闭统计复位项目");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.open_stats_for(None, cx);
            assert!(workbench.stats_open);
            assert_eq!(workbench.stats_project, None, "顶栏入口不复用侧栏项目");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.show_welcome(Some("F:/demo".into()), cx);
            assert_eq!(workbench.stats_project, None, "切换项目复位");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            let session = workbench.sessions[0].clone();
            workbench.open_session(&session, cx);
            assert_eq!(workbench.stats_project, None, "切换会话复位");
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn turn_finished_and_busy_start_reschedule_stats_and_ledger(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            let (stats_epoch, ledger_epoch) = (workbench.stats_epoch, workbench.ledger_epoch);
            workbench.turn_finished("other-session", cx);
            assert_eq!(workbench.stats_epoch, stats_epoch, "非活动会话结束不刷新");
            workbench.turn_finished("stats-session", cx);
            assert_eq!(workbench.stats_epoch, stats_epoch + 1, "回合结束 400ms 防抖刷新");
            let busy = Transcript {
                busy: true,
                ..Default::default()
            };
            workbench.sync_active_transcript("stats-session", &busy, cx);
            assert_eq!(workbench.ledger_epoch, ledger_epoch + 1, "回合开始切 3s 快档");
            assert_eq!(workbench.stats_epoch, stats_epoch + 1, "忙时由快档定时器负责");
            workbench.transcripts.insert("stats-session".into(), busy.clone());
            workbench.sync_active_transcript("stats-session", &busy, cx);
            assert_eq!(workbench.ledger_epoch, ledger_epoch + 1, "持续忙不重复换挡");
        });
    }

    pub(crate) fn add_ask_approval(
        entity: &my_gpui_kit::Entity<Workbench>,
        cx: &mut my_gpui_kit::TestAppContext,
        request_id: &str,
    ) {
        entity.update(cx, |workbench, _| {
            let request = serde_json::json!({
                "id": request_id,
                "method": "ask",
                "questions": [{"id": "q", "question": "方向？", "options": ["左", "右"], "recommended": 1}]
            });
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request: request.clone(),
                received_at_ms: 0,
            });
            workbench.sync_ask_timeout(request_id, &request);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn welcome_send_without_agent_keeps_the_composer_draft(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.pending_draft = Some("你好".into());
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("welcome-composer").is_some());
        })
        .unwrap();
        entity.update(cx, |workbench, cx| workbench.send(cx));
        // 应用里由侧栏 1s tick 驱动 drain_updates；测试轮询排空直到失败回执到达。
        for _ in 0..50 {
            cx.run_until_parked();
            let restored = entity.update(cx, |workbench, cx| {
                workbench.tick(cx);
                workbench.pending_draft.is_some()
            });
            if restored {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-composer").is_none());
            assert!(window.try_find("session-composer").is_some());
        })
        .unwrap();
        let (active, input, welcome_draft, saved_draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            let input = workbench.composer.as_ref().unwrap();
            (
                workbench.active_id.clone(),
                input.read(cx).value().to_string(),
                workbench.drafts.get("welcome:F:/demo").cloned(),
                workbench.saved_drafts.project("F:/demo").text,
            )
        });
        assert!(active.is_some());
        assert_eq!(input, "你好");
        assert_eq!(welcome_draft, None, "已发出的欢迎页输入不能留在内存草稿");
        assert!(saved_draft.is_empty(), "已发出的欢迎页输入不能留在落盘草稿");
    }

    #[my_gpui_kit::test]
    pub(crate) fn welcome_draft_is_scoped_per_project(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_cwd = Some("F:/a".into());
            workbench.pending_draft = Some("项目A草稿".into());
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        entity.update(cx, |workbench, cx| {
            workbench.select_project("F:/b".into(), cx);
            assert_eq!(
                workbench.drafts.get("welcome:F:/a").map(String::as_str),
                Some("项目A草稿"),
                "切走前保存 A 的未发送草稿"
            );
            assert_eq!(
                workbench.drafts.get("welcome:F:/b").map(String::as_str),
                Some(""),
                "另一项目不继承 A 的草稿"
            );
            assert!(workbench.saved_drafts.project("F:/b").text.is_empty());
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        entity.update(cx, |workbench, cx| {
            workbench.select_project("F:/a".into(), cx);
            assert_eq!(
                workbench.drafts.get("welcome:F:/a").map(String::as_str),
                Some("项目A草稿"),
                "回到 A 仍能看到未发送的草稿"
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn incompatible_prewarm_is_discarded_and_late_session_ignored(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-stale".into(),
                cwd: "F:/other".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: None,
            });
            workbench.alive.insert("real-prewarm-stale".into());
        });
        entity.update(cx, |workbench, cx| workbench.submit_text("预热消息", cx));
        entity.update(cx, |workbench, cx| {
            assert!(workbench.prewarm.is_none());
            assert!(workbench.discarded_prewarms.contains("gpui-new-warm-stale"));
            let late = SessionMeta {
                id: "real-prewarm-stale".into(),
                title: "新会话".into(),
                cwd: "F:/other".into(),
                ..Default::default()
            };
            assert!(
                !workbench.apply_session_created_update(
                    "gpui-new-warm-stale".into(),
                    late,
                    cx
                )
            );
            assert!(!workbench.alive.contains("real-prewarm-stale"));
            assert!(!workbench
                .sessions
                .iter()
                .any(|session| session.id == "real-prewarm-stale"));
            assert!(!workbench.pending_sessions.contains_key("real-prewarm-stale"));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn session_created_keeps_catalog_model_menu(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.catalog_models = vec![omp_core::model_catalog::ModelInfo {
                id: "auto/deepseek-v4.1-flash".into(),
                provider: "magpie".into(),
                name: "DeepSeek".into(),
                selector: "magpie/auto/deepseek-v4.1-flash".into(),
                kind: "chat".into(),
                context_window: 0,
                max_tokens: 0,
                reasoning: false,
                input: Vec::new(),
                thinking: None,
                extra: Default::default(),
            }];
            workbench.active_id = Some("gpui-new-model".into());
            workbench
                .model_options
                .insert("gpui-new-model".into(), vec![("magpie".into(), "auto/deepseek-v4.1-flash".into())]);
            workbench.apply_session_created(
                "gpui-new-model",
                &SessionMeta {
                    id: "real-model".into(),
                    title: "新会话".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(
                workbench.models,
                vec![(
                    "DeepSeek".to_string(),
                    "magpie/auto/deepseek-v4.1-flash".to_string()
                )]
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn session_created_without_catalog_uses_provider_selector(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.catalog_models.clear();
            workbench.active_id = Some("gpui-new-model".into());
            workbench
                .model_options
                .insert("gpui-new-model".into(), vec![("magpie".into(), "auto/deepseek-v4.1-flash".into())]);
            workbench.apply_session_created(
                "gpui-new-model",
                &SessionMeta {
                    id: "real-model".into(),
                    title: "新会话".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(
                workbench.models,
                vec![(
                    "magpie/auto/deepseek-v4.1-flash".to_string(),
                    "magpie/auto/deepseek-v4.1-flash".to_string()
                )]
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn prewarm_session_is_adopted_without_reopening(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-test".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: None,
            });
        });
        entity.update(cx, |workbench, cx| workbench.submit_text("预热消息", cx));
        let (active, prewarm, draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            (
                workbench.active_id.clone(),
                workbench.prewarm.is_some(),
                workbench.drafts.get("gpui-new-warm-test").cloned(),
            )
        });
        assert_eq!(active.as_deref(), Some("gpui-new-warm-test"));
        assert!(!prewarm, "复用预热会话后不应保留旧预热记录");
        assert!(
            draft.as_deref().is_none_or(str::is_empty),
            "已发出的消息不应留在草稿里：{draft:?}"
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn prewarm_survives_live_limit_and_shutdown_discards_it(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-live".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: Some(SessionMeta {
                    id: "real-warm-live".into(),
                    title: "新会话".into(),
                    cwd: "F:/demo".into(),
                    ..Default::default()
                }),
            });
            workbench.alive.insert("gpui-new-warm-live".into());
            let evicted = crate::live_sessions::enforce_live_limit(workbench, 0, true);
            assert!(
                evicted.is_empty(),
                "预热会话不应被存活上限驱逐：{evicted:?}"
            );
            assert!(workbench.prewarm.is_some());
            assert!(workbench.alive.contains("gpui-new-warm-live"));
            workbench.shutdown_session("gpui-new-warm-live");
            assert!(
                workbench.prewarm.is_none(),
                "关掉预热进程后 prewarm 状态必须清掉"
            );
            assert!(workbench.discarded_prewarms.contains("gpui-new-warm-live"));
            assert!(workbench.discarded_prewarms.contains("real-warm-live"));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn ask_timeout_window_preserves_countdown_and_draft_across_frames(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-render");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-status").is_some());
            assert!(window.try_find("ask-custom-control-0").is_some());
        })
        .unwrap();
        let before = cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-render")
                .unwrap()
                .remaining()
        });
        assert_eq!(before, Duration::from_secs(60));
        entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        assert_eq!(
            cx.update(|cx| {
                entity
                    .read(cx)
                    .ask_timeouts
                    .get("ask-render")
                    .unwrap()
                    .remaining()
            }),
            Duration::from_secs(59)
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-stop-ask-render").is_some());
            window.click("ask-timeout-stop-ask-render", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-stop-ask-render").is_none());
            assert!(window.try_find("ask-timeout-status").is_some());
        })
        .unwrap();
    }

    pub(crate) fn add_dialog_request(
        entity: &my_gpui_kit::Entity<Workbench>,
        cx: &mut my_gpui_kit::TestAppContext,
        request: serde_json::Value,
    ) {
        entity.update(cx, |workbench, _| {
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request,
                received_at_ms: 0,
            });
        });
    }

    pub(crate) fn render_active_window(
        cx: &mut my_gpui_kit::TestAppContext,
        window: AnyWindowHandle,
        first: bool,
    ) {
        cx.update_window(window, |_, window, cx| {
            if first {
                window.activate_window();
            }
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn sent_prompt_leaves_no_draft_after_switch_round_trip(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let session = |id: &str| SessionMeta {
            id: id.into(),
            title: id.into(),
            cwd: "F:/demo".into(),
            ..Default::default()
        };
        entity.update(cx, |workbench, _| {
            workbench.sessions = vec![session("s1"), session("s2")];
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s1"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let input = entity.read(cx).composer.clone().unwrap();
            input.update(cx, |state, cx| {
                state.set_value("第一条", window, cx);
                state.focus_handle(cx).focus(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window, "enter");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s2"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s1"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        let (value, draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            (
                workbench.composer.as_ref().unwrap().read(cx).value().to_string(),
                workbench.drafts.get("s1").cloned(),
            )
        });
        assert_eq!(draft.as_deref(), Some(""), "已发出的内容不能留在草稿表");
        assert_eq!(value, "", "切回会话后输入框应为空");
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_select_respects_initial_index_and_keyboard_cursor(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "sel-init",
            "method": "select",
            "selectionMarker": "checkbox",
            "message": "选哪些？",
            "options": ["A", "B", "C"],
            "initialIndex": 1
        });
        add_dialog_request(&entity, cx, request.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.run_until_parked();
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        let key = select_question_key(&request, &parse_select_options(&request));
        let cursor = cx.update(|cx| entity.read(cx).dialog_cursor.get(&(key, 0)).copied());
        assert_eq!(cursor, Some(2), "首帧应落在 initialIndex=1，下移后到 2");
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_ask_multi_shows_hint(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "ask-hint",
                "method": "ask",
                "questions": [{"id": "q", "question": "方向？", "multi": true, "options": ["左", "右"]}]
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("ask-multi-hint").is_some(), "多选 ask 应显示多选提示");
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_ask_multi_arrow_moves_and_selects(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "ask-arrow",
            "method": "ask",
            "questions": [{
                "id": "q",
                "question": "方向？",
                "multi": true,
                "options": ["左", "右"]
            }]
        });
        add_dialog_request(&entity, cx, request.clone());
        entity.update(cx, |workbench, _| {
            workbench.sync_ask_timeout("ask-arrow", &request);
        });
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                entity
                    .read(cx)
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied()
                    .unwrap_or(0),
                0,
                "初始高亮应在第一项"
            );
        });
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            let selected = workbench
                .ask_drafts
                .get("ask-arrow")
                .unwrap()[0]
                .0
                .borrow()
                .clone();
            assert_eq!(selected, vec!["右".to_string()], "多选下移即选中");
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(1),
                "多选下移后游标应在第二项"
            );
        });
        // 逐帧断言：上移回第一项并同步选中，空格保持当前项不越界。
        cx.simulate_keystrokes(window, "up");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(0),
                "上移应回到第一项"
            );
            assert_eq!(
                workbench.ask_drafts.get("ask-arrow").unwrap()[0]
                    .0
                    .borrow()
                    .clone(),
                vec!["左".to_string()],
                "移动即选中同一项"
            );
        });
        cx.simulate_keystrokes(window, "space");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(0),
                "空格不应移动游标"
            );
            assert_eq!(
                workbench.ask_drafts.get("ask-arrow").unwrap()[0]
                    .0
                    .borrow()
                    .clone(),
                vec!["左".to_string()],
                "空格确认当前高亮项"
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_form_required_hint_does_not_block_submit(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-required",
                "method": "form",
                "html": "<form><input name='goal' required><input name='note'></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            assert!(window.try_find("form-incomplete-hint-form-required").is_some());
            window.click("dialog-confirm-approval-form-required", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "必填提示不应阻止提交"
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_form_paginates_and_renders_media(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-paged",
                "method": "form",
                "html": "<form><img src='https://a/b.png' alt='图'><svg viewBox='0 0 1 1'><circle r='1'/></svg>\
                    <input name='a'><input name='b'><input name='c'><input name='d'><input name='e'></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            assert!(window.try_find("form-media-0").is_some());
            assert!(window.try_find("form-media-1").is_some());
            assert!(window.try_find("form-pager-form-paged").is_some());
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| entity.read(cx).approvals.is_empty()));
    }

    #[my_gpui_kit::test]
    pub(crate) fn task_hud_chips_gate_on_content_and_turn(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let todo_message = |id: &str, status: &str| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "assistant".into(),
            tool_name: Some("TodoWrite".into()),
            tool_status: Some("success".into()),
            tool_args: Some(serde_json::json!({"todos":[{"content":"写测试","status": status}]})),
            ..Default::default()
        };
        let user_message = |id: &str| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "user".into(),
            text: "补充信息".into(),
            ..Default::default()
        };
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-session".into());
            wb.running.insert("hud-session".into(), false);
            wb.transcripts.insert(
                "hud-session".into(),
                Transcript {
                    messages: vec![todo_message("t1", "pending")],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some());
            assert!(window.try_find("task-hud-chip-terminal").is_none());
            assert!(window.try_find("task-hud-chip-agents").is_none());
        })
        .unwrap();
        // 未完成任务遇到补充信息的 user 消息：待办保留。
        entity.update(cx, |wb, _| {
            wb.transcripts
                .get_mut("hud-session")
                .unwrap()
                .messages
                .push(user_message("u1"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some(), "未完成待办应保留");
        })
        .unwrap();
        // 上一轮全完成后再来下一轮 user 消息：清空。
        entity.update(cx, |wb, _| {
            let messages = &mut wb.transcripts.get_mut("hud-session").unwrap().messages;
            messages[0] = todo_message("t1", "completed");
            messages.push(user_message("u2"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_none(), "完成后下一轮应清空");
        })
        .unwrap();
        // 当前轮重新写 todo：重新出现。
        entity.update(cx, |wb, _| {
            wb.transcripts
                .get_mut("hud-session")
                .unwrap()
                .messages
                .push(todo_message("t2", "pending"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some(), "当前轮新待办应重新出现");
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn task_hud_clears_todos_on_auto_clear_frame(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-clear".into());
            wb.running.insert("hud-clear".into(), false);
            wb.transcripts.insert(
                "hud-clear".into(),
                Transcript {
                    messages: vec![omp_core::session_transcript::TranscriptMessage {
                        id: "t1".into(),
                        role: "assistant".into(),
                        tool_name: Some("TodoWrite".into()),
                        tool_status: Some("success".into()),
                        tool_args: Some(serde_json::json!({
                            "todos": [{"content": "写测试", "status": "in_progress"}]
                        })),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some());
        })
        .unwrap();
        entity.update(cx, |wb, cx| {
            // todo_auto_clear 由转录层处理：置权威空状态后面板清空（不再走 Frame 转发）。
            wb.transcripts
                .get_mut("hud-clear")
                .expect("transcript")
                .apply_frame(&serde_json::json!({"type": "todo_auto_clear"}));
            cx.notify();
        });
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("task-hud-chip-proc").is_none(),
                "todo_auto_clear 帧应清空待办"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn task_hud_requests_subagents_only_after_session_alive(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-wait".into());
            wb.running.insert("hud-wait".into(), false);
        });
        render_active_window(cx, window, true);
        // 进程尚未注册：不发 get_subagents，也就不会出现「没有运行中的会话」错误。
        for _ in 0..5 {
            entity.update(cx, |wb, cx| {
                wb.tick(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-error").is_none());
        })
        .unwrap();
        // 会话就绪后应发出一次请求；测试环境没有真实进程，回执错误恰好证明请求已发出。
        entity.update(cx, |wb, cx| {
            wb.alive.insert("hud-wait".into());
            cx.notify();
        });
        let mut requested = false;
        for _ in 0..50 {
            cx.run_until_parked();
            entity.update(cx, |wb, cx| {
                wb.tick(cx);
            });
            render_active_window(cx, window, false);
            requested = cx
                .update_window(window, |_, window, _| {
                    window.try_find("task-hud-error").is_some()
                })
                .unwrap();
            if requested {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(requested, "会话就绪后应发出 get_subagents 请求");
    }

    #[my_gpui_kit::test]
    pub(crate) fn task_hud_syncs_todos_and_subagents_across_concurrent_sessions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let todo = |id: &str, phases: serde_json::Value| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "assistant".into(),
            tool_name: Some("todo".into()),
            tool_status: Some("success".into()),
            todo_phases: Some(phases),
            ..Default::default()
        };
        let tasks = |items: &[(&str, &str)]| {
            serde_json::json!([{
                "name": "Core",
                "tasks": items
                    .iter()
                    .map(|(content, status)| serde_json::json!({"content": content, "status": status}))
                    .collect::<Vec<_>>()
            }])
        };
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s1".into());
            wb.transcripts.insert(
                "s1".into(),
                Transcript {
                    messages: vec![todo("t1", tasks(&[("a", "in_progress"), ("b", "pending")]))],
                    ..Default::default()
                },
            );
            wb.transcripts.insert(
                "s2".into(),
                Transcript {
                    messages: vec![todo(
                        "t2",
                        tasks(&[
                            ("x", "completed"),
                            ("y", "pending"),
                            ("z", "pending"),
                            ("w", "pending"),
                        ]),
                    )],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-1").is_some());
            assert!(window.try_find("task-hud-todo-2").is_none(), "活动会话只显示自己的待办");
        })
        .unwrap();

        // 执行中 todo 进度变化（新增条目）应随 transcript 更新实时刷新。
        entity.update(cx, |wb, cx| {
            wb.transcripts.get_mut("s1").unwrap().messages.push(todo(
                "t1b",
                tasks(&[("a", "completed"), ("b", "in_progress"), ("c", "pending")]),
            ));
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("task-hud-todo-2").is_some(),
                "执行中更新的待办应实时出现在面板"
            );
        })
        .unwrap();

        // 并发会话各自推送子智能体帧：两边的状态都要保留，不能只记活动会话。
        entity.update(cx, |_, cx| {
            cx.emit(UiEvent::Frame {
                task_id: "s1".into(),
                frame: serde_json::json!({"type":"subagent_lifecycle","payload":{"id":"a1","agent":"scout","status":"started"}}),
            });
            cx.emit(UiEvent::Frame {
                task_id: "s2".into(),
                frame: serde_json::json!({"type":"subagent_lifecycle","payload":{"id":"b1","agent":"reviewer","status":"started"}}),
            });
        });
        cx.run_until_parked();
        let agent_counts = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update(|cx| {
                let wb = entity.read(cx);
                let hud = wb.task_hud.as_ref().expect("task hud").read(cx);
                (hud.agents_for("s1").len(), hud.agents_for("s2").len())
            })
        };
        assert_eq!(agent_counts(cx), (1, 1), "并发会话的子智能体状态都应保留");

        // 切到 s2：显示 s2 的 4 条待办；再切回 s1：子智能体条目不能丢。
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s2".into());
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-3").is_some(), "切到 s2 应显示其待办");
        })
        .unwrap();
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s1".into());
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-2").is_some());
            assert!(window.try_find("task-hud-todo-3").is_none());
        })
        .unwrap();
        assert_eq!(agent_counts(cx), (1, 1), "切回会话后子智能体条目应保留");
    }


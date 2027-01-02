use super::*;
use super::tests_a::*;
use my_gpui_kit::test::TestWindowExt as _;
use my_gpui_kit::AnyWindowHandle;

    #[my_gpui_kit::test]
    pub(crate) fn dialog_select_multi_space_picks_and_done_submits(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "sel-multi",
            "method": "select",
            "selectionMarker": "checkbox",
            "message": "选哪些？",
            "options": ["A", "B", {"label": "Done selecting", "value": "__done__"}],
            "initialIndex": 1
        });
        add_dialog_request(&entity, cx, request.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.simulate_keystrokes(window, "space");
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "多选 space 应提交当前高亮项"
        );
        let mut next = request.clone();
        next["id"] = serde_json::json!("sel-multi-2");
        next["checkedIndices"] = serde_json::json!([1]);
        add_dialog_request(&entity, cx, next);
        render_active_window(cx, window, false);
        let key = select_question_key(&request, &parse_select_options(&request));
        assert_eq!(
            cx.update(|cx| entity.read(cx).dialog_cursor.get(&(key, 0)).copied()),
            Some(1),
            "同题续帧应保留高亮游标"
        );
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-sel-multi-2", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "确认应收卷提交"
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_approval_mcp_chip_renders_for_origin_line(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "mcp-approval",
                "method": "select",
                "message": "Allow tool: mcp__srv__search\nOrigin: MCP server tool srv",
                "options": ["Allow", "Deny"]
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("approval-tool-chip").is_some());
            assert!(window.try_find("approval-mcp-chip").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_form_media_preview_opens_on_thumbnail_click(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-preview",
                "method": "form",
                "html": "<form><img src='https://a/b.png' alt='图'><input name='a' required></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("form-media-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("form-media-preview-form-preview").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn dialog_cursor_drops_previous_request_keys(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let old = serde_json::json!({
            "id": "old-sel",
            "method": "select",
            "message": "旧题",
            "options": ["A", "B"]
        });
        add_dialog_request(&entity, cx, old.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        let old_key = select_question_key(&old, &parse_select_options(&old));
        assert!(cx.update(|cx| entity.read(cx).dialog_cursor.contains_key(&(old_key.clone(), 0))));
        entity.update(cx, |workbench, _| workbench.approvals.clear());
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "new-sel",
                "method": "select",
                "message": "新题",
                "options": ["C", "D"]
            }),
        );
        render_active_window(cx, window, false);
        assert!(
            cx.update(|cx| entity
                .read(cx)
                .dialog_cursor
                .keys()
                .all(|(key, _)| key != &old_key)),
            "旧请求的游标键应被清理"
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn ask_timeout_window_keeps_recommendation_running_and_stops_on_edit(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-edit");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("ask-ask-edit-0-1", cx);
        })
        .unwrap();
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-edit")
                .unwrap()
                .stopped()
        }));
        entity.update(cx, |workbench, _| {
            let controls = workbench.ask_drafts.get_mut("ask-edit").unwrap();
            controls[0].0.borrow_mut().clear();
        });
        entity.update(cx, |workbench, _| workbench.stop_ask_timeout("ask-edit"));
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-edit")
                .unwrap()
                .stopped()
        }));
        for _ in 0..60 {
            entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        }
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-edit")
        }));
    }

    #[my_gpui_kit::test]
    pub(crate) fn ask_timeout_form_window_renders_and_stops_without_reentering(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let request = serde_json::json!({
                "id": "form-render",
                "method": "form",
                "html": "<form><fieldset><legend>方向？</legend><label><input type='radio' name='q' value='左'></label><label><input type='radio' name='q' value='右' checked> 右</label></fieldset></form>"
            });
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request: request.clone(),
                received_at_ms: 0,
            });
            workbench.sync_ask_timeout("form-render", &request);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-status").is_some());
            window.click("ask-timeout-stop-form-render", cx);
        })
        .unwrap();
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("form-render")
                .unwrap()
                .stopped()
        }));
    }

    #[my_gpui_kit::test]
    pub(crate) fn ask_timeout_window_submits_once_when_expired(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-due");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        for _ in 0..60 {
            entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        }
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-due")
        }));
        assert!(!cx.update(|cx| entity.read(cx).ask_timeouts.contains_key("ask-due")));
        entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-due")
        }));
    }

    #[test]
    pub(crate) fn restored_queue_orders_steering_before_follow_up() {
        let mut next_id = 7;
        let items = restored_queue_items(
            vec!["插队".into()],
            vec!["后续一".into(), "后续二".into()],
            &mut next_id,
        );
        assert_eq!(
            items.iter().map(|item| item.raw.as_str()).collect::<Vec<_>>(),
            ["插队", "后续一", "后续二"]
        );
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [7, 8, 9]
        );
        assert_eq!(next_id, 10);
        assert!(items.iter().all(|item| !item.lean));
    }

    #[test]
    pub(crate) fn cancelled_approval_is_withdrawn_and_next_one_becomes_active() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "approval-cancel-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        workbench.active_id = Some("s1".into());
        let approval = |task_id: &str, id: &str| crate::session_actor::PendingApproval {
            task_id: task_id.into(),
            request: serde_json::json!({"id": id, "method": "select", "options": ["a"]}),
            received_at_ms: 0,
        };
        workbench.approvals = vec![
            approval("s1", "r1"),
            approval("s1", "r2"),
            approval("s2", "r3"),
        ];
        workbench.forget_approval("s1", "r1");
        assert_eq!(workbench.approvals.len(), 2);
        assert_eq!(workbench.active_approval().unwrap().request["id"], "r2");
        workbench.forget_approval("s1", "r2");
        assert!(workbench.active_approval().is_none());
        assert_eq!(workbench.approvals.len(), 1);
        assert_eq!(workbench.approvals[0].request["id"], "r3");
    }

    #[test]
    pub(crate) fn catalog_refresh_keeps_new_session_until_it_is_on_disk_or_closed() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "catalog-refresh-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        let session = SessionMeta {
            id: "real-new-session".into(),
            title: "新会话".into(),
            cwd: "F:/demo".into(),
            owned: true,
            ..Default::default()
        };
        workbench
            .pending_sessions
            .insert(session.id.clone(), session.clone());

        assert!(workbench.merge_session_catalog(Vec::new()));
        assert_eq!(workbench.sessions, [session.clone()]);
        assert!(!workbench.merge_session_catalog(Vec::new()));

        let mut disk = vec![SessionMeta {
            id: "existing".into(),
            ..Default::default()
        }];
        assert!(workbench.merge_session_catalog(std::mem::take(&mut disk)));
        assert_eq!(
            workbench
                .sessions
                .iter()
                .map(|session| session.id.as_str())
                .collect::<Vec<_>>(),
            ["existing", "real-new-session"]
        );

        workbench.pending_sessions.remove("real-new-session");
        assert!(workbench.merge_session_catalog(Vec::new()));
        assert!(workbench.sessions.is_empty());
        assert!(!workbench.merge_session_catalog(Vec::new()));
    }

    #[test]
    pub(crate) fn release_idle_sessions_skips_busy_and_keep_alive() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "release-idle-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        let ids = ["idle", "busy", "kept", "active", "dead"];
        workbench.sessions = ids
            .iter()
            .map(|id| SessionMeta {
                id: (*id).into(),
                title: (*id).into(),
                ..Default::default()
            })
            .collect();
        workbench.alive = ["idle", "busy", "kept", "active"]
            .into_iter()
            .map(String::from)
            .collect();
        workbench.running.insert("busy".into(), true);
        workbench.keep_alive.insert("kept".into());
        workbench.active_id = Some("active".into());

        assert_eq!(workbench.release_idle_sessions(), 2);
        assert!(!workbench.alive.contains("idle"));
        assert!(!workbench.alive.contains("active"));
        assert!(workbench.alive.contains("busy"));
        assert!(workbench.alive.contains("kept"));
    }

    #[test]
    pub(crate) fn branch_modes_and_goal_cancellation_are_explicit() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "branch-mode-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        workbench.git.branches = vec![
            crate::project_ops::GitBranch {
                name: "main".into(),
                current: true,
            },
            crate::project_ops::GitBranch {
                name: "existing".into(),
                current: false,
            },
        ];
        workbench.select_branch("main".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Current
        );
        workbench.select_branch("existing".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Existing
        );
        workbench.select_new_branch("new".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::New
        );
        // 空仓库尚无本地分支，但当前分支名来自 git：不能误判成「新建分支」。
        workbench.git.branches.clear();
        workbench.git.current_branch = Some("main".into());
        workbench.selected_branch = Some("main".into());
        workbench.sync_selected_branch_mode();
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Current
        );
        workbench.draft_goal = Some("old".into());
        workbench.goal_token_budget = Some(300_000);
        workbench.active_cwd = Some("F:/demo".into());
        workbench.begin_goal_edit();
        workbench.draft_goal = Some("changed".into());
        workbench.goal_token_budget = Some(800_000);
        workbench.cancel_goal_edit();
        assert_eq!(workbench.draft_goal.as_deref(), Some("old"));
        assert_eq!(workbench.goal_token_budget, Some(300_000));
        workbench.begin_goal_edit();
        workbench.commit_goal(Some("new".into()), Some(0));
        assert_eq!(workbench.draft_goal.as_deref(), Some("new"));
        assert_eq!(workbench.goal_token_budget, None);
        workbench.commit_goal(Some("new".into()), Some(500_000));
        assert_eq!(workbench.goal_token_budget, Some(500_000));
        workbench.commit_goal(None, Some(500_000));
        assert_eq!(workbench.draft_goal, None);
        assert_eq!(workbench.goal_token_budget, None);
    }

    #[test]
    pub(crate) fn worktree_owner_registration_and_branch_validation_follow_ledger() {
        // valid_branch 会起 git 子进程，必须与 project_ops 的环境变量测试串行。
        let _env_lock = crate::project_ops::tests::env_lock();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "worktree-owner-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut state = omp_core::sidebar_state::ProjectsState::default();
        state.projects.insert(
            r"F:\repo".into(),
            omp_core::sidebar_state::ProjectMeta {
                path: r"F:\repo".into(),
                r#type: "dev".into(),
                name: Some("仓库".into()),
                ..Default::default()
            },
        );
        state.save(&dirs).unwrap();
        let mut workbench = Workbench::new(dirs.clone(), ask_test_status());
        let worktree = r"C:\Users\x\.omp\wt\feature-one";
        workbench.remember_worktree_owner(worktree, r"F:\repo");
        assert!(workbench.worktree_owners.is_worktree_workspace(worktree));
        assert_eq!(
            omp_core::worktree_owners::WorktreeOwners::load(&dirs)
                .unwrap()
                .lookup(worktree),
            Some(r"F:\repo".to_string())
        );
        workbench.active_cwd = Some(worktree.into());
        assert_eq!(workbench.project_home(worktree), r"F:\repo");
        assert_eq!(workbench.project_display_name(worktree), "仓库");
        workbench.sessions = vec![SessionMeta {
            id: "wt-session".into(),
            cwd: worktree.into(),
            ..Default::default()
        }];
        let other_worktree = r"C:\Users\x\.omp\wt\feature-two";
        workbench.remember_worktree_owner(other_worktree, "f:/repo/");
        workbench.sessions.push(SessionMeta {
            id: "wt-session-2".into(),
            cwd: other_worktree.into(),
            ..Default::default()
        });
        let options = workbench.project_options();
        assert!(options
            .iter()
            .all(|(path, _)| !path.contains(".omp/wt")));
        assert_eq!(
            options,
            vec![(r"F:\repo".to_string(), "仓库".to_string())]
        );

        workbench.git.branches = vec![
            crate::project_ops::GitBranch {
                name: "main".into(),
                current: true,
            },
            crate::project_ops::GitBranch {
                name: "feature/taken".into(),
                current: false,
            },
        ];
        workbench.git.occupied_branches = vec!["feature/taken".into()];
        assert!(workbench
            .validate_new_branch("main")
            .unwrap_err()
            .contains("已存在"));
        assert!(workbench
            .validate_new_branch("feature/taken")
            .unwrap_err()
            .contains("worktree"));
        assert!(workbench.validate_new_branch("feature/new").is_ok());
        assert!(workbench.validate_new_branch("bad name").is_err());
    }

    #[test]
    pub(crate) fn 运行胶囊在回合结束后保持五秒粘性窗口() {
        let mut hold = TurnHold::default();
        assert!(!hold.active(1_000));
        hold.update(true, 1_000);
        assert!(hold.active(4_999));
        // 信号转假后仍保持 TURN_HOLD_MS 粘性窗口。
        hold.update(false, 5_000);
        assert!(hold.active(9_999));
        assert!(!hold.active(10_000));
        // 窗口内再次活跃会刷新起点。
        hold.update(true, 8_000);
        hold.update(false, 8_000);
        assert!(hold.active(12_999));
        assert!(!hold.active(13_000));
    }

    #[test]
    pub(crate) fn temporary_session_project_metadata_moves_to_real_id() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "migration-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let path = omp_core::sidebar_state::ProjectsState::projects_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "sessionNames": {"temp": "name"}, "sessionPersonas": {"temp": "persona"},
                "pinnedSessions": {"temp": true}, "sessionLabels": {"temp": "green"}, "future": 1
            })
            .to_string(),
        )
        .unwrap();
        migrate_project_session_id(&dirs, "temp", "real");
        let data: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for field in [
            "sessionNames",
            "sessionPersonas",
            "pinnedSessions",
            "sessionLabels",
        ] {
            assert!(data[field].get("temp").is_none());
            assert!(data[field].get("real").is_some());
        }
        assert_eq!(data["future"], 1);
        omp_core::app_state::release_writer(&dirs);
    }

    #[test]
    pub(crate) fn batch_candidates_skip_running() {
        let session = SessionMeta {
            id: "busy".into(),
            ..Default::default()
        };
        assert!(batch_candidates(&[session], &HashMap::from([("busy".into(), true)])).is_empty());
    }
    #[test]
    pub(crate) fn usage_only_counts_today() {
        let mut stats = omp_core::usage::UsageStats::default();
        stats.buckets.push(omp_core::usage::UsageBucket {
            date: "2026-12-19".into(),
            total: 12,
            messages: 2,
            ..Default::default()
        });
        stats.buckets.push(omp_core::usage::UsageBucket {
            date: "2026-12-18".into(),
            total: 90,
            ..Default::default()
        });
        assert_eq!(usage_today(&stats, "2026-12-19").0, 12);
    }

    #[test]
    pub(crate) fn match_prompt_jump_uses_user_messages_within_one_second() {
        use omp_core::session_transcript::TranscriptMessage;
        let mut transcript = Transcript::default();
        transcript.messages = vec![
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                created_at: 5_000,
                ..Default::default()
            },
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                created_at: 10_000,
                ..Default::default()
            },
        ];
        assert_eq!(match_prompt_jump(&transcript, 9_000).as_deref(), Some("u1"));
        assert_eq!(match_prompt_jump(&transcript, 11_000).as_deref(), Some("u1"));
        assert_eq!(match_prompt_jump(&transcript, 11_001), None);
        assert_eq!(match_prompt_jump(&transcript, 8_999), None);
        assert_eq!(match_prompt_jump(&transcript, 5_000), None);
    }

    #[my_gpui_kit::test]
    pub(crate) fn queue_panel_reorders_edits_runs_now_and_clears(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-queue".into());
            wb.transcripts.insert("s-queue".into(), Transcript::default());
            wb.enqueue_prompt("s-queue", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue", "二".into(), "二".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue", "三".into(), "三".into(), Vec::new(), cx);
        });
        let order = |cx: &mut my_gpui_kit::TestAppContext| -> Vec<String> {
            cx.update(|cx| {
                entity
                    .read(cx)
                    .active_queue()
                    .iter()
                    .map(|item| item.raw.clone())
                    .collect()
            })
        };
        assert_eq!(order(cx), ["一", "二", "三"]);
        let ids: Vec<u64> = cx
            .update(|cx| entity.read(cx).active_queue().iter().map(|item| item.id).collect());
        let revision_before = cx.update(|cx| entity.read(cx).queue_revision);

        // 拖动排序：向上拖插到目标之前，向下拖插到目标之后；自己/不存在的目标不生效。
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[1], ids[0], cx));
        assert_eq!(order(cx), ["二", "一", "三"]);
        assert!(cx.update(|cx| entity.read(cx).queue_revision) > revision_before);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[1], ids[0], cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[2], cx));
        assert_eq!(order(cx), ["二", "三", "一"]);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[1], cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        let revision_before_noop = cx.update(|cx| entity.read(cx).queue_revision);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[0], cx));
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], 999_999, cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        assert_eq!(
            cx.update(|cx| entity.read(cx).queue_revision),
            revision_before_noop
        );

        // 编辑：进入编辑态并写回原文与最终提示词。
        entity.update(cx, |wb, cx| wb.edit_queued(ids[1], cx));
        assert_eq!(cx.update(|cx| entity.read(cx).queue_edit_id), Some(ids[1]));
        entity.update(cx, |wb, cx| wb.save_queue_edit("  改后的内容  ", cx));
        assert!(cx.update(|cx| entity.read(cx).queue_edit_id).is_none());
        assert_eq!(order(cx), ["一", "改后的内容", "三"]);

        // 立即执行：从队列移除并交给发送流程。
        entity.update(cx, |wb, cx| wb.run_queued_now(ids[0], cx));
        assert_eq!(order(cx), ["改后的内容", "三"]);
        let sent = cx.update(|cx| {
            entity
                .read(cx)
                .sent_prompts
                .get("s-queue")
                .cloned()
                .unwrap_or_default()
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "一");

        // 删除：移出队列。
        entity.update(cx, |wb, cx| wb.remove_queued(ids[2], cx));
        assert_eq!(order(cx), ["改后的内容"]);

        // 只看对话：按会话记忆并来回切换。
        assert!(!cx.update(|cx| entity
            .read(cx)
            .session_ui
            .peek("s-queue")
            .is_some_and(|state| state.prose_only)));
        entity.update(cx, |wb, cx| wb.toggle_prose_only(cx));
        assert!(cx.update(|cx| entity.read(cx).session_ui.peek("s-queue").unwrap().prose_only));
        entity.update(cx, |wb, cx| wb.toggle_prose_only(cx));
        assert!(!cx.update(|cx| entity.read(cx).session_ui.peek("s-queue").unwrap().prose_only));

        // 清空：整队清空并递增修订号。
        let revision_before_clear = cx.update(|cx| entity.read(cx).queue_revision);
        entity.update(cx, |wb, cx| wb.clear_queue(cx));
        assert!(order(cx).is_empty());
        assert!(cx.update(|cx| entity.read(cx).queue_revision) > revision_before_clear);
        entity.update(cx, |wb, cx| wb.clear_queue(cx));
        assert!(order(cx).is_empty());
    }

    #[my_gpui_kit::test]
    pub(crate) fn queue_edit_attachments_split_images_and_files_and_dedupe(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, temp) = ask_test_workbench(cx);
        let image_path = temp.path().join("shot.png");
        let file_path = temp.path().join("note.txt");
        std::fs::write(&image_path, b"png-bytes").unwrap();
        std::fs::write(&file_path, b"hello").unwrap();
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-edit".into());
            wb.transcripts.insert("s-edit".into(), Transcript::default());
            wb.enqueue_prompt("s-edit", "原文".into(), "原文".into(), Vec::new(), cx);
        });
        let id = cx.update(|cx| entity.read(cx).active_queue()[0].id);
        entity.update(cx, |wb, cx| wb.edit_queued(id, cx));

        // 图片与普通文件分流；重复拖入不产生重复项。
        entity.update(cx, |wb, cx| {
            wb.add_queue_edit_attachment(vec![image_path.clone(), file_path.clone()], cx);
            wb.add_queue_edit_attachment(vec![image_path.clone(), file_path.clone()], cx);
        });
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert_eq!(wb.queue_edit_images.len(), 1);
            assert_eq!(wb.queue_edit_images[0].0, "shot.png");
            assert_eq!(
                wb.queue_edit_attachments,
                vec![file_path.to_string_lossy().into_owned()]
            );
        });

        // 逐个移除；关闭编辑弹窗后草稿清空且队列保持原样。
        entity.update(cx, |wb, cx| wb.remove_queue_edit_image(0, cx));
        entity.update(cx, |wb, cx| wb.remove_queue_edit_attachment(0, cx));
        entity.update(cx, |wb, cx| wb.close_queue_edit(cx));
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(wb.queue_edit_images.is_empty());
            assert!(wb.queue_edit_attachments.is_empty());
            assert!(wb.queue_edit_id.is_none());
            assert!(wb.active_queue()[0].images.is_empty());
            assert!(wb.active_queue()[0].attachments.is_empty());
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn queue_edit_image_opens_zoomable_preview(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let (entity, window, _temp) = ask_test_workbench(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        // 1x1 透明 PNG。
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-preview".into());
            wb.transcripts.insert("s-preview".into(), Transcript::default());
            wb.enqueue_prompt("s-preview", "看这张图".into(), "看这张图".into(), Vec::new(), cx);
        });
        let id = cx.update(|cx| entity.read(cx).active_queue()[0].id);
        entity.update(cx, |wb, cx| {
            wb.edit_queued(id, cx);
            wb.queue_edit_images.push(("shot.png".into(), png.into()));
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("queue-edit-dialog").is_some());
            assert!(window.try_find("queue-edit-body").is_some());
            assert!(window.try_find("queue-edit-drop-overlay").is_some());
            window.click("queue-edit-image-thumb-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("queue-image-preview").is_some());
            assert!(window.try_find("queue-image-preview-stage").is_some());
            assert!(window.try_find_by_label("100%").is_some());
            window.click("queue-image-preview-zoom-in", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label("125%").is_some());
            window.click("queue-image-preview-fit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label("100%").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn 待发送队列在会话空闲后自动出队(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-drain".into());
            wb.transcripts.insert("s-drain".into(), Transcript::default());
            wb.enqueue_prompt("s-drain", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-drain", "二".into(), "二".into(), Vec::new(), cx);
        });
        // 空闲：一次 tick 就把队首发出去。
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let remaining = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect::<Vec<String>>()
        });
        assert_eq!(remaining, ["二"]);
        // 发出后该会话被标记为「忙」（还有一条在途等回显），这时不该再发。
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let remaining = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect::<Vec<String>>()
        });
        assert_eq!(remaining, ["二"]);
    }

    #[my_gpui_kit::test]
    pub(crate) fn 非当前会话的队列也会自动出队(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-current".into());
            wb.transcripts.insert("s-current".into(), Transcript::default());
            wb.transcripts.insert("s-other".into(), Transcript::default());
            wb.enqueue_prompt("s-other", "旁路".into(), "旁路".into(), Vec::new(), cx);
        });
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let other_left = cx.update(|cx| {
            entity
                .read(cx)
                .queues
                .get("s-other")
                .map(Vec::len)
                .unwrap_or(0)
        });
        assert_eq!(other_left, 0);
    }

    #[my_gpui_kit::test]
    pub(crate) fn apply_queue_merge_keeps_remaining_members_when_first_item_was_sent(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-merge".into());
            wb.enqueue_prompt("s-merge", "第一条".into(), "第一条".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-merge", "第二条".into(), "第二条".into(), Vec::new(), cx);
            let ids: Vec<u64> = wb.active_queue().iter().map(|item| item.id).collect();
            wb.queues.get_mut("s-merge").unwrap().remove(0);
            wb.queue_groups = vec![omp_core::queue_edit::QueueGroup {
                id: "g1".into(),
                title: "组".into(),
                items: vec![
                    omp_core::queue_edit::QueueItem {
                        id: ids[0],
                        text: "第一条".into(),
                    },
                    omp_core::queue_edit::QueueItem {
                        id: ids[1],
                        text: "第二条".into(),
                    },
                ],
                after: Vec::new(),
            }];
            wb.queue_expected_revision = wb.queue_revision;
            wb.queue_merge_open = true;
            wb.apply_queue_merge(cx);
            let kept: Vec<(u64, String)> = wb
                .active_queue()
                .iter()
                .map(|item| (item.id, item.raw.clone()))
                .collect();
            assert_eq!(kept, vec![(ids[1], "第二条".to_string())]);
            assert!(!wb.queue_merge_open);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn save_queue_edit_reports_missing_item(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-edit".into());
            wb.queue_edit_id = Some(999);
            wb.save_queue_edit("新内容", cx);
            assert_eq!(wb.queue_edit_id, Some(999));
            assert!(wb
                .queue_edit_error
                .as_deref()
                .is_some_and(|error| error.contains("已不在队列中")));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn discarded_prewarm_ignores_late_session_created(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.prewarm = Some(PrewarmSession {
                id: "gpui-new-stale".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: None,
                model: String::new(),
                session: None,
            });
            wb.invalidate_prewarm();
            let changed = wb.apply_session_created_update(
                "gpui-new-stale".into(),
                SessionMeta {
                    id: "real-stale".into(),
                    cwd: "F:/demo".into(),
                    ..Default::default()
                },
                cx,
            );
            assert!(!changed);
            assert!(wb.sessions.is_empty());
            assert!(!wb.transcripts.contains_key("real-stale"));
            assert!(wb.discarded_prewarms.is_empty());
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn queue_panel_renders_icon_actions_without_reorder_buttons(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-queue-panel".into());
            wb.transcripts
                .insert("s-queue-panel".into(), Transcript::default());
            wb.enqueue_prompt("s-queue-panel", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue-panel", "二".into(), "二".into(), Vec::new(), cx);
        });
        let ids: Vec<u64> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.id)
                .collect()
        });
        assert_eq!(ids.len(), 2);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            let has = |id: String| window.try_find(id).is_some();
            // 只渲染新队列面板一套 UI，旧队列列表 id 不再出现。
            assert!(has("queue-panel".into()));
            assert!(!has("session-queue".into()));
            // 整合（多条时）与清空按钮。
            assert!(has("queue-panel-merge".into()));
            assert!(has("queue-panel-clear".into()));
            for id in &ids {
                assert!(
                    has(format!("queue-panel-item-{id}")),
                    "缺少 queue-panel-item-{id}"
                );
                for suffix in ["edit", "run", "remove"] {
                    assert!(
                        has(format!("queue-panel-{suffix}-{id}")),
                        "缺少 queue-panel-{suffix}-{id}"
                    );
                    assert!(!has(format!("queue-{suffix}-{id}")));
                }
                assert!(!has(format!("queue-item-{id}")));
            }
            // 旧的重排箭头与「插入」按钮已移除，改用整行拖动。
            for suffix in ["up", "first", "down", "last", "steer"] {
                for id in &ids {
                    assert!(
                        !has(format!("queue-panel-{suffix}-{id}")),
                        "不应再出现 queue-panel-{suffix}-{id}"
                    );
                }
            }
        })
        .unwrap();

        // 整行拖动：把第一项拖到第二项 → 移到目标之后。
        cx.update_window(window, |_, window, cx| {
            window.drag_to(
                format!("queue-panel-item-{}", ids[0]),
                format!("queue-panel-item-{}", ids[1]),
                cx,
            );
        })
        .unwrap();
        let order: Vec<String> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect()
        });
        assert_eq!(order, ["二", "一"]);

        // 点击「删除」图标按钮：移出队列。
        cx.update_window(window, |_, window, cx| {
            window.click(format!("queue-panel-remove-{}", ids[1]), cx);
        })
        .unwrap();
        let remaining: Vec<String> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect()
        });
        assert_eq!(remaining, ["一"]);
    }

    #[my_gpui_kit::test]
    pub(crate) fn request_prompt_jump_resolves_after_transcript_ready(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });
        entity.update(cx, |wb, _| {
            wb.sessions.push(SessionMeta {
                id: "target".into(),
                title: "目标".into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            });
            wb.active_id = Some("other".into());
            wb.transcripts.insert("other".into(), Transcript::default());
        });
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("target".into(), 10_000, cx)
        });
        // 目标会话尚未收到转录：请求挂起，不提前发事件。
        assert!(events.borrow().is_empty());
        assert_eq!(
            cx.update(|cx| entity.read(cx).active_id.clone()),
            Some("target".to_string())
        );

        entity.update(cx, |wb, cx| {
            wb.starting_sessions.remove("target");
            let mut transcript = Transcript::default();
            transcript.messages = vec![
                TranscriptMessage {
                    id: "u-old".into(),
                    role: "user".into(),
                    created_at: 1_000,
                    ..Default::default()
                },
                TranscriptMessage {
                    id: "u-hit".into(),
                    role: "user".into(),
                    created_at: 10_400,
                    ..Default::default()
                },
            ];
            wb.transcripts.insert("target".into(), transcript);
            // 模拟 Update::Transcript 到达后的解析入口。
            wb.try_resolve_prompt_jump(cx);
        });
        assert_eq!(events.borrow().as_slice(), ["u-hit"]);

        // 已就绪的活动会话：立即命中并派发，不再挂起。
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("target".into(), 10_400, cx)
        });
        assert_eq!(events.borrow().as_slice(), ["u-hit", "u-hit"]);
        assert!(cx.update(|cx| entity.read(cx).pending_prompt_jump.is_none()));
    }

    #[my_gpui_kit::test]
    pub(crate) fn side_panel_tabs_open_close_and_overflow(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-panel".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Files, SidePanel::Git]);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            // 旧调用方直接赋值：同步后按规范顺序进入集合并保持激活。
            wb.side_panel = Some(SidePanel::Agents);
            wb.sync_side_panel_tabs();
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            wb.open_side_panel(SidePanel::Changes);
            assert_eq!(
                wb.side_panel_tabs,
                vec![
                    SidePanel::Agents,
                    SidePanel::Files,
                    SidePanel::Changes,
                    SidePanel::Git
                ]
            );
            // 关闭当前标签：激活右邻。
            wb.close_side_panel_tab(SidePanel::Changes);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            assert_eq!(
                wb.side_panel_tabs,
                vec![SidePanel::Agents, SidePanel::Files, SidePanel::Git]
            );
            // 关闭未打开标签无副作用。
            wb.close_side_panel_tab(SidePanel::Preview);
            assert_eq!(wb.side_panel_tabs.len(), 3);
            // 关闭当前最右标签：激活左邻。
            wb.open_side_panel(SidePanel::Preview);
            wb.close_side_panel_tab(SidePanel::Preview);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            assert_eq!(
                wb.side_panel_tabs,
                vec![SidePanel::Agents, SidePanel::Files, SidePanel::Git]
            );
            // 关闭非当前标签不影响激活。
            wb.close_side_panel_tab(SidePanel::Files);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            wb.close_side_panel_tab(SidePanel::Git);
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            wb.close_side_panel_tab(SidePanel::Agents);
            assert!(wb.side_panel_tabs.is_empty());
            assert_eq!(wb.side_panel, None);
            wb.open_side_panel(SidePanel::Preview);
            wb.close_side_panel_window();
            assert_eq!(wb.side_panel, None);
            assert!(wb.side_panel_tabs.is_empty());

            let tabs = [
                SidePanel::Agents,
                SidePanel::Files,
                SidePanel::Changes,
                SidePanel::Git,
                SidePanel::Preview,
            ];
            let (visible, overflow) = split_side_panel_tabs(&tabs, SidePanel::Agents, 3);
            assert_eq!(
                visible,
                vec![SidePanel::Files, SidePanel::Changes, SidePanel::Agents]
            );
            assert_eq!(overflow, vec![SidePanel::Git, SidePanel::Preview]);
            let (visible, overflow) = split_side_panel_tabs(&tabs[..2], SidePanel::Files, 3);
            assert_eq!(visible, vec![SidePanel::Agents, SidePanel::Files]);
            assert!(overflow.is_empty());
        });
    }

    #[test]
    pub(crate) fn side_window_layout_matches_tauri_split_model() {
        assert_eq!(clamp_side_window_split(10.0), 20.0);
        assert_eq!(clamp_side_window_split(80.0), 60.0);
        assert_eq!(clamp_side_window_split(30.4), 30.0);
        assert_eq!(clamp_side_window_split(f32::NAN), 30.0);

        assert_eq!(session_frame_width(1200.0, false), 960.0);
        assert_eq!(session_frame_width(2000.0, false), 1400.0);
        assert_eq!(session_frame_width(800.0, false), 800.0);
        assert_eq!(session_frame_width(2000.0, true), 1680.0);
        assert_eq!(session_frame_width(2560.0, true), 1792.0);
        assert_eq!(session_frame_width(800.0, true), 800.0);

        assert!((side_panel_width_px(1680.0, 30.0) - 502.5).abs() < 0.01);
        assert_eq!(side_panel_width_px(1000.0, 20.0), 320.0);
        assert_eq!(side_panel_width_px(300.0, 60.0), 295.0);
    }

    #[my_gpui_kit::test]
    pub(crate) fn side_panel_state_is_isolated_per_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-a".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));

            wb.active_id = Some("s-b".into());
            wb.sync_side_ui();
            assert!(wb.side_panel_tabs.is_empty());
            assert_eq!(wb.side_panel, None);
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.side_panel, Some(SidePanel::Preview));

            wb.active_id = Some("s-a".into());
            wb.sync_side_ui();
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Files, SidePanel::Git]);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));

            wb.close_side_panel_window();
            assert_eq!(wb.side_panel, None);
            wb.active_id = Some("s-b".into());
            wb.sync_side_ui();
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Preview]);
            assert_eq!(wb.side_panel, Some(SidePanel::Preview));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn welcome_side_panel_only_allows_project_panels(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.open_side_panel(SidePanel::Agents);
            assert_eq!(wb.effective_side_panel(), None);
            wb.open_side_panel(SidePanel::Files);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            // 远程欢迎态只剩 files/git。
            wb.active_cwd = Some(format!(
                "{}host:/work",
                omp_core::sidebar_state::REMOTE_PROJECT_PREFIX
            ));
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Git));

            // 远程会话同样隐藏本地预览。
            wb.active_id = Some("s-remote".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.effective_side_panel(), None);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Git));
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn welcome_side_panel_renders_project_panel_only(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_cwd = Some("F:/demo".into());
            wb.open_side_panel(SidePanel::Agents);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-side-panel").is_none());
            assert!(window.try_find("side-panel-resizer").is_none());
        })
        .unwrap();
        entity.update(cx, |wb, _| wb.open_side_panel(SidePanel::Files));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-stage").is_some());
            assert!(window.try_find("session-side-panel-slot").is_some());
            assert!(window.try_find("side-panel-resizer").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn side_panel_resizer_keyboard_and_double_click(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-resize".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.side_window_split = 30.0;
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("side-panel-resizer").is_some());
            window.click("side-panel-resizer", cx);
            window.press("left", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 28.0);
        cx.update_window(window, |_, window, cx| {
            window.press("shift-right", cx);
            window.press("home", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 20.0);
        cx.update_window(window, |_, window, cx| {
            window.press("end", cx);
            window.press("left", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 58.0);
        cx.update_window(window, |_, window, cx| {
            window.double_click("side-panel-resizer", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 30.0);
        // 向左拖 10% 的会话区宽度：副窗口占比应增加 10。
        let center = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.find("side-panel-resizer").bounds().center()
            })
            .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.drag(
                center,
                center - my_gpui_kit::point(px(102.0), px(0.0)),
                cx,
            );
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 40.0);
    }

    #[my_gpui_kit::test]
    pub(crate) fn hud_selection_opens_panel_and_terminal(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.select_hud_agent("a1");
            assert_eq!(wb.focused_hud_agent.as_deref(), Some("a1"));
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            assert!(wb.side_panel_tabs.contains(&SidePanel::Agents));

            wb.terminal_dock = false;
            wb.select_hud_terminal_run("run-1");
            assert_eq!(wb.focused_hud_run.as_deref(), Some("run-1"));
            assert_eq!(wb.side_panel, Some(SidePanel::Terminal));
            assert!(wb.side_panel_tabs.contains(&SidePanel::Terminal));
            assert!(!wb.terminal_dock);

            assert_eq!(
                wb.stop_running_terminal(),
                Err("没有活动会话，无法停止终端".to_string())
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn request_prompt_jump_miss_clears_pending_without_event(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-miss".into());
            let mut transcript = Transcript::default();
            transcript.messages = vec![TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                created_at: 5_000,
                ..Default::default()
            }];
            wb.transcripts.insert("s-miss".into(), transcript);
        });
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("s-miss".into(), 20_000, cx)
        });
        assert!(events.borrow().is_empty());
        assert!(cx.update(|cx| entity.read(cx).pending_prompt_jump.is_none()));
    }

    #[test]
    pub(crate) fn workbench_shortcuts_ignore_ime_composition() {
        let shortcuts = std::collections::BTreeMap::new();
        assert!(workbench_shortcut_enabled(false));
        assert!(!workbench_shortcut_enabled(true));

        // 非组合态：Ctrl+K 打开命令面板、Ctrl+N 新建会话、Escape 关闭诊断。
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, true, false, false, "k", false),
            Some(UiEvent::OpenCommandPalette)
        ));
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, true, false, false, "n", false),
            Some(UiEvent::NewSession)
        ));
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, false, false, false, "escape", false),
            Some(UiEvent::CloseDiagnostics)
        ));
        assert!(workbench_shortcut_event(&shortcuts, false, false, false, "k", false).is_none());
        assert!(workbench_shortcut_event(&shortcuts, false, false, false, "n", false).is_none());

        // 组合态：Ctrl+K / Ctrl+N 忽略，Escape 仍关闭诊断。
        assert!(workbench_shortcut_event(&shortcuts, true, false, false, "k", true).is_none());
        assert!(workbench_shortcut_event(&shortcuts, true, false, false, "n", true).is_none());
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, false, false, false, "escape", true),
            Some(UiEvent::CloseDiagnostics)
        ));

        // 自定义绑定：搜索改成 Ctrl+P 后旧键不再触发。
        let mut custom = std::collections::BTreeMap::new();
        custom.insert("search".to_string(), "Ctrl+P".to_string());
        assert!(matches!(
            workbench_shortcut_event(&custom, true, false, false, "p", false),
            Some(UiEvent::OpenCommandPalette)
        ));
        assert!(workbench_shortcut_event(&custom, true, false, false, "k", false).is_none());

        // palette 打开时：组合态不触发关闭，Escape 始终关闭。
        assert!(palette_close_shortcut(&shortcuts, true, false, false, "k", false));
        assert!(!palette_close_shortcut(&shortcuts, true, false, false, "k", true));
        assert!(palette_close_shortcut(&shortcuts, false, false, false, "escape", true));
        assert!(palette_close_shortcut(&shortcuts, false, false, false, "escape", false));
        assert!(!palette_close_shortcut(&shortcuts, false, false, false, "n", false));
        assert!(!palette_close_shortcut(&shortcuts, false, false, false, "k", false));
        assert!(palette_close_shortcut(&custom, true, false, false, "p", false));
        assert!(!palette_close_shortcut(&custom, true, false, false, "k", false));
    }

    #[my_gpui_kit::test]
    pub(crate) fn session_changes_pill_renders_for_active_session_and_opens_tips(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, temp) = ask_test_workbench(cx);
        let workspace = temp.path().to_string_lossy().replace('\\', "/");
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s1".into());
            workbench.active_cwd = Some(workspace.clone());
            let mut transcript = Transcript::default();
            transcript.file_changes = vec![omp_core::session_changes::FileChangeTool {
                id: "c1".into(),
                name: "edit".into(),
                args: Some(serde_json::json!({
                    "file_path": format!("{workspace}/src/a.rs")
                })),
                status: "success".into(),
                started_at: 1,
                ended_at: Some(2),
            }];
            transcript.file_changes_revision = 1;
            workbench.transcripts.insert("s1".into(), transcript);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-changes-pill").is_some());
            window.click("session-changes-pill", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        // v0.13 弹层展开动画 167ms：推进时钟让 popover 完全展开后再点内部元素。
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                window.try_find("session-changes-tips").is_some(),
                "点击胶囊应展开最近修改 tips"
            );
            window.click("session-changes-pill-all", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| entity.read(cx).side_panel),
            Some(SidePanel::Changes)
        );
    }

    #[my_gpui_kit::test]
    pub(crate) fn session_changes_pill_handles_subagent_frames_without_reentrant_read(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, temp) = ask_test_workbench(cx);
        let workspace = temp.path().to_string_lossy().replace('\\', "/");
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s1".into());
            workbench.active_cwd = Some(workspace.clone());
            let mut transcript = Transcript::default();
            transcript.file_changes_revision = 1;
            workbench.transcripts.insert("s1".into(), transcript);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        // 在 Workbench 更新闭包内发帧：胶囊订阅回调不得回读 Workbench。
        entity.update(cx, |_, cx| {
            cx.emit(UiEvent::Frame {
                task_id: "s1".into(),
                frame: serde_json::json!({
                    "type": "subagent_lifecycle",
                    "payload": {"id": "sub-1", "agent": "task", "description": "探查", "status": "running"}
                }),
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn extension_status_enters_cards_and_renders_in_active_window(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("task-ext".into());
            workbench
                .transcripts
                .insert("task-ext".into(), omp_core::session_transcript::Transcript::default());
            workbench.capability_open = true;
            workbench.apply_extension_status(
                "task-ext",
                &serde_json::json!({"statusKey": "lint", "statusText": "检查通过"}),
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("ext-key-lint").is_some(),
                "扩展状态应按会话入账并渲染状态卡"
            );
            assert!(window.try_find("ext-text-lint").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(crate) fn session_error_toast_is_active_only_and_ten_seconds(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_id = Some("s-error".into());
            workbench.notify_session_error("s-error", Some("MCP 启动失败"), cx);
            workbench.notify_session_error("s-error", Some("MCP 启动失败"), cx);
            workbench.notify_session_error("s-other", Some("后台会话失败"), cx);
        });
        cx.update(|cx| {
            let state = my_gpui_kit::services::overlay_state(cx);
            let state = state.read(cx);
            assert_eq!(state.toasts.len(), 1, "同错误不重复弹，非活动会话不弹");
            let toast = &state.toasts[0];
            assert_eq!(toast.message, "MCP 启动失败");
            assert_eq!(toast.kind, my_gpui_kit::services::FeedbackKind::Error);
            assert_eq!(toast.duration_ms, 10_000);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn extension_notice_shows_info_toast(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.notify_extension_notice(cx, "扩展通知：构建完成".into());
        });
        cx.update(|cx| {
            assert_eq!(
                last_toast(cx),
                Some((
                    "扩展通知：构建完成".to_string(),
                    my_gpui_kit::services::FeedbackKind::Info
                )),
                "扩展 notify 应只出 info 级 toast"
            );
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn question_history_window_shows_fallback_guard_when_no_session_file(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.history_open = true;
        });
        let dialog = cx.update(|cx| {
            cx.new(|cx| crate::question_history::QuestionHistoryDialog::new(entity.clone(), cx))
        });
        let history_window: AnyWindowHandle = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(700.0)),
                |window, cx| my_gpui_kit::component::Root::new(dialog, window, cx),
            )
            .into();
        cx.run_until_parked();
        cx.update_window(history_window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(history_window, |_, window, _| {
            assert!(
                window.try_find("history-fell-back").is_some(),
                "无会话文件时应回落到当前消息流并显示降级提示"
            );
            assert!(window.try_find("history-loading").is_none());
        })
        .unwrap();
    }

    /// 点击顶栏会话名：信息栏展开/收起三态（手动值优先于设置默认值）。
    #[my_gpui_kit::test]
    pub(crate) fn session_info_bar_toggle_follows_manual_value_over_setting_default(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-toggle".into());
        });
        // 默认展开（设置默认值为 true）。
        assert!(cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 收起。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
        });
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 再点一次展开。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
        });
        assert!(cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 设置默认值改成 false 后，手动切过的会话仍按手动值（收起）。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
            wb.info_bar_default_expanded = false;
        });
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 没手动切过的会话按设置默认值。
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-other")));
    }

    /// 会话显示名：自动命名 / 手动改名写进内存覆盖，目录扫描冲回磁盘标题也不丢。
    #[my_gpui_kit::test]
    pub(crate) fn session_display_title_prefers_in_memory_override(cx: &mut my_gpui_kit::TestAppContext) {        let (entity, _window, _temp) = ask_test_workbench(cx);
        let session = SessionMeta {
            id: "s-name".into(),
            title: String::new(),
            ..Default::default()
        };
        entity.update(cx, |wb, cx| {
            wb.sessions.push(session.clone());
            wb.apply_auto_name("s-name", "修复侧栏红点".into(), cx);
        });
        assert_eq!(
            cx.update(|cx| entity.read(cx).session_display_title(&session)),
            "修复侧栏红点"
        );
        // 目录扫描把磁盘标题覆盖回来（标题为空）后，覆盖名仍在。
        entity.update(cx, |wb, _| {
            if let Some(entry) = wb.sessions.iter_mut().find(|entry| entry.id == "s-name") {
                entry.title = String::new();
            }
        });
        assert_eq!(
            cx.update(|cx| entity.read(cx).session_display_title(&session)),
            "修复侧栏红点"
        );
    }

    /// 点击顶栏会话名：发出 ToggleInfoBar 事件，状态条（空闲 / 默认模型那一栏）跟着收起与展开。
    #[my_gpui_kit::test]
    pub(crate) fn topbar_session_name_click_toggles_status_bar(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        // 测试窗口只挂了 Workbench（没有 OmpDesktopApp 转发 UiEvent），
        // 所以自己订阅：既能验证点击真的发事件（按钮没被拖动区吞掉），
        // 又能在收到事件后手动执行 toggle（等价于真实 app 的转发）。
        let toggles = Rc::new(std::cell::RefCell::new(0usize));
        let captured = toggles.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if matches!(event, UiEvent::ToggleInfoBar) {
                    *captured.borrow_mut() += 1;
                }
            })
        });
        entity.update(cx, |workbench, _| {
            stats_test_session(workbench, false);
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_some(),
                "默认展开时应有状态条"
            );
            assert!(
                window.try_find("transcript-expand-all").is_none()
                    && window.try_find("transcript-prose-only").is_none()
                    && window.try_find("transcript-export-html").is_none(),
                "顶栏不再保留全部折叠/只看对话/导出 HTML 按钮"
            );
            assert!(
                window.try_find("transcript-readouts").is_some(),
                "会话状态与用量读数应集中在状态条左侧"
            );
            assert!(
                window.try_find("transcript-session-status").is_some(),
                "状态条最左侧应显示会话状态"
            );
            assert!(
                window.try_find("transcript-status-dot").is_some(),
                "会话状态前应有状态点"
            );
            assert!(
                window.try_find("transcript-status-label").is_some(),
                "会话状态点后应有状态文案"
            );
            assert!(
                window.try_find("topbar-session-name").is_some(),
                "顶栏应有会话名按钮"
            );
            assert!(
                window.try_find("topbar-context").is_none(),
                "顶栏不再保留上下文入口"
            );
            assert!(
                window.try_find("topbar-capability").is_none(),
                "顶栏不再保留能力入口"
            );
            assert!(
                window.try_find("topbar-workflow").is_none(),
                "顶栏不再保留工作流入口"
            );
        })
        .unwrap();
        // 点一次：发出事件，按 app 的转发方式收起状态条。
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-session-name", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*toggles.borrow(), 1, "点击顶栏会话名应发出 ToggleInfoBar");
        entity.update(cx, |wb, cx| wb.toggle_info_bar(cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_none(),
                "收起后状态条不应渲染"
            );
        })
        .unwrap();
        // 再点一次：重新展开。
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-session-name", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*toggles.borrow(), 2, "再次点击仍应发出 ToggleInfoBar");
        entity.update(cx, |wb, cx| wb.toggle_info_bar(cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_some(),
                "再次展开后状态条应回来"
            );
        })
        .unwrap();
    }

    /// 顶栏打开方式：点图标先展开两项菜单，不直接打开目录；选菜单项才发出对应事件。
    #[my_gpui_kit::test]
    pub(crate) fn topbar_open_with_click_expands_menu_before_opening(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let events = Rc::new(std::cell::RefCell::new(Vec::<UiEvent>::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if matches!(event, UiEvent::OpenFolder | UiEvent::OpenInVsCode) {
                    captured.borrow_mut().push(event.clone());
                }
            })
        });
        entity.update(cx, |workbench, _| {
            stats_test_session(workbench, false);
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-open-with-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            events.borrow().is_empty(),
            "点击图标只展开菜单，不直接打开目录"
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("topbar-open-with-menu").is_some(),
                "点击后应展开打开方式菜单"
            );
            assert!(window.try_find("topbar-open-with-item-0").is_some());
            assert!(window.try_find("topbar-open-with-item-1").is_some());
            window.click("topbar-open-with-item-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(matches!(
            events.borrow().as_slice(),
            [UiEvent::OpenFolder]
        ));
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-open-with-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            window.click("topbar-open-with-item-1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(matches!(
            events.borrow().as_slice(),
            [UiEvent::OpenFolder, UiEvent::OpenInVsCode]
        ));
    }

    #[my_gpui_kit::test]
    pub(crate) fn user_selected_model_survives_session_switch_and_stale_snapshot(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            let session = |id: &str| SessionMeta {
                id: id.into(),
                title: id.into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            };
            let mut confirmed = Transcript::default();
            confirmed.model = Some("prov/new".into());
            wb.transcripts.insert("s-a".into(), confirmed);
            wb.running.insert("s-a".into(), true);
            wb.running.insert("s-b".into(), true);
            wb.open_session(&session("s-a"), cx);
            wb.set_model("prov/new".into());
            wb.open_session(&session("s-b"), cx);
            wb.open_session(&session("s-a"), cx);
            assert_eq!(wb.selected_model, "prov/new");
            // 引擎重连/恢复时到达的旧模型快照不能把界面拖回旧值。
            let mut stale = Transcript::default();
            stale.model = Some("prov/old".into());
            wb.sync_session_model_state("s-a", &stale);
            assert_eq!(wb.selected_model, "prov/new");
            assert_eq!(
                wb.session_selected_models.get("s-a").map(String::as_str),
                Some("prov/new")
            );
        });
    }

use super::events::*;
use super::schedule::*;
use super::helpers::*;
use super::helpers2::*;
use super::helpers3::*;
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;
    use std::sync::OnceLock;
    #[test]
    fn today_is_calendar_date() {
        assert_eq!(chrono_now_date().len(), 10);
    }
    #[test]
    fn token_count_matches_tauri_units() {
        assert_eq!(token_count(12_345), "12.3K");
        assert_eq!(token_count(131_072), "131K");
        assert_eq!(token_count(1_000_000), "1M");
        assert_eq!(token_count(999_600), "1M");
        assert_eq!(token_count(2_500_000_000), "2.5B");
        assert_eq!(token_count(42), "42");
    }
    #[test]
    fn usage_ring_segments_cover_all_nonzero_rows() {
        let rows = vec![
            ("模型一".to_string(), 40),
            ("模型二".to_string(), 30),
            ("模型三".to_string(), 20),
            ("模型四".to_string(), 10),
            ("零值".to_string(), 0),
        ];
        let items = usage_chart_segments(&rows);
        assert_eq!(items.iter().map(|(_, value, _)| *value).sum::<u64>(), 100);
        assert!(!items.iter().any(|(label, _, _)| label == "零值"));
        assert!((items.iter().map(|(_, _, percent)| *percent).sum::<f32>() - 100.0).abs() < 0.001);
        assert!(usage_chart_segments(&[]).is_empty());
    }

    #[test]
    fn usage_ring_merges_rows_beyond_the_six_color_limit() {
        let rows: Vec<(String, u64)> = (0..8)
            .map(|index| (format!("模型{index}"), 10))
            .collect();
        let items = usage_chart_segments(&rows);
        assert_eq!(items.len(), 6);
        assert_eq!(items.last().map(|(label, value, _)| (label.as_str(), *value)), Some(("其他", 30)));
        assert_eq!(items.iter().map(|(_, value, _)| *value).sum::<u64>(), 80);
        assert!((items.iter().map(|(_, _, percent)| *percent).sum::<f32>() - 100.0).abs() < 0.001);
    }
    #[test]
    fn usage_ring_single_segment_covers_the_full_circle() {
        let items = usage_chart_segments(&[("唯一模型".into(), 10)]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1, 10);
        assert_eq!(items[0].2, 100.0);
    }
    #[test]
    fn management_session_ids_do_not_collide_within_one_millisecond() {
        let first = format!("gpui-new-{}-{}", now_ms(), next_management_session_id());
        let second = format!("gpui-new-{}-{}", now_ms(), next_management_session_id());
        assert_ne!(first, second);
    }
    #[test]
    fn schedule_draft_preserves_identity_and_metadata() {
        let existing = crate::management::ScheduleTask {
            id: "s1".into(),
            name: "旧".into(),
            cwd: "/old".into(),
            cron: "0 9 * * *".into(),
            prompt: "旧提示".into(),
            model: "m".into(),
            thinking: "high".into(),
            mode: "规划".into(),
            attachments: vec!["a".into()],
            enabled: true,
            created_at: 12,
            last_fired_at: 34,
        };
        let editor = ScheduleDraft {
            target: ScheduleEditorTarget::Edit(existing.id.clone()),
            name: " 新 ".into(),
            cwd: " /new ".into(),
            cron: " */5 * * * * ".into(),
            cron_preset: 6,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: "新提示".into(),
            model: "m2".into(),
            thinking: "low".into(),
            mode: "编辑".into(),
            attachments: vec!["b".into()],
            enabled: false,
        };
        let cron = editor.effective_cron().unwrap();
        assert_eq!(cron, "*/5 * * * *");
        let saved = schedule_task_from_draft(&editor, Some(&existing), &cron);
        assert_eq!(saved.id, existing.id);
        assert_eq!(saved.name, "新");
        assert_eq!(saved.cwd, "/new");
        assert_eq!(saved.cron, "*/5 * * * *");
        assert_eq!(saved.attachments, vec!["b".to_string()]);
        assert_eq!((saved.created_at, saved.last_fired_at), (12, 34));
        assert!(!saved.enabled);
    }
    #[test]
    fn schedule_draft_effective_cron_covers_presets() {
        let mut draft = ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: "08:30".into(),
            cron_weekday: "5".into(),
            cron_month_day: "15".into(),
            cron_every_n: "20".into(),
            cron_minute: "7".into(),
            prompt: "hi".into(),
            model: String::new(),
            thinking: String::new(),
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        };
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * *");
        draft.cron_preset = 1;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * 1-5");
        draft.cron_preset = 2;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * 5");
        draft.cron_preset = 3;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 15 * *");
        draft.cron_preset = 4;
        assert_eq!(draft.effective_cron().unwrap(), "7 * * * *");
        draft.cron_preset = 5;
        assert_eq!(draft.effective_cron().unwrap(), "*/20 * * * *");
        draft.cron_preset = 6;
        draft.cron = " 0 9 1,15 * * ".into();
        assert_eq!(draft.effective_cron().unwrap(), "0 9 1,15 * *");
        draft.cron_preset = 0;
        draft.cron_time = "25:00".into();
        assert!(draft.effective_cron().is_err());
        draft.cron_time = "9".into();
        assert!(draft.effective_cron().is_err());
    }
    #[test]
    fn schedule_modes_use_web_values_on_disk() {
        for (stored, label, changed) in [
            ("plan", "规划", "确认"),
            ("confirm", "确认", "编辑"),
            ("edit", "编辑", "完全"),
            ("full", "完全", "规划"),
        ] {
            assert_eq!(crate::management::schedule_mode_label(stored), label);
            let draft = ScheduleDraft {
                target: ScheduleEditorTarget::Edit("s1".into()),
                name: "任务".into(),
                cwd: "F:/demo".into(),
                cron: "* * * * *".into(),
                cron_preset: 6,
                cron_time: "09:00".into(),
                cron_weekday: "1".into(),
                cron_month_day: "1".into(),
                cron_every_n: "15".into(),
                cron_minute: "0".into(),
                prompt: "hi".into(),
                model: String::new(),
                thinking: String::new(),
                mode: label.into(),
                attachments: Vec::new(),
                enabled: true,
            };
            let task = crate::management::ScheduleTask {
                id: "s1".into(),
                mode: stored.into(),
                ..Default::default()
            };
            let saved = schedule_task_from_draft(&draft, Some(&task), "* * * * *");
            assert_eq!(saved.mode, stored);
            let mut changed_draft = draft;
            changed_draft.mode = changed.into();
            let saved = schedule_task_from_draft(&changed_draft, Some(&task), "* * * * *");
            assert_eq!(crate::management::schedule_mode_label(&saved.mode), changed);
        }
    }

    #[test]
    fn schedule_suggestion_fills_only_blank_fields() {
        let parsed = parse_schedule_suggestion(
            "```json\n{\"name\":\"每日清理\",\"time\":\"8:5\",\"prompt\":\"清理缓存\"}\n```",
        )
        .unwrap();
        assert_eq!(parsed.name, "每日清理");
        assert_eq!(normalize_hhmm(&parsed.time).as_deref(), Some("08:05"));
        let mut draft = ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: "保留标题".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: String::new(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: String::new(),
            model: String::new(),
            thinking: String::new(),
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        };
        apply_schedule_suggestion(&mut draft, &parsed);
        assert_eq!(draft.name, "保留标题");
        assert_eq!(draft.cron_time, "08:05");
        assert_eq!(draft.prompt, "清理缓存");
        let mut filled = draft.clone();
        filled.cron_time = "10:30".into();
        apply_schedule_suggestion(&mut filled, &parsed);
        assert_eq!(filled.cron_time, "10:30");
        assert_eq!(filled.prompt, "清理缓存");
        assert!(parse_schedule_suggestion("优化后的提示词").is_none());
    }

    fn dialog_test_host() -> &'static tempfile::TempDir {
        static HOST: OnceLock<tempfile::TempDir> = OnceLock::new();
        let temp = HOST.get_or_init(|| tempfile::tempdir().unwrap());
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-dialog-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        temp
    }

    fn open_dialog_test_window(
        cx: &mut my_gpui_kit::TestAppContext,
    ) -> (
        tempfile::TempDir,
        my_gpui_kit::Entity<crate::settings::state::SettingsState>,
        my_gpui_kit::Entity<SidebarView>,
        my_gpui_kit::AnyWindowHandle,
    ) {
        dialog_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-dialog-window",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        // 测试窗口不走桌面会话过滤：并发测试的 actor 线程会写入 desktop_sessions 基线，
        // 默认开启的过滤会把测试注入的会话滤掉。
        let mut projects_state = omp_core::sidebar_state::ProjectsState::default();
        projects_state.only_desktop_sessions = false;
        projects_state.save(&dirs).unwrap();
        cx.update(|app| my_gpui_kit::init(app));
        let settings_cell = Rc::new(std::cell::RefCell::new(None));
        let sidebar_cell = Rc::new(std::cell::RefCell::new(None));
        let window: my_gpui_kit::AnyWindowHandle = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(760.0), my_gpui_kit::px(800.0)),
                |window, cx| {
                    let status = crate::StatusSnapshot {
                        app_version: "test".into(),
                        omp_version: "test".into(),
                        omp_executable: None,
                        install_state: crate::InstallState::Missing,
                        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
                        omp_recommended_version: None,
                        omp_minimum_version: None,
                        data_dir: dirs.data_dir().to_path_buf(),
                        log_dir: dirs.log_dir().to_path_buf(),
                        architecture: "x86_64",
                        runtime_arch: "x86_64",
                        runtime_error: None,
                    };
                    let workbench = cx.new(|_| Workbench::new(dirs, status.clone()));
                    let settings_dirs = workbench.read(cx).dirs.clone();
                    let settings = cx
                        .new(|_| crate::settings::state::SettingsState::new(settings_dirs, status));
                    let sidebar = cx.new(|cx| SidebarView::new(workbench, settings.clone(), cx));
                    *settings_cell.borrow_mut() = Some(settings);
                    *sidebar_cell.borrow_mut() = Some(sidebar.clone());
                    my_gpui_kit::component::Root::new(sidebar, window, cx)
                },
            )
            .into();
        let settings = settings_cell.borrow().as_ref().unwrap().clone();
        let sidebar = sidebar_cell.borrow().as_ref().unwrap().clone();
        (temp, settings, sidebar, window)
    }

    fn assert_dialog_centered(
        window: &Window,
        id: &'static str,
        dialog: my_gpui_kit::Bounds<my_gpui_kit::Pixels>,
    ) {
        let viewport = window.viewport_size();
        assert!(
            (dialog.origin.x + dialog.size.width / 2.0 - viewport.width / 2.0).abs()
                < my_gpui_kit::px(2.0),
            "{id} must be horizontally centered: {dialog:?} / {viewport:?}"
        );
        assert!(
            (dialog.origin.y + dialog.size.height / 2.0 - viewport.height / 2.0).abs()
                < my_gpui_kit::px(2.0),
            "{id} must be vertically centered: {dialog:?} / {viewport:?}"
        );
    }

    fn assert_dialog_in_viewport(window: &mut Window, id: &'static str) {
        let viewport = window.viewport_size();
        let dialog = window.find(id).bounds();
        assert!(
            dialog.origin.x >= my_gpui_kit::px(0.0)
                && dialog.origin.y >= my_gpui_kit::px(0.0)
                && dialog.origin.x + dialog.size.width <= viewport.width
                && dialog.origin.y + dialog.size.height <= viewport.height,
            "{id} must stay inside the viewport: {dialog:?} / {viewport:?}"
        );
        assert_dialog_centered(window, id, dialog);
    }

    #[my_gpui_kit::test]
    fn usage_ring_is_centered_and_hover_shows_model_breakdown(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{Modifiers, VisualTestContext};

        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let today = local_today();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.usage = Some(omp_core::usage::UsageStats {
                buckets: vec![
                    omp_core::usage::UsageBucket {
                        date: today.clone(),
                        model: "vendor/deepseek-v4.1-flash".into(),
                        provider: "auto".into(),
                        total: 80,
                        input: 40,
                        output: 40,
                        ..Default::default()
                    },
                    omp_core::usage::UsageBucket {
                        date: today,
                        model: "glm-5.4".into(),
                        provider: "custom".into(),
                        total: 60,
                        input: 30,
                        output: 30,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            });
            sidebar.usage_open = true;
            sidebar.usage_theme = UsageTheme::Classic;
            sidebar.usage_error = None;
            sidebar.usage_loading = false;
            cx.notify();
        });
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(window, cx);
        let ring_bounds = visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            let ring_bounds = window.find("usage-ring").bounds();
            assert_eq!(
                ring_bounds.size,
                my_gpui_kit::size(my_gpui_kit::px(56.0), my_gpui_kit::px(56.0))
            );
            ring_bounds
        });
        visual.simulate_mouse_move(ring_bounds.center(), None, Modifiers::default());
        cx.executor().advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_millis(700));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            assert!(window.try_find("usage-ring-tip-panel").is_some());
            assert!(window.try_find("usage-ring-tip-row-0").is_some());
            assert!(window.try_find("usage-ring-tip-row-1").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn sidebar_awaiting_marker_exposes_label_and_opens_session(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            let sessions = {
                let workbench = sidebar.workbench.clone();
                workbench.update(cx, |workbench, _| {
                    workbench.sessions.push(omp_core::catalog::SessionMeta {
                        id: "await-session".into(),
                        title: "等待确认".into(),
                        cwd: "F:/proj".into(),
                        ..Default::default()
                    });
                    workbench.approvals.push(crate::session_actor::PendingApproval {
                        task_id: "await-session".into(),
                        request: serde_json::json!({"id": "ask-session", "method": "ask"}),
                        received_at_ms: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_millis() as i64,
                    });
                });
                sidebar.workbench.read(cx).sessions.clone()
            };
            seed_sidebar_sessions(sidebar, sessions, cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("awaiting-badge-await-session").is_some());
            assert!(window.try_find("awaiting-stripe-await-session").is_some());
            assert!(window.try_find("open-await-session").is_some());
            window.click("open-await-session", cx);
        })
        .unwrap();
        let active = cx.update(|cx| sidebar.read(cx).workbench.read(cx).active_id.clone());
        assert_eq!(active.as_deref(), Some("await-session"));
    }

    #[my_gpui_kit::test]
    fn sidebar_awaiting_marker_is_static_when_motion_disabled(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        assert!(!cx.update(|cx| my_gpui_kit::motion_enabled(cx)));
        let color: my_gpui_kit::Hsla = gpui::rgb(0xffaa00).into();
        let element = cx.update(|cx| awaiting_marker("static-session".into(), color, cx));
        let _ = element;
        cx.update(|cx| cx.set_reduce_motion(false));
    }

    #[my_gpui_kit::test]
    fn sidebar_settings_help_stats_and_files_use_centered_dialogs(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        for (panel, id) in [
            (Panel::Help, "sidebar-help-dialog"),
            (Panel::Worktree("F:/demo".into()), "sidebar-worktree-dialog"),
        ] {
            sidebar.update(cx, |sidebar, cx| sidebar.open_panel(panel, cx));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
                window.render_frame(cx);
                assert!(window.try_find(id).is_some(), "{id} did not render");
                assert!(window.try_find("sidebar-panel").is_none());
                assert_dialog_in_viewport(window, id);
                assert_dialog_centered(window, id, window.find(id).bounds());
            })
            .unwrap();
        }
    }

    #[my_gpui_kit::test]
    fn sidebar_project_stats_action_opens_workbench_stats_for_project(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| sidebar.project_action("F:/demo", "stats", cx));
        let workbench = cx.update(|cx| sidebar.read(cx).workbench.clone());
        let (open, project) = workbench.update(cx, |workbench, _| {
            (workbench.stats_open, workbench.stats_project.clone())
        });
        assert!(open, "右键「会话统计」打开统计弹窗");
        assert_eq!(project.as_deref(), Some("F:/demo"));
    }

    #[my_gpui_kit::test]
    fn sidebar_prompt_reuses_real_local_prompt_settings(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenPanel(Panel::Prompt("F:/demo".into())), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-prompt-dialog").is_some());
            assert!(window.try_find("settings-search-input").is_some());
            assert!(window.try_find("prompts-panel").is_some());
            assert!(window.try_find("prompt-add").is_some());
            assert_dialog_in_viewport(window, "sidebar-prompt-dialog");
        })
        .unwrap();
        let (domain, page, workspace) = cx.update(|cx| {
            let settings = settings.read(cx);
            (
                settings.domain.clone(),
                settings.page.clone(),
                settings.current_workspace.clone(),
            )
        });
        assert_eq!(domain, "model");
        assert_eq!(page, "model.prompts");
        assert_eq!(workspace, "F:/demo");
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("prompts-panel").is_some());
            assert!(window.try_find("prompt-add").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_cards_are_equal_size_three_per_row(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        sidebar.update(cx, |sidebar, _| {
            sidebar.model.state.projects.insert(
                "F:/long-project".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/long-project".into(),
                    name: Some("一个特别特别长的项目名称用于验证不挤压下次执行时间".into()),
                    ..Default::default()
                },
            );
        });
        for (id, name, prompt) in [
            ("a", "短名", "短提示"),
            (
                "b",
                "一个很长很长的定时任务名称用来测试截断",
                "这是一段很长很长的提示词，用来测试卡片在两行内截断时不会把卡片撑高，也不会让同排其他卡片变矮。这是一段很长很长的提示词，用来测试卡片在两行内截断时不会把卡片撑高，也不会让同排其他卡片变矮。",
            ),
            ("c", "每周重启", "调用 skill"),
            ("d", "第四张", "跨行卡片"),
        ] {
            crate::management::upsert_schedule(
                &dirs,
                crate::management::ScheduleTask {
                    id: id.into(),
                    name: name.into(),
                    cwd: if id == "d" { "F:/long-project" } else { "F:/demo" }.into(),
                    cron: "0 9 * * *".into(),
                    prompt: prompt.into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        let loaded = cx.update(|cx| {
            sidebar
                .read(cx)
                .management
                .schedules
                .as_ref()
                .map(|state| state.tasks.len())
        });
        assert_eq!(loaded, Some(4));
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            let a = window.find("schedule-card-a").bounds();
            let b = window.find("schedule-card-b").bounds();
            let c = window.find("schedule-card-c").bounds();
            let d = window.find("schedule-card-d").bounds();
            assert_eq!(a.origin.y, b.origin.y);
            assert_eq!(b.origin.y, c.origin.y);
            let width_diff = |x: gpui::Pixels, y: gpui::Pixels| (f32::from(x) - f32::from(y)).abs();
            assert!(width_diff(a.size.width, b.size.width) <= 1.0);
            assert!(width_diff(b.size.width, c.size.width) <= 1.0);
            assert!(width_diff(d.size.width, a.size.width) <= 1.0);
            assert_eq!(a.size.height, b.size.height);
            assert_eq!(b.size.height, c.size.height);
            assert_eq!(d.size.height, a.size.height);
            assert!(d.origin.y > a.origin.y);
            let new_schedule = window.find("new-schedule").bounds();
            assert!(window.try_find("check-due").is_none());
            assert!(new_schedule.origin.y < a.origin.y);
            assert!(f32::from(a.size.height) <= 160.0);
            let meta_a = window.find("schedule-meta-a").bounds();
            let meta_b = window.find("schedule-meta-b").bounds();
            let meta_c = window.find("schedule-meta-c").bounds();
            assert_eq!(meta_a.origin.y, meta_b.origin.y);
            assert_eq!(meta_b.origin.y, meta_c.origin.y);
            assert_eq!(meta_a.size.height, meta_b.size.height);
            assert!(meta_a.origin.y + meta_a.size.height <= a.origin.y + a.size.height);
            for (task_id, card) in [("a", a), ("b", b), ("c", c), ("d", d)] {
                let next = window.find(format!("schedule-next-{task_id}")).bounds();
                let label = window.find(format!("schedule-next-label-{task_id}")).bounds();
                let project = window.find(format!("schedule-project-{task_id}")).bounds();
                assert!(next.origin.x >= card.origin.x);
                assert!(next.origin.x + next.size.width <= card.origin.x + card.size.width);
                assert!(label.origin.x >= next.origin.x);
                assert!(label.size.width > gpui::px(0.0));
                assert!(label.origin.x + label.size.width <= project.origin.x);
                assert!(project.origin.x + project.size.width <= next.origin.x + next.size.width);
                assert!(f32::from(project.size.width) <= f32::from(next.size.width) * 0.4 + 1.0);
            }
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_editor_puts_optimize_under_prompt_and_uses_session_model_menus(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        crate::management::save_schedules(
            &dirs,
            &crate::management::SchedulesState {
                tasks: vec![crate::management::ScheduleTask {
                    id: "a".into(),
                    name: "每周清理".into(),
                    cwd: "F:/demo".into(),
                    cron: "0 4 * * 0".into(),
                    prompt: "清理缓存".into(),
                    enabled: true,
                    ..Default::default()
                }],
                runs: Vec::new(),
                idle_tasks: Vec::new(),
            },
        )
        .unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::EditSchedule("a".into()), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("check-due").is_none());
            assert!(window.try_find("new-schedule").is_none());
            assert!(window.try_find("schedule-model-provider-select").is_none());
            assert!(window.try_find("schedule-thinking-select-trigger").is_some());
            window.click("schedule-project-select-trigger", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                window.try_find("schedule-project-select-menu").is_some(),
                "project dropdown menu must open"
            );
            assert!(
                window
                    .try_find("schedule-project-select-menu-search")
                    .is_some(),
                "project dropdown search must render"
            );
            let project_search = window.find("schedule-project-select-menu-search").bounds();
            let project_list = window.find("schedule-project-select-list").bounds();
            assert!(project_search.bottom() <= project_list.top());
            assert!(f32::from(project_list.size.height) <= 400.0);
            window.press("escape", cx);
            window.render_frame(cx);
            let optimize = window.find("optimize-schedule-prompt").bounds();
            let cancel = window.find("cancel-schedule").bounds();
            let save = window.find("save-schedule").bounds();
            assert!(cancel.origin.x < save.origin.x);
            let preset = window.find("schedule-cron-preset-group").bounds();
            assert!(f32::from(preset.size.height) <= 40.0);
            let model = window.find("schedule-model-select-trigger").bounds();
            assert!(
                model.size.width > gpui::px(300.0),
                "model select too narrow: {model:?}"
            );
            assert!(
                optimize.origin.y < model.origin.y,
                "optimize button must stay under the prompt field, above the model row"
            );
            assert!(optimize.origin.y > preset.origin.y);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_history_renders_run_cards_without_list_actions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        crate::management::save_schedules(
            &dirs,
            &crate::management::SchedulesState {
                tasks: vec![crate::management::ScheduleTask {
                    id: "a".into(),
                    name: "每周清理".into(),
                    cwd: "F:/demo".into(),
                    cron: "0 4 * * 0".into(),
                    prompt: "清理缓存".into(),
                    enabled: true,
                    ..Default::default()
                }],
                runs: vec![
                    crate::management::ScheduleRunRecord {
                        id: "run-1".into(),
                        schedule_id: "a".into(),
                        session_id: "session-1".into(),
                        trigger: crate::management::ScheduleTrigger::Manual,
                        started_at: 1_700_000_000_000,
                        ended_at: 1_700_000_022_000,
                        status: crate::management::ScheduleRunStatus::Succeeded,
                        error: String::new(),
                    },
                    crate::management::ScheduleRunRecord {
                        id: "run-2".into(),
                        schedule_id: "a".into(),
                        session_id: String::new(),
                        trigger: crate::management::ScheduleTrigger::Cron,
                        started_at: 1_700_000_100_000,
                        ended_at: 1_700_000_101_000,
                        status: crate::management::ScheduleRunStatus::Failed,
                        error: "启动失败".into(),
                    },
                ],
                idle_tasks: Vec::new(),
            },
        )
        .unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenScheduleHistory("a".into()), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("check-due").is_none());
            assert!(window.try_find("new-schedule").is_none());
            assert!(window.try_find("optimize-schedule-prompt").is_none());
            assert!(window.try_find("schedule-history-run").is_some());
            assert!(window.try_find("schedule-history-back").is_some());
            let run_1 = window.find("schedule-run-run-1").bounds();
            let run_2 = window.find("schedule-run-run-2").bounds();
            assert!(run_2.origin.y < run_1.origin.y);
            assert!(window.try_find("schedule-open-session-run-1").is_some());
            assert!(window.try_find("schedule-open-session-run-2").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn idle_tasks_tab_lists_paginates_and_shows_state_actions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        let mut state = crate::management::SchedulesState::default();
        for index in 0..12u64 {
            let status = match index {
                0 => crate::management::IdleTaskStatus::Succeeded,
                1 => crate::management::IdleTaskStatus::Failed,
                2 => crate::management::IdleTaskStatus::Running,
                _ => crate::management::IdleTaskStatus::Pending,
            };
            state.idle_tasks.push(crate::management::IdleTask {
                id: format!("idle-{index:02}"),
                name: format!("任务 {index}"),
                cwd: "F:/demo".into(),
                prompt: format!("执行 {index}"),
                created_at: 1_700_000_000_000 + (index as i64) * 1000,
                status,
                session_id: if index < 2 {
                    format!("sess-{index}")
                } else {
                    String::new()
                },
                ..Default::default()
            });
        }
        state.idle_tasks.push(crate::management::IdleTask {
            id: "idle-archived".into(),
            name: "已归档".into(),
            cwd: "F:/demo".into(),
            prompt: "旧任务".into(),
            created_at: 1_700_000_000_000,
            archived: true,
            status: crate::management::IdleTaskStatus::Succeeded,
            ..Default::default()
        });
        crate::management::save_schedules(&dirs, &state).unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).workbench.read(cx).idle_badges),
            (9, 2)
        );
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::TaskTab(TaskTab::Idle), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("idle-task-idle-00").is_some());
            assert!(window.try_find("idle-task-idle-09").is_some());
            assert!(window.try_find("idle-task-idle-10").is_none());
            assert!(window.try_find("idle-task-idle-archived").is_none());
            assert!(window.try_find("idle-run-idle-00").is_none());
            assert!(window.try_find("idle-continue-idle-00").is_some());
            assert!(window.try_find("idle-result-idle-00").is_some());
            assert!(window.try_find("idle-run-idle-01").is_some());
            assert!(window.try_find("idle-run-idle-02").is_none());
            assert!(window.try_find("idle-archive-idle-02").is_none());
            // idle-00 操作列最宽（继续对话/查看结果/删除/归档），不得撑出所在行。
            let row = window.find("idle-task-idle-00").bounds();
            assert!(window.find("idle-archive-idle-00").bounds().right() <= row.right());
            assert!(window.try_find("idle-pagination").is_some());
            window.click("idle-pagination-next", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-task-idle-10").is_some());
            assert!(window.try_find("idle-task-idle-00").is_none());
        })
        .unwrap();
        // 开关开=有效：idle-10 未闲置（开关开），点一下变关，落盘 paused=true。
        cx.update_window(window, |_, window, cx| window.click("idle-paused-idle-10", cx))
            .unwrap();
        cx.run_until_parked();
        assert!(
            crate::management::load_schedules(&dirs)
                .unwrap()
                .idle_tasks
                .iter()
                .find(|task| task.id == "idle-10")
                .is_some_and(|task| task.paused)
        );
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenIdleHistory, cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-task-idle-archived").is_some());
            assert!(window.try_find("idle-task-idle-00").is_none());
            assert!(window.try_find("idle-run-idle-archived").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn recycle_panel_filters_by_kind_and_project(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms();
        sidebar.update(cx, |sidebar, cx| {
            for (path, name, archived_at) in [
                ("F:/alpha", "Alpha", None),
                ("F:/beta", "Beta", None),
                ("F:/gamma", "Gamma", Some(now)),
            ] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        name: Some(name.into()),
                        archived_at,
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.archived_sessions = vec![
                omp_core::sidebar_state::ArchivedSession {
                    id: "alpha-1".into(),
                    title: "修复登录 Bug".into(),
                    cwd: "F:/alpha".into(),
                    file: String::new(),
                    archived_at: now,
                },
                omp_core::sidebar_state::ArchivedSession {
                    id: "beta-2".into(),
                    title: "写文档".into(),
                    cwd: "F:/beta".into(),
                    file: String::new(),
                    archived_at: now,
                },
            ];
            sidebar.open_panel(Panel::Recycle, cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-recycle-dialog").is_some());
            assert!(window.try_find("restore-alpha-1").is_some());
            assert!(window.try_find("restore-beta-2").is_some());
            assert!(window.try_find("restore-project-F:/gamma").is_some());
            let panel = window.find("recycle-panel").bounds();
            assert!(panel.size.width <= my_gpui_kit::px(720.0));
            assert!(panel.size.height <= my_gpui_kit::px(500.0));
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::RecycleKind(RecycleKind::Projects), cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("restore-project-F:/gamma").is_some());
            assert!(window.try_find("restore-alpha-1").is_none());
            assert!(window.try_find("restore-beta-2").is_none());
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::RecycleKind(RecycleKind::Sessions), cx);
            sidebar.on_event(SidebarEvent::RecycleProject(Some("F:/alpha".into())), cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("restore-alpha-1").is_some());
            assert!(window.try_find("restore-beta-2").is_none());
            assert!(window.try_find("restore-project-F:/gamma").is_none());
        })
        .unwrap();
    }

    #[test]
    fn collapsed_preview_keeps_all_active_when_over_six() {
        let tasks: Vec<omp_core::catalog::SessionMeta> = (0..8)
            .map(|index| omp_core::catalog::SessionMeta {
                id: format!("s{index}"),
                ..Default::default()
            })
            .collect();
        let active = [true, true, true, true, true, true, true, false];
        let shown = preview_tasks(&tasks, &active, false, false);
        assert_eq!(shown.len(), 7);
        assert!(shown.iter().all(|task| task.id != "s7"));
        // 一个停止运行：回到最新 6 条
        let active = [true, true, true, true, true, true, false, false];
        assert_eq!(preview_tasks(&tasks, &active, false, false).len(), 6);
        // 展开后全量
        assert_eq!(preview_tasks(&tasks, &active, true, false).len(), 8);
    }

    #[test]
    fn management_status_and_time_are_readable() {
        assert_eq!(
            schedule_status(crate::management::ScheduleRunStatus::Failed),
            "失败"
        );
        assert_eq!(format_time(0), "从未");
        assert_eq!(flow_kind(crate::management::FlowKind::Workflow), "工作流");
        assert_eq!(flow_scope(crate::management::FlowScope::Project), "项目");
    }

    fn seed_sidebar_sessions(
        sidebar: &mut SidebarView,
        mut sessions: Vec<omp_core::catalog::SessionMeta>,
        cx: &mut Context<SidebarView>,
    ) {
        // 并行全量测试时，Workbench 的 actor 线程可能在 SidebarView::new 之前写入桌面会话基线，
        // 令 desktop_filter_active 变真；种子会话必须标记为桌面自有，否则会被过滤掉。
        for session in &mut sessions {
            session.owned = true;
        }
        sidebar.model.state.projects.insert(
            "F:/proj".into(),
            omp_core::sidebar_state::ProjectMeta {
                path: "F:/proj".into(),
                ..Default::default()
            },
        );
        sidebar.model.sessions = sessions;
        sidebar.view = View::Project;
        cx.notify();
    }

    #[my_gpui_kit::test]
    fn session_rows_keep_columns_aligned_and_reserve_tail_slot(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![
                    omp_core::catalog::SessionMeta {
                        id: "a".into(),
                        title: "运行中的会话".into(),
                        cwd: "F:/proj".into(),
                        modified: now,
                        ..Default::default()
                    },
                    omp_core::catalog::SessionMeta {
                        id: "b".into(),
                        title: "普通会话".into(),
                        cwd: "F:/proj".into(),
                        modified: now - 1000.0,
                        ..Default::default()
                    },
                ],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.running.insert("a".into(), true);
                workbench.keep_alive.insert("a".into());
                workbench.alive.insert("a".into());
                workbench.alive.insert("b".into());
                workbench.active_id = Some("b".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let row_a = window.find("session-a").bounds();
            let row_b = window.find("session-b").bounds();
            assert!(
                (f32::from(row_a.size.height) - 28.0).abs() <= 1.0,
                "row a height {}",
                f32::from(row_a.size.height)
            );
            assert!(
                (f32::from(row_b.size.height) - 28.0).abs() <= 1.0,
                "row b height {}",
                f32::from(row_b.size.height)
            );
            let title_a = window.find("session-title-a").bounds();
            let title_b = window.find("session-title-b").bounds();
            assert!(
                (f32::from(title_a.origin.x) - f32::from(title_b.origin.x)).abs() <= 1.0,
                "titles start at different x: {title_a:?} / {title_b:?}"
            );
            assert!(title_a.origin.x > row_a.origin.x);
            let time_a = window.find("session-time-a").bounds();
            let time_b = window.find("session-time-b").bounds();
            let right = |b: my_gpui_kit::Bounds<my_gpui_kit::Pixels>| {
                f32::from(b.origin.x + b.size.width)
            };
            assert!(
                (right(time_a) - right(time_b)).abs() <= 1.0,
                "time right edges differ: {time_a:?} / {time_b:?}"
            );
            let tail_a = window.find("session-tail-a").bounds();
            let tail_b = window.find("session-tail-b").bounds();
            assert!((f32::from(tail_a.size.width) - 24.0).abs() <= 1.0);
            assert!((f32::from(tail_b.size.width) - 24.0).abs() <= 1.0);
            assert!(
                (f32::from(tail_a.origin.x) - f32::from(tail_b.origin.x)).abs() <= 1.0
            );
            assert!(window.try_find("session-stop-a").is_some());
            assert!(window.try_find("session-stop-b").is_none());
            assert!(window.try_find("session-close-a").is_none());
            assert!(window.try_find("session-close-b").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn session_close_button_clears_alive(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.alive.insert("b".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-close-b").is_some());
            window.click("session-close-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (alive, active, live) = cx.update(|cx| {
            let wb = sidebar.read(cx).workbench.read(cx);
            (
                wb.alive.contains("b"),
                wb.active_id.clone(),
                wb.is_session_live("b"),
            )
        });
        assert!(!alive, "会话关闭后仍标记存活");
        assert_eq!(active, None, "点关闭按钮不应加载该会话");
        assert!(!live, "点关闭按钮不应把该会话重新拉起");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("session-close-b").is_none(),
                "关闭后仍渲染关闭按钮"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn running_stop_button_stops_without_opening_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "r".into(),
                    title: "运行中会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.running.insert("r".into(), true);
                workbench.alive.insert("r".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-stop-r").is_some());
            window.click("session-stop-r", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (active, running) = cx.update(|cx| {
            let wb = sidebar.read(cx).workbench.read(cx);
            (
                wb.active_id.clone(),
                wb.running.get("r").copied().unwrap_or(false),
            )
        });
        assert_eq!(active, None, "点停止按钮不应加载该会话");
        assert!(!running, "停止按钮应结束运行态");
    }

    #[my_gpui_kit::test]
    fn right_click_opens_context_menu_without_opening_session(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            window.right_click("open-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (active, menu) = cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            (
                sidebar.workbench.read(cx).active_id.clone(),
                sidebar.context_menu.clone(),
            )
        });
        assert_eq!(active, None, "右键会话行不应加载该会话");
        assert!(menu.is_some(), "右键应打开会话菜单");
    }

    #[my_gpui_kit::test]
    fn status_dot_states_follow_process_liveness(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            let mut transcript = omp_core::session_transcript::Transcript::default();
            transcript.messages.push(omp_core::session_transcript::TranscriptMessage {
                role: "assistant".into(),
                ..Default::default()
            });
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.alive.insert("done-alive".into());
                workbench.transcripts.insert("done-alive".into(), transcript.clone());
                workbench.transcripts.insert("done-dead".into(), transcript);
                workbench.running.insert("busy".into(), true);
                workbench.run_state.transition(
                    "crashed",
                    omp_core::session_run_state::RunPhase::Crashed,
                    "崩了",
                    1,
                    now_ms(),
                );
            });
            assert_eq!(sidebar.run_state("done-alive", cx), SessionRunState::Done);
            assert_eq!(sidebar.run_state("done-dead", cx), SessionRunState::Stopped);
            assert_eq!(sidebar.run_state("busy", cx), SessionRunState::Running);
            assert_eq!(sidebar.run_state("crashed", cx), SessionRunState::Failed);
        });
    }

    #[my_gpui_kit::test]
    fn time_view_shows_project_name_under_title(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/proj".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/proj".into(),
                    name: Some("我的项目".into()),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![omp_core::catalog::SessionMeta {
                id: "a".into(),
                title: "普通会话".into(),
                cwd: "F:/proj".into(),
                modified: now,
                ..Default::default()
            }];
            sidebar.view = View::Time;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let row = window.find("session-a").bounds();
            let title = window.find("session-title-a").bounds();
            let project = window.find("session-project-a").bounds();
            assert_eq!(
                window.find("open-a").label(),
                Some("普通会话 · 我的项目")
            );
            assert!(
                f32::from(row.size.height) >= 40.0,
                "row height {}",
                f32::from(row.size.height)
            );
            assert!(
                f32::from(project.origin.y)
                    >= f32::from(title.origin.y) + f32::from(title.size.height) - 1.0,
                "project name should sit under title: {title:?} / {project:?}"
            );
            assert!(
                (f32::from(project.origin.x) - f32::from(title.origin.x)).abs() <= 1.0,
                "project name x differs from title x: {title:?} / {project:?}"
            );
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.view = View::Project;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-project-a").is_none());
            assert_eq!(window.find("open-a").label(), Some("普通会话"));
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn tag_view_labels_untagged_and_aligns_left(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/proj".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/proj".into(),
                    name: Some("我的项目".into()),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![omp_core::catalog::SessionMeta {
                id: "a".into(),
                title: "普通会话".into(),
                cwd: "F:/proj".into(),
                modified: now,
                ..Default::default()
            }];
            sidebar.view = View::Tag;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let header = window.find("tag-__untagged__");
            assert_eq!(header.label(), Some("无标签"));
            let header_bounds = header.bounds();
            let label_bounds = window.find("tag-label-__untagged__").bounds();
            assert!(
                f32::from(label_bounds.origin.x) - f32::from(header_bounds.origin.x) < 40.0,
                "tag header should be left aligned: {header_bounds:?} / {label_bounds:?}"
            );
            assert!(
                f32::from(header_bounds.size.width) >= 200.0,
                "tag header should span the sidebar: {header_bounds:?}"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn compact_context_menu_groups_and_dispatches_selection(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            window.right_click("session-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_some());
            let menu = window.find("project-context-menu").bounds();
            let viewport = window.viewport_size();
            assert!(
                (f32::from(menu.size.width) - 188.0).abs() <= 1.0,
                "menu width {}",
                f32::from(menu.size.width)
            );
            assert!(
                menu.origin.x >= px(0.0)
                    && menu.origin.y >= px(0.0)
                    && menu.origin.x + menu.size.width <= viewport.width
                    && menu.origin.y + menu.size.height <= viewport.height,
                "menu must stay inside the viewport: {menu:?} / {viewport:?}"
            );
            let row = window.find("project-context-menu-item-label").bounds();
            assert!(
                (f32::from(row.size.height) - 28.0).abs() <= 1.0,
                "menu row height {}",
                f32::from(row.size.height)
            );
            window.click("project-context-menu-item-label", cx);
            assert!(window.try_find("project-context-menu-submenu").is_some());
            window.click("project-context-menu-sub-label:0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_none());
            assert!(window.try_find("project-context-menu-submenu").is_none());
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).model.state.session_labels.get("b").copied()),
            Some(LabelColor::Red)
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.right_click("session-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_some());
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn session_row_click_opens_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![
                    omp_core::catalog::SessionMeta {
                        id: "a".into(),
                        title: "会话 A".into(),
                        cwd: "F:/proj".into(),
                        modified: now,
                        ..Default::default()
                    },
                    omp_core::catalog::SessionMeta {
                        id: "b".into(),
                        title: "会话 B".into(),
                        cwd: "F:/proj".into(),
                        modified: now - 1000.0,
                        ..Default::default()
                    },
                ],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.click("open-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).workbench.read(cx).active_id.clone()),
            Some("b".to_string())
        );
    }

    /// 改名写回侧栏状态后，sync_sessions 必须把会话行与名称覆盖一起刷新。
    #[my_gpui_kit::test]
    fn sync_sessions_picks_up_renamed_session_title(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        let workbench = cx.update(|cx| sidebar.read(cx).workbench.clone());
        cx.update(|cx| {
            workbench.update(cx, |wb, cx| {
                wb.sessions.push(omp_core::catalog::SessionMeta {
                    id: "s-rename".into(),
                    title: "新会话".into(),
                    cwd: "F:/proj".into(),
                    ..Default::default()
                });
                wb.rename("s-rename".into(), "排查子智能体".into(), cx);
            });
        });
        cx.update(|cx| sidebar.update(cx, |sidebar, cx| sidebar.sync_sessions(cx)));
        cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            let row = sidebar
                .model
                .sessions
                .iter()
                .find(|session| session.id == "s-rename")
                .unwrap();
            assert_eq!(row.title, "排查子智能体");
            assert_eq!(
                sidebar.model.state.session_names.get("s-rename").map(String::as_str),
                Some("排查子智能体")
            );
        });
    }

    #[my_gpui_kit::test]
    fn projects_reorder_by_dragging(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/alpha".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/alpha".into(),
                    ..Default::default()
                },
            );
            sidebar.model.state.projects.insert(
                "F:/beta".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/beta".into(),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![
                omp_core::catalog::SessionMeta {
                    id: "s1".into(),
                    title: "甲的会话".into(),
                    cwd: "F:/alpha".into(),
                    modified: now,
                    ..Default::default()
                },
                omp_core::catalog::SessionMeta {
                    id: "s2".into(),
                    title: "乙的会话".into(),
                    cwd: "F:/beta".into(),
                    modified: now - 1000.0,
                    ..Default::default()
                },
            ];
            sidebar.model.state.project_order = vec![
                "F:/hidden".into(),
                "F:/alpha".into(),
                "F:/beta".into(),
            ];
            sidebar.view = View::Project;
            cx.notify();
        });
        cx.run_until_parked();
        let before: Vec<String> = cx.update(|cx| {
            sidebar
                .read(cx)
                .model
                .groups()
                .into_iter()
                .map(|group| group.cwd)
                .collect()
        });
        assert_eq!(before, vec!["F:/alpha".to_string(), "F:/beta".to_string()]);
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let alpha = window.find("group-F:/alpha").bounds();
            let beta = window.find("group-F:/beta").bounds();
            // 整行可拖：从项目名区域起拖，不再要求精确命中 12px 的手柄图标。
            let from = my_gpui_kit::point(
                alpha.origin.x + alpha.size.width * 0.5,
                alpha.origin.y + alpha.size.height * 0.5,
            );
            let to = my_gpui_kit::point(
                beta.origin.x + beta.size.width * 0.5,
                beta.origin.y + beta.size.height * 0.5,
            );
            window.drag(from, to, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).model.state.project_order.clone()),
            vec![
                "F:/hidden".to_string(),
                "F:/beta".to_string(),
                "F:/alpha".to_string()
            ]
        );
    }

    #[my_gpui_kit::test]
    fn dragging_project_across_pinned_section_follows_target_section(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            for path in ["F:/pinned", "F:/plain"] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.project_order =
                vec!["F:/pinned".into(), "F:/plain".into()];
            sidebar
                .model
                .state
                .pinned_projects
                .insert("F:/pinned".into(), true);
            sidebar.move_project("F:/plain".into(), "F:/pinned".into(), cx);
        });
        let order = cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            (
                sidebar
                    .model
                    .groups()
                    .into_iter()
                    .map(|group| group.cwd)
                    .collect::<Vec<_>>(),
                sidebar.model.is_project_pinned("F:/plain"),
            )
        });
        assert_eq!(order.0, vec!["F:/plain".to_string(), "F:/pinned".to_string()]);
        assert!(order.1, "拖进置顶段后跟随目标段置顶");
    }

    #[my_gpui_kit::test]
    fn tag_projects_reorder_by_dragging_initializes_order(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            for path in ["F:/alpha", "F:/beta"] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        tags: Some(vec!["工作".into()]),
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.project_order = vec!["F:/alpha".into(), "F:/beta".into()];
            sidebar.view = View::Tag;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let alpha = window.find("group-F:/alpha").bounds();
            let beta = window.find("group-F:/beta").bounds();
            let from = my_gpui_kit::point(
                alpha.origin.x + alpha.size.width * 0.5,
                alpha.origin.y + alpha.size.height * 0.5,
            );
            let to = my_gpui_kit::point(
                beta.origin.x + beta.size.width * 0.5,
                beta.origin.y + beta.size.height * 0.5,
            );
            window.drag(from, to, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| {
                sidebar
                    .read(cx)
                    .model
                    .state
                    .tag_project_order
                    .get("工作")
                    .cloned()
            }),
            Some(vec!["F:/beta".to_string(), "F:/alpha".to_string()])
        );
    }

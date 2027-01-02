use super::*;
use super::tools::*;
use super::tool_args::*;
use super::turn_plan::*;
use super::markdown::*;


    use my_gpui_kit::test::TestWindowExt as _;
    use serde_json::json;

    #[my_gpui_kit::test]
    pub(super) fn plan_blocks_accept_annotations(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::{size, AnyWindowHandle};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-plan-annotate-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "帮我做个计划".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                created_at: base + 1_000,
                completed_at: Some(base + 5_000),
                ..Default::default()
            },
        ];
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "计划批注".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            for id in [
                "plan-block-a1-1",
                "plan-block-a1-2",
                "plan-annotate-a1",
                "plan-annotate-send-a1",
                "plan-note-global-a1",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("plan-block-a1-2", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update(|cx| {
            let wb = workbench.read(cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .expect("点击块后应有批注草稿");
            assert!(draft.blocks.contains_key(&2));
            assert_eq!(draft.blocks.get(&2).unwrap().excerpt, "- 第一步 - 第二步");
        });
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("plan-note-a1-2").is_some(),
                "点击后应出现批注条目"
            );
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("plan-block-a1-1", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update(|cx| {
            let wb = workbench.read(cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .unwrap();
            assert!(draft.blocks.contains_key(&1));
            assert!(draft.blocks.contains_key(&2));
        });
    }

    #[test]
    pub(super) fn blob_image_uri_resolves_from_blobs_dir() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = dir.path().join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
            .unwrap();
        std::fs::write(blobs.join("abc123"), &png).unwrap();
        assert!(decode_image("blob:sha256:abc123", Some(&blobs)).is_some());
        assert!(decode_image("blob:sha256:../secret", Some(&blobs)).is_none());
    }

    #[test]
    pub(super) fn local_image_path_decodes_for_browser_screenshots() {
        let dir = tempfile::tempdir().unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
            .unwrap();
        let path = dir.path().join("shot.png");
        std::fs::write(&path, &png).unwrap();
        assert!(decode_image(path.to_string_lossy().as_ref(), None).is_some());
        assert!(decode_image("relative/shot.png", None).is_none());
        assert!(decode_image(dir.path().to_string_lossy().as_ref(), None).is_none());
    }

    #[test]
    pub(super) fn summary_prefers_path_then_command() {
        assert_eq!(
            tool_summary(
                "Edit",
                Some(&json!({"file_path": "src/a.rs", "command": "x"}))
            ),
            "src/a.rs"
        );
        assert_eq!(
            tool_summary("Bash", Some(&json!({"command": "cargo test\nmore"}))),
            "cargo test"
        );
        assert_eq!(tool_summary("Read", None), "Read");
    }

    #[test]
    pub(super) fn edit_stats_reads_both_formats() {
        assert_eq!(edit_stats("done +12 -3"), Some((12, 3)));
        assert_eq!(
            edit_stats("1 file changed, 4 insertions(+), 2 deletions(-)"),
            Some((4, 2))
        );
        assert_eq!(edit_stats("no numbers here"), None);
    }

    #[test]
    pub(super) fn short_name_drops_namespace() {
        assert_eq!(short_tool_name("mcp.server.read_file"), "read_file");
        assert_eq!(short_tool_name("Bash"), "Bash");
    }

    #[test]
    pub(super) fn background_job_tool_stays_running_and_ticks() {
        let mut message = TranscriptMessage {
            id: "t-bg".into(),
            tool_name: Some("Bash".into()),
            tool_status: Some("success".into()),
            created_at: 1_000,
            completed_at: Some(61_000),
            duration_ms: Some(60_000),
            background_job: true,
            ..Default::default()
        };
        assert_eq!(tool_status_of(&message), ToolStatus::Running);
        assert_eq!(
            tool_elapsed(&message, true, 62_000).as_deref(),
            Some("1m01s")
        );

        message.background_job = false;
        assert_eq!(tool_status_of(&message), ToolStatus::Success);
        assert_eq!(
            tool_elapsed(&message, true, 62_000).as_deref(),
            Some("1m00s")
        );
    }

    #[test]
    pub(super) fn tool_categories_match_tauri_rules() {
        assert_eq!(tool_category_of("bash"), ToolCategory::Terminal);
        assert_eq!(tool_category_of("todo_write"), ToolCategory::Other);
        assert_eq!(tool_category_of("apply_patch"), ToolCategory::Edit);
        assert_eq!(tool_category_of("read_file"), ToolCategory::Read);
        assert_eq!(tool_category_of("web_search"), ToolCategory::Web);
        assert_eq!(tool_category_of("grep"), ToolCategory::Search);
        assert_eq!(tool_category_of("subagent"), ToolCategory::Agent);
        assert_eq!(tool_category_of("media.image.gen"), ToolCategory::Media);
        assert_eq!(tool_category_of("media.image.edit"), ToolCategory::Media);
        assert_eq!(tool_category_of("media.speech.speak"), ToolCategory::Media);
        assert_eq!(tool_category_of("unknown_tool"), ToolCategory::Other);
    }

    #[test]
    pub(super) fn tool_headline_and_added_lines_follow_tauri() {
        let mut message = TranscriptMessage {
            id: "t1".into(),
            role: "assistant".into(),
            tool_name: Some("edit".into()),
            tool_status: Some("success".into()),
            tool_args: Some(json!({"file_path": "src/a.rs", "new_string": "a\nb\nc"})),
            ..Default::default()
        };
        assert_eq!(tool_headline(&message, ToolCategory::Edit, None), "a.rs");
        assert_eq!(added_lines(&message, ToolCategory::Edit, ToolStatus::Success), Some(3));
        message.is_error = true;
        message.tool_result = "first line\nsecond".into();
        assert_eq!(tool_headline(&message, ToolCategory::Edit, None), "first line");
        assert_eq!(added_lines(&message, ToolCategory::Edit, ToolStatus::Error), None);
    }

    #[test]
    pub(super) fn ask_pairs_parse_questions_and_answers() {
        let message = TranscriptMessage {
            id: "ask1".into(),
            role: "assistant".into(),
            tool_name: Some("ask".into()),
            tool_status: Some("success".into()),
            tool_args: Some(json!({
                "questions": [
                    {"id": "q1", "question": "方向？"},
                    {"id": "q2", "question": "功能？"}
                ]
            })),
            tool_result: json!({"answers": [
                {"id": "q1", "selectedOptions": ["左"]},
                {"id": "q2", "selectedOptions": [], "customInput": "自由文本"}
            ]})
            .to_string(),
            ..Default::default()
        };
        let pairs = ask_pairs(&message).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].answer, "左");
        assert_eq!(pairs[1].answer, "自由文本");
    }

    #[test]
    pub(super) fn ask_pairs_fall_back_when_output_is_not_answers() {
        let message = TranscriptMessage {
            id: "ask2".into(),
            role: "assistant".into(),
            tool_name: Some("ask".into()),
            tool_status: Some("error".into()),
            tool_args: Some(json!({"question": "继续？"})),
            tool_result: "plain error text".into(),
            ..Default::default()
        };
        assert!(ask_pairs(&message).is_none());
    }

    #[test]
    pub(super) fn long_prose_folding_respects_thresholds_and_structure() {
        let short = "hello";
        assert!(!prose_is_long(short));
        let long = "x".repeat(8001);
        assert!(prose_is_long(&long));
        let many_lines = (0..121).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        assert!(prose_is_long(&many_lines));
        assert!(!is_structured_doc("## 标题\n\n正文"));
        assert!(is_structured_doc("## 标题\n\n- 列表项"));
        assert!(is_structured_doc("## 标题一\n\n## 标题二"));
        let doc = "## 标题\n\n正文\n\n```\ncode\n```";
        assert_eq!(markdown_segments(doc).len(), 3);
        assert_eq!(markdown_preview(doc), "## 标题\n\n正文");
        let fenced = "before\n```\na\n\nb\n```\nafter";
        assert_eq!(strip_code_fences(fenced).trim(), "before\nafter");
    }

    #[my_gpui_kit::test]
    pub(super) fn renders_status_plan_tools_and_turn_summary(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.thinking_level = Some("high".into());
        transcript.context_tokens = Some(12_000);
        transcript.context_window = Some(80_000);
        transcript.context_percent = Some(15.0);
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "帮我优化会话窗口".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "t1".into(),
                role: "tool".into(),
                text: "读取完成".into(),
                tool_name: Some("read_file".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"path": "src/main.rs"})),
                tool_result: "fn main() {}".into(),
                created_at: base + 100,
                completed_at: Some(base + 400),
                duration_ms: Some(300),
                ..Default::default()
            },
            TranscriptMessage {
                id: "t2".into(),
                role: "tool".into(),
                text: "检查完成".into(),
                tool_name: Some("shell".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"command": "cargo check"})),
                tool_result: "ok".into(),
                created_at: base + 500,
                completed_at: Some(base + 900),
                duration_ms: Some(400),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                created_at: base + 1_000,
                completed_at: Some(base + 5_000),
                usage: Some(420),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "会话窗口优化".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        // 虚拟列表第一帧测量行高，第二帧才把可见行登记到测试树。
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            if let Ok(path) = std::env::var("GPUI_TRANSCRIPT_SCREENSHOT") {
                if let Ok(image) = window.render_to_image() {
                    let _ = image.save(path);
                }
            }
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            for id in [
                "transcript-status-bar",
                "msg-u1",
                "msg-a1",
                "turn-fold-u1",
                "plan-a1",
                "plan-confirm-a1",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
            assert!(
                window.try_find("tool-group-tools:t1").is_none(),
                "完成后过程默认折叠"
            );
            assert!(window.try_find("transcript-running-status").is_none());
            window.click("turn-fold-u1", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("tool-group-tools:t1").is_some(),
                "点击摘要行后应展开过程"
            );
        })
        .unwrap();

        // 渲染租约内构建灯箱不得自读 TranscriptView（否则 entity_map 双重租约 panic）。
        let transcript_view = cx.new(|cx| TranscriptView::new(workbench.clone(), window, cx));
        transcript_view.update(cx, |view, cx| {
            let cache: ImageCache = Rc::new(RefCell::new(HashMap::new()));
            let _ = lightbox_overlay(
                "blob:sha256:abc",
                1.0,
                (0.0, 0.0),
                (960.0, 720.0),
                cx.entity(),
                &cache,
                cx,
            );
            // 灯箱缩放/平移状态：倍率夹取、中心锚点缩放、双击切换、拖拽累积。
            view.open_image("blob:sha256:abc", cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            view.zoom_lightbox(2.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 2.0);
            view.begin_lightbox_drag(10.0, 20.0, 1, cx);
            view.drag_lightbox(30.0, 45.0, true, cx);
            view.end_lightbox_drag(cx);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (20.0, 25.0));
            view.zoom_lightbox(2.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (40.0, 50.0));
            view.zoom_lightbox(100.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, LIGHTBOX_MAX_SCALE);
            view.reset_lightbox_view(cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (0.0, 0.0));
            view.begin_lightbox_drag(0.0, 0.0, 2, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 2.0);
            view.begin_lightbox_drag(0.0, 0.0, 2, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            view.close_lightbox(cx);
            assert!(!view.lightbox_open());
        });
    }

    #[test]
    pub(super) fn 等待占位行覆盖重试倒计时重试中恢复与顾问追赶() {
        let mut transcript = Transcript::default();
        assert_eq!(waiting_data(&transcript).label, "思考中");
        transcript.retry_in_flight = true;
        assert_eq!(waiting_data(&transcript).label, "正在重试…");
        transcript.retry_in_flight = false;
        transcript.retry_deadline = Some(now_ms() + 4_000);
        let label = waiting_data(&transcript).label;
        assert!(label.ends_with("秒后重试"), "unexpected label: {label}");
        transcript.retry_deadline = None;
        transcript.retrying = true;
        transcript.retry_attempt = Some(1);
        transcript.retry_max = Some(3);
        assert_eq!(waiting_data(&transcript).label, "正在重试（第 1/3 次）");
        transcript.retrying = false;
        transcript.recovery_phase = Some("recovering".into());
        assert_eq!(waiting_data(&transcript).label, "正在恢复会话…");
        transcript.recovery_phase = Some("failed".into());
        assert!(waiting_data(&transcript).warning);
        transcript.recovery_phase = None;
        transcript.advisor_catchup = true;
        assert_eq!(waiting_data(&transcript).label, "顾问追赶中…");
    }

    #[test]
    pub(super) fn 截断摘要包含省略行数字节与最小化过滤() {
        let truncation = ToolTruncation {
            truncated_by: Some("lines".into()),
            total_lines: Some(200),
            output_lines: Some(50),
            elided_lines: Some(150),
            elided_bytes: Some(2048),
            column_truncated_lines: Some(3),
            column_max: Some(120),
            minimized: Some(omp_core::session_transcript::ToolMinimized {
                filter: Some("git".into()),
                input_bytes: Some(120_400),
                output_bytes: Some(3_200),
            }),
            ..Default::default()
        };
        let summary = truncation_summary(&truncation);
        assert!(summary.contains("省略 150 行"));
        assert!(summary.contains("省略 2048 字节"));
        assert!(summary.contains("按行截断"));
        assert!(summary.contains("3 行超宽被裁"));
        assert!(summary.contains("最小化过滤（git）"));
        let empty = truncation_summary(&ToolTruncation::default());
        assert_eq!(empty, "输出已被截断");
    }

    #[test]
    pub(super) fn 工具耗时优先使用开始与结束时刻() {
        let message = TranscriptMessage {
            tool_name: Some("bash".into()),
            tool_status: Some("success".into()),
            created_at: 100,
            started_at: Some(500),
            ended_at: Some(1500),
            ..Default::default()
        };
        assert_eq!(tool_elapsed(&message, false, 9999).as_deref(), Some("1.0s"));
        let running = TranscriptMessage {
            tool_status: Some("running".into()),
            created_at: 100,
            started_at: Some(1_000),
            ..Default::default()
        };
        assert_eq!(
            tool_elapsed(&running, true, 3_500).as_deref(),
            Some("2.5s")
        );
        let fallback = TranscriptMessage {
            tool_status: Some("running".into()),
            created_at: 2_000,
            ..Default::default()
        };
        assert_eq!(
            tool_elapsed(&fallback, true, 3_000).as_deref(),
            Some("1.0s")
        );
    }

    #[my_gpui_kit::test]
    pub(super) fn 长输出展开全文点击后显示输出内容(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let long_output = (0..40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "检查输出".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "检查完成".into(),
                created_at: base + 100,
                completed_at: Some(base + 500),
                ..Default::default()
            },
            TranscriptMessage {
                id: "t1".into(),
                role: "tool".into(),
                tool_name: Some("shell".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"command": "x"})),
                tool_result: long_output,
                created_at: base + 600,
                completed_at: Some(base + 900),
                duration_ms: Some(300),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "输出展开".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("tool-output-t1").is_none(),
                "工具卡默认收起"
            );
            window.click("tool-header-t1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("tool-output-toggle-t1").is_some(),
                "缺少展开按钮"
            );
            assert!(
                window.try_find("tool-output-t1").is_none(),
                "长输出应默认折叠"
            );
            window.click("tool-output-toggle-t1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("tool-output-t1").is_some(),
                "点击展开后应显示输出"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(super) fn 复制按钮只在有正文的助手消息上渲染并写入剪贴板(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "a-think".into(),
                role: "assistant".into(),
                thinking: "只有思考过程".into(),
                created_at: base,
                completed_at: Some(base + 500),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a-text".into(),
                role: "assistant".into(),
                text: "可以复制的正文".into(),
                created_at: base + 600,
                completed_at: Some(base + 1_000),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "复制按钮".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }

        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("tool-group-tools:a-think").is_some(),
                "缺少思考步骤组"
            );
            assert!(
                window.try_find("copy-a-think").is_none(),
                "无正文消息不应渲染复制按钮"
            );
            assert!(
                window.try_find("copy-a-text").is_some(),
                "有正文消息缺少复制按钮"
            );
            window.click("copy-a-text", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let copied = cx.update(|app| app.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("可以复制的正文"));
    }

    #[my_gpui_kit::test]
    pub(super) fn wheel_scroll_streaming_preserves_viewport(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-scroll-stream-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.busy = true;
        let mut messages = Vec::new();
        for i in 0..30 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("第 {i} 个问题：滚动测试"),
                created_at: base + i * 10_000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!(
                    "## 第 {i} 段回答\n\n正文段落 {i}。\n\n- 第一项\n- 第二项\n- 第三项\n\n收尾段落 {i}。"
                ),
                created_at: base + i * 10_000 + 1000,
                completed_at: Some(base + i * 10_000 + 5000),
                ..Default::default()
            });
            if i == 0 {
                messages.push(TranscriptMessage {
                    id: "t0".into(),
                    role: "tool".into(),
                    tool_name: Some("shell".into()),
                    tool_status: Some("success".into()),
                    tool_args: Some(serde_json::json!({"command": "seq 1 200"})),
                    tool_result: (1..=200)
                        .map(|line| format!("输出行 {line}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    created_at: base + 6000,
                    completed_at: Some(base + 6500),
                    ..Default::default()
                });
            }
        }
        messages.push(TranscriptMessage {
            id: "stream".into(),
            role: "assistant".into(),
            text: "流式正文 ".into(),
            streaming: true,
            created_at: base + 300_000,
            ..Default::default()
        });
        transcript.messages = messages;
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "流式滚动测试".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }
        let anchor = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update_window(window, |_, window, _| {
                ["msg-u29", "msg-a29", "msg-u28", "msg-a28", "msg-u27"]
                    .into_iter()
                    .find_map(|id| {
                        window
                            .try_find(id)
                            .map(|bounds| (id.to_string(), bounds.bounds().origin.y))
                    })
                    .expect("视口内应有消息")
            })
            .unwrap()
        };
        let wheel = |cx: &mut my_gpui_kit::TestAppContext, lines: f32| {
            cx.update_window(window, |_, window, cx| {
                window.dispatch_event(
                    my_gpui_kit::PlatformInput::Scroll(my_gpui_kit::ScrollEvent {
                        position: my_gpui_kit::point(px(640.0), px(430.0)),
                        delta: my_gpui_kit::ScrollDelta::Lines(my_gpui_kit::point(0.0, lines)),
                        modifiers: my_gpui_kit::Modifiers::default(),
                        touch_phase: my_gpui_kit::TouchPhase::Moved,
                        source: my_gpui_kit::ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
            .unwrap();
        };

        wheel(cx, 5.0);
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(16));
            render(cx);
        }
        let before = anchor(cx);

        for i in 0..8 {
            workbench.update(cx, |wb, cx| {
                if let Some(transcript) = wb.transcripts.get_mut("s1") {
                    transcript.messages.last_mut().unwrap().text.push_str("新增流式正文。");
                    transcript.revision += 1;
                }
                cx.notify();
            });
            render(cx);
            let current = anchor(cx);
            assert_eq!(
                current.0, before.0,
                "流式新增行不得把视口拉回底部（第 {i} 次更新）"
            );
            assert!(
                (current.1 - before.1).abs() < px(1.0),
                "流式新增行不得移动当前视口锚点 {}: {:?} -> {:?}",
                before.0,
                before.1,
                current.1
            );
        }

        let before_toggle = anchor(cx);
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("transcript-details-toggle").is_some(),
                "状态条应始终显示详情开关"
            );
            window.click("transcript-details-toggle", cx);
        })
        .unwrap();
        render(cx);
        assert_eq!(
            cx.update(|app| workbench.read(app).session_ui.peek("s1").and_then(|s| s.force_expanded)),
            Some(true)
        );
        let expanded = anchor(cx);
        assert_eq!(expanded.0, before_toggle.0, "展开详情不得丢失当前阅读行");
        assert!(
            (expanded.1 - before_toggle.1).abs() < px(200.0),
            "展开详情不得跳到底部或大幅移动视口: {:?} -> {:?}",
            before_toggle,
            expanded
        );
        cx.update_window(window, |_, window, cx| {
            window.click("transcript-details-toggle", cx);
        })
        .unwrap();
        render(cx);
        assert_eq!(
            cx.update(|app| workbench.read(app).session_ui.peek("s1").and_then(|s| s.force_expanded)),
            Some(false)
        );
        let collapsed = anchor(cx);
        assert_eq!(collapsed.0, before_toggle.0, "收起详情不得丢失当前阅读行");
        assert!(
            (collapsed.1 - before_toggle.1).abs() < px(200.0),
            "收起详情不得跳到底部或大幅移动视口: {:?} -> {:?}",
            before_toggle,
            collapsed
        );

        wheel(cx, -1000.0);
        for _ in 0..30 {
            cx.executor().advance_clock(Duration::from_millis(16));
            render(cx);
        }
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("transcript-back-to-bottom").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(super) fn head_trim_preserves_visible_row_and_follow_tail(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-head-trim-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let view_cell = Rc::new(RefCell::new(None));
        let view_build = view_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                let view = cx.new(|cx| {
                    TranscriptView::new(wb.clone(), window.window_handle(), cx)
                });
                *view_build.borrow_mut() = Some(view.clone());
                my_gpui_kit::component::Root::new(view, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        let view = view_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.busy = true;
        let mut messages = Vec::new();
        for i in 0..220 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("问题 {i}"),
                created_at: base + i * 1000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!("回答 {i}"),
                created_at: base + i * 1000 + 100,
                completed_at: Some(base + i * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.messages = messages;
        transcript.trim_history_window();
        assert_eq!(transcript.messages.len(), 400, "夹具裁剪后应有 400 条消息");
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            wb.active_id = Some("s1".into());
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "窗口裁剪测试".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_cwd = Some(workspace);
            cx.notify();
        });
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }
        assert_eq!(
            workbench.update(cx, |wb, _| wb.transcripts.get("s1").map(|t| t.messages.len())),
            Some(400),
            "窗口应保留 400 条消息"
        );
        let row_count = view.update(cx, |view, _| view.row_count());
        assert!(row_count > 40, "行模型应足够滚动，实际 {row_count}");
        assert_eq!(
            view.update(cx, |view, _| view.list.item_count()),
            row_count,
            "列表应同步行模型"
        );
        view.update(cx, |view, cx| {
            view.list.pause_following_tail();
            view.list.scroll_to(ListOffset {
                item_ix: 40,
                offset_in_item: px(0.0),
            });
            cx.notify();
        });
        render(cx);
        let before = view.update(cx, |view, _| view.list.logical_scroll_top().item_ix);
        assert!(before >= 20, "测试前置滚动锚点应至少为 20，实际 {before}");
        let before_key = view.update(cx, |view, _| {
            view.store.rows()[before].key.clone()
        });
        let mut transcript = workbench.update(cx, |wb, _| wb.transcripts["s1"].clone());
        for turn in 220..230 {
            transcript.messages.push(TranscriptMessage {
                id: format!("u{turn}"),
                role: "user".into(),
                text: format!("问题 {turn}"),
                created_at: base + turn * 1000,
                ..Default::default()
            });
            transcript.messages.push(TranscriptMessage {
                id: format!("a{turn}"),
                role: "assistant".into(),
                text: format!("回答 {turn}"),
                created_at: base + turn * 1000 + 100,
                completed_at: Some(base + turn * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.trim_history_window();
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        render(cx);
        let after = view.update(cx, |view, _| view.list.logical_scroll_top().item_ix);
        let expected_after = view.update(cx, |view, _| {
            view.store.rows().iter().position(|row| row.key == before_key).unwrap()
        });
        assert!(after < before, "头部裁剪后可见行索引应前移");
        assert_eq!(after, expected_after, "头部裁剪后可见行应保持稳定");
        assert!(!view.update(cx, |view, _| view.is_pinned()), "阅读历史时保持非贴底");
        view.update(cx, |view, cx| {
            view.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
            view.list.scroll_to_end();
            view.pinned = true;
            cx.notify();
        });
        render(cx);
        let mut transcript = workbench.update(cx, |wb, _| wb.transcripts["s1"].clone());
        for turn in 230..240 {
            transcript.messages.push(TranscriptMessage {
                id: format!("u{turn}"),
                role: "user".into(),
                text: format!("问题 {turn}"),
                created_at: base + turn * 1000,
                ..Default::default()
            });
            transcript.messages.push(TranscriptMessage {
                id: format!("a{turn}"),
                role: "assistant".into(),
                text: format!("回答 {turn}"),
                created_at: base + turn * 1000 + 100,
                completed_at: Some(base + turn * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.trim_history_window();
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        render(cx);
        assert!(view.update(cx, |view, _| view.is_pinned()), "底部跟随不得因裁剪丢失");
        assert_eq!(
            view.update(cx, |view, _| view.list.item_count()),
            view.update(cx, |view, _| view.store.rows().len()),
            "裁剪后列表行数必须与行模型一致"
        );
    }

    #[my_gpui_kit::test]
    pub(super) fn wheel_scroll_and_scrollbar(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-scroll-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        let mut messages = Vec::new();
        for i in 0..30 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("第 {i} 个问题：滚动测试"),
                created_at: base + i * 10_000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!(
                    "## 第 {i} 段回答\n\n正文段落 {i}。\n\n- 第一项\n- 第二项\n- 第三项\n\n收尾段落 {i}。"
                ),
                created_at: base + i * 10_000 + 1000,
                completed_at: Some(base + i * 10_000 + 5000),
                ..Default::default()
            });
        }
        transcript.messages = messages;
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "滚动测试".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }

        let has_back_to_bottom = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update_window(window, |_, window, _| {
                window.try_find("transcript-back-to-bottom").is_some()
            })
            .unwrap()
        };
        let wheel = |cx: &mut my_gpui_kit::TestAppContext, lines: f32| {
            cx.update_window(window, |_, window, cx| {
                window.dispatch_event(
                    my_gpui_kit::PlatformInput::Scroll(my_gpui_kit::ScrollEvent {
                        position: my_gpui_kit::point(px(640.0), px(430.0)),
                        delta: my_gpui_kit::ScrollDelta::Lines(my_gpui_kit::point(0.0, lines)),
                        modifiers: my_gpui_kit::Modifiers::default(),
                        touch_phase: my_gpui_kit::TouchPhase::Moved,
                        source: my_gpui_kit::ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
            .unwrap();
        };
        let tick = |cx: &mut my_gpui_kit::TestAppContext, ms: u64| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };

        cx.update_window(window, |_, window, _| {
            let bounds = window
                .try_find("transcript-scroll-overlay")
                .expect("会话滚动条覆盖层缺失")
                .bounds();
            assert!(
                bounds.size.width > px(200.0) && bounds.size.height > px(200.0),
                "滚动条覆盖层应铺满会话列表: {bounds:?}"
            );
        })
        .unwrap();

        // 初始贴底跟随：没有「回到底部」按钮。
        assert!(!has_back_to_bottom(cx));

        // 向上滚 3 行（正 delta 为向上）：事件本身不直接跳位置，等 16ms 缓动第一帧才离开底部。
        wheel(cx, 3.0);
        render(cx);
        assert!(has_back_to_bottom(cx), "滚轮事件应立即脱离贴底跟随");

        // 缓动收敛后仍停在中间，不回弹。
        for _ in 0..20 {
            tick(cx, 16);
        }
        render(cx);
        assert!(has_back_to_bottom(cx), "缓动收敛后应保持在中间位置");

        // 向下滚到底：目标被 clamp 到末端，恢复贴底跟随，按钮消失。
        wheel(cx, -1000.0);
        for _ in 0..20 {
            tick(cx, 16);
        }
        render(cx);
        assert!(!has_back_to_bottom(cx), "滚到底后应恢复贴底跟随");
    }

    pub(super) fn open_transcript_window(
        cx: &mut my_gpui_kit::TestAppContext,
        transcript: Transcript,
        display: &str,
    ) -> (
        tempfile::TempDir,
        Entity<Workbench>,
        my_gpui_kit::AnyWindowHandle,
    ) {
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-fold-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        let base = 1_700_000_000_000i64;
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "过程折叠".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.process_display = ProcessDisplay::parse(display);
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        (temp, workbench, window)
    }

    pub(super) fn render_frames(cx: &mut my_gpui_kit::TestAppContext, window: my_gpui_kit::AnyWindowHandle) {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
    }

    #[my_gpui_kit::test]
    pub(super) fn 运行中思考正文默认展开且正文出现后收起(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, workbench, window) = open_transcript_window(cx, transcript, "afterReply");
        let mut height_before = 0.0f32;
        let mut status_height_before = 0.0f32;
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some(), "运行中应有折叠摘要行");
            assert!(
                window.try_find("thinking-body-think-1").is_some(),
                "运行中思考正文应默认展开"
            );
            assert!(
                window.try_find("turn-fold-u1").is_some(),
                "运行中应只有轮末单行状态行"
            );
            assert!(window.try_find("transcript-running-status").is_none());
            status_height_before = f32::from(window.find("turn-fold-u1").bounds().size.height);
            height_before = f32::from(window.find("tool-group-tools:think-1").bounds().size.height);
        })
        .unwrap();
        // 正文开始流式：思考默认收成单行「深度思考」，状态行切到生成回复中。
        workbench.update(cx, |wb, cx| {
            if let Some(transcript) = wb.transcripts.get_mut("s1") {
                transcript.messages[1].streaming = false;
                transcript.messages.push(TranscriptMessage {
                    id: "a2".into(),
                    role: "assistant".into(),
                    text: "答案".into(),
                    streaming: true,
                    created_at: base + 500,
                    ..Default::default()
                });
                transcript.revision += 1;
            }
            cx.notify();
        });
        render_frames(cx, window);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "正文流式后思考应默认收起"
            );
            assert!(window.try_find("thinking-think-1").is_some());
            assert!(window.try_find("msg-a2").is_some());
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(window.try_find("transcript-running-status").is_none());
            let status_height_after = f32::from(window.find("turn-fold-u1").bounds().size.height);
            assert_eq!(
                status_height_before, status_height_after,
                "状态行切换活动文案时高度必须保持不变"
            );
            let height_after = f32::from(window.find("tool-group-tools:think-1").bounds().size.height);
            assert!(
                height_after < height_before,
                "思考收起后过程行应重测变矮: {height_before} -> {height_after}"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(super) fn 过程折叠模式运行中只保留当前一条(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "process");
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(
                window.try_find("tool-group-tools:think-1").is_some(),
                "当前进行中的过程行应保留单行标题"
            );
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "过程折叠模式不展开细节"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    pub(super) fn 完全不折叠模式不显示摘要行且过程平铺(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                created_at: base + 100,
                completed_at: Some(base + 200),
                ..Default::default()
            },
            TranscriptMessage {
                // omp 实时工具消息的 role 就是 assistant，靠 tool_name 区分工具卡。
                id: "t1".into(),
                role: "assistant".into(),
                tool_name: Some("read_file".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"path": "src/main.rs"})),
                created_at: base + 300,
                completed_at: Some(base + 400),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "答案".into(),
                created_at: base + 500,
                completed_at: Some(base + 900),
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "never");
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("turn-fold-u1").is_some(),
                "四种展示模式都保留单行状态行"
            );
            assert!(window.try_find("tool-group-tools:think-1").is_some());
            assert!(
                window.try_find("thinking-body-think-1").is_some(),
                "完全不折叠时思考正文展开"
            );
            assert!(window.try_find("tool-header-t1").is_some());
            assert!(window.try_find("msg-a1").is_some());
        })
        .unwrap();
    }

    #[test]
    pub(super) fn running_tool_is_not_reported_as_thinking_or_generating() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.messages.push(TranscriptMessage {
            id: "t1".into(),
            role: "assistant".into(),
            tool_name: Some("bash".into()),
            tool_status: Some("running".into()),
            streaming: true,
            tool_args: Some(serde_json::json!({"command": "cargo test"})),
            ..Default::default()
        });
        let label = running_activity(&transcript, 0, 0);
        assert!(!label.contains("思考") && !label.contains("生成"), "{label}");
        assert!(label.contains("bash") || label.contains("运行"), "{label}");
    }

    #[my_gpui_kit::test]
    pub(super) fn 简洁模式运行中过程保持单行(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "compact");
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(window.try_find("tool-group-tools:think-1").is_some());
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "简洁模式不展开思考正文"
            );
        })
        .unwrap();
    }

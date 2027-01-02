use super::*;

pub fn greeting() -> &'static str {
    greeting_for_hour(chrono::Local::now().hour())
}

pub(crate) fn greeting_for_hour(hour: u32) -> &'static str {
    match hour {
        0..=5 => "夜深了，继续攻克问题",
        6..=11 => "早上好呀，新的一天开始啦",
        12..=17 => "下午好，保持节奏",
        _ => "晚上好，收个尾再休息",
    }
}

pub(crate) fn approval_fields_input(_method: &str, value: String) -> serde_json::Value {
    crate::ui_request::value_fields(value)
}
pub(crate) fn mode_code(mode: &str) -> &'static str {
    match mode {
        "规划" | "plan" => "plan",
        "确认" | "confirm" => "confirm",
        "完全" | "full" => "full",
        _ => "edit",
    }
}

pub fn approval_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "规划" | "确认" => Some("always-ask"),
        "编辑" => Some("write"),
        "完全" => Some("yolo"),
        _ => None,
    }
}
/// 测试用的会话状态快照（各测试模块共用）。
#[cfg(test)]
pub(crate) fn ask_test_status() -> StatusSnapshot {
    StatusSnapshot {
        app_version: "test",
        omp_version: "test".into(),
        omp_executable: None,
        install_state: crate::InstallState::Missing,
        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
        omp_recommended_version: None,
        omp_minimum_version: None,
        data_dir: std::path::PathBuf::from("data"),
        log_dir: std::path::PathBuf::from("logs"),
        architecture: "x86_64",
        runtime_arch: "x86_64",
        runtime_error: None,
    }
}

/// 测试宿主目录（进程内共享）。
#[cfg(test)]
pub(crate) fn ask_test_host() -> &'static tempfile::TempDir {
    static HOST: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "ask-timeout-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs);
        temp
    })
}

/// 测试用的工作台宿主（各测试模块共用）。
#[cfg(test)]
pub(crate) fn ask_test_workbench(
    cx: &mut my_gpui_kit::TestAppContext,
) -> (
    my_gpui_kit::Entity<Workbench>,
    my_gpui_kit::AnyWindowHandle,
    tempfile::TempDir,
) {
    ask_test_host();
    let temp = tempfile::tempdir().unwrap();
    let dirs = omp_core::host::AppDirs::new(
        "ask-timeout-window",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    assert!(omp_core::app_state::initialize(&dirs));
    let values = crate::settings::store::SettingsValues {
        ask_timeout_enabled: true,
        ask_timeout_minutes: 1,
        ..Default::default()
    };
    crate::settings::store::save(&dirs, &values).unwrap();
    cx.update(|app| my_gpui_kit::init(app));
    let entity_cell = Rc::new(std::cell::RefCell::new(None));
    let build = entity_cell.clone();
    let window: my_gpui_kit::AnyWindowHandle = cx
        .open_window(
            my_gpui_kit::size(my_gpui_kit::px(1100.0), my_gpui_kit::px(760.0)),
            |window, cx| {
                let entity = cx.new(|_| Workbench::new(dirs, ask_test_status()));
                *build.borrow_mut() = Some(entity.clone());
                my_gpui_kit::component::Root::new(entity, window, cx)
            },
        )
        .into();
    let entity = entity_cell.borrow().clone().unwrap();
    (entity, window, temp)
}

#[cfg(test)]
mod default_tests {
    use super::*;

    #[test]
    pub(crate) fn greeting_covers_every_time_boundary() {
        assert_eq!(greeting_for_hour(0), "夜深了，继续攻克问题");
        assert_eq!(greeting_for_hour(5), "夜深了，继续攻克问题");
        assert_eq!(greeting_for_hour(6), "早上好呀，新的一天开始啦");
        assert_eq!(greeting_for_hour(11), "早上好呀，新的一天开始啦");
        assert_eq!(greeting_for_hour(12), "下午好，保持节奏");
        assert_eq!(greeting_for_hour(17), "下午好，保持节奏");
        assert_eq!(greeting_for_hour(18), "晚上好，收个尾再休息");
        assert_eq!(greeting_for_hour(23), "晚上好，收个尾再休息");
    }

    #[test]
    pub(crate) fn prompt_keeps_slash_commands_verbatim() {
        let command = "/skill:demo --flag value";
        assert_eq!(plan_prompt("规划", true, false, command), command);
    }

    #[test]
    pub(crate) fn smart_plan_only_augments_non_plan_modes() {
        assert!(plan_prompt("编辑", true, false, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("规划", true, false, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("编辑", false, false, "改一下").contains("先判断任务复杂度"));
    }

    #[test]
    pub(crate) fn engine_plan_mode_drops_client_plan_directive() {
        // 支持 /plan 的引擎：规划档由引擎接管，不再注入客户端提示词前缀。
        assert_eq!(plan_prompt("规划", true, true, "改一下"), "改一下");
        assert_eq!(plan_prompt("plan", false, true, "改一下"), "改一下");
        // 旧引擎退回原口径。
        assert!(plan_prompt("规划", true, false, "改一下").contains("先输出完整实施计划"));
        // 其他档位不受影响。
        assert!(plan_prompt("编辑", false, true, "改一下").contains("允许直接编辑文件"));
    }

    #[test]
    pub(crate) fn default_mode_and_explicit_mode_use_stable_codes() {
        assert_eq!(mode_code("规划"), "plan");
        assert_eq!(mode_code("确认"), "confirm");
        assert_eq!(mode_code("编辑"), "edit");
        assert_eq!(mode_code("完全"), "full");
        assert_eq!(default_mode_label(mode_code("规划")), "规划");
    }

    #[test]
    pub(crate) fn strip_mode_directives_hides_generated_gpui_and_legacy_prompts() {
        let gpui = plan_prompt("完全", true, false, "测试");
        assert_eq!(strip_mode_directives(&gpui), "测试");
        let plan = plan_prompt("规划", false, false, "改一下");
        assert_eq!(strip_mode_directives(&plan), "改一下");
        let legacy = "【完全访问】以下为对话模式设定。\n\n【智能计划】旧指令\n\n测试正文";
        assert_eq!(strip_mode_directives(legacy), "测试正文");
        let mixed = format!("【智能计划】旧指令\n\n{gpui}");
        assert_eq!(strip_mode_directives(&mixed), "测试");
    }

    #[test]
    pub(crate) fn strip_mode_directives_preserves_commands_middle_text_and_attachments() {
        assert_eq!(strip_mode_directives("/skill:demo"), "/skill:demo");
        let middle = "前面\n[完全访问档：直接执行任务与必要命令，不再请求确认。]\n正文";
        assert_eq!(strip_mode_directives(middle), middle);
        let only_directive = "【完全访问】只有指令\n\n";
        assert_eq!(strip_mode_directives(only_directive), only_directive);
        let partial = "【完全访问】没有空行结尾";
        assert_eq!(strip_mode_directives(partial), partial);
        let attachment = plan_prompt("完全", false, false, "测试\n\n附件：\nC:/tmp/a.txt");
        assert_eq!(
            strip_mode_directives(&attachment),
            "测试\n\n附件：\nC:/tmp/a.txt"
        );
    }

    #[test]
    pub(crate) fn normalize_prompt_text_matches_with_and_without_directives() {
        // 引擎回显可能带指令也可能不带；归一化后两者要相等。
        let with = plan_prompt("完全", true, false, "你好");
        let without = "你好";
        assert_eq!(normalize_prompt_text(&with), normalize_prompt_text(without));
        assert_eq!(normalize_prompt_text(&with), "你好");
        // 首尾空白不参与比对。
        assert_eq!(normalize_prompt_text("  你好  "), "你好");
    }

    #[my_gpui_kit::test]
    pub(crate) fn run_state_error_clears_sent_prompts_and_restores_the_draft(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let task_id = "gpui-new-busy";
            workbench.active_id = Some(task_id.into());
            workbench.transcripts.insert(task_id.into(), Transcript::default());
            workbench.drafts.insert(task_id.into(), "你好".into());
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("你好".into(), 0, Some("你好".into()))]);
            workbench.running.insert(task_id.into(), true);
            assert!(workbench.is_session_busy(task_id), "发送态挂起时会话是忙的");

            workbench.apply_run_state(task_id, false, Some("发送失败：没有运行中的会话".into()));

            assert!(!workbench.is_session_busy(task_id), "失败后必须解除忙状态");
            assert_eq!(
                workbench.failures.get(task_id).map(String::as_str),
                Some("发送失败：没有运行中的会话")
            );
            assert_eq!(workbench.pending_draft.as_deref(), Some("你好"), "草稿要还原回输入框");
            assert!(!workbench.pending_clear);
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn turn_finished_clears_sent_prompts_even_without_echo_match(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            let task_id = "gpui-new-turn-end";
            workbench.active_id = Some(task_id.into());
            let mut transcript = Transcript::default();
            transcript.messages.push(omp_core::session_transcript::TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "引擎改写后的文本".into(),
                ..Default::default()
            });
            workbench.transcripts.insert(task_id.into(), transcript);
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("原始发送文本".into(), 0, Some("原始发送文本".into()))]);
            workbench.running.insert(task_id.into(), true);
            assert!(workbench.is_session_busy(task_id), "回合未结束时会话是忙的");

            workbench.running.insert(task_id.into(), false);
            assert!(
                workbench.turn_finished(task_id, cx),
                "回合结束必须清掉未匹配回显的发送记录"
            );

            assert!(workbench.sent_prompts.get(task_id).is_none());
            assert!(!workbench.is_session_busy(task_id), "回合结束后必须解除忙状态");
        });
    }

    #[my_gpui_kit::test]
    pub(crate) fn closed_clears_sent_prompts_and_restores_user_input_only(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let task_id = "gpui-new-closed";
            workbench.active_id = Some(task_id.into());
            workbench.drafts.insert(task_id.into(), "你好".into());
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("你好".into(), 0, Some("你好".into()))]);
            assert!(workbench.is_session_busy(task_id));

            workbench.apply_closed(task_id);

            assert!(!workbench.is_session_busy(task_id), "会话关闭后必须解除忙状态");
            assert_eq!(workbench.pending_draft.as_deref(), Some("你好"));

            // 自动预置提示词不污染输入框。
            workbench.pending_draft = None;
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("预置提示词".into(), 0, None)]);
            workbench.apply_closed(task_id);
            assert!(workbench.pending_draft.is_none(), "自动提示词不应回填输入框");
        });
    }

}

impl Workbench {}

pub fn default_mode_label(mode: &str) -> &'static str {
    match mode {
        "plan" => "规划",
        "confirm" => "确认",
        "full" => "完全",
        _ => "编辑",
    }
}

pub(crate) const DIRECTIVE_PLAN: &str =
    "先输出完整实施计划，列出步骤、涉及文件、验证命令与风险，等待用户确认后再修改代码。";
pub(crate) const DIRECTIVE_CONFIRM: &str = "涉及写入、删除或危险命令前必须逐项请求确认；只读操作可直接执行。";
pub(crate) const DIRECTIVE_EDIT: &str = "允许直接编辑文件；危险命令仍须确认。";
pub(crate) const DIRECTIVE_FULL: &str = "完全访问档：直接执行任务与必要命令，不再请求确认。";
pub(crate) const DIRECTIVE_DEFAULT: &str = "按默认模式执行。";
pub(crate) const DIRECTIVE_SMART_PLAN: &str =
    "先判断任务复杂度；复杂任务先给出实施计划并等待确认，简单任务直接执行。";
pub(crate) const MODE_DIRECTIVES: [&str; 5] = [
    DIRECTIVE_PLAN,
    DIRECTIVE_CONFIRM,
    DIRECTIVE_EDIT,
    DIRECTIVE_FULL,
    DIRECTIVE_DEFAULT,
];
pub(crate) const LEGACY_DIRECTIVE_MARKERS: [&str; 5] = [
    "【计划模式】",
    "【变更前确认】",
    "【完全访问】",
    "【模式恢复】",
    "【智能计划】",
];

pub fn plan_prompt(mode: &str, smart_plan: bool, engine_plan: bool, message: &str) -> String {
    if message.trim_start().starts_with('/') {
        return message.to_string();
    }
    let mode = default_mode_label(mode_code(mode));
    // 引擎已接管计划模式：plan mode 自带只读与计划上下文，不再注入客户端指令前缀。
    if mode == "规划" && engine_plan {
        return message.to_string();
    }
    let directive = match mode {
        "规划" => DIRECTIVE_PLAN,
        "确认" => DIRECTIVE_CONFIRM,
        "编辑" => DIRECTIVE_EDIT,
        "完全" => DIRECTIVE_FULL,
        _ => DIRECTIVE_DEFAULT,
    };
    let mut parts = vec![format!("[{directive}]")];
    if smart_plan && mode != "规划" {
        parts.push(DIRECTIVE_SMART_PLAN.into());
    }
    parts.push(message.into());
    parts.join("\n")
}

/// 去掉 GPUI / 旧 Tauri 会话开头的模式指令段；只用于展示与历史，发送内容不变。
pub fn strip_mode_directives(text: &str) -> &str {
    let mut current = text.trim_start();
    let mut stripped = false;
    loop {
        let mut next = None;
        for directive in MODE_DIRECTIVES {
            if let Some(rest) = current
                .strip_prefix('[')
                .and_then(|value| value.strip_prefix(directive))
                .and_then(|value| value.strip_prefix("]\n"))
            {
                next = Some(strip_smart_plan_line(rest));
                break;
            }
        }
        if next.is_none() {
            if let Some(marker) = LEGACY_DIRECTIVE_MARKERS
                .iter()
                .find(|marker| current.starts_with(**marker))
            {
                let rest = &current[marker.len()..];
                match rest.find("\n\n") {
                    Some(blank) => next = Some(&rest[blank + 2..]),
                    None => return text,
                }
            }
        }
        let Some(rest) = next else { break };
        current = rest;
        stripped = true;
    }
    if stripped && !current.trim().is_empty() {
        current
    } else {
        text
    }
}

pub(crate) fn is_unknown_command(error: &str) -> bool {
    error.contains("Unknown command:")
}

/// 归一化提示词文本：剥掉模式指令与首尾空白。
///
/// 用于「发出的消息」与「转录里的 user 消息」比对：引擎回显时可能带上也可能没带
/// 模式指令，附件清单的换行也可能不同，只有归一化后比对才稳。
pub fn normalize_prompt_text(text: &str) -> String {
    strip_mode_directives(text).trim().to_string()
}

pub(crate) fn strip_smart_plan_line(rest: &str) -> &str {
    let Some(tail) = rest.strip_prefix(DIRECTIVE_SMART_PLAN) else {
        return rest;
    };
    if tail.is_empty() {
        tail
    } else {
        tail.strip_prefix('\n').unwrap_or(rest)
    }
}
pub(crate) fn prompt_images_from(images: &[(String, String)]) -> Vec<crate::session_actor::PromptImage> {
    images
        .iter()
        .filter_map(|(name, data)| {
            let mime = match std::path::Path::new(name)
                .extension()
                .and_then(|value| value.to_str())
            {
                Some("png") => "image/png",
                Some("jpg" | "jpeg") => "image/jpeg",
                Some("gif") => "image/gif",
                Some("webp") => "image/webp",
                _ => return None,
            };
            Some(crate::session_actor::PromptImage {
                kind: "image",
                mime_type: mime.into(),
                data: data.clone(),
            })
        })
        .collect()
}


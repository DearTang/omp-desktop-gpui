use super::*;
use super::events::*;

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

pub(super) fn next_management_session_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
pub(super) fn idle_status_label(status: crate::management::IdleTaskStatus) -> &'static str {
    match status {
        crate::management::IdleTaskStatus::Pending => "待执行",
        crate::management::IdleTaskStatus::Running => "执行中",
        crate::management::IdleTaskStatus::Succeeded => "已完成",
        crate::management::IdleTaskStatus::Failed => "失败",
    }
}

pub(super) fn idle_status_tone(status: crate::management::IdleTaskStatus) -> my_gpui_kit::MyTone {
    match status {
        crate::management::IdleTaskStatus::Pending => my_gpui_kit::MyTone::Neutral,
        crate::management::IdleTaskStatus::Running => my_gpui_kit::MyTone::Info,
        crate::management::IdleTaskStatus::Succeeded => my_gpui_kit::MyTone::Success,
        crate::management::IdleTaskStatus::Failed => my_gpui_kit::MyTone::Danger,
    }
}

/// 闲时任务列表的固定列宽（逻辑像素）：项目、发起/执行时间、状态。
pub(super) const IDLE_COL_PROJECT: f32 = 120.0;
pub(super) const IDLE_COL_TIME: f32 = 100.0;
pub(super) const IDLE_COL_STATUS: f32 = 72.0;

/// 表头与行共用同一列宽；固定列不收缩，空间不足时只压缩任务名列。
pub(super) fn idle_fixed_col(width: f32, child: impl IntoElement) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .child(child)
}

pub(super) fn schedule_status(status: crate::management::ScheduleRunStatus) -> &'static str {
    match status {
        crate::management::ScheduleRunStatus::Running => "运行中",
        crate::management::ScheduleRunStatus::Succeeded => "成功",
        crate::management::ScheduleRunStatus::Failed => "失败",
        crate::management::ScheduleRunStatus::Skipped => "已跳过",
    }
}
pub(super) fn flow_kind(kind: crate::management::FlowKind) -> &'static str {
    match kind {
        crate::management::FlowKind::Skill => "技能",
        crate::management::FlowKind::Command => "命令",
        crate::management::FlowKind::Workflow => "工作流",
        crate::management::FlowKind::Schedule => "定时任务",
    }
}
pub(super) fn flow_scope(scope: crate::management::FlowScope) -> &'static str {
    match scope {
        crate::management::FlowScope::User => "用户",
        crate::management::FlowScope::Project => "项目",
    }
}
pub(super) fn schedule_icon_action(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: String,
    icon: &'static str,
    label: &'static str,
    disabled: bool,
    event: SidebarEvent,
) -> my_gpui_kit::MyIconButton {
    let weak = weak.clone();
    my_gpui_kit::MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .accessibility_label(label)
        .tooltip(label)
        .disabled(disabled)
        .on_click(move |_, cx| weak_emit(&weak, event.clone(), cx))
}

pub(super) fn schedule_select_trigger(
    p: my_gpui_kit::Palette,
    label: impl Into<my_gpui_kit::SharedString>,
) -> my_gpui_kit::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.control_border)
        .bg(p.bg_surface)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_sm()
        .text_color(p.text_primary)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(
            MyIcon::new("ChevronDown")
                .size(px(14.0))
                .color(p.text_tertiary),
        )
        .into_any_element()
}

pub(super) fn schedule_input_row(
    label: &'static str,
    input: Option<&Entity<my_gpui_kit::component::input::InputState>>,
) -> my_gpui_kit::AnyElement {
    match input {
        Some(state) => my_gpui_kit::MyFieldRow::new(label)
            .child(my_gpui_kit::MyInput::new(state))
            .into_any_element(),
        None => div().into_any_element(),
    }
}

pub(super) fn schedule_sub_field(
    p: my_gpui_kit::Palette,
    label: &'static str,
    control: impl IntoElement,
) -> my_gpui_kit::AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
        .flex_1()
        .child(div().text_xs().text_color(p.text_secondary).child(label))
        .child(control)
        .into_any_element()
}

pub(super) fn schedule_sub_input(
    p: my_gpui_kit::Palette,
    label: &'static str,
    input: Option<&Entity<my_gpui_kit::component::input::InputState>>,
) -> my_gpui_kit::AnyElement {
    match input {
        Some(state) => schedule_sub_field(p, label, my_gpui_kit::MyInput::new(state)),
        None => div().into_any_element(),
    }
}

pub(super) fn schedule_run_tone(status: crate::management::ScheduleRunStatus) -> my_gpui_kit::MyTone {
    match status {
        crate::management::ScheduleRunStatus::Running => my_gpui_kit::MyTone::Info,
        crate::management::ScheduleRunStatus::Succeeded => my_gpui_kit::MyTone::Success,
        crate::management::ScheduleRunStatus::Failed => my_gpui_kit::MyTone::Danger,
        crate::management::ScheduleRunStatus::Skipped => my_gpui_kit::MyTone::Neutral,
    }
}

pub(super) fn format_time(ms: i64) -> String {
    if ms <= 0 {
        "从未".into()
    } else {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|time| {
                time.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| ms.to_string())
    }
}
#[derive(Clone, Debug, Default)]
pub(super) struct ScheduleSuggestion {
    pub(super) name: String,
    pub(super) time: String,
    pub(super) cron: String,
    pub(super) prompt: String,
}

pub(super) fn normalize_hhmm(raw: &str) -> Option<String> {
    let (hour, minute) = raw.trim().split_once(':')?;
    let hour: u32 = hour.trim().parse().ok()?;
    let minute: u32 = minute.trim().parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(format!("{hour:02}:{minute:02}"))
}

pub(super) fn parse_schedule_suggestion(raw: &str) -> Option<ScheduleSuggestion> {
    let text = raw.trim();
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&text[start..=end]).ok()?;
    let field = |keys: &[&str]| -> String {
        keys.iter()
            .find_map(|key| value.get(*key).and_then(serde_json::Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let suggestion = ScheduleSuggestion {
        name: field(&["name", "title"]),
        time: field(&["time", "scheduleTime"]),
        cron: field(&["cron"]),
        prompt: field(&["prompt", "content"]),
    };
    if suggestion.name.is_empty()
        && suggestion.time.is_empty()
        && suggestion.cron.is_empty()
        && suggestion.prompt.is_empty()
    {
        None
    } else {
        Some(suggestion)
    }
}

pub(super) fn schedule_optimize_instruction(editor: &ScheduleDraft) -> String {
    let name = editor.name.trim();
    let prompt = editor.prompt.trim();
    let schedule = editor
        .effective_cron()
        .map(|cron| format!("{cron}（{}）", crate::management::cron_describe(&cron)))
        .unwrap_or_else(|_| "未填写".to_string());
    format!(
        "请根据已填写信息完善一个定时任务，只返回 JSON 对象，不要 Markdown、不要解释。\n\
格式：{{\"name\":\"简洁任务名（20 字以内）\",\"time\":\"HH:mm\",\"prompt\":\"可直接执行的完整提示词\"}}\n\
要求：保留已填写内容的原意、约束和技术细节；优化已有执行内容；未填写的内容按上下文合理补全；不要执行任务。\n\
已填写信息：\n任务名：{}\n执行时间：{schedule}\n执行内容：{}",
        if name.is_empty() { "未填写" } else { name },
        if prompt.is_empty() { "未填写" } else { prompt },
    )
}

pub(super) fn apply_schedule_suggestion(editor: &mut ScheduleDraft, suggestion: &ScheduleSuggestion) {
    if editor.name.trim().is_empty() && !suggestion.name.is_empty() {
        editor.name = suggestion.name.clone();
    }
    match editor.cron_preset {
        0..=3 if editor.cron_time.trim().is_empty() => {
            if let Some(time) = normalize_hhmm(&suggestion.time) {
                editor.cron_time = time;
            }
        }
        6 if editor.cron.trim().is_empty() => {
            if !suggestion.cron.trim().is_empty() {
                editor.cron = suggestion.cron.trim().to_string();
            } else if let Some(time) = normalize_hhmm(&suggestion.time) {
                if let Some((hour, minute)) = time.split_once(':') {
                    let hour: u8 = hour.parse().unwrap_or(9);
                    let minute: u8 = minute.parse().unwrap_or(0);
                    editor.cron = format!("{minute} {hour} * * *");
                }
            }
        }
        _ => {}
    }
    if !suggestion.prompt.is_empty() {
        editor.prompt = suggestion.prompt.clone();
    }
}

pub(super) fn schedule_task_from_draft(
    editor: &ScheduleDraft,
    existing: Option<&crate::management::ScheduleTask>,
    cron: &str,
) -> crate::management::ScheduleTask {
    crate::management::ScheduleTask {
        id: match &editor.target {
            ScheduleEditorTarget::New => format!("schedule-{}", now_ms()),
            ScheduleEditorTarget::Edit(id) => id.clone(),
        },
        name: editor.name.trim().into(),
        cwd: editor.cwd.trim().into(),
        cron: cron.trim().into(),
        prompt: editor.prompt.clone(),
        model: editor.model.clone(),
        thinking: editor.thinking.clone(),
        mode: match existing.map(|task| task.mode.as_str()) {
            Some(stored @ ("plan" | "confirm" | "edit" | "full"))
                if crate::management::schedule_mode_label(stored) == editor.mode =>
            {
                stored.into()
            }
            _ => match editor.mode.as_str() {
                "规划" => "plan",
                "确认" => "confirm",
                "编辑" => "edit",
                "完全" => "full",
                other => other,
            }
            .into(),
        },
        enabled: editor.enabled,
        attachments: editor.attachments.clone(),
        created_at: existing.map(|task| task.created_at).unwrap_or_else(now_ms),
        last_fired_at: existing.map(|task| task.last_fired_at).unwrap_or_default(),
    }
}

impl SidebarView {
    pub(super) fn load_management(&mut self, cx: &mut Context<Self>) {
        self.management.loading = true;
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::load_schedules(&dirs) {
            Ok(schedules) => {
                let badges = crate::management::idle_badge_counts(&schedules);
                self.management.schedules = Some(schedules);
                self.workbench.update(cx, |wb, _| wb.idle_badges = badges);
            }
            Err(error) => self.management.error = Some(error),
        }
        match crate::management::load_flows(&dirs) {
            Ok(flows) => self.management.flows = Some(flows),
            Err(error) => {
                let error = format!("流程库：{error}");
                self.management.error = Some(match self.management.error.take() {
                    Some(previous) => format!("{previous}；{error}"),
                    None => error,
                });
            }
        }
        self.management.loading = false;
    }

    pub(super) fn open_management_command(
        &mut self,
        command: crate::management::ManagementCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        match command {
            crate::management::ManagementCommand::Skipped { reason, .. } => {
                self.management.notice = Some(reason);
                return Ok(true);
            }
            crate::management::ManagementCommand::Failed { error, .. } => {
                self.management.error = Some(error);
                return Ok(true);
            }
            other => self
                .workbench
                .update(cx, |wb, cx| wb.open_management_command(other, cx)),
        }
    }

    pub(super) fn management_result(
        &mut self,
        result: Result<crate::management::ManagementCommand, String>,
        cx: &mut Context<Self>,
    ) {
        match result.and_then(|command| self.open_management_command(command, cx)) {
            Ok(false) => self.management.notice = Some("已创建真实会话并发送首条消息".into()),
            Ok(true) => {}
            Err(error) => self.management.error = Some(error),
        }
        if !self
            .management
            .error
            .as_ref()
            .is_some_and(|error| error.contains("解析"))
        {
            self.load_management(cx);
        }
    }

    pub(super) fn run_schedule(&mut self, id: String, cx: &mut Context<Self>) {
        self.management.history_for = Some(id.clone());
        match crate::control::execute_sync(
            "schedules.run",
            &serde_json::json!({ "id": id }),
            &self.workbench,
            &self.settings,
            cx,
        ) {
            Ok(_) => self.management.notice = Some("已创建真实会话并发送首条消息".into()),
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    pub(super) fn toggle_schedule(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "schedules.set_enabled",
            &serde_json::json!({ "id": id, "enabled": enabled }),
            "",
        ) {
            Ok(_) => self.management.error = None,
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    pub(super) fn optimize_schedule_prompt(&mut self, cx: &mut Context<Self>) {
        if self.management.optimizing {
            return;
        }
        let Some(editor) = self.management.editor.clone() else {
            return;
        };
        if editor.name.trim().is_empty() && editor.prompt.trim().is_empty() {
            self.management.error = Some("请先填写任务标题或执行内容再优化".into());
            return;
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let (cwd, model) = {
            let wb = self.workbench.read(cx);
            (
                if editor.cwd.trim().is_empty() {
                    wb.active_cwd.clone().unwrap_or_default()
                } else {
                    editor.cwd.clone()
                },
                if editor.model.trim().is_empty() {
                    wb.selected_model.clone()
                } else {
                    editor.model.clone()
                },
            )
        };
        let instruction = schedule_optimize_instruction(&editor);
        let target = editor.target.clone();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.management.optimizing = true;
        self.management.error = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &instruction, cancel)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |this, cx| {
                    this.management.optimizing = false;
                    match result {
                        Ok(text) => {
                            if let Some(editor) = &mut this.management.editor {
                                if editor.target == target {
                                    if let Some(suggestion) = parse_schedule_suggestion(&text) {
                                        apply_schedule_suggestion(editor, &suggestion);
                                    } else if !text.trim().is_empty() {
                                        editor.prompt = text;
                                    }
                                    // 下一次 render 走 ensure_schedule_editor 把新文本写回输入框。
                                    this.management.editor_pending = true;
                                }
                            }
                        }
                        Err(error) => this.management.error = Some(error),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn run_due_schedules(&mut self, cx: &mut Context<Self>) -> bool {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::claim_due(&dirs, now_ms()) {
            Ok(claimed) => {
                let fired = !claimed.is_empty();
                for (_, command) in claimed {
                    self.management_result(Ok(command), cx);
                }
                fired
            }
            Err(error) => {
                self.management.error = Some(error);
                true
            }
        }
    }

    pub(super) fn new_schedule(&mut self, cx: &mut Context<Self>) {
        let (model, thinking) = {
            let wb = self.workbench.read(cx);
            (wb.selected_model.clone(), wb.thinking.clone())
        };
        self.management.history_for = None;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.editor = Some(ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: String::new(),
            cwd: self
                .model
                .state
                .project_order
                .first()
                .cloned()
                .unwrap_or_default(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: String::new(),
            model,
            thinking,
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        });
        self.management.editor_pending = true;
    }

    pub(super) fn edit_schedule(&mut self, id: String, _cx: &mut Context<Self>) {
        let task = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.tasks.iter().find(|task| task.id == id).cloned());
        self.management.history_for = None;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.editor = task.map(|task| ScheduleDraft {
            target: ScheduleEditorTarget::Edit(task.id.clone()),
            name: task.name,
            cwd: task.cwd,
            cron: task.cron,
            cron_preset: 6,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: task.prompt,
            model: task.model,
            thinking: task.thinking,
            mode: crate::management::schedule_mode_label(&task.mode).into(),
            attachments: task.attachments,
            enabled: task.enabled,
        });
        self.management.editor_pending = true;
    }

    pub(super) fn ensure_schedule_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.management.input_subscriptions.clear();
        self.management.inputs.clear();
        let Some(editor) = self.management.editor.clone() else {
            self.management.prompt = None;
            return;
        };
        let values = [
            editor.name.clone(),
            editor.cron_time.clone(),
            editor.cron_month_day.clone(),
            editor.cron_every_n.clone(),
            editor.cron_minute.clone(),
            editor.cron.clone(),
        ];
        for (index, value) in values.into_iter().enumerate() {
            let input: Entity<my_gpui_kit::component::input::InputState> =
                window.use_keyed_state(format!("schedule-input-{index}"), cx, |window, cx| {
                    my_gpui_kit::component::input::InputState::new(window, cx)
                });
            input.update(cx, |input, cx| input.set_value(value, window, cx));
            let subscription = cx.subscribe(
                &input,
                move |this: &mut SidebarView,
                      input: Entity<my_gpui_kit::component::input::InputState>,
                      event: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<SidebarView>| {
                    if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                        this.on_event(
                            SidebarEvent::ScheduleDraftChange(
                                index,
                                my_gpui_kit::input_state::value(&input, cx),
                            ),
                            cx,
                        );
                    }
                },
            );
            self.management.input_subscriptions.push(subscription);
            self.management.inputs.push(input);
        }
        let prompt: Entity<my_gpui_kit::component::input::TextareaState> =
            window.use_keyed_state("schedule-prompt-input", cx, |window, cx| {
                my_gpui_kit::component::input::TextareaState::new(window, cx)
            });
        prompt.update(cx, |input, cx| input.set_value(editor.prompt, window, cx));
        let prompt_subscription = cx.subscribe(
            &prompt,
            |this: &mut SidebarView,
             input: Entity<my_gpui_kit::component::input::TextareaState>,
             event: &my_gpui_kit::component::input::InputEvent,
             cx: &mut Context<SidebarView>| {
                if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                    this.on_event(
                        SidebarEvent::SchedulePromptChange(input.read(cx).value().to_string()),
                        cx,
                    );
                }
            },
        );
        self.management
            .input_subscriptions
            .push(prompt_subscription);
        self.management.prompt = Some(prompt);
        let model_query = self.management.model_query.clone();
        let search: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("schedule-model-search", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        if search.read(cx).value().as_ref() != model_query {
            search.update(cx, |input, cx| input.set_value(model_query, window, cx));
        }
        let search_subscription = cx.subscribe(
            &search,
            |this: &mut SidebarView,
             input: Entity<my_gpui_kit::component::input::InputState>,
             event: &my_gpui_kit::component::input::InputEvent,
             cx: &mut Context<SidebarView>| {
                if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                    this.management.model_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        self.management
            .input_subscriptions
            .push(search_subscription);
        self.management.model_search = Some(search);
    }

    pub(super) fn save_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.management.editor.clone() else {
            return;
        };
        if editor.name.trim().is_empty()
            || editor.cwd.trim().is_empty()
            || editor.prompt.trim().is_empty()
        {
            self.management.error = Some("请填写任务标题、归属项目与执行内容".into());
            return;
        }
        let cron = match editor.effective_cron() {
            Ok(cron) => cron,
            Err(error) => {
                self.management.error = Some(error);
                return;
            }
        };
        let dirs = self.workbench.read(cx).dirs.clone();
        if let Err(error) = crate::management::cron_next(&dirs, &cron, now_ms()) {
            self.management.error = Some(format!(
                "cron 表达式不合法（标准 5 字段：分 时 日 月 周）：{error}"
            ));
            return;
        }
        let existing = self.management.schedules.as_ref().and_then(|state| {
            state.tasks.iter().find(
                |task| matches!(&editor.target, ScheduleEditorTarget::Edit(id) if id == &task.id),
            )
        });
        let task = schedule_task_from_draft(&editor, existing, &cron);
        let result = serde_json::to_value(&task)
            .map_err(|error| format!("定时任务参数无效：{error}"))
            .and_then(|task| {
                crate::control::execute_data(
                    &dirs,
                    "schedules.save",
                    &serde_json::json!({ "task": task }),
                    "",
                )
            })
            .map(|_| ());
        if result.is_ok() {
            self.management.editor = None;
            self.management.input_subscriptions.clear();
            self.management.inputs.clear();
            self.management.prompt = None;
        }
        match result {
            Ok(()) => {
                self.management.notice = Some("定时任务已保存".into());
                self.management.error = None;
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    pub(super) fn remove_schedule(&mut self, id: &str, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "schedules.delete",
            &serde_json::json!({ "id": id }),
            "",
        ) {
            Ok(_) => {
                self.management.notice = Some("定时任务已删除".into());
                self.management.error = None;
                if self.management.history_for.as_deref() == Some(id) {
                    self.management.history_for = None;
                }
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    /// 闲时任务保存（内容、闲置开关、归档都走同一条控制接口）。
    pub(super) fn save_idle_task(&mut self, task: crate::management::IdleTask, cx: &mut Context<Self>) -> bool {
        let dirs = self.workbench.read(cx).dirs.clone();
        let payload = serde_json::json!({ "task": task });
        match crate::control::execute_data(&dirs, "idle_tasks.save", &payload, "") {
            Ok(_) => {
                self.management.error = None;
                self.load_management(cx);
                true
            }
            Err(error) => {
                self.management.error = Some(error);
                false
            }
        }
    }

    pub(super) fn toggle_idle_paused(&mut self, id: String, paused: bool, cx: &mut Context<Self>) {
        let Some(task) = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id).cloned())
        else {
            return;
        };
        let mut updated = task;
        updated.paused = paused;
        if self.save_idle_task(updated, cx) {
            self.management.notice = Some(if paused {
                "已设为闲置，不参与闲时自动发起".into()
            } else {
                "已取消闲置，恢复闲时自动发起".into()
            });
        }
    }

    pub(super) fn archive_idle_task(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(task) = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id).cloned())
        else {
            return;
        };
        let mut updated = task;
        updated.archived = true;
        if self.save_idle_task(updated, cx) {
            self.management.notice = Some("闲时任务已归档，可在「查询历史」中查看".into());
        }
    }

    pub(super) fn remove_idle_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "idle_tasks.delete",
            &serde_json::json!({ "id": id }),
            "",
        ) {
            Ok(_) => {
                self.management.notice = Some("闲时任务已删除".into());
                self.management.error = None;
                if self.management.idle_result_for.as_deref() == Some(id) {
                    self.management.idle_result_for = None;
                }
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    pub(super) fn run_idle_task(&mut self, id: String, cx: &mut Context<Self>) {
        match crate::control::execute_sync(
            "idle_tasks.run",
            &serde_json::json!({ "id": id }),
            &self.workbench,
            &self.settings,
            cx,
        ) {
            Ok(_) => {
                self.management.notice = Some("已启动会话并自动发送任务".into());
                self.management.error = None;
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    /// 闲时自动发起：运行中任务数不超过阈值时，按发起时间顺序后台启动（不切换当前会话）。
    pub(super) fn run_idle_tasks(&mut self, cx: &mut Context<Self>) -> bool {
        let running = self.workbench.read(cx).running_count();
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::claim_idle_tasks(&dirs, running) {
            Ok(commands) if !commands.is_empty() => {
                let mut started = 0;
                for command in commands {
                    let result = self.workbench.update(cx, |wb, cx| {
                        wb.open_management_command_with_focus(command, false, cx)
                    });
                    match result {
                        Ok(_) => started += 1,
                        Err(error) => self.management.error = Some(error),
                    }
                }
                if started > 0 {
                    self.load_management(cx);
                    true
                } else {
                    false
                }
            }
            Ok(_) => false,
            Err(error) => {
                self.management.error = Some(error);
                true
            }
        }
    }
}

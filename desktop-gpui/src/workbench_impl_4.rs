use super::*;
use super::fns::*;
use super::fns3::*;

impl Workbench {
    /// 主窗动作 / 流程入口 / 跨会话镜像 / 预置提示词：直接投递文本，等价于输入框发送链路。
    pub fn submit_text(&mut self, message: &str, cx: &mut Context<Self>) {
        let message = message.trim().to_string();
        if message.is_empty() {
            return;
        }
        // 斜杠切换模型 / 模型预设由引擎执行，交还帧同步：清掉该会话的显式选择，界面跟随引擎。
        if message == "/model"
            || message.starts_with("/model ")
            || message.starts_with("/modelpreset switch")
        {
            if let Some(task_id) = self.active_id.clone() {
                self.session_selected_models.remove(&task_id);
            }
        }
        self.submit_message(message, false, cx);
    }

    /// 上下文面板「压缩」：对当前活动会话发 `compact` RPC。
    pub fn compact_context(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let busy = self.is_session_busy(&task_id);
        let compacting = self
            .transcripts
            .get(&task_id)
            .is_some_and(|transcript| transcript.compacting);
        if !omp_core::context_guard::can_compact(busy, compacting) {
            my_gpui_kit::services::toast_warning(cx, "当前会话正在运行，无法压缩上下文");
            return;
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "compact".into(),
            params: serde_json::json!({}),
            tag: omp_core::context_guard::COMPACT_TAG.into(),
        });
        cx.notify();
    }

    /// 上下文面板「交接」：对当前活动会话发 `handoff` RPC。
    pub fn handoff_context(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "handoff".into(),
            params: serde_json::json!({}),
            tag: omp_core::context_guard::HANDOFF_TAG.into(),
        });
        cx.notify();
    }

    /// 主窗动作回传：经活动会话（或首个会话）发送 RPC；无可用会话返回 false。
    pub fn send_app_control_rpc(&self, command: &str, params: serde_json::Value, tag: &str) -> bool {
        let Some(task_id) = self
            .active_id
            .clone()
            .or_else(|| self.sessions.first().map(|session| session.id.clone()))
        else {
            return false;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: command.to_string(),
            params,
            tag: tag.to_string(),
        });
        true
    }

    pub fn sync_ask_timeout_settings(&mut self, enabled: bool, minutes: i64) {
        self.ask_timeout_enabled = enabled;
        self.ask_timeout_minutes = minutes;
    }

    pub fn sync_default_settings(
        &mut self,
        mode: String,
        smart_plan: bool,
        fast_mode_feature: bool,
    ) {
        self.smart_plan_enabled = smart_plan;
        self.fast_mode_feature_enabled = fast_mode_feature;
        self.default_mode = mode;
        if self.active_id.is_none() {
            self.mode = default_mode_label(&self.default_mode).into();
        }
    }

    /// 设置页/壳层变更后同步到工作台（面板尺寸、自动发送等即时生效项）。
    pub fn sync_panel_settings(
        &mut self,
        values: &crate::settings::store::SettingsValues,
        cx: &mut Context<Self>,
    ) {
        self.ask_timeout_enabled = values.ask_timeout_enabled;
        self.ask_timeout_minutes = values.ask_timeout_minutes;
        self.side_window_split = clamp_side_window_split(values.side_window_split);
        self.terminal_dock_height = values.terminal_dock_height.clamp(160.0, 640.0);
        self.auto_send_prompt = values.auto_send_prompt;
        self.session_font_size = values.session_font_size;
        self.process_display = crate::process_display::ProcessDisplay::parse(&values.process_display);
        self.details_default_collapsed = values.details_default != "expanded";
        // 「会话信息栏默认展开」：只影响还没手动切过的会话（对齐 Tauri 的
        // `infoBarExpanded ?? settings.sessionInfoBarExpanded`）。
        self.info_bar_default_expanded = values.info_bar;
        let next_default_model = values.default_model.clone();
        let next_default_thinking = normalize_thinking_setting(&values.default_thinking);
        if self.default_model != next_default_model || self.default_thinking != next_default_thinking {
            self.default_model = next_default_model;
            self.default_thinking = next_default_thinking;
            if self.active_id.is_none() {
                self.selected_model = if self.default_model.is_empty() {
                    "默认模型".into()
                } else {
                    self.default_model.clone()
                };
                self.thinking =
                    self.normalize_thinking_for(&self.selected_model, &self.default_thinking);
            }
        }
        cx.notify();
    }

    /// 窗口重新激活时拉取另一版应用可能刚写入的共享模型偏好。
    pub fn refresh_shared_preferences(&mut self, cx: &mut Context<Self>) {
        let shared = crate::settings::store::load_shared_preferences(&self.dirs);
        self.default_model = shared.default_model.clone();
        self.default_thinking = normalize_thinking_setting(&shared.default_thinking);
        if self.active_id.is_none() {
            let resolved = if shared.active_selector.trim().is_empty() {
                self.default_model.clone()
            } else {
                shared.active_selector.trim().to_owned()
            };
            self.selected_model = if resolved.is_empty() {
                "默认模型".into()
            } else {
                resolved
            };
            let requested = shared
                .model_profiles
                .get(&self.selected_model)
                .and_then(|profile| profile.thinking_level.as_deref())
                .unwrap_or(&self.default_thinking);
            self.thinking = self.normalize_thinking_for(&self.selected_model, requested);
        }
        cx.notify();
    }

    /// 字号作用域判定：鼠标悬停在终端坞 → 终端；悬停在会话消息流 → 会话；其余 → 应用。
    ///
    /// 两个 hover 标记独立维护：「从会话区移到终端坞」时两个 hover 回调的触发顺序
    /// 不确定，只看标记能避免结果随顺序抖动。
    pub fn resolve_font_size_target(&self) -> crate::font_size::FontSizeTarget {
        let (session, terminal) = self.font_size_hover;
        if terminal {
            crate::font_size::FontSizeTarget::Terminal
        } else if session {
            crate::font_size::FontSizeTarget::Session
        } else {
            crate::font_size::FontSizeTarget::App
        }
    }

    /// 字号快捷键：按当前作用域（应用 / 终端 / 会话）调整字号，并持久化到 settings.json。
    ///
    /// `delta` 为像素步进（正数放大、负数缩小）；`reset` 为真时回到该作用域的默认值。
    pub fn adjust_font_size(
        &mut self,
        target: crate::font_size::FontSizeTarget,
        delta: f32,
        reset: bool,
        cx: &mut Context<Self>,
    ) {
        use crate::font_size::FontSizeTarget;
        let mut values = match self.settings.as_ref() {
            Some(settings) => settings.read(cx).values.clone(),
            None => crate::settings::store::load(&self.dirs).unwrap_or_default(),
        };
        let (message, _px) = match target {
            FontSizeTarget::App => {
                let scale = if reset {
                    crate::font_size::reset_app_scale()
                } else {
                    crate::font_size::step_app_scale(values.font_size_scale, delta)
                };
                values.font_size_scale = scale;
                my_gpui_kit::set_font_size_scale(cx, scale);
                (
                    format!(
                        "界面字号已调整为 {}px",
                        crate::font_size::app_scale_to_px(scale)
                    ),
                    crate::font_size::app_scale_to_px(scale),
                )
            }
            FontSizeTarget::Terminal => {
                let size = if reset {
                    crate::font_size::reset_terminal_size()
                } else {
                    crate::font_size::step_terminal_size(values.terminal_font_size, delta)
                };
                values.terminal_font_size = size;
                (format!("终端字号已调整为 {size}px"), size)
            }
            FontSizeTarget::Session => {
                let size = if reset {
                    crate::font_size::reset_session_size()
                } else {
                    crate::font_size::step_session_size(values.session_font_size, delta)
                };
                values.session_font_size = size;
                self.session_font_size = size;
                (format!("会话字号已调整为 {size}px"), size)
            }
        };
        // 持久化：有设置中心实体时走它的保存链路（会同步 apply_kit），否则直接落盘。
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| {
                settings.set_font_values(
                    values.font_size_scale,
                    values.terminal_font_size,
                    values.session_font_size,
                    cx,
                );
            });
        } else if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
            log::warn!("保存字号失败：{error}");
        }
        my_gpui_kit::services::toast_info(cx, message);
        cx.notify();
    }

    /// 预置提示词「自动发送」开关：即时生效并持久化到 settings.json。
    pub fn toggle_auto_send_prompt(&mut self, cx: &mut Context<Self>) {
        let next = !self.auto_send_prompt;
        self.auto_send_prompt = next;
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| {
                settings.on_event(
                    crate::settings::state::SettingsEvent::SetBool(
                        "chat.autoSendPrompt".into(),
                        next,
                    ),
                    cx,
                );
            });
        } else if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
            values.auto_send_prompt = next;
            if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                log::warn!("保存自动发送开关失败：{error}");
            }
        }
        cx.notify();
    }

    pub fn stop_ask_timeout(&mut self, request_id: &str) {
        let Some(timer) = self.ask_timeouts.get(request_id) else {
            return;
        };
        if !timer.eligible || timer.stopped() || timer.auto_submitted() {
            return;
        }
        let Some(approval) = self
            .approvals
            .iter()
            .find(|approval| approval_id(approval) == request_id)
        else {
            return;
        };
        let (questions, _) = parse_ask_questions(approval.request.get("questions"));
        let matches = self
            .ask_drafts
            .get(request_id)
            .is_some_and(|controls| ask_drafts_match_recommendation(&questions, controls));
        if !matches {
            if let Some(timer) = self.ask_timeouts.get_mut(request_id) {
                timer.stop_for_edit();
            }
        }
    }

    pub fn stop_ask_timeout_by_user(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if let Some(timer) = self.ask_timeouts.get_mut(request_id) {
            timer.stop_by_user();
        }
        cx.notify();
    }

    pub(crate) fn ask_timeout_view(&self, request_id: &str) -> (Duration, bool, bool, bool, bool) {
        self.ask_timeouts.get(request_id).map_or(
            (Duration::ZERO, false, false, false, false),
            |timer| {
                (
                    timer.remaining(),
                    timer.blocked(),
                    timer.stopped(),
                    timer.running(),
                    timer.auto_submitted(),
                )
            },
        )
    }

    pub fn tick_ask_timeouts(&mut self, cx: &mut Context<Self>) -> bool {
        self.ask_timeouts.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });
        self.ask_drafts.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });
        self.ask_pages.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });

        let active_requests: std::collections::HashSet<_> =
            self.approvals.iter().map(approval_id).collect();
        self.pending_ask_clears
            .retain(|(request_id, _)| active_requests.contains(request_id));
        let due: Vec<_> = self
            .ask_timeouts
            .iter_mut()
            .filter_map(|(request_id, timer)| {
                timer.tick();
                timer
                    .take_submission()
                    .map(|fields| (request_id.clone(), fields))
            })
            .collect();
        let mut changed = self.ask_timeouts.values().any(|timer| timer.running());
        for (request_id, fields) in due {
            if let Some(approval) = self
                .approvals
                .iter()
                .find(|approval| approval_id(approval) == request_id)
            {
                let task_id = approval.task_id.clone();
                self.respond_approval(task_id, request_id, fields);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
        changed
    }

    /// 丢弃一条待确认请求在界面侧的队列与附属状态（应答/引擎取消共用），不触发回发。
    pub(crate) fn forget_approval(&mut self, task_id: &str, request_id: &str) {
        self.cross_session_awaiting_edges
            .retain(|(tab, req, _)| !(tab == task_id && req == request_id));
        self.ask_timeouts.remove(request_id);
        self.ask_drafts.remove(request_id);
        self.ask_pages.remove(request_id);
        self.pending_ask_clears.retain(|(id, _)| id != request_id);
        self.dialog_cursor.retain(|(key, _), _| key.as_str() != request_id);
        self.approvals.retain(|approval| {
            approval.task_id != task_id || approval_id(approval) != request_id
        });
    }

    pub fn respond_approval(
        &mut self,
        task_id: String,
        request_id: String,
        fields: serde_json::Value,
    ) {
        // 引擎 plan mode 审批弹窗选「按计划执行」：引擎已自行退出 plan，这里恢复客户端原档位。
        let plan_approved = self
            .approvals
            .iter()
            .find(|approval| approval_id(approval) == request_id)
            .is_some_and(|approval| {
                crate::ui_request::is_plan_approval_request(&approval.request)
                    && fields
                        .get("value")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(crate::ui_request::is_plan_approve_choice)
            });
        if plan_approved {
            self.leave_plan_mode(&task_id, false);
        }
        self.forget_approval(&task_id, &request_id);
        self.actor.send(Command::RespondUi {
            task_id,
            request_id,
            fields,
        });
    }

    pub(crate) fn mode_for(&self, id: &str) -> &str {
        self.session_modes
            .get(id)
            .map(String::as_str)
            .unwrap_or(&self.default_mode)
    }

    pub fn mode_label(&self) -> &str {
        match &self.active_id {
            Some(id) => default_mode_label(mode_code(self.mode_for(id))),
            None => default_mode_label(mode_code(&self.default_mode)),
        }
    }

    pub fn set_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.mode = mode.clone();
        match &self.active_id {
            Some(task_id) => {
                if let Some(overlay) = approval_mode(&mode) {
                    self.plan_prev_modes.remove(task_id);
                    let code: String = mode_code(&mode).into();
                    let previous = self
                        .session_modes
                        .insert(task_id.clone(), code.clone());
                    self.actor.send(Command::SetMode {
                        task_id: task_id.clone(),
                        mode: overlay.into(),
                    });
                    let next_is_plan = code == "plan";
                    let prev_is_plan = previous
                        .as_deref()
                        .is_some_and(|value| mode_code(value) == "plan");
                    if next_is_plan != prev_is_plan {
                        self.sync_engine_plan_mode(task_id, next_is_plan);
                    }
                }
            }
            // 欢迎态没有会话可挂模式：选中的模式就是新会话的默认模式。
            None => self.default_mode = mode_code(&mode).into(),
        }
        cx.notify();
    }

    /// 引擎是否支持 `/plan`（19.8.3+）：支持时「规划」档即引擎 plan mode。
    pub(crate) fn engine_plan_supported(&self) -> bool {
        omp_core::omp_env::plan_mode_supported(self.status.omp_version.as_str())
    }

    /// 档位与引擎 plan mode 联动：进规划档发 `/plan on`，离开发 `/plan off`；旧引擎静默跳过。
    pub(crate) fn sync_engine_plan_mode(&self, task_id: &str, enabled: bool) {
        if self.engine_plan_supported() {
            self.actor.send(Command::SetPlanMode {
                task_id: task_id.to_string(),
                enabled,
            });
        }
    }

    /// 结束规划档：恢复自动进入前记录的档位（手动停在规划档则回到编辑），
    /// 并同步审批 overlay 与引擎 plan mode。`send_engine_off` 为 false 表示引擎已自行退出。
    pub(crate) fn leave_plan_mode(&mut self, task_id: &str, send_engine_off: bool) -> bool {
        let recorded = self.plan_prev_modes.remove(task_id);
        let previous = match recorded {
            Some(value) => Some(value),
            None if mode_code(self.mode_for(task_id)) == "plan" => Some("edit".to_string()),
            None => None,
        };
        let Some(previous) = previous else {
            return false;
        };
        let label = default_mode_label(mode_code(&previous));
        self.session_modes
            .insert(task_id.to_string(), mode_code(&previous).into());
        if self.active_id.as_deref() == Some(task_id) {
            self.mode = label.to_string();
        }
        if let Some(overlay) = approval_mode(label) {
            self.actor.send(Command::SetMode {
                task_id: task_id.to_string(),
                mode: overlay.into(),
            });
        }
        if send_engine_off {
            self.sync_engine_plan_mode(task_id, false);
        }
        true
    }

    /// prompt 历史按 tab 隔离：会话态用会话 id，欢迎态用 `welcome:<cwd>`。
    pub(crate) fn history_key(&self) -> String {
        self.active_id
            .clone()
            .or_else(|| {
                self.active_cwd
                    .as_ref()
                    .map(|cwd| format!("welcome:{cwd}"))
            })
            .unwrap_or_default()
    }

    /// ↑/↓ 召回历史（-1 更旧 / 1 更新）；返回 true 表示输入框内容已被改写。
    pub fn history_step(&mut self, direction: i32, cx: &mut Context<Self>) -> bool {
        let key = self.history_key();
        if key.is_empty() {
            return false;
        }
        let draft = self.draft_text();
        let limit = crate::settings::store::load(&self.dirs)
            .map(|values| values.recycle_prompt_history_limit as usize)
            .unwrap_or(50);
        match self.prompt_history.step(&key, direction, &draft, limit) {
            Some(text) => {
                self.set_draft(text, cx);
                true
            }
            None => false,
        }
    }

    pub(crate) fn history_limit(&self) -> usize {
        crate::settings::store::load(&self.dirs)
            .map(|values| values.recycle_prompt_history_limit as usize)
            .unwrap_or(50)
    }

    /// Ctrl+↑ 打开的 prompt 历史选择器（新→旧，按设置上限截断）。
    pub fn open_history_picker(&mut self, cx: &mut Context<Self>) {
        let entries = self
            .prompt_history
            .options(&self.history_key(), self.history_limit());
        if entries.is_empty() {
            return;
        }
        self.history_picker = Some(0);
        cx.notify();
    }

    pub fn history_picker_entries(&self) -> Vec<String> {
        self.prompt_history
            .options(&self.history_key(), self.history_limit())
    }

    pub fn move_history_picker(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(current) = self.history_picker else {
            return;
        };
        let len = self.history_picker_entries().len();
        let mut next = current;
        crate::welcome_state::move_selection(&mut next, len, delta);
        self.history_picker = Some(next);
        cx.notify();
    }

    pub fn close_history_picker(&mut self, cx: &mut Context<Self>) {
        if self.history_picker.take().is_some() {
            cx.notify();
        }
    }

    /// 历史选择器选中：写回草稿并退出历史游标（对齐 Tauri `applyHistoryPick`）。
    pub fn apply_history_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let entries = self.history_picker_entries();
        let Some(text) = entries.get(index).cloned() else {
            self.close_history_picker(cx);
            return;
        };
        self.history_picker = None;
        self.prompt_history.reset_cursor(&self.history_key());
        self.set_draft(text, cx);
    }

    pub(crate) fn active_turn_live(&self) -> bool {
        self.active_id
            .as_ref()
            .is_some_and(|id| self.is_session_busy(id))
    }

    /// 运行胶囊是否可见：回合运行中或结束后 5s 粘性窗口内。
    pub fn live_turn_active(&self, now_ms: i64) -> bool {
        self.active_id.is_some() && (self.active_turn_live() || self.turn_hold.active(now_ms))
    }

    /// 运行中时每秒重绘一次，让胶囊耗时走动；回合结束自动退出。
    pub(crate) fn ensure_turn_tick(&mut self, cx: &mut Context<Self>) {
        if self.turn_tick_active {
            return;
        }
        self.turn_tick_active = true;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1000))
                    .await;
                let Some(alive) = weak
                    .update(cx, |wb, cx| {
                        let now = now_unix_ms();
                        wb.turn_hold.update(wb.active_turn_live(), now);
                        let active = wb.live_turn_active(now);
                        if !active {
                            wb.turn_tick_active = false;
                        }
                        cx.notify();
                        active
                    })
                    .ok()
                else {
                    break;
                };
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// 输入框禁用态（优化中/无目标）；已退出会话暂未建模，见迁移台账。
    pub fn composer_disabled(&self) -> bool {
        crate::welcome_state::composer_input_disabled(
            self.active_id.is_some() || self.active_cwd.is_some(),
            false,
            self.optimizing.is_some(),
        )
    }

    /// 发送键（禁用, 加载中）。
    pub fn send_button_state(&self) -> (bool, bool) {
        let draft = self.draft_text();
        crate::welcome_state::send_button_state(
            &draft,
            self.active_id.is_some() || self.active_cwd.is_some(),
            self.optimizing.is_some(),
            self.sending,
        )
    }

    /// 当前输入框里的草稿文本（欢迎态按项目、会话态按会话 id）。
    pub fn draft_text(&self) -> String {
        if let Some(id) = &self.active_id {
            return self.drafts.get(id).cloned().unwrap_or_default();
        }
        match &self.active_cwd {
            Some(cwd) => self
                .drafts
                .get(&format!("welcome:{cwd}"))
                .cloned()
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    pub fn set_draft(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending_draft = Some(text.clone());
        if let Some(id) = &self.active_id {
            self.drafts.insert(id.clone(), text);
        } else if let Some(cwd) = &self.active_cwd {
            self.drafts.insert(format!("welcome:{cwd}"), text);
        }
        self.record_welcome_draft();
        cx.notify();
    }

    /// 计划卡「确认执行」：写入输入框并走正常发送链路。
    pub fn confirm_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.leave_plan_mode(&task_id, true);
        }
        self.send_text("按计划执行", window, cx);
    }

    pub fn send_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = &self.composer {
            let text = text.to_owned();
            composer.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.send(cx);
    }

    /// 计划卡「调整建议」：预填前缀并聚焦输入框。
    pub fn focus_draft(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_draft(prefix.to_owned(), cx);
        if let Some(composer) = &self.composer {
            let handle = composer.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
        cx.notify();
    }

    /// 计划分段批注：给某一块加一条批注条目（已存在不覆盖）。
    pub fn add_plan_note(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        excerpt: &str,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let mut draft = state.plan_notes.get(plan_id).cloned().unwrap_or_default();
            if draft.blocks.contains_key(&block) {
                return;
            }
            draft.blocks.insert(
                block,
                omp_core::plan_annotations::PlanBlockNote {
                    block,
                    excerpt: excerpt.to_owned(),
                    note: String::new(),
                },
            );
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 更新某条块批注的正文；草稿或条目不存在时忽略（不复活已删条目）。
    pub fn set_plan_note_text(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        note: String,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            if let Some(draft) = state.plan_notes.get_mut(plan_id) {
                if let Some(entry) = draft.blocks.get_mut(&block) {
                    entry.note = note;
                }
            }
        });
        cx.notify();
    }

    /// 更新整份计划的全局意见。
    pub fn set_plan_global_note(
        &mut self,
        session: &str,
        plan_id: &str,
        note: String,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let mut draft = state.plan_notes.get(plan_id).cloned().unwrap_or_default();
            draft.global = note;
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 删除一条块批注。
    pub fn remove_plan_note(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let Some(mut draft) = state.plan_notes.get(plan_id).cloned() else {
                return;
            };
            draft.blocks.remove(&block);
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 清空一份计划的全部批注草稿。
    pub fn clear_plan_notes(&mut self, session: &str, plan_id: &str, cx: &mut Context<Self>) {
        self.session_ui.mutate(session, |state| {
            state.plan_notes.remove(plan_id);
        });
        cx.notify();
    }

    /// 计划卡「按批注修订」：拼反馈正文发回模型，成功后清空草稿。
    pub fn send_plan_annotations(&mut self, session: &str, plan_id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self
            .session_ui
            .peek(session)
            .and_then(|state| state.plan_notes.get(plan_id))
            .cloned()
        else {
            return;
        };
        let notes: Vec<omp_core::plan_annotations::PlanBlockNote> =
            draft.blocks.values().cloned().collect();
        let feedback = omp_core::plan_annotations::build_plan_feedback(&notes, &draft.global);
        if feedback.is_empty() || self.active_cwd.is_none() {
            return;
        }
        // 批注反馈不携带输入框里尚未发送的附件与图片，发送后原样恢复。
        let attachments = std::mem::take(&mut self.attachments);
        let images = std::mem::take(&mut self.images);
        self.submit_message(feedback, false, cx);
        self.attachments = attachments;
        self.images = images;
        self.session_ui.mutate(session, |state| {
            state.plan_notes.remove(plan_id);
        });
        my_gpui_kit::services::toast_success(cx, "批注已发出，等模型出新一版计划");
        cx.notify();
    }

    pub fn add_images(&mut self, images: Vec<(String, String)>, cx: &mut Context<Self>) {
        if images.is_empty() {
            return;
        }
        self.images.extend(images);
        cx.notify();
    }

    pub fn add_attachments(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            let image = matches!(
                path.extension().and_then(|value| value.to_str()),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp")
            );
            if image {
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let name = path
                    .file_name()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.images.push((
                    name,
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                ));
            } else if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
        self.record_welcome_draft();
        self.persist_welcome_drafts();
        cx.notify();
    }

    pub fn optimize_draft(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.composer else { return };
        let original = input.read(cx).value().to_string();
        if original.trim().is_empty()
            || original.trim_start().starts_with('/')
            || self.optimizing.is_some()
        {
            return;
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        self.optimizing = Some(cancel);
        let dirs = self.dirs.clone();
        let cwd = self.active_cwd.clone().unwrap_or_default();
        let model = self.selected_model.clone();
        let weak = cx.weak_entity();
        let instruction = format!("请优化下面的任务提示词。保留原语言、目标、约束和技术细节，不执行任务，只返回优化后的提示词正文：\n\n{original}");
        cx.spawn(async move |_, cx| {
            let dirs = dirs.clone();
            let cwd = cwd.clone();
            let model = model.clone();
            let instruction = instruction.clone();
            let result = blocking_task(cx, move || {
                crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &instruction, worker_cancel)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |this, cx| {
                    this.optimizing = None;
                    match result {
                        Ok(text) => {
                            this.original_prompt = Some(original);
                            this.pending_draft = Some(text);
                        }
                        Err(error) => {
                            this.original_prompt = None;
                            if !error.contains("已取消") {
                                this.error = Some(error);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn export_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            return;
        };
        let file = std::path::PathBuf::from(&session.file);
        if !file.is_file() {
            self.error = Some("会话文件不存在，无法导出".into());
            cx.notify();
            return;
        }
        let weak = cx.weak_entity();
        my_gpui_kit::ext::file_dialog::save_file(
            window,
            cx,
            my_gpui_kit::ext::SaveFileOptions::new()
                .suggested_name(format!("{}.jsonl", session.id))
                .prompt("导出会话"),
            move |path, _, cx| {
                if let (my_gpui_kit::ext::FileDialogOutcome::Picked(path), Some(entity)) = (path, weak.upgrade()) {
                    let result = std::fs::copy(&file, &path)
                        .map(|_| ())
                        .map_err(|error| error.to_string());
                    entity.update(cx, |this, cx| {
                        this.error = result.err();
                        cx.notify();
                    });
                }
            },
        );
    }

    /// 分享会话：先弹确认（说明会上传到 omp 分享服务），确认后调 `omp share` 回显加密链接。
    pub fn share_session(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            return;
        };
        self.share_confirm = Some(session.file.clone());
        cx.notify();
    }

    pub fn cancel_share(&mut self, cx: &mut Context<Self>) {
        self.share_confirm = None;
        cx.notify();
    }

    /// 确认后后台跑 `omp share <session file>`，成功复制链接，失败明确报错（不回退复制文件）。
    pub fn confirm_share(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.share_confirm.take() else {
            return;
        };
        if self.share_busy {
            return;
        }
        self.share_busy = true;
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let args = vec!["share".to_string(), file];
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(120),
                        None,
                        "分享会话",
                    )
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.share_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        match omp_core::session_files::extract_share_link(&out.output) {
                            Some(link) => {
                                my_gpui_kit::services::copy_text(cx, link.clone());
                                my_gpui_kit::services::toast_success(
                                    cx,
                                    format!("已复制加密分享链接：{link}"),
                                );
                            }
                            None => my_gpui_kit::services::toast_warning(
                                cx,
                                format!("omp share 未返回链接：{}", out.output.trim()),
                            ),
                        }
                    }
                    Ok(out) => {
                        my_gpui_kit::services::toast_error(cx, format!("分享失败：{}", out.error));
                    }
                    Err(error) => {
                        my_gpui_kit::services::toast_error(cx, format!("分享失败：{error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

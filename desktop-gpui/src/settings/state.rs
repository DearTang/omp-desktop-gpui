use std::collections::BTreeMap;

use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::{
    component::input::InputEvent, div, prelude::FluentBuilder as _, px, Context, Entity,
    EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use omp_core::{host::AppDirs, proxy::ProxySettings, sidebar_state::ProjectsState};

use crate::StatusSnapshot;

use super::{
    model::Language,
    reliability::{AutoSwitchData, AutoSwitchKind, AutoSwitchRule, ReliabilitySettings},
    store,
    view::render_field,
};

#[derive(Clone, Debug)]
pub enum SettingsEvent {
    Domain(String),
    Page(String),
    SelectField(String),
    Theme(String),
    Accent(f32),
    FontScale(f32),
    Motion(bool),
    Split(f32),
    SidebarWidth(f32),
    SidebarCollapsed(bool),
    SidePanelWidth(f32),
    TerminalDockHeight(f32),
    UsageVisible(bool),
    UsageTheme(String),
    DoneNotice(bool),
    AskTimeoutEnabled(bool),
    AskTimeoutMinutes(i64),
    ChatMode(String),
    SmartPlan(bool),
    FastModeFeature(bool),
    ProxyEnabled(bool),
    ProxyScheme(String),
    ProxyInput(&'static str, String),
    DesktopSessionsOnly(bool),
    TestProxy,
    SaveProxy,
    ReliabilityToggle(&'static str, bool),
    ReliabilityInput(String, String),
    ApplyRetryDraft,
    SaveReliability,
    AddFallbackEntry,
    RemoveFallbackEntry(usize),
    AddFallbackWindow(usize),
    RemoveFallbackWindow(usize, usize),
    AutoSwitchAdd,
    AutoSwitchEdit(usize),
    AutoSwitchDelete(String),
    AutoSwitchToggle(String, bool),
    AutoSwitchInput(String, String),
    AutoSwitchKind(usize, AutoSwitchKind),
    AutoSwitchWeekday(usize, u8, bool),
    AutoSwitchPrimary(usize, bool),
    SaveAutoSwitchDraft,
    CancelAutoSwitchDraft,
    RunAutoSwitch(String),
}

impl EventEmitter<SettingsEvent> for SettingsState {}

pub struct SettingsState {
    pub dirs: AppDirs,
    pub current_workspace: String,
    pub status: StatusSnapshot,
    pub values: store::SettingsValues,
    saved_values: store::SettingsValues,
    pub autoswitch: AutoSwitchData,
    saved_autoswitch: AutoSwitchData,
    pub reliability_draft: ReliabilitySettings,
    pub autoswitch_draft: Option<AutoSwitchRule>,
    pub new_fallback_selector: String,
    pub proxy: ProxySettings,
    saved_proxy: ProxySettings,
    pub only_desktop_sessions: bool,
    pub language: Language,
    pub domain: String,
    pub page: String,
    pub selected_field: Option<String>,
    pub query: String,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub saving_proxy: bool,
    pub testing_proxy: bool,
    pub proxy_test: Option<String>,
    clear_search_input: bool,
    refresh_proxy_input: bool,
    pub refresh_reliability_inputs: bool,
    programmatic_input: bool,
    test_receiver:
        Option<std::sync::mpsc::Receiver<Result<omp_core::proxy::ProxyTestResult, String>>>,
    save_receiver: Option<std::sync::mpsc::Receiver<Result<ProxySettings, String>>>,
    inputs: BTreeMap<String, Entity<my_gpui_kit::component::input::InputState>>,
    textareas: BTreeMap<String, Entity<my_gpui_kit::component::input::TextareaState>>,
    subscriptions: Vec<Subscription>,
}

impl SettingsState {
    pub fn new(dirs: AppDirs, status: StatusSnapshot) -> Self {
        let loaded = store::load(&dirs);
        let projects = ProjectsState::load(&dirs);
        let mut error = loaded
            .as_ref()
            .err()
            .cloned()
            .or_else(|| projects.as_ref().err().cloned());
        let values = loaded.unwrap_or_default();
        let only_desktop_sessions = projects.unwrap_or_default().only_desktop_sessions;
        let saved_values = values.clone();
        let autoswitch = store::load_autoswitch(&dirs);
        if error.is_none() {
            error = autoswitch.as_ref().err().cloned();
        }
        let autoswitch = autoswitch.unwrap_or_default();
        let reliability_draft = values.reliability.clone();
        let saved_autoswitch = autoswitch.clone();
        let proxy = omp_core::proxy::current_settings();
        let saved_proxy = proxy.clone();
        Self {
            dirs,
            current_workspace: String::new(),
            status,
            values,
            saved_values,
            autoswitch,
            saved_autoswitch,
            reliability_draft,
            autoswitch_draft: None,
            new_fallback_selector: String::new(),
            proxy,
            saved_proxy,
            only_desktop_sessions,
            language: Language::Zh,
            domain: "appearance".into(),
            page: "appearance.theme".into(),
            selected_field: None,
            query: String::new(),
            error,
            notice: None,
            saving_proxy: false,
            testing_proxy: false,
            proxy_test: None,
            clear_search_input: false,
            refresh_proxy_input: false,
            refresh_reliability_inputs: false,
            programmatic_input: false,
            test_receiver: None,
            save_receiver: None,
            inputs: BTreeMap::new(),
            textareas: BTreeMap::new(),
            subscriptions: Vec::new(),
        }
    }

    pub fn sync_usage(&mut self, visible: bool, theme: &str, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.values.usage_visible != visible {
            self.values.usage_visible = visible;
            changed = true;
        }
        let theme = if theme == "compact" {
            "compact"
        } else {
            "classic"
        };
        if self.values.usage_theme != theme {
            self.values.usage_theme = theme.into();
            changed = true;
        }
        if changed {
            let previous = self.saved_values.clone();
            if let Err(error) = store::save(&self.dirs, &self.values) {
                self.values = previous;
                self.error = Some(error);
            } else {
                self.saved_values = self.values.clone();
                cx.emit(SettingsEvent::UsageVisible(visible));
            }
        }
    }

    fn ensure_more_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reliability = self.reliability_draft.clone();
        let draft = self.autoswitch_draft.clone();
        let mut fields: Vec<(String, String, &str)> = Vec::new();
        for (index, entry) in reliability.custom_fallback_chain.iter().enumerate() {
            fields.push((
                chain_input_id("selector", index),
                entry.selector.clone(),
                "provider/model",
            ));
            for (window, window_value) in entry.windows.iter().enumerate() {
                fields.push((
                    window_input_id(index, window, "start"),
                    window_value.start.clone(),
                    "HH:mm",
                ));
                fields.push((
                    window_input_id(index, window, "end"),
                    window_value.end.clone(),
                    "HH:mm",
                ));
            }
        }
        if let Some(rule) = &draft {
            fields.extend([
                (
                    rule_input_id(&rule.id, "name"),
                    rule.name.clone(),
                    "规则名称",
                ),
                (
                    rule_input_id(&rule.id, "from"),
                    rule.from_selector.clone(),
                    "provider/model；空=任意模型",
                ),
                (
                    rule_input_id(&rule.id, "to"),
                    rule.to_selector.clone(),
                    "provider/model",
                ),
                (rule_input_id(&rule.id, "time"), rule.time.clone(), "HH:mm"),
            ]);
        }
        for (id, value, placeholder) in fields {
            if self.inputs.contains_key(&id) {
                continue;
            }
            let input = my_gpui_kit::input_state::input(window, cx, &value, placeholder);
            let event_id = id.clone();
            let subscription = cx.subscribe(
                &input,
                move |this: &mut Self, input, event: &InputEvent, cx: &mut Context<Self>| {
                    if this.programmatic_input || !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = my_gpui_kit::input_state::value(&input, cx);
                    let event = if event_id.starts_with("autoswitch-rule-") {
                        SettingsEvent::AutoSwitchInput(event_id.clone(), value)
                    } else {
                        SettingsEvent::ReliabilityInput(event_id.clone(), value)
                    };
                    this.on_event(event, cx);
                },
            );
            self.inputs.insert(id.clone(), input);
            self.subscriptions.push(subscription);
        }
    }

    pub fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inputs.is_empty() {
            self.programmatic_input = true;
            if self.refresh_reliability_inputs {
                self.refresh_reliability_inputs = false;
                self.sync_reliability_inputs(window, cx);
            }
            if self.refresh_proxy_input {
                self.refresh_proxy_input = false;
                self.refresh_proxy_inputs(window, cx);
            }
            if self.clear_search_input {
                self.clear_search_input = false;
                if let Some(input) = self.inputs.get("search") {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            self.programmatic_input = false;
            return;
        }
        self.ensure_more_inputs(window, cx);
        let reliability = self.reliability_draft.clone();
        let mut fields: Vec<(String, String, &str)> = vec![
            ("search".into(), String::new(), "搜索设置 / Search settings"),
            ("proxy-host".into(), self.proxy.host.clone(), "代理地址"),
            ("proxy-port".into(), self.proxy.port.to_string(), "代理端口"),
            (
                "proxy-username".into(),
                self.proxy.username.clone(),
                "代理账号",
            ),
            (
                "proxy-password".into(),
                self.proxy.password.clone(),
                "代理密码",
            ),
            (
                "new-fallback-selector".into(),
                self.new_fallback_selector.clone(),
                "provider/model",
            ),
        ];
        self.programmatic_input = true;
        for (id, value, placeholder) in fields {
            let id = id.clone();
            if self.inputs.contains_key(&id) {
                continue;
            }
            let input = my_gpui_kit::input_state::input(window, cx, &value, placeholder);
            let event_id = id.clone();
            let subscription = cx.subscribe(
                &input,
                move |this: &mut Self, input, event: &InputEvent, cx: &mut Context<Self>| {
                    if this.programmatic_input || !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = my_gpui_kit::input_state::value(&input, cx);
                    let event = if event_id.starts_with("autoswitch-rule-") {
                        SettingsEvent::AutoSwitchInput(event_id.clone(), value)
                    } else if event_id == "new-fallback-selector" {
                        this.new_fallback_selector.clone_from(&value);
                        SettingsEvent::ReliabilityInput(event_id.clone(), value)
                    } else if event_id.starts_with("chain-") {
                        SettingsEvent::ReliabilityInput(event_id.clone(), value)
                    } else {
                        match event_id.as_str() {
                            "search" => SettingsEvent::SelectField(value),
                            "proxy-host" => SettingsEvent::ProxyInput("proxy-host", value),
                            "proxy-port" => SettingsEvent::ProxyInput("proxy-port", value),
                            "proxy-username" => SettingsEvent::ProxyInput("proxy-username", value),
                            _ => SettingsEvent::ProxyInput("proxy-password", value),
                        }
                    };
                    this.on_event(event, cx);
                },
            );
            self.inputs.insert(id.clone(), input);
            self.subscriptions.push(subscription);
        }
        self.programmatic_input = false;
        let textareas = [
            (
                "retry-codes",
                reliability
                    .retry_error_codes
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            ("block-rules", reliability.retry_block_rules.join("\n")),
        ];
        for (id, value) in textareas {
            if self.textareas.contains_key(id) {
                continue;
            }
            let textarea = my_gpui_kit::input_state::textarea(window, cx, &value, "每行一项");
            self.textareas.insert(id.to_string(), textarea);
        }
        self.refresh_reliability_inputs = false;
    }

    pub fn sync_reliability_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &self.reliability_draft;
        let mut values: Vec<(String, String)> = vec![(
            "new-fallback-selector".into(),
            self.new_fallback_selector.clone(),
        )];
        for (index, entry) in draft.custom_fallback_chain.iter().enumerate() {
            values.push((chain_input_id("selector", index), entry.selector.clone()));
            for (window_index, window_value) in entry.windows.iter().enumerate() {
                values.push((
                    window_input_id(index, window_index, "start"),
                    window_value.start.clone(),
                ));
                values.push((
                    window_input_id(index, window_index, "end"),
                    window_value.end.clone(),
                ));
            }
        }
        if let Some(rule) = &self.autoswitch_draft {
            values.extend([
                (rule_input_id(&rule.id, "name"), rule.name.clone()),
                (rule_input_id(&rule.id, "from"), rule.from_selector.clone()),
                (rule_input_id(&rule.id, "to"), rule.to_selector.clone()),
                (rule_input_id(&rule.id, "time"), rule.time.clone()),
            ]);
        }
        for (id, value) in values {
            if let Some(input) = self.inputs.get(&id) {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        let textareas = [
            (
                "retry-codes",
                draft
                    .retry_error_codes
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            ("block-rules", draft.retry_block_rules.join("\n")),
        ];
        for (id, value) in textareas {
            if let Some(textarea) = self.textareas.get(id) {
                textarea.update(cx, |textarea, cx| textarea.set_value(value, window, cx));
            }
        }
    }

    pub fn refresh_reliability_inputs(&mut self) {
        self.refresh_reliability_inputs = true;
    }

    pub fn textarea(
        &self,
        id: &str,
    ) -> Option<&Entity<my_gpui_kit::component::input::TextareaState>> {
        self.textareas.get(id)
    }

    fn textarea_text(&self, id: &str, cx: &Context<Self>) -> String {
        self.textareas
            .get(id)
            .map_or_else(String::new, |input| input.read(cx).value().to_string())
    }

    fn input_value(&self, id: &str, cx: &Context<Self>) -> String {
        self.inputs.get(id).map_or_else(String::new, |input| {
            my_gpui_kit::input_state::value(input, cx)
        })
    }

    pub fn on_event(&mut self, event: SettingsEvent, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        let previous = self.values.clone();
        let previous_autoswitch = self.autoswitch.clone();
        match &event {
            SettingsEvent::Domain(id) => {
                self.domain = id.clone();
                if let Some(page) = super::model::Catalog::get().domain_pages(id).first() {
                    self.page = page.id.clone();
                }
                self.selected_field = None;
            }
            SettingsEvent::Page(id) => {
                self.page = id.clone();
                self.selected_field = None;
            }
            SettingsEvent::SelectField(value) => {
                self.query = value.clone();
                self.selected_field = super::model::Catalog::get()
                    .search(value, self.language)
                    .first()
                    .map(|field| field.id.clone());
            }
            SettingsEvent::Theme(value) => self.values.theme = value.clone(),
            SettingsEvent::Accent(value) => self.values.accent_hue = *value,
            SettingsEvent::FontScale(value) => self.values.font_size_scale = *value,
            SettingsEvent::Motion(value) => self.values.motion = *value,
            SettingsEvent::Split(value) => {
                if !(0.25..=0.75).contains(value) {
                    self.error = Some("主副窗口占比必须在 25% 到 75% 之间".into());
                    cx.notify();
                    return;
                }
                self.values.split_ratio = *value;
            }
            SettingsEvent::SidebarWidth(value) => {
                if !(220.0..=420.0).contains(value) {
                    self.error = Some("侧栏宽度必须在 220 到 420 之间".into());
                    cx.notify();
                    return;
                }
                self.values.sidebar_width = *value;
            }
            SettingsEvent::SidebarCollapsed(value) => self.values.sidebar_collapsed = *value,
            SettingsEvent::SidePanelWidth(value) => {
                if !(240.0..=720.0).contains(value) {
                    self.error = Some("会话侧栏宽度必须在 240 到 720 之间".into());
                    cx.notify();
                    return;
                }
                self.values.side_panel_width = *value;
            }
            SettingsEvent::TerminalDockHeight(value) => {
                if !(160.0..=640.0).contains(value) {
                    self.error = Some("终端坞高度必须在 160 到 640 之间".into());
                    cx.notify();
                    return;
                }
                self.values.terminal_dock_height = *value;
            }
            SettingsEvent::UsageVisible(value) => self.values.usage_visible = *value,
            SettingsEvent::UsageTheme(value) => self.values.usage_theme = value.clone(),
            SettingsEvent::DoneNotice(value) => self.values.done_notice_enabled = *value,
            SettingsEvent::AskTimeoutEnabled(value) => self.values.ask_timeout_enabled = *value,
            SettingsEvent::AskTimeoutMinutes(value) => {
                if !(1..=30).contains(value) {
                    self.error = Some("提问超时时长必须在 1 到 30 分钟之间".into());
                    cx.notify();
                    return;
                }
                self.values.ask_timeout_minutes = *value;
            }
            SettingsEvent::ChatMode(value) => self.values.chat_mode = value.clone(),
            SettingsEvent::SmartPlan(value) => self.values.smart_plan_enabled = *value,
            SettingsEvent::FastModeFeature(value) => self.values.fast_mode_feature_enabled = *value,
            SettingsEvent::DesktopSessionsOnly(value) => {
                if self.only_desktop_sessions == *value {
                    return;
                }
                match store::set_only_desktop_sessions(&self.dirs, *value) {
                    Ok(projects) => self.only_desktop_sessions = projects.only_desktop_sessions,
                    Err(error) => {
                        self.error = Some(error);
                        cx.notify();
                        return;
                    }
                }
                self.notice = Some("设置已保存".into());
                cx.emit(event);
                cx.notify();
                return;
            }
            SettingsEvent::ProxyEnabled(value) => self.proxy.enabled = *value,
            SettingsEvent::ProxyScheme(value) => {
                self.proxy.scheme = value.clone();
                self.proxy.port = match self.proxy.scheme.as_str() {
                    "https" => 443,
                    "socks5" | "socks5h" => 1080,
                    _ => 8080,
                };
            }
            SettingsEvent::ProxyInput(id, value) => match *id {
                "proxy-host" => self.proxy.host = value.clone(),
                "proxy-username" => self.proxy.username = value.clone(),
                "proxy-password" => self.proxy.password = value.clone(),
                "proxy-port" => match value.parse::<u16>() {
                    Ok(port) => self.proxy.port = port,
                    Err(_) if !value.is_empty() => {
                        self.error = Some("代理端口必须是 0 到 65535 的整数".into());
                    }
                    Err(_) => {}
                },
                _ => {}
            },
            SettingsEvent::TestProxy => {
                self.test_proxy(cx);
                return;
            }
            SettingsEvent::SaveProxy => {
                self.save_proxy(cx);
                return;
            }
            SettingsEvent::ReliabilityToggle(key, value) => match *key {
                "retryEnabled" => self.reliability_draft.retry_enabled = *value,
                "emptyTurn" => self.reliability_draft.empty_turn_resume_enabled = *value,
                "fallbackEnabled" => self.reliability_draft.model_fallback_enabled = *value,
                "fallbackRecover" => self.reliability_draft.auto_retry_recover_original = *value,
                _ => return,
            },
            SettingsEvent::SaveReliability => {
                self.reliability_draft.retry_error_codes =
                    parse_codes(&self.textarea_text("retry-codes", cx));
                self.reliability_draft.retry_block_rules =
                    parse_lines(&self.textarea_text("block-rules", cx));
                let mut values = self.values.clone();
                values.reliability = self.reliability_draft.clone();
                if let Err(error) = store::save(&self.dirs, &values) {
                    self.reliability_draft = self.values.reliability.clone();
                    self.refresh_reliability_inputs = true;
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
                self.values = values;
                self.saved_values = self.values.clone();
                self.reliability_draft = self.values.reliability.clone();
                self.notice = Some("可靠性设置已保存".into());
                cx.emit(event);
                cx.notify();
                return;
            }
            SettingsEvent::ReliabilityInput(id, _) if id.starts_with("chain-") => {
                let value = self.input_value(id, cx);
                if let Some((entry_index, window_index, field)) = parse_window_id(id) {
                    if let Some(window) = self
                        .reliability_draft
                        .custom_fallback_chain
                        .get_mut(entry_index)
                        .and_then(|entry| entry.windows.get_mut(window_index))
                    {
                        match field {
                            "start" => window.start = value,
                            "end" => window.end = value,
                            _ => return,
                        }
                    }
                } else if let Some((index, _)) = parse_chain_id(id) {
                    if let Some(entry) = self.reliability_draft.custom_fallback_chain.get_mut(index)
                    {
                        entry.selector = value;
                    }
                }
            }
            SettingsEvent::ReliabilityInput(..) => {}
            SettingsEvent::ApplyRetryDraft => {
                self.reliability_draft.retry_error_codes =
                    parse_codes(&self.textarea_text("retry-codes", cx));
                self.reliability_draft.retry_block_rules =
                    parse_lines(&self.textarea_text("block-rules", cx));
            }
            SettingsEvent::AddFallbackEntry => {
                self.reliability_draft.custom_fallback_chain.push(
                    super::reliability::FallbackChainEntry {
                        selector: self.new_fallback_selector.trim().into(),
                        windows: Vec::new(),
                    },
                );
                self.new_fallback_selector.clear();
                self.refresh_reliability_inputs = true;
            }
            SettingsEvent::RemoveFallbackEntry(index) => {
                if *index < self.reliability_draft.custom_fallback_chain.len() {
                    self.reliability_draft.custom_fallback_chain.remove(*index);
                    self.refresh_reliability_inputs = true;
                }
            }
            SettingsEvent::AddFallbackWindow(index) => {
                if let Some(entry) = self.reliability_draft.custom_fallback_chain.get_mut(*index) {
                    entry.windows.push(super::reliability::FallbackWindow {
                        start: "00:00".into(),
                        end: "00:00".into(),
                        days: Vec::new(),
                    });
                    self.refresh_reliability_inputs = true;
                }
            }
            SettingsEvent::RemoveFallbackWindow(index, window) => {
                if let Some(entry) = self.reliability_draft.custom_fallback_chain.get_mut(*index) {
                    if *window < entry.windows.len() {
                        entry.windows.remove(*window);
                        self.refresh_reliability_inputs = true;
                    }
                }
            }
            SettingsEvent::AutoSwitchAdd => {
                self.autoswitch_draft = Some(AutoSwitchRule {
                    id: format!("as-{}", next_autoswitch_id()),
                    name: String::new(),
                    kind: AutoSwitchKind::QuotaDrain,
                    enabled: true,
                    time: "09:00".into(),
                    weekdays: vec![1, 2, 3, 4, 5],
                    from_selector: String::new(),
                    to_selector: String::new(),
                    switch_primary: true,
                });
                self.refresh_reliability_inputs = true;
            }
            SettingsEvent::AutoSwitchEdit(index) => {
                self.autoswitch_draft = self.autoswitch.rules.get(*index).cloned()
            }
            SettingsEvent::AutoSwitchDelete(id) => {
                self.autoswitch.rules.retain(|rule| rule.id != *id);
                self.autoswitch.last_fired.remove(id);
                if self
                    .autoswitch_draft
                    .as_ref()
                    .is_some_and(|rule| rule.id == *id)
                {
                    self.autoswitch_draft = None;
                }
            }
            SettingsEvent::AutoSwitchToggle(id, value) => {
                if let Some(rule) = self.autoswitch.rules.iter_mut().find(|rule| rule.id == *id) {
                    rule.enabled = *value;
                }
            }
            SettingsEvent::AutoSwitchInput(id, _) => {
                let value = self.input_value(id, cx);
                let Some(rule) = self.autoswitch_draft.as_mut() else {
                    return;
                };
                match rule_field(rule, id) {
                    Some("name") => rule.name = value,
                    Some("from") => rule.from_selector = value,
                    Some("to") => rule.to_selector = value,
                    Some("time") => rule.time = value,
                    _ => return,
                }
            }
            SettingsEvent::AutoSwitchKind(_, kind) => {
                if let Some(rule) = self.autoswitch_draft.as_mut() {
                    rule.kind = *kind;
                    self.refresh_reliability_inputs = true;
                }
            }
            SettingsEvent::AutoSwitchWeekday(_, day, checked) => {
                if let Some(rule) = self.autoswitch_draft.as_mut() {
                    if *checked {
                        if !rule.weekdays.contains(day) {
                            rule.weekdays.push(*day);
                        }
                    } else {
                        rule.weekdays.retain(|value| value != day);
                    }
                    self.refresh_reliability_inputs = true;
                }
            }
            SettingsEvent::AutoSwitchPrimary(_, value) => {
                if let Some(rule) = self.autoswitch_draft.as_mut() {
                    rule.switch_primary = *value;
                }
            }
            SettingsEvent::SaveAutoSwitchDraft => {
                let Some(rule) = self.autoswitch_draft.clone() else {
                    return;
                };
                let mut rule = rule;
                rule.name = rule.name.trim().into();
                rule.from_selector = rule.from_selector.trim().into();
                rule.to_selector = rule.to_selector.trim().into();
                if let Some(index) = self
                    .autoswitch
                    .rules
                    .iter()
                    .position(|item| item.id == rule.id)
                {
                    self.autoswitch.rules[index] = rule;
                } else {
                    self.autoswitch.rules.push(rule);
                }
                self.autoswitch_draft = None;
                self.refresh_reliability_inputs = true;
            }
            SettingsEvent::CancelAutoSwitchDraft => {
                self.autoswitch_draft = None;
                self.refresh_reliability_inputs = true;
            }
            SettingsEvent::RunAutoSwitch(id) => {
                self.notice = Some(format!("已请求执行自动切换规则 {id}"));
                cx.emit(event);
                cx.notify();
                return;
            }
        }
        if self.autoswitch != previous_autoswitch {
            if let Err(error) = store::save_autoswitch(&self.dirs, &self.autoswitch) {
                self.autoswitch = previous_autoswitch;
                self.autoswitch_draft = None;
                self.error = Some(error);
            } else {
                self.saved_autoswitch = self.autoswitch.clone();
                self.notice = Some("自动切换设置已保存".into());
            }
        } else if self.values != previous {
            if let Err(error) = store::save(&self.dirs, &self.values) {
                self.values = self.saved_values.clone();
                self.reliability_draft = self.values.reliability.clone();
                self.refresh_reliability_inputs = true;
                self.error = Some(error);
            } else {
                self.saved_values = self.values.clone();
                super::view::apply_kit(&self.values, cx);
                self.notice = Some("设置已保存".into());
            }
        }
        if self.values != previous {
            self.reliability_draft = self.values.reliability.clone();
        }
        if self.refresh_reliability_inputs {
            self.refresh_reliability_inputs = false;
        }
        cx.emit(event);
        cx.notify();
    }

    pub fn set_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        if self.current_workspace == path {
            return;
        }
        self.current_workspace = path;
        cx.notify();
    }

    pub fn jump_to_field(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(field) = super::model::Catalog::get()
            .fields
            .iter()
            .find(|field| field.id == id)
            .cloned()
        else {
            return;
        };
        self.domain = field.domain;
        self.page = field.page;
        self.selected_field = Some(field.id.clone());
        self.query.clear();
        self.clear_search_input = true;
        cx.notify();
    }

    fn test_proxy(&mut self, cx: &mut Context<Self>) {
        if self.testing_proxy || self.saving_proxy {
            return;
        }
        let draft = self.proxy.clone();
        self.testing_proxy = true;
        self.proxy_test = None;
        cx.notify();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.test_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(store::test_proxy(draft));
            })
            .detach();
    }

    fn save_proxy(&mut self, cx: &mut Context<Self>) {
        if self.saving_proxy {
            return;
        }
        let draft = self.proxy.clone();
        self.saving_proxy = true;
        cx.notify();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.save_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(store::save_proxy(draft));
            })
            .detach();
    }

    pub fn poll_proxy(&mut self, cx: &mut Context<Self>) {
        if let Some(receiver) = &self.test_receiver {
            if let Ok(result) = receiver.try_recv() {
                self.test_receiver = None;
                self.testing_proxy = false;
                self.proxy_test = Some(match result {
                    Ok(result) if result.ok => format!("连接成功，延迟 {} ms", result.latency_ms),
                    Ok(result) => result.message,
                    Err(error) => format!("连接失败：{error}"),
                });
                cx.notify();
            }
        }
        if let Some(receiver) = &self.save_receiver {
            if let Ok(result) = receiver.try_recv() {
                self.save_receiver = None;
                self.saving_proxy = false;
                match result {
                    Ok(saved) => {
                        self.proxy = saved.clone();
                        self.saved_proxy = saved;
                        self.refresh_proxy_input = true;
                        self.notice = Some("代理设置已保存，新会话生效".into());
                    }
                    Err(error) => {
                        self.proxy = self.saved_proxy.clone();
                        self.refresh_proxy_input = true;
                        self.error = Some(error);
                    }
                }
                cx.notify();
            }
        }
    }

    fn refresh_proxy_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let values = [
            ("proxy-host", self.proxy.host.clone()),
            ("proxy-port", self.proxy.port.to_string()),
            ("proxy-username", self.proxy.username.clone()),
            ("proxy-password", self.proxy.password.clone()),
        ];
        for (id, value) in values {
            if let Some(input) = self.inputs.get(id) {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }

    pub fn input(&self, id: &str) -> Option<&Entity<my_gpui_kit::component::input::InputState>> {
        self.inputs.get(id)
    }

    pub fn input_mut(
        &mut self,
        id: &str,
    ) -> Option<&mut Entity<my_gpui_kit::component::input::InputState>> {
        self.inputs.get_mut(id)
    }

    pub fn is_migrated(&self, id: &str) -> bool {
        matches!(
            id,
            "general.network.enabled"
                | "general.network.scheme"
                | "general.network.host"
                | "general.network.port"
                | "general.network.username"
                | "general.network.password"
                | "general.runtime.desktopOnly"
                | "general.notifications.done"
                | "general.runtime.askTimeout"
                | "general.runtime.askTimeoutMinutes"
                | "model.reliability.retryEnabled"
                | "model.reliability.emptyTurn"
                | "model.reliability.retryCodes"
                | "model.reliability.blockKeywords"
                | "model.reliability.retryAttempts"
                | "model.reliability.retryInterval"
                | "model.reliability.fallbackEnabled"
                | "model.reliability.fallbackMode"
                | "model.reliability.fallbackRecover"
                | "model.reliability.switchRuleName"
                | "model.reliability.switchKind"
                | "model.reliability.switchTime"
                | "model.reliability.switchWeekdays"
                | "model.reliability.switchFrom"
                | "model.reliability.switchTo"
                | "appearance.theme.mode"
                | "appearance.theme.accentHue"
                | "appearance.typography.fontSize"
                | "appearance.typography.motion"
                | "appearance.layout.split"
                | "appearance.layout.usageWidget"
                | "appearance.layout.usageTheme"
        )
    }
}

pub fn chain_input_id(field: &str, index: usize) -> String {
    format!("chain-{field}-{index}")
}

pub fn window_input_id(entry: usize, window: usize, field: &str) -> String {
    format!("chain-window-{entry}-{window}-{field}")
}

pub fn rule_input_id(id: &str, field: &str) -> String {
    format!("autoswitch-rule-{id}-{field}")
}

fn parse_chain_id(id: &str) -> Option<(usize, &str)> {
    let rest = id.strip_prefix("chain-")?;
    let (field, index) = rest.rsplit_once('-')?;
    if field != "selector" {
        return None;
    }
    Some((index.parse().ok()?, field))
}

fn parse_window_id(id: &str) -> Option<(usize, usize, &str)> {
    let rest = id.strip_prefix("chain-window-")?;
    let (entry, rest) = rest.split_once('-')?;
    let (window, field) = rest.split_once('-')?;
    if !matches!(field, "start" | "end") {
        return None;
    }
    Some((entry.parse().ok()?, window.parse().ok()?, field))
}

fn rule_field<'a>(rule: &AutoSwitchRule, id: &'a str) -> Option<&'a str> {
    let prefix = rule_input_id(&rule.id, "");
    let field = id.strip_prefix(&prefix)?;
    match field {
        "name" | "from" | "to" | "time" => Some(field),
        _ => None,
    }
}

fn parse_codes(text: &str) -> Vec<u16> {
    text.split(|character: char| character.is_whitespace() || character == ',' || character == '，')
        .filter(|value| !value.is_empty())
        .filter_map(|value| value.parse().ok())
        .collect()
}

fn parse_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn next_autoswitch_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    now.wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed))
}

impl Render for SettingsState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let catalog = super::model::Catalog::get();
        let language = self.language;
        let entity = cx.weak_entity();
        let current_domain = self.domain.clone();
        let current_page = self.page.clone();
        let selected_page = current_page.clone();
        let query = self.query.clone();
        let status = self.status.clone();
        let mut nav = my_gpui_kit::div()
            .w(my_gpui_kit::px(190.0))
            .min_h_0()
            .flex_shrink_0()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scrollbar()
            .border_r_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface);
        if let Some(input) = self.inputs.get("search") {
            nav = nav.child(
                my_gpui_kit::MyInput::new(input)
                    .id("settings-search-input")
                    .accessibility_label("搜索设置")
                    .clearable(true),
            );
        }
        for domain in &catalog.domains {
            let id = domain.id.clone();
            let domain_entity = entity.clone();
            nav = nav.child(
                div()
                    .id(format!("settings-domain-{}", domain.id))
                    .test_support()
                    .child(
                        my_gpui_kit::MyListRow::new(format!("settings-domain-row-{}", domain.id))
                            .aria_label(language.text(&domain.label))
                            .selected(domain.id == current_domain)
                            .child(language.text(&domain.label).to_string())
                            .on_click(move |_, cx| {
                                if let Some(entity) = domain_entity.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.on_event(SettingsEvent::Domain(id.clone()), cx)
                                    });
                                }
                            }),
                    ),
            );
            if domain.id == current_domain {
                let page_entity = entity.clone();
                let selected_page = selected_page.clone();
                nav =
                    nav.child(
                        my_gpui_kit::div().pl_3().flex_col().gap_1().children(
                            catalog
                                .domain_pages(&domain.id)
                                .into_iter()
                                .map(move |page| {
                                    let entity = page_entity.clone();
                                    let selected_page = selected_page.clone();
                                    let page_id = page.id.clone();
                                    let label = language.text(&page.label).to_string();
                                    div()
                                        .id(format!("settings-page-{}", page.id))
                                        .test_support()
                                        .child(
                                            my_gpui_kit::MyListRow::new(format!(
                                                "settings-page-row-{}",
                                                page.id
                                            ))
                                            .aria_label(label.clone())
                                            .selected(page.id == selected_page)
                                            .child(label)
                                            .on_click(move |_, cx| {
                                                if let Some(entity) = entity.upgrade() {
                                                    entity.update(cx, |this, cx| {
                                                        this.on_event(
                                                            SettingsEvent::Page(page_id.clone()),
                                                            cx,
                                                        )
                                                    });
                                                }
                                            }),
                                        )
                                }),
                        ),
                    );
            }
        }
        let error = self.error.clone();
        let notice = self.notice.clone();
        let proxy_test = self.proxy_test.clone();
        let mut content = my_gpui_kit::div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_6()
            .flex_col()
            .gap_4()
            .overflow_y_scrollbar();
        let title = catalog
            .page(&current_page)
            .map(|page| language.text(&page.label).to_string())
            .unwrap_or_else(|| "设置".into());
        content = content.child(
            my_gpui_kit::div()
                .text_xl()
                .font_weight(my_gpui_kit::FontWeight::BOLD)
                .child(title),
        );
        if !query.trim().is_empty() {
            let results = catalog.search(&query, language);
            content = content.child(
                my_gpui_kit::div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("{} 个匹配项；选择结果跳转并高亮", results.len())),
            );
            for field in results {
                let entity = entity.clone();
                let field_id = field.id.clone();
                let page_label = catalog
                    .page(&field.page)
                    .map(|page| language.text(&page.label).to_string())
                    .unwrap_or_default();
                let label = language.text(&field.label).to_string();
                content = content.child(
                    div()
                        .id(format!("settings-result-{}", field.id))
                        .test_support()
                        .child(
                            my_gpui_kit::MyListRow::new(format!(
                                "settings-result-row-{}",
                                field.id
                            ))
                            .aria_label(label.clone())
                            .child(label)
                            .child(page_label)
                            .on_click(move |_, cx| {
                                if let Some(entity) = entity.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.jump_to_field(field_id.clone(), cx)
                                    });
                                }
                            }),
                        ),
                );
            }
        } else {
            if current_page == "general.diagnostics" {
                content = content.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child("运行环境"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .child(format!("应用版本：{}", status.app_version)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .child(format!("omp 版本：{}", status.omp_version)),
                        )
                        .child(div().text_xs().child(status.health_text()))
                        .child(
                            div()
                                .text_xs()
                                .child(format!("数据目录：{}", status.data_dir.display())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .child(format!("日志目录：{}", status.log_dir.display())),
                        ),
                );
            }
            if current_page == "model.context" {
                let dirs = self.dirs.clone();
                let workspace = self.current_workspace.clone();
                let panel = window.use_keyed_state("settings-context-files", cx, |_, cx| {
                    super::context_view::ContextFilesPanel::new(&dirs)
                });
                if panel.read(cx).workspace() != workspace {
                    panel.update(cx, |panel, cx| panel.set_workspace(workspace, cx));
                }
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                content = content.child(panel);
            }
            if current_page == "model.prompts" {
                let dirs = self.dirs.clone();
                let workspace = self.current_workspace.clone();
                let panel = window.use_keyed_state("settings-prompts-personas", cx, |_, cx| {
                    super::prompts_view::PromptsPanel::new(&dirs)
                });
                if panel.read(cx).workspace() != workspace {
                    panel.update(cx, |panel, cx| panel.set_workspace(workspace, cx));
                }
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                content = content.child(panel);
            }
            if current_page == "general.network" {
                content = content.child(
                    div().flex().gap_2().child(
                        my_gpui_kit::MyButton::new("setting-proxy-save")
                            .label("保存代理设置")
                            .primary()
                            .disabled(self.saving_proxy || self.testing_proxy)
                            .on_click({
                                let entity = entity.clone();
                                move |_, cx| {
                                    if let Some(entity) = entity.upgrade() {
                                        entity.update(cx, |this, cx| {
                                            this.on_event(SettingsEvent::SaveProxy, cx)
                                        });
                                    }
                                }
                            }),
                    ),
                );
                content = content.child(
                    div()
                        .id("setting-proxy-test-status")
                        .test_support()
                        .text_xs()
                        .child(if self.testing_proxy {
                            "正在测试代理连接…".to_string()
                        } else {
                            proxy_test.unwrap_or_default()
                        }),
                );
            }
            if current_page == "model.reliability" {
                content = content.child(
                    my_gpui_kit::MyButton::new("save-reliability")
                        .label("保存可靠性设置")
                        .primary()
                        .on_click({
                            let entity = entity.clone();
                            move |_, cx| {
                                if let Some(entity) = entity.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.on_event(SettingsEvent::SaveReliability, cx)
                                    });
                                }
                            }
                        }),
                );
            }
            if !matches!(current_page.as_str(), "model.context" | "model.prompts") {
                for (_, fields) in catalog.groups_on(&current_page) {
                    let group = fields
                        .first()
                        .map(|field| field.group_label.clone())
                        .unwrap_or_default();
                    content = content.child(
                        my_gpui_kit::div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(group),
                    );
                    for field in fields {
                        content = content.child(render_field(self, &field.id, window, cx));
                    }
                }
            }
        }
        my_gpui_kit::div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .bg(p.bg_base)
            .text_color(p.text_primary)
            .child(nav)
            .child(
                content
                    .when_some(error, |this, error| {
                        this.child(
                            my_gpui_kit::MyAlert::new("settings-error", error)
                                .title("设置错误")
                                .tone(my_gpui_kit::MyTone::Danger),
                        )
                    })
                    .when_some(notice, |this, notice| {
                        this.child(
                            my_gpui_kit::MyAlert::new("settings-notice", notice)
                                .title("设置")
                                .tone(my_gpui_kit::MyTone::Success),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::AppContext as _;

    fn setup() -> (tempfile::TempDir, AppDirs, StatusSnapshot) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "settings-state-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let status = StatusSnapshot {
            app_version: "test".into(),
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        (temp, dirs, status)
    }

    #[my_gpui_kit::test]
    fn reliability_draft_save_rolls_back_invalid_values(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.reliability_draft.retry_max_attempts = 6;
            state.on_event(SettingsEvent::SaveReliability, cx);
            assert_eq!(state.values.reliability.retry_max_attempts, 3);
            assert_eq!(state.reliability_draft.retry_max_attempts, 3);
            assert!(state.error.is_some());
            state.reliability_draft.retry_max_attempts = 5;
            state.on_event(SettingsEvent::SaveReliability, cx);
            assert_eq!(
                store::load(&dirs).unwrap().reliability.retry_max_attempts,
                5
            );
        });
    }

    #[my_gpui_kit::test]
    fn autoswitch_draft_saves_and_manual_run_emits(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        let (sender, receiver) = std::sync::mpsc::channel();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&entity, move |_, event: &SettingsEvent, _| {
                if matches!(event, SettingsEvent::RunAutoSwitch(_)) {
                    let _ = sender.send(event.clone());
                }
            })
        });
        entity.update(cx, |state, cx| {
            state.on_event(SettingsEvent::AutoSwitchAdd, cx);
            let id = state.autoswitch_draft.as_ref().unwrap().id.clone();
            state.autoswitch_draft.as_mut().unwrap().name = "备用".into();
            state.autoswitch_draft.as_mut().unwrap().to_selector = "b/model".into();
            state.on_event(SettingsEvent::SaveAutoSwitchDraft, cx);
            assert_eq!(store::load_autoswitch(&dirs).unwrap().rules.len(), 1);
            state.on_event(SettingsEvent::RunAutoSwitch(id), cx);
        });
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SettingsEvent::RunAutoSwitch(_)));
    }

    #[my_gpui_kit::test]
    fn theme_change_is_applied_and_persisted(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.on_event(SettingsEvent::Theme("light".into()), cx);
            assert_eq!(state.values.theme, "light");
            assert_eq!(
                cx.global::<my_gpui_kit::KitConfig>().theme_preference,
                my_gpui_kit::ThemeMode::Light
            );
        });
        assert_eq!(store::load(&dirs).unwrap().theme, "light");
    }

    #[my_gpui_kit::test]
    fn search_jump_keeps_selected_field_highlighted(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs, status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.jump_to_field("general.network.port".into(), cx);
            assert_eq!(state.page, "general.network");
            assert_eq!(
                state.selected_field.as_deref(),
                Some("general.network.port")
            );
            assert!(state.query.is_empty());
            assert!(state.clear_search_input);
        });
    }

    #[my_gpui_kit::test]
    fn proxy_test_result_is_polled_into_the_page(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs, status)));
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(omp_core::proxy::ProxyTestResult {
                ok: false,
                latency_ms: 2,
                message: "连接失败：测试".into(),
            }))
            .unwrap();
        entity.update(cx, |state, _| {
            state.testing_proxy = true;
            state.test_receiver = Some(receiver);
        });
        entity.update(cx, |state, cx| state.poll_proxy(cx));
        let result = cx.update(|cx| {
            let state = entity.read(cx);
            (state.testing_proxy, state.proxy_test.clone())
        });
        assert!(!result.0);
        assert_eq!(result.1.as_deref(), Some("连接失败：测试"));
    }

    #[test]
    fn settings_restore_after_reopening() {
        let (_temp, dirs, status) = setup();
        let mut values = SettingsState::new(dirs.clone(), status.clone()).values;
        values.theme = "system".into();
        values.accent_hue = 240.0;
        values.font_size_scale = 1.2;
        values.motion = false;
        store::save(&dirs, &values).unwrap();
        assert_eq!(SettingsState::new(dirs, status).values, values);
    }
}

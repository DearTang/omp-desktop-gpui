use std::collections::BTreeMap;

use my_gpui_kit::ScrollableElement as _;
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
    /// 会话正文（消息流）字号，单位 px。
    SessionFontSize(f32),
    Motion(bool),
    SideWindowSplit(f32),
    SidebarWidth(f32),
    SidebarCollapsed(bool),
    TerminalDockHeight(f32),
    UsageVisible(bool),
    UsageHideDetails(bool),
    UsageTheme(String),
    DoneNotice(bool),
    AskTimeoutEnabled(bool),
    AskTimeoutMinutes(i64),
    ChatMode(String),
    SmartPlan(bool),
    FastModeFeature(bool),
    MemoryToolsDisabled(bool),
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
    RpcRequest {
        command: String,
        params: serde_json::Value,
        tag: String,
    },
    ReloadValues,
    SetString(String, String),
    SetBool(String, bool),
    SetNumber(String, f64),
    SetText(String, String),
    GcPreview,
    /// 模型配置（models.yml）已变更：让工作台重读并刷新模型选择器。
    ModelsChanged,
    /// 设置页左上角「返回首页」：由宿主关闭设置页。
    Back,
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
    /// 子智能体并发上限（omp config.yml 的 task.maxConcurrency；未设置时显示默认 5）。
    pub subagent_max_concurrency: i64,
    pub language: Language,
    pub domain: String,
    pub page: String,
    pub selected_field: Option<String>,
    /// 正在录制快捷键的动作键（search / newSession / ...）；None 表示未录制。
    pub shortcut_recording: Option<String>,
    pub query: String,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub saving_proxy: bool,
    pub testing_proxy: bool,
    pub proxy_test: Option<String>,
    pub gc_preview: Option<String>,
    clear_search_input: bool,
    refresh_proxy_input: bool,
    pub refresh_reliability_inputs: bool,
    programmatic_input: bool,
    test_receiver:
        Option<std::sync::mpsc::Receiver<Result<omp_core::proxy::ProxyTestResult, String>>>,
    save_receiver: Option<std::sync::mpsc::Receiver<Result<ProxySettings, String>>>,
    rpc_results: Vec<(String, Result<serde_json::Value, String>)>,
    inputs: BTreeMap<String, Entity<my_gpui_kit::component::input::InputState>>,
    textareas: BTreeMap<String, Entity<my_gpui_kit::component::input::TextareaState>>,
    subscriptions: Vec<Subscription>,
}

/// 把开机自启动偏好落到系统启动项；测试构建只验证偏好保存，不碰注册表。
fn apply_autostart(enable: bool) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    omp_core::autostart::set_enabled(crate::APP_TITLE, enable)
}

/// 子智能体并发上限的唯一数据源是 omp config.yml 的 task.maxConcurrency；未设置按默认 5 展示。
fn read_subagent_max_concurrency(dirs: &AppDirs) -> i64 {
    omp_core::omp_config::read_config(dirs, None)
        .ok()
        .and_then(|snapshot| snapshot.task_max_concurrency)
        .map(|value| value as i64)
        .unwrap_or(5)
}

/// 主题字符串（dark/light/system）按当前实际明暗解析：system 看 KitConfig 当前模式。
fn theme_is_dark(theme: &str, cx: &my_gpui_kit::App) -> bool {
    match theme {
        "dark" => true,
        "light" => false,
        // system：apply_kit 之前 KitConfig 里还是旧主题，直接读当前窗口外观
        _ => matches!(
            cx.window_appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ),
    }
}

fn settings_title(query: &str, current_page: &str, language: super::model::Language) -> String {
    if query.trim().is_empty() {
        super::model::Catalog::get()
            .page(current_page)
            .map(|page| language.text(&page.label).to_string())
            .unwrap_or_else(|| "设置".into())
    } else {
        format!("搜索“{}”", query.trim())
    }
}

fn settings_breadcrumb(query: &str, current_page: &str, language: super::model::Language) -> String {
    if !query.trim().is_empty() {
        return "设置 / 搜索结果".into();
    }
    let catalog = super::model::Catalog::get();
    let Some(page) = catalog.page(current_page) else {
        return "设置".into();
    };
    let domain = catalog
        .domains
        .iter()
        .find(|domain| domain.id == page.domain)
        .map(|domain| language.text(&domain.label))
        .unwrap_or("设置");
    format!("设置 / {domain} / {}", language.text(&page.label))
}

fn settings_description(query: &str, current_page: &str, language: super::model::Language) -> String {
    if !query.trim().is_empty() {
        return match language {
            super::model::Language::Zh => "按字段名称、描述或关键词查找设置项。".into(),
            super::model::Language::En => "Search settings by label, description, or keyword.".into(),
        };
    }
    match (language, current_page) {
        (super::model::Language::Zh, "model.providers") => {
            "管理供应商连接、模型清单与登录方式。".into()
        }
        (super::model::Language::En, "model.providers") => {
            "Manage provider connections, model catalogs, and sign-in methods.".into()
        }
        _ => {
            let title = settings_title("", current_page, language);
            match language {
                super::model::Language::Zh => format!("管理{title}相关偏好。"),
                super::model::Language::En => format!("Manage preferences for {title}."),
            }
        }
    }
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
        let mut values = loaded.unwrap_or_default();
        // 遥测开关的唯一真值是 telemetry-consent.json，设置项只是镜像。
        values.telemetry_enabled = omp_core::telemetry::consent_status(&dirs).enabled;
        let only_desktop_sessions = projects.unwrap_or_default().only_desktop_sessions;
        let subagent_max_concurrency = read_subagent_max_concurrency(&dirs);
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
            subagent_max_concurrency,
            language: Language::Zh,
            domain: "appearance".into(),
            page: "appearance.theme".into(),
            selected_field: None,
            shortcut_recording: None,
            query: String::new(),
            error,
            notice: None,
            saving_proxy: false,
            testing_proxy: false,
            proxy_test: None,
            gc_preview: None,
            clear_search_input: false,
            refresh_proxy_input: false,
            refresh_reliability_inputs: false,
            programmatic_input: false,
            test_receiver: None,
            save_receiver: None,
            rpc_results: Vec::new(),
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
            (
                "setting-background-url".into(),
                self.values.background_url.clone(),
                "背景图片地址",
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
                    } else if event_id == "setting-background-url" {
                        SettingsEvent::SetText(
                            "appearance.window.backgroundUrl".into(),
                            value,
                        )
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

    /// 字号快捷键专用：一次性写入界面 / 终端 / 会话三处字号并落盘。
    ///
    /// 与 `on_event` 不同，这里不走字段 id 匹配——快捷键可能改的是设置页里
    /// 还没有对应控件的字段（如会话字号）。
    pub fn set_font_values(
        &mut self,
        font_size_scale: f32,
        terminal_font_size: f32,
        session_font_size: f32,
        cx: &mut Context<Self>,
    ) {
        let previous = self.values.clone();
        self.values.font_size_scale = font_size_scale;
        self.values.terminal_font_size = terminal_font_size;
        self.values.session_font_size = session_font_size;
        if let Err(error) = store::save(&self.dirs, &self.values) {
            self.values = previous;
            self.error = Some(error);
            cx.notify();
            return;
        }
        self.saved_values = self.values.clone();
        super::view::apply_kit(&self.values, cx);
        self.notice = Some("字号已保存".into());
        cx.notify();
    }

    /// 设置页存在尚未保存的草稿时，控制接口的写入需要让路。
    pub fn has_unsaved_changes(&self) -> bool {
        self.values != self.saved_values
            || self.reliability_draft != self.saved_values.reliability
            || self.autoswitch_draft.is_some()
            || self.proxy != self.saved_proxy
    }

    /// 批量回滚后从磁盘重新加载设置，丢弃草稿并重新应用外观。
    pub fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        // 读取失败时保留当前内存值并记错误：用默认值覆盖会把用户设置静默重置。
        let mut values = match store::load(&self.dirs) {
            Ok(values) => values,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        // 与 new() 同口径：遥测开关的唯一真值是 telemetry-consent.json，settings.json 只是镜像
        values.telemetry_enabled = omp_core::telemetry::consent_status(&self.dirs).enabled;
        let autoswitch = match store::load_autoswitch(&self.dirs) {
            Ok(data) => data,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.values = values;
        self.saved_values = self.values.clone();
        self.reliability_draft = self.values.reliability.clone();
        self.autoswitch = autoswitch;
        self.saved_autoswitch = self.autoswitch.clone();
        self.autoswitch_draft = None;
        self.proxy = omp_core::proxy::current_settings();
        self.saved_proxy = self.proxy.clone();
        match ProjectsState::load(&self.dirs) {
            Ok(projects) => self.only_desktop_sessions = projects.only_desktop_sessions,
            Err(error) => self.error = Some(error),
        }
        self.refresh_reliability_inputs = true;
        self.refresh_proxy_input = true;
        super::view::apply_kit(&self.values, cx);
        cx.notify();
    }

    pub fn on_event(&mut self, event: SettingsEvent, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        let previous = self.values.clone();
        let previous_autoswitch = self.autoswitch.clone();
        match &event {
            SettingsEvent::ModelsChanged => {}
            SettingsEvent::Back => {
                self.shortcut_recording = None;
                cx.emit(event);
                cx.notify();
                return;
            }
            SettingsEvent::Domain(id) => {
                self.shortcut_recording = None;
                self.domain = id.clone();
                if let Some(page) = super::model::Catalog::get().domain_pages(id).first() {
                    self.page = page.id.clone();
                }
                self.selected_field = None;
            }
            SettingsEvent::Page(id) => {
                self.shortcut_recording = None;
                self.page = id.clone();
                self.selected_field = None;
                if id == "general.runtime" {
                    self.subagent_max_concurrency = read_subagent_max_concurrency(&self.dirs);
                }
            }
            SettingsEvent::SelectField(value) => {
                self.query = value.clone();
                self.selected_field = super::model::Catalog::get()
                    .search(value, self.language)
                    .first()
                    .map(|field| field.id.clone());
            }
            SettingsEvent::Theme(value) => {
                self.values.theme = value.clone();
                self.values.prose_theme = if theme_is_dark(value, cx) {
                    self.values.prose_theme_dark.clone()
                } else {
                    self.values.prose_theme_light.clone()
                };
            }
            SettingsEvent::Accent(value) => self.values.accent_hue = *value,
            SettingsEvent::FontScale(value) => self.values.font_size_scale = *value,
            SettingsEvent::SessionFontSize(value) => {
                if !value.is_finite() || !(10.0..=32.0).contains(value) {
                    self.error = Some("会话字号必须在 10 到 32 之间".into());
                    cx.notify();
                    return;
                }
                self.values.session_font_size = value.round();
            }
            SettingsEvent::Motion(value) => self.values.motion = *value,
            SettingsEvent::SideWindowSplit(value) => {
                if !value.is_finite() || !(20.0..=60.0).contains(value) {
                    self.error = Some("主副窗口占比必须在 20% 到 60% 之间".into());
                    cx.notify();
                    return;
                }
                self.values.side_window_split = value.round();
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
            SettingsEvent::TerminalDockHeight(value) => {
                if !(160.0..=640.0).contains(value) {
                    self.error = Some("终端坞高度必须在 160 到 640 之间".into());
                    cx.notify();
                    return;
                }
                self.values.terminal_dock_height = *value;
            }
            SettingsEvent::UsageVisible(value) => self.values.usage_visible = *value,
            SettingsEvent::UsageHideDetails(value) => self.values.usage_hide_details = *value,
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
            SettingsEvent::MemoryToolsDisabled(value) => self.values.memory_tools_disabled = *value,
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
            SettingsEvent::RpcRequest { .. } => {
                cx.emit(event);
                cx.notify();
                return;
            }
            SettingsEvent::ReloadValues => {
                match store::load(&self.dirs) {
                    Ok(values) => {
                        self.values = values.clone();
                        self.saved_values = values;
                        self.reliability_draft = self.values.reliability.clone();
                    }
                    Err(error) => self.error = Some(error),
                }
                cx.emit(event);
                cx.notify();
                return;
            }
            SettingsEvent::SetString(id, value) => {
                if id == "general.language.ui" {
                    self.values.language = value.clone();
                    self.language = if value == "en" {
                        Language::En
                    } else {
                        Language::Zh
                    };
                } else {
                    self.apply_field_string(id, value, cx);
                }
            }
            SettingsEvent::SetBool(id, value) => {
                if id == "general.privacy.telemetry" {
                    match omp_core::telemetry::set_enabled(&self.dirs, *value) {
                        Ok(_) => self.values.telemetry_enabled = *value,
                        Err(error) => {
                            self.error = Some(error);
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    self.apply_field_bool(id, *value);
                }
            }
            SettingsEvent::SetNumber(id, value) => {
                if id == "general.runtime.subagentMaxConcurrency" {
                    self.apply_subagent_max_concurrency(*value);
                } else {
                    self.apply_field_number(id, *value);
                }
            }
            SettingsEvent::SetText(id, value) => self.apply_field_text(id, value),
            SettingsEvent::GcPreview => {
                // 白名单内开关：会话范围用 --stale，日志/缓存范围用 --blobs，其余走默认预览。
                let flags = match self.values.gc_scope.as_str() {
                    "sessions" => vec!["--stale".to_string()],
                    "logs" => vec!["--blobs".to_string()],
                    _ => Vec::new(),
                };
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { omp_core::omp_env::omp_gc_preview_sync(flags) })
                        .await;
                    let _ = this.update(cx, |state, cx| {
                        match result {
                            Ok(result) if result.ok => {
                                state.gc_preview = Some(result.output.trim().to_string());
                            }
                            Ok(result) => {
                                state.gc_preview = None;
                                state.error = Some(if result.error.is_empty() {
                                    "清理预览失败".into()
                                } else {
                                    result.error
                                });
                            }
                            Err(error) => {
                                state.gc_preview = None;
                                state.error = Some(error);
                            }
                        }
                        cx.emit(SettingsEvent::GcPreview);
                        cx.notify();
                    });
                })
                .detach();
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
            // 与批量保存同一套顺序与回滚：先落盘成功再动开机自启注册表，
            // 避免保存失败时内存回滚了而注册表已改。
            let _ = self.commit_patched_values(previous.clone(), cx);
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

    fn apply_field_string(&mut self, id: &str, value: &str, cx: &my_gpui_kit::App) {
        match id {
            "general.language.output" => self.values.output_language = value.to_string(),
            "general.runtime.crossSessionMode" => {
                self.values.cross_session_mode = value.to_string()
            }
            "appearance.theme.accent" => {
                self.values.accent = value.to_string();
                self.values.accent_hue = match value {
                    "blue" => 210.0,
                    "violet" => 270.0,
                    "amber" => 40.0,
                    "rose" => 340.0,
                    _ => 180.0,
                };
            }
            "appearance.theme.prose" => {
                self.values.prose_theme = value.to_string();
                // 同步写回当前明暗对应的 dark/light 字段：切主题时按它回写，不写会覆盖用户选择
                if theme_is_dark(&self.values.theme, cx) {
                    self.values.prose_theme_dark = value.to_string();
                } else {
                    self.values.prose_theme_light = value.to_string();
                }
            }
            "appearance.window.material" => self.values.window_material = value.to_string(),
            "appearance.window.backgroundMode" => {
                self.values.background_mode = value.to_string()
            }
            "appearance.floating.quotaDisplay" => {
                self.values.floating_quota_display = value.to_string()
            }
            "general.diagnostics.logRetention" => self.values.log_retention = value.to_string(),
            "general.diagnostics.gcScope" => self.values.gc_scope = value.to_string(),
            "appearance.layout.processDisplay" => {
                self.values.process_display = value.to_string()
            }
            "appearance.layout.detailsDefault" => {
                self.values.details_default = value.to_string()
            }
            _ => {}
        }
    }

    fn apply_field_bool(&mut self, id: &str, value: bool) {
        match id {
            "general.startup.autostart" => self.values.autostart = value,
            "chat.autoSendPrompt" => self.values.auto_send_prompt = value,
            "general.startup.picker" => self.values.startup_picker = value,
            "general.runtime.idleExit" => self.values.idle_exit = value,
            "general.runtime.crossSession" => self.values.cross_session = value,
            "general.runtime.untrustedProject" => self.values.untrusted_project = value,
            "appearance.layout.infoBar" => self.values.info_bar = value,
            "appearance.floating.ball" => self.values.floating_ball = value,
            _ => {}
        }
    }

    /// 子智能体并发上限写入 omp config.yml（1–64），不落 settings.json。
    fn apply_subagent_max_concurrency(&mut self, value: f64) {
        let limit = value.round().clamp(1.0, 64.0) as i64;
        match omp_core::omp_config::save_config_patch(
            &self.dirs,
            None,
            &serde_json::json!({ "taskMaxConcurrency": limit }),
        ) {
            Ok(snapshot) => {
                self.subagent_max_concurrency = snapshot
                    .task_max_concurrency
                    .map(|value| value as i64)
                    .unwrap_or(limit);
                self.notice = Some("子智能体并发上限已保存到 omp config.yml".into());
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
    }

    fn apply_field_number(&mut self, id: &str, value: f64) {
        match id {
            "general.runtime.idleExitMinutes" => self.values.idle_exit_minutes = value.round() as i64,
            "general.runtime.maxSessions" => self.values.max_sessions = value.round() as i64,
            "general.runtime.memoryThreshold" => {
                self.values.memory_threshold_gb = value.round().clamp(1.0, 32.0) as i64
            }
            "appearance.typography.opacity" => self.values.opacity = value as f32,
            "appearance.typography.popupOpacity" => self.values.popup_opacity = value as f32,
            "appearance.window.frost" => self.values.frost = value as f32,
            "appearance.window.backgroundIntensity" => {
                self.values.background_intensity = value as f32
            }
            "appearance.floating.warnThreshold" => {
                let warn = value.round().clamp(1.0, 99.0) as i64;
                self.values.floating_warn_threshold = warn;
                if self.values.floating_danger_threshold <= warn {
                    // 阈值滑块步长为 5，联动值也对齐到 5 的倍数。
                    self.values.floating_danger_threshold =
                        (((warn / 5) + 1) * 5).min(100);
                }
            }
            "appearance.floating.dangerThreshold" => {
                let danger = value.round().clamp(2.0, 100.0) as i64;
                self.values.floating_danger_threshold = danger;
                if self.values.floating_warn_threshold >= danger {
                    // 阈值滑块步长为 5，联动值也对齐到 5 的倍数。
                    self.values.floating_warn_threshold =
                        (((danger - 1) / 5) * 5).max(1);
                }
            }
            _ => {}
        }
    }

    fn apply_field_text(&mut self, id: &str, value: &str) {
        match id {
            "appearance.window.backgroundUrl" => self.values.background_url = value.to_string(),
            "general.shortcuts.search"
            | "general.shortcuts.newSession"
            | "general.shortcuts.fontIncrease"
            | "general.shortcuts.fontDecrease"
            | "general.shortcuts.fontReset" => {
                let key = id.trim_start_matches("general.shortcuts.").to_string();
                if crate::shortcut_keys::parse_shortcut(value).is_none() {
                    self.error = Some(format!("快捷键格式无效：{value}（示例：Ctrl+K）"));
                    return;
                }
                self.values.shortcuts.insert(key, value.trim().to_string());
            }
            _ => {}
        }
    }

    /// 主窗动作 `settings.patch`：把已校验补丁写入设置并沿用统一保存/回滚路径。
    pub fn apply_settings_patch(
        &mut self,
        patch: &[(String, serde_json::Value)],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let previous = self.values.clone();
        for (key, value) in patch {
            if let Err(error) = self.apply_settings_patch_key(key, value) {
                self.values = previous;
                return Err(error);
            }
        }
        self.commit_patched_values(previous, cx)
    }

    /// 主窗动作 `appearance.patch`：把已校验外观补丁写入设置。
    pub fn apply_appearance_patch(
        &mut self,
        patch: &[(String, serde_json::Value)],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let previous = self.values.clone();
        let has_follow = patch.iter().any(|(key, _)| key == "followSystemTheme");
        let follow_on = patch
            .iter()
            .find(|(key, _)| key == "followSystemTheme")
            .and_then(|(_, value)| value.as_bool())
            .unwrap_or(false);
        let mut is_dark: Option<bool> = None;
        for (key, value) in patch {
            match key.as_str() {
                "followSystemTheme" => {}
                "isDark" => is_dark = value.as_bool(),
                "backgroundMode" => {
                    self.values.background_mode = value.as_str().unwrap_or_default().to_string()
                }
                "backgroundImage" => {
                    self.values.background_url = value.as_str().unwrap_or_default().to_string()
                }
                "backgroundOpacity" => {
                    self.values.opacity = value.as_f64().unwrap_or(1.0) as f32
                }
                "accentHue" => self.values.accent_hue = value.as_f64().unwrap_or(210.0) as f32,
                "popupSolidity" => {
                    self.values.popup_opacity = value.as_f64().unwrap_or(1.0) as f32
                }
                "windowMaterial" => {
                    self.values.window_material = value.as_str().unwrap_or_default().to_string()
                }
                "windowFrost" => self.values.frost = value.as_f64().unwrap_or(0.0) as f32,
                "uiFontScale" => {
                    self.values.font_size_scale = value.as_f64().unwrap_or(1.0) as f32
                }
                "motionEnabled" => self.values.motion = value.as_bool().unwrap_or(true),
                "proseThemeDark" => {
                    self.values.prose_theme_dark = value.as_str().unwrap_or_default().to_string();
                }
                "proseThemeLight" => {
                    self.values.prose_theme_light = value.as_str().unwrap_or_default().to_string();
                }
                "uiSolidity" => {
                    self.values.ui_solidity = value.as_f64().unwrap_or(1.0) as f32
                }
                other => {
                    self.values = previous;
                    return Err(format!("外观设置 {other} 不开放"));
                }
            }
        }
        if has_follow && follow_on {
            self.values.theme = "system".into();
        } else if let Some(dark) = is_dark {
            self.values.theme = if dark { "dark" } else { "light" }.into();
        } else if has_follow && self.values.theme == "system" {
            let dark = matches!(
                cx.global::<my_gpui_kit::KitConfig>().theme.mode,
                my_gpui_kit::ThemeMode::Dark
            );
            self.values.theme = if dark { "dark" } else { "light" }.into();
        }
        // 按最终主题把对应口径写回 prose_theme（跟随系统时看当前实际明暗），
        // 补丁里同时改 theme 与 proseTheme* 时不再读到旧主题
        self.values.prose_theme = if theme_is_dark(&self.values.theme, cx) {
            self.values.prose_theme_dark.clone()
        } else {
            self.values.prose_theme_light.clone()
        };
        self.commit_patched_values(previous, cx)
    }

    /// 主窗动作 `shortcuts.set`：写回快捷键绑定并保存。
    pub fn apply_shortcut_set(
        &mut self,
        id: &str,
        keys: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let previous = self.values.clone();
        match keys {
            Some(keys) if !keys.is_empty() => {
                self.values.shortcuts.insert(id.to_string(), keys);
            }
            _ => {
                self.values.shortcuts.remove(id);
            }
        }
        self.commit_patched_values(previous, cx)
    }

    fn apply_settings_patch_key(
        &mut self,
        key: &str,
        value: &serde_json::Value,
    ) -> Result<(), String> {
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
        let flag = |value: &serde_json::Value| value.as_bool().unwrap_or(false);
        let number = |value: &serde_json::Value| value.as_f64().unwrap_or(0.0);
        match key {
            "chatMode" => self.values.chat_mode = text(value),
            "defaultModel" => self.values.default_model = text(value),
            "outputLanguage" => self.values.output_language = text(value),
            "smartPlanEnabled" => self.values.smart_plan_enabled = flag(value),
            "sessionInfoBarExpanded" => self.values.info_bar = flag(value),
            "fastModeFeatureEnabled" => self.values.fast_mode_feature_enabled = flag(value),
            "defaultThinking" => self.values.default_thinking = text(value),
            "fastMode" => self.values.fast_mode = flag(value),
            "expertLibraryEnabled" => self.values.expert_library_enabled = flag(value),
            "subagentModelPolicy" => self.values.subagent_model_policy = text(value),
            "subagentFixedModel" => self.values.subagent_fixed_model = text(value),
            "subagentFollowMainNames" => {
                self.values.subagent_follow_main_names = value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "mcpExcludedFromDefault" => {
                self.values.mcp_excluded_from_default = value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "compactTiers" => self.values.compact_tiers = value.as_array().cloned().unwrap_or_default(),
            "startupSessionPickerEnabled" => self.values.startup_picker = flag(value),
            "memoryToolsDisabled" => self.values.memory_tools_disabled = flag(value),
            "sessionIdleExitEnabled" => self.values.idle_exit = flag(value),
            "sessionIdleExitMinutes" => {
                let minutes = number(value).round() as i64;
                if !(1..=1440).contains(&minutes) {
                    return Err("空闲退出时间必须在 1 到 1440 分钟之间".into());
                }
                self.values.idle_exit_minutes = minutes;
            }
            "askTimeoutEnabled" => self.values.ask_timeout_enabled = flag(value),
            "askTimeoutMinutes" => {
                let minutes = number(value).round() as i64;
                if !(1..=30).contains(&minutes) {
                    return Err("提问超时时长必须在 1 到 30 分钟之间".into());
                }
                self.values.ask_timeout_minutes = minutes;
            }
            "crossSessionEnabled" => self.values.cross_session = flag(value),
            "untrustedProject" => self.values.untrusted_project = flag(value),
            "crossSessionDefaultMode" => self.values.cross_session_mode = text(value),
            "maxLiveSessions" => {
                let max = number(value).round() as i64;
                if !(1..=64).contains(&max) {
                    return Err("最大同时运行会话数必须在 1 到 64 之间".into());
                }
                self.values.max_sessions = max;
            }
            "liveSessionMemoryThresholdGb" => {
                let threshold = number(value).round() as i64;
                if !(1..=32).contains(&threshold) {
                    return Err("内存阈值必须在 1 到 32 GB 之间".into());
                }
                self.values.memory_threshold_gb = threshold;
            }
            "promptHistoryLimit" => {
                self.values.recycle_prompt_history_limit = number(value).max(0.0) as u32
            }
            "autoRetryEnabled" => self.values.reliability.retry_enabled = flag(value),
            "emptyTurnResumeEnabled" => {
                self.values.reliability.empty_turn_resume_enabled = flag(value)
            }
            "autoRetryModelFallback" => {
                self.values.reliability.model_fallback_enabled = flag(value)
            }
            "modelFallbackMode" => {
                self.values.reliability.model_fallback_mode = match text(value).as_str() {
                    "preference" => super::reliability::FallbackMode::Preference,
                    "custom" => super::reliability::FallbackMode::Custom,
                    other => return Err(format!("模型回退模式非法：{other}")),
                };
            }
            "autoRetryRecoverOriginal" => {
                self.values.reliability.auto_retry_recover_original = flag(value)
            }
            "retryErrorCodes" => {
                let items = value.as_array().ok_or("重试错误码必须是数组")?;
                let mut codes = Vec::with_capacity(items.len());
                for item in items {
                    let code = item
                        .as_u64()
                        .and_then(|code| u16::try_from(code).ok())
                        .filter(|code| (100..=599).contains(code))
                        .ok_or("重试错误码必须是 100 到 599 的整数")?;
                    codes.push(code);
                }
                self.values.reliability.retry_error_codes = codes;
            }
            "retryMaxAttempts" => {
                self.values.reliability.retry_max_attempts = number(value).max(1.0) as u32
            }
            "retryIntervalSeconds" => {
                self.values.reliability.retry_interval_seconds = number(value).max(0.0) as u64
            }
            "retryBlockRules" => {
                self.values.reliability.retry_block_rules = value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "terminalShell" => self.values.terminal_shell = text(value),
            "terminalFontFamily" => self.values.terminal_font_family = text(value),
            "customFallbackChain" => {
                self.values.reliability.custom_fallback_chain =
                    serde_json::from_value(value.clone())
                        .map_err(|error| format!("降级链格式非法：{error}"))?;
            }
            other => return Err(format!("设置项 {other} 尚未在 GPUI 接通")),
        }
        Ok(())
    }

    fn commit_patched_values(
        &mut self,
        previous: store::SettingsValues,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.values == previous {
            return Ok(());
        }
        if let Err(error) = store::save(&self.dirs, &self.values) {
            self.values = previous;
            self.reliability_draft = self.values.reliability.clone();
            self.refresh_reliability_inputs = true;
            self.error = Some(error.clone());
            cx.notify();
            return Err(error);
        }
        if previous.autostart != self.values.autostart {
            if let Err(error) = apply_autostart(self.values.autostart) {
                self.values.autostart = previous.autostart;
                if let Err(restore) = store::save(&self.dirs, &self.values) {
                    log::warn!("回滚自启动设置失败：{restore}");
                }
                self.reliability_draft = self.values.reliability.clone();
                self.refresh_reliability_inputs = true;
                self.error = Some(error.clone());
                cx.notify();
                return Err(error);
            }
        }
        self.saved_values = self.values.clone();
        self.reliability_draft = self.values.reliability.clone();
        if previous.cross_session != self.values.cross_session
            || previous.cross_session_mode != self.values.cross_session_mode
            || previous.output_language != self.values.output_language
        {
            if let Err(error) = crate::app_ui_actions::sync_cross_session_config(
                &self.dirs,
                &self.values,
                None,
            ) {
                log::warn!("同步跨项目协作配置失败：{error}");
            }
        }
        if previous.log_retention != self.values.log_retention {
            crate::logging::cleanup_now(&self.dirs);
        }
        super::view::apply_kit(&self.values, cx);
        self.notice = Some("设置已保存".into());
        cx.notify();
        Ok(())
    }

    /// 开始录制某个动作的快捷键（值：search / newSession / ...）。
    pub fn begin_shortcut_recording(&mut self, key: String, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        self.shortcut_recording = Some(key);
        cx.notify();
    }

    /// 取消录制（Esc）。
    pub fn cancel_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        if self.shortcut_recording.take().is_some() {
            cx.notify();
        }
    }

    /// 录制完成：把新组合写回设置并走统一保存链路。
    pub fn finish_shortcut_recording(&mut self, key: &str, chord: String, cx: &mut Context<Self>) {
        self.shortcut_recording = None;
        let id = format!("general.shortcuts.{key}");
        self.on_event(SettingsEvent::SetText(id, chord), cx);
    }

    pub fn push_rpc_result(&mut self, tag: String, result: Result<serde_json::Value, String>, cx: &mut Context<Self>) {
        self.rpc_results.push((tag, result));
        cx.notify();
    }

    pub fn take_rpc_results(&mut self) -> Vec<(String, Result<serde_json::Value, String>)> {
        std::mem::take(&mut self.rpc_results)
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
        // S4：通用 / 外观 / 扩展 19 页全部有 GPUI 落点（扩展页面板由 extensions_view 承载）。
        if id.starts_with("workspace.")
            || id.starts_with("data.")
            || id.starts_with("general.")
            || id.starts_with("appearance.")
            || id.starts_with("extensions.")
        {
            return true;
        }
        if matches!(
            id,
            "model.providers.id"
                | "model.providers.alias"
                | "model.providers.api"
                | "model.providers.baseUrl"
                | "model.providers.apiKey"
                | "model.providers.channel"
                | "model.providers.quota"
                | "model.defaults.chatMode"
                | "model.defaults.smartPlan"
                | "model.defaults.fastMode"
                | "model.context.memoryTools"
                | "model.context.files"
                | "model.prompts.prompts"
                | "model.prompts.personas"
                | "model.compaction.thresholds"
        ) {
            return true;
        }
        matches!(
            id,
            "model.reliability.retryEnabled"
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
        let p = my_gpui_kit::palette(cx);
        let catalog = super::model::Catalog::get();
        let language = self.language;
        let entity = cx.weak_entity();
        let current_domain = self.domain.clone();
        let current_page = self.page.clone();
        let query = self.query.clone();
        let back_entity = entity.clone();
        let mut nav = my_gpui_kit::div()
            .w(my_gpui_kit::px(224.0))
            .min_h_0()
            .flex_shrink_0()
            .flex_col()
            .gap_1()
            .p_3()
            .overflow_y_scrollbar()
            .border_r_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .id("settings-page-close")
                    .test_support()
                    .child(
                        my_gpui_kit::MyListRow::new("settings-back-row")
                            .aria_label("返回首页")
                            .leading(
                                my_gpui_kit::MyIcon::new("ArrowLeft")
                                    .size(px(crate::ui_metrics::icon::INLINE))
                                    .color(p.text_secondary),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text_secondary)
                                    .child("返回首页"),
                            )
                            .on_click(move |_, cx| {
                                if let Some(entity) = back_entity.upgrade() {
                                    entity.update(cx, |_, cx| cx.emit(SettingsEvent::Back));
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child("设置"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("偏好、模型与工作区"),
                    ),
            );
        if let Some(input) = self.inputs.get("search") {
            nav = nav.child(
                my_gpui_kit::MyInput::new(input)
                    .id("settings-search-input")
                    .accessibility_label("搜索设置")
                    .prefix(
                        my_gpui_kit::MyIcon::new("Search")
                            .size(px(crate::ui_metrics::icon::INLINE))
                            .color(p.text_tertiary),
                    )
                    .clearable(true),
            );
        }
        nav = nav.child(div().h(px(1.0)).bg(p.border_subtle).my_2());
        nav = nav.child(
            div()
                .px_2()
                .text_xs()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.text_tertiary)
                .child("分区"),
        );
        for domain in &catalog.domains {
            let id = domain.id.clone();
            let domain_entity = entity.clone();
            let selected = domain.id == current_domain;
            let count = catalog.domain_pages(&domain.id).len();
            let icon = if domain.icon.is_empty() {
                "Setting"
            } else {
                domain.icon.as_str()
            };
            let mut group = div()
                .id(format!("settings-domain-{}", domain.id))
                .test_support()
                .flex_col()
                .child(
                    my_gpui_kit::MyListRow::new(format!("settings-domain-row-{}", domain.id))
                        .aria_label(language.text(&domain.label))
                        .selected(selected)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    my_gpui_kit::MyIcon::new(icon)
                                        .size(px(crate::ui_metrics::icon::INLINE))
                                        .color(if selected { p.accent } else { p.text_tertiary }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(language.text(&domain.label).to_string()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if selected {
                                            p.accent
                                        } else {
                                            p.text_tertiary
                                        })
                                        .child(count.to_string()),
                                )
                                .child(
                                    my_gpui_kit::MyIcon::new(if selected {
                                        "ChevronDown"
                                    } else {
                                        "ChevronRight"
                                    })
                                    .size(px(crate::ui_metrics::icon::CHEVRON))
                                    .color(if selected { p.accent } else { p.text_tertiary }),
                                ),
                        )
                        .on_click(move |_, cx| {
                            if let Some(entity) = domain_entity.upgrade() {
                                entity.update(cx, |this, cx| {
                                    this.on_event(SettingsEvent::Domain(id.clone()), cx)
                                });
                            }
                        }),
                );
            if selected {
                for page in catalog.domain_pages(&domain.id) {
                    let page_entity = entity.clone();
                    let page_id = page.id.clone();
                    let label = language.text(&page.label).to_string();
                    let selected = page.id == current_page;
                    let icon = if page.icon.is_empty() {
                        "FolderOpened"
                    } else {
                        page.icon.as_str()
                    };
                    group = group.child(
                        div().pl_4().child(
                            div()
                                .id(format!("settings-page-{}", page.id))
                                .test_support()
                                .child(
                                    my_gpui_kit::MyListRow::new(format!(
                                        "settings-page-row-{}",
                                        page.id
                                    ))
                                    .aria_label(label.clone())
                                    .selected(selected)
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                my_gpui_kit::MyIcon::new(icon)
                                                    .size(px(crate::ui_metrics::icon::INLINE))
                                                    .color(if selected {
                                                        p.accent
                                                    } else {
                                                        p.text_tertiary
                                                    }),
                                            )
                                            .child(div().flex_1().child(label)),
                                    )
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = page_entity.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.on_event(
                                                    SettingsEvent::Page(page_id.clone()),
                                                    cx,
                                                )
                                            });
                                        }
                                    }),
                                ),
                        ),
                    );
                }
            }
            nav = nav.child(group);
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
            .gap_4();
        // 页面头（面包屑 + 标题）固定，只滚动正文区；供应商页正文不滚，由面板内部两栏各自滚动。
        let mut body = my_gpui_kit::div()
            .flex_1()
            .min_h_0()
            .flex_col()
            .gap_4();
        let title = settings_title(&query, &current_page, language);
        content = content
            .child(
                div()
                    .id("settings-breadcrumb")
                    .test_support()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(settings_breadcrumb(&query, &current_page, language)),
            )
            .child(
                my_gpui_kit::MyPageHeader::new(title)
                    .description(settings_description(&query, &current_page, language)),
            );
        if !query.trim().is_empty() {
            let results = catalog.search(&query, language);
            body = body.child(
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
                body = body.child(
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
            if let Some(view) =
                super::general_view::render_page(self, &current_page, window, cx)
            {
                body = body.child(view);
            }
            if let Some(view) =
                super::appearance_view::render_page(self, &current_page, window, cx)
            {
                body = body.child(view);
            }
            if let Some(view) =
                super::extensions_view::render_page(self, &current_page, window, cx)
            {
                body = body.child(view);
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
                body = body.child(panel);
            }
            if current_page == "model.context" {
                body = body.child(render_field(
                    self,
                    "model.context.memoryTools",
                    window,
                    cx,
                ));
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
                if panel.update(cx, |panel, _| panel.take_settings_changed()) {
                    if let Ok(values) = store::load(&self.dirs) {
                        self.values = values.clone();
                        self.saved_values = values;
                        self.reliability_draft = self.values.reliability.clone();
                    }
                }
                body = body.child(panel);
            }
            if current_page == "model.providers" {
                let dirs = self.dirs.clone();
                let settings = entity.clone();
                let rpc_results = self.take_rpc_results();
                let panel = window.use_keyed_state("settings-models-providers", cx, |_, cx| {
                    super::models_view::ModelsPanel::new(&dirs, settings.clone())
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                if !rpc_results.is_empty() {
                    panel.update(cx, |panel, cx| panel.apply_rpc_results(rpc_results, cx));
                }
                body = body.child(panel);
            }
            if current_page == "model.compaction" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-compaction", cx, |_, cx| {
                    super::models_view::CompactionPanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "workspace.projects" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-projects", cx, |_, cx| {
                    super::workspace_view::ProjectsPanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "workspace.terminal" {
                let dirs = self.dirs.clone();
                let settings = entity.clone();
                let panel = window.use_keyed_state("settings-terminal", cx, |_, cx| {
                    super::workspace_view::TerminalPanel::new(&dirs, settings.clone())
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "workspace.remoteDev" {
                let panel = window.use_keyed_state("settings-remote-hosts", cx, |_, cx| {
                    super::workspace_view::RemoteHostsPanel::new()
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "workspace.ompConfig" {
                let dirs = self.dirs.clone();
                let workspace = self.current_workspace.clone();
                let panel = window.use_keyed_state("settings-omp-config", cx, |_, cx| {
                    super::workspace_view::OmpConfigPanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(&workspace, cx));
                } else {
                    panel.update(cx, |panel, cx| panel.set_workspace(&workspace, cx));
                }
                body = body.child(panel);
            }
            if current_page == "workspace.remoteAccess" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-remote-access", cx, |_, cx| {
                    super::workspace_view::RemoteControlPanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "data.usage" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-usage", cx, |_, cx| {
                    super::usage_view::UsagePanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "data.recycle" {
                let dirs = self.dirs.clone();
                let settings = entity.clone();
                let panel = window.use_keyed_state("settings-recycle", cx, |_, cx| {
                    super::data_view::RecyclePanel::new(&dirs, settings.clone())
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "data.configDir" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-config-dir", cx, |_, cx| {
                    super::data_view::ConfigDirPanel::new(&dirs)
                });
                body = body.child(panel);
            }
            if current_page == "data.appControl" {
                let dirs = self.dirs.clone();
                let panel = window.use_keyed_state("settings-app-control", cx, |_, cx| {
                    super::data_view::AppControlPanel::new(&dirs)
                });
                if !panel.read(cx).is_loaded() {
                    panel.update(cx, |panel, cx| panel.refresh(cx));
                }
                body = body.child(panel);
            }
            if current_page == "data.about" {
                let dirs = self.dirs.clone();
                let status = self.status.clone();
                let panel = window.use_keyed_state("settings-about", cx, |_, cx| {
                    super::data_view::AboutPanel::new(&dirs, status.clone())
                });
                body = body.child(panel);
            }
            if current_page == "general.network" {
                body = body.child(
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
                body = body.child(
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
                body = body.child(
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
            let is_panel_page = current_page.starts_with("general.")
                || current_page.starts_with("appearance.")
                || current_page.starts_with("extensions.")
                || matches!(
                current_page.as_str(),
                "model.context"
                    | "model.prompts"
                    | "model.providers"
                    | "model.compaction"
                    | "workspace.projects"
                    | "workspace.terminal"
                    | "workspace.remoteDev"
                    | "workspace.ompConfig"
                    | "workspace.remoteAccess"
                    | "data.usage"
                    | "data.recycle"
                    | "data.configDir"
                    | "data.appControl"
                    | "data.about"
            );
            if !is_panel_page {
                for (_, fields) in catalog.groups_on(&current_page) {
                    let group = fields
                        .first()
                        .map(|field| field.group_label.clone())
                        .unwrap_or_default();
                    body = body.child(
                        my_gpui_kit::div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(group),
                    );
                    for field in fields {
                        body = body.child(render_field(self, &field.id, window, cx));
                    }
                }
            }
        }
        if current_page == "model.providers" {
            content = content.child(body);
        } else {
            content = content.child(body.overflow_y_scrollbar());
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
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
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
    fn reload_from_disk_refreshes_inputs_and_projects_flag(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        let mut values = store::load(&dirs).unwrap();
        values.theme = "light".into();
        store::save(&dirs, &values).unwrap();
        store::set_only_desktop_sessions(&dirs, true).unwrap();
        entity.update(cx, |state, cx| {
            state.reload_from_disk(cx);
            assert_eq!(state.values.theme, "light");
            assert!(state.only_desktop_sessions);
            assert!(state.refresh_reliability_inputs);
            assert!(state.refresh_proxy_input);
        });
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

    #[test]
    fn settings_breadcrumb_and_description_explain_model_page() {
        assert_eq!(
            settings_breadcrumb("", "model.providers", Language::Zh),
            "设置 / 模型与对话 / 提供商与模型"
        );
        assert_eq!(
            settings_breadcrumb("代理", "model.providers", Language::Zh),
            "设置 / 搜索结果"
        );
        assert!(settings_description("", "model.providers", Language::Zh).contains("供应商连接"));
    }

    #[test]
    fn settings_title_switches_between_page_and_search_results() {
        assert_eq!(settings_title("", "data.usage", Language::Zh), "使用统计");
        assert_eq!(
            settings_title("代理", "data.usage", Language::Zh),
            "搜索“代理”"
        );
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
    fn shortcut_recording_rejects_invalid_and_persists_valid_binding(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        entity.update(cx, |state, cx| {
            // 非法文本拒绝且保留旧值
            state.on_event(
                SettingsEvent::SetText("general.shortcuts.search".into(), "Ctrl+".into()),
                cx,
            );
            assert!(state.error.is_some(), "非法快捷键应报错");
            assert!(!state.values.shortcuts.contains_key("search"));

            // 录制流程：开始 → 完成写入并持久化
            state.begin_shortcut_recording("search".into(), cx);
            assert_eq!(state.shortcut_recording.as_deref(), Some("search"));
            state.finish_shortcut_recording("search", "Ctrl+P".into(), cx);
            assert!(state.shortcut_recording.is_none());
            assert_eq!(
                state.values.shortcuts.get("search").map(String::as_str),
                Some("Ctrl+P")
            );
        });
        let loaded = crate::settings::store::load(&dirs).unwrap();
        assert_eq!(
            loaded.shortcuts.get("search").map(String::as_str),
            Some("Ctrl+P")
        );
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
    fn s3_pages_cover_all_fields_as_migrated() {
        let (_temp, dirs, status) = setup();
        let state = SettingsState::new(dirs, status);
        let pages = [
            "model.providers",
            "model.defaults",
            "model.reliability",
            "model.context",
            "model.prompts",
            "model.compaction",
            "workspace.projects",
            "workspace.terminal",
            "workspace.remoteDev",
            "workspace.ompConfig",
            "workspace.remoteAccess",
            "data.usage",
            "data.recycle",
            "data.configDir",
            "data.appControl",
            "data.about",
        ];
        let catalog = super::super::model::Catalog::get();
        let mut count = 0;
        for page in pages {
            for field in catalog.fields_on(page) {
                count += 1;
                assert!(
                    state.is_migrated(&field.id),
                    "S3 字段未标记已迁移：{}",
                    field.id
                );
            }
        }
        assert_eq!(count, 91);
    }

    #[test]
    fn s4_pages_cover_all_fields_as_migrated() {
        let (_temp, dirs, status) = setup();
        let state = SettingsState::new(dirs, status);
        let pages = [
            "general.language",
            "general.startup",
            "general.runtime",
            "general.network",
            "general.notifications",
            "general.shortcuts",
            "general.privacy",
            "general.diagnostics",
            "appearance.theme",
            "appearance.typography",
            "appearance.layout",
            "appearance.window",
            "appearance.floating",
            "extensions.mcp",
            "extensions.skills",
            "extensions.plugins",
            "extensions.commands",
            "extensions.tools",
            "extensions.subagents",
        ];
        let catalog = super::super::model::Catalog::get();
        let mut count = 0;
        for page in pages {
            for field in catalog.fields_on(page) {
                count += 1;
                assert!(
                    state.is_migrated(&field.id),
                    "S4 字段未标记已迁移：{}",
                    field.id
                );
            }
        }
        assert_eq!(count, 64);
    }

    #[my_gpui_kit::test]
    fn s4_field_events_persist_and_reload(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.on_event(
                SettingsEvent::SetString("appearance.theme.accent".into(), "blue".into()),
                cx,
            );
            state.on_event(
                SettingsEvent::SetBool("general.startup.autostart".into(), true),
                cx,
            );
            state.on_event(
                SettingsEvent::SetNumber("general.runtime.maxSessions".into(), 4.0),
                cx,
            );
            state.on_event(
                SettingsEvent::SetText("general.shortcuts.search".into(), "Ctrl+K".into()),
                cx,
            );
            state.on_event(
                SettingsEvent::SetString("appearance.theme.prose".into(), "serif".into()),
                cx,
            );
            state.on_event(
                SettingsEvent::SetString(
                    "appearance.layout.processDisplay".into(),
                    "compact".into(),
                ),
                cx,
            );
            state.on_event(
                SettingsEvent::SetString(
                    "appearance.layout.detailsDefault".into(),
                    "expanded".into(),
                ),
                cx,
            );
            assert_eq!(state.values.accent, "blue");
            assert_eq!(state.values.accent_hue, 210.0);
            assert!(state.values.autostart);
            assert_eq!(state.values.max_sessions, 4);
            assert_eq!(
                state.values.shortcuts.get("search").map(String::as_str),
                Some("Ctrl+K")
            );
            assert_eq!(state.values.prose_theme, "serif");
            assert_eq!(state.values.process_display, "compact");
            assert_eq!(state.values.details_default, "expanded");
            assert!(state.error.is_none());
        });
        let loaded = store::load(&dirs).unwrap();
        assert_eq!(loaded.accent, "blue");
        assert!(loaded.autostart);
        assert_eq!(loaded.max_sessions, 4);
        assert_eq!(loaded.prose_theme, "serif");
        assert_eq!(loaded.process_display, "compact");
        assert_eq!(loaded.details_default, "expanded");
    }

    #[my_gpui_kit::test]
    fn subagent_max_concurrency_writes_omp_config_and_clamps(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            assert_eq!(state.subagent_max_concurrency, 5);
            state.on_event(
                SettingsEvent::SetNumber("general.runtime.subagentMaxConcurrency".into(), 8.0),
                cx,
            );
            assert_eq!(state.subagent_max_concurrency, 8);
            assert!(state.error.is_none());
        });
        let snapshot = omp_core::omp_config::read_config(&dirs, None).unwrap();
        assert_eq!(snapshot.task_max_concurrency, Some(8));
        entity.update(cx, |state, cx| {
            state.on_event(
                SettingsEvent::SetNumber("general.runtime.subagentMaxConcurrency".into(), 100.0),
                cx,
            );
            assert_eq!(state.subagent_max_concurrency, 64);
            state.on_event(
                SettingsEvent::SetNumber("general.runtime.subagentMaxConcurrency".into(), 0.0),
                cx,
            );
            assert_eq!(state.subagent_max_concurrency, 1);
        });
        let snapshot = omp_core::omp_config::read_config(&dirs, None).unwrap();
        assert_eq!(snapshot.task_max_concurrency, Some(1));
        // 外部改 config.yml 后切到「会话与并发」页应刷新；重新打开设置也读同一份值。
        omp_core::omp_config::save_config_patch(
            &dirs,
            None,
            &serde_json::json!({ "taskMaxConcurrency": 12 }),
        )
        .unwrap();
        entity.update(cx, |state, cx| {
            state.on_event(SettingsEvent::Page("general.runtime".into()), cx);
            assert_eq!(state.subagent_max_concurrency, 12);
        });
        assert_eq!(read_subagent_max_concurrency(&dirs), 12);
    }

    #[my_gpui_kit::test]
    fn s4_telemetry_toggle_writes_consent(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.on_event(
                SettingsEvent::SetBool("general.privacy.telemetry".into(), false),
                cx,
            );
            assert!(!state.values.telemetry_enabled);
            assert!(state.error.is_none());
        });
        let consent = omp_core::telemetry::consent_status(&dirs);
        // 只断言开关落盘的结果：`configured` 取决于编译期 OMP_TELEMETRY_* 配置，
        // 与本次关闭操作无关，带上它会让测试在配置了遥测的机器上必然失败。
        assert!(!consent.enabled, "关闭遥测后同意状态必须落盘为禁用");
    }

    #[test]
    fn s4_shortcut_rows_cover_five_fields() {
        let overrides = std::collections::BTreeMap::new();
        let rows = super::super::general_view::shortcut_rows(&overrides);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].0, "general.shortcuts.search");
    }

    #[my_gpui_kit::test]
    fn side_window_split_event_persists_and_rejects_out_of_range(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, dirs, status) = setup();
        cx.update(|app| my_gpui_kit::init(app));
        let entity = cx.update(|cx| cx.new(|_| SettingsState::new(dirs.clone(), status)));
        cx.run_until_parked();
        entity.update(cx, |state, cx| {
            state.on_event(SettingsEvent::SideWindowSplit(42.4), cx);
            assert_eq!(state.values.side_window_split, 42.0);
            assert!(state.error.is_none());
            state.on_event(SettingsEvent::SideWindowSplit(19.0), cx);
            assert_eq!(state.values.side_window_split, 42.0);
            assert!(state.error.is_some());
        });
        assert_eq!(store::load(&dirs).unwrap().side_window_split, 42.0);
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

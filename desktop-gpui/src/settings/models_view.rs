//! 模型与对话：供应商、模型、登录/登录捕获与上下文阈值。

use std::collections::BTreeMap;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::login_capture::{self, LoginCaptureProfile};
use omp_core::model_catalog::{self, ModelEntry, ProviderEntry};
use omp_core::omp_config;
use serde_json::{json, Value};

use super::form::FormState;
use super::state::{SettingsEvent, SettingsState};

fn default_provider() -> ProviderEntry {
    ProviderEntry {
        id: String::new(),
        alias: String::new(),
        base_url: String::new(),
        api_key: String::new(),
        api: "openai-completions".into(),
        auth_header: false,
        auth: None,
        headers: BTreeMap::new(),
        models: Vec::new(),
        enabled: Some(true),
        extra: BTreeMap::new(),
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn result_summary(tag: &str, result: &Result<Value, String>) -> String {
    let name = tag.strip_prefix("settings-").unwrap_or(tag);
    match result {
        Ok(value) => format!("{name}：{}", value_text(value)),
        Err(error) => format!("{name} 失败：{error}"),
    }
}

fn parse_models(text: &str, existing: &[ModelEntry]) -> Result<Vec<ModelEntry>, String> {
    let mut models = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let parts = line.split('|').map(str::trim).collect::<Vec<_>>();
        let id = parts[0];
        if id.is_empty() {
            return Err("模型 ID 不能为空".into());
        }
        let mut entry = existing
            .iter()
            .find(|model| model.id == id)
            .cloned()
            .unwrap_or(ModelEntry {
                id: id.to_string(),
                alias: String::new(),
                name: String::new(),
                context_window: 0,
                max_tokens: 0,
                reasoning: false,
                thinking_levels: Vec::new(),
                input: Vec::new(),
                supports_tools: true,
                api: None,
                thinking: None,
                extra: BTreeMap::new(),
            });
        entry.id = id.to_string();
        if let Some(name) = parts.get(1) {
            entry.name = (*name).to_string();
        }
        if let Some(context) = parts.get(2).filter(|value| !value.is_empty()) {
            entry.context_window = context
                .parse()
                .map_err(|_| format!("模型 {id} 的上下文窗口不是数字：{context}"))?;
        }
        if let Some(max) = parts.get(3).filter(|value| !value.is_empty()) {
            entry.max_tokens = max
                .parse()
                .map_err(|_| format!("模型 {id} 的最大输出不是数字：{max}"))?;
        }
        models.push(entry);
    }
    Ok(models)
}

fn models_text(models: &[ModelEntry]) -> String {
    models
        .iter()
        .map(|model| {
            format!(
                "{}|{}|{}|{}",
                model.id, model.name, model.context_window, model.max_tokens
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub struct ModelsPanel {
    dirs: AppDirs,
    settings: my_gpui_kit::WeakEntity<SettingsState>,
    providers: Vec<ProviderEntry>,
    selected: Option<String>,
    draft: Option<ProviderEntry>,
    is_new: bool,
    form: FormState,
    profiles: Vec<LoginCaptureProfile>,
    capture_index: usize,
    capture_form: FormState,
    login_providers: Vec<String>,
    login_accounts: Vec<String>,
    rpc_log: Vec<String>,
    token_status: String,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl ModelsPanel {
    pub fn new(dirs: &AppDirs, settings: my_gpui_kit::WeakEntity<SettingsState>) -> Self {
        Self {
            dirs: dirs.clone(),
            settings,
            providers: Vec::new(),
            selected: None,
            draft: None,
            is_new: false,
            form: FormState::default(),
            profiles: Vec::new(),
            capture_index: 0,
            capture_form: FormState::default(),
            login_providers: Vec::new(),
            login_accounts: Vec::new(),
            rpc_log: Vec::new(),
            token_status: String::new(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        self.form.forget("provider-");
        self.capture_form.forget("capture-");
        match model_catalog::load_providers(&self.dirs) {
            Ok(providers) => self.providers = providers,
            Err(error) => {
                self.error = Some(error);
                self.providers.clear();
            }
        }
        match login_capture::load_profiles(&self.dirs) {
            Ok(profiles) => self.profiles = profiles,
            Err(error) => {
                self.error.get_or_insert(error);
            }
        };
        match login_capture::account_token_status(&self.dirs) {
            Ok(value) => self.token_status = value_text(&value),
            Err(error) => self.token_status = format!("读取账号令牌状态失败：{error}"),
        }
        self.selected = self.providers.first().map(|provider| provider.id.clone());
        self.draft = self.selected.as_ref().and_then(|id| {
            self.providers
                .iter()
                .find(|provider| &provider.id == id)
                .cloned()
        });
        self.is_new = false;
        self.sync_capture_form();
        cx.notify();
    }

    pub fn apply_rpc_results(
        &mut self,
        results: Vec<(String, Result<Value, String>)>,
        cx: &mut Context<Self>,
    ) {
        for (tag, result) in results {
            self.rpc_log.push(result_summary(&tag, &result));
            if self.rpc_log.len() > 12 {
                self.rpc_log.remove(0);
            }
            if let Ok(value) = &result {
                match tag.as_str() {
                    "settings-login-providers" => {
                        self.login_providers = value
                            .as_array()
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|item| {
                                        item.as_str()
                                            .map(str::to_string)
                                            .or_else(|| {
                                                item.get("id")
                                                    .and_then(Value::as_str)
                                                    .map(str::to_string)
                                            })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                    "settings-logout-accounts" => {
                        self.login_accounts = value
                            .as_array()
                            .map(|items| items.iter().map(value_text).collect())
                            .unwrap_or_default();
                    }
                    _ => {}
                }
            }
        }
        cx.notify();
    }

    fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.draft = self
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .cloned();
        self.is_new = false;
        self.form.forget("provider-");
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn start_new(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.draft = Some(default_provider());
        self.is_new = true;
        self.form.forget("provider-");
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let channel = draft
            .extra
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let values = [
            ("provider-id", draft.id.clone()),
            ("provider-alias", draft.alias.clone()),
            ("provider-api", draft.api.clone()),
            ("provider-base-url", draft.base_url.clone()),
            ("provider-api-key", draft.api_key.clone()),
            ("provider-channel", channel),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
        let models = models_text(&draft.models);
        self.form
            .textarea(window, cx, "provider-models", &models, "每行 id|名称|上下文|最大输出");
    }

    fn save_provider(&mut self, cx: &mut Context<Self>) {
        let Some(mut draft) = self.draft.clone() else {
            return;
        };
        let id = self.form.input_value(cx, "provider-id").trim().to_string();
        draft.id = id;
        draft.alias = self.form.input_value(cx, "provider-alias").trim().to_string();
        draft.api = self.form.input_value(cx, "provider-api").trim().to_string();
        draft.base_url = self.form.input_value(cx, "provider-base-url").trim().to_string();
        draft.api_key = self.form.input_value(cx, "provider-api-key").trim().to_string();
        let channel = self.form.input_value(cx, "provider-channel").trim().to_string();
        if channel.is_empty() {
            draft.extra.remove("channel");
        } else {
            draft.extra.insert("channel".into(), Value::String(channel));
        }
        let text = self.form.textarea_value(cx, "provider-models");
        match parse_models(&text, &draft.models) {
            Ok(models) => draft.models = models,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        }
        match model_catalog::save_provider(&self.dirs, draft.clone()) {
            Ok(()) => {
                self.draft = Some(draft);
                self.notice = Some("供应商与模型已保存到 models.yml".into());
                self.error = None;
                self.selected = Some(self.form.input_value(cx, "provider-id").trim().to_string());
                self.is_new = false;
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.form.forget("provider-");
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        match model_catalog::delete_provider(&self.dirs, &id) {
            Ok(()) => {
                self.notice = Some(format!("已删除供应商 {id}"));
                self.selected = None;
                self.draft = None;
                self.form.forget("provider-");
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn toggle_provider(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        match model_catalog::set_provider_enabled(&self.dirs, id, enabled) {
            Ok(()) => {
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.notice = Some(format!(
                    "供应商 {id} 已{}",
                    if enabled { "启用" } else { "停用" }
                ));
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn move_provider(&mut self, id: &str, down: bool, cx: &mut Context<Self>) {
        let mut ids = self
            .providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect::<Vec<_>>();
        let Some(index) = ids.iter().position(|item| item == id) else {
            return;
        };
        let target = if down {
            (index + 1).min(ids.len().saturating_sub(1))
        } else {
            index.saturating_sub(1)
        };
        if target == index {
            return;
        }
        ids.swap(index, target);
        match model_catalog::reorder_providers(&self.dirs, &ids) {
            Ok(()) => {
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.notice = Some("供应商顺序已保存".into());
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn sync_capture_form(&mut self) {
        self.capture_form.forget("capture-");
    }

    fn send_rpc(&self, cx: &mut Context<Self>, command: &str, params: Value, tag: &str) {
        let Some(settings) = self.settings.upgrade() else {
            return;
        };
        settings.update(cx, |settings, cx| {
            settings.on_event(
                SettingsEvent::RpcRequest {
                    command: command.to_string(),
                    params,
                    tag: tag.to_string(),
                },
                cx,
            )
        });
    }

    fn sync_capture_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.get(self.capture_index).cloned() else {
            return;
        };
        let values = [
            ("capture-provider", profile.provider_id),
            ("capture-label", profile.label),
            ("capture-url", profile.login_url),
            ("capture-keys", profile.token_keys.join(",")),
            ("capture-min", profile.min_length.to_string()),
            ("capture-title", profile.window_title),
        ];
        for (id, value) in values {
            self.capture_form.input(window, cx, id, &value, "");
        }
    }

    fn save_capture(&mut self, cx: &mut Context<Self>) {
        let profile = LoginCaptureProfile {
            provider_id: self.capture_form.input_value(cx, "capture-provider").trim().into(),
            label: self.capture_form.input_value(cx, "capture-label").trim().into(),
            login_url: self.capture_form.input_value(cx, "capture-url").trim().into(),
            token_keys: self
                .capture_form
                .input_value(cx, "capture-keys")
                .split(',')
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_string)
                .collect(),
            detect_jwt: self
                .profiles
                .get(self.capture_index)
                .map(|profile| profile.detect_jwt)
                .unwrap_or(true),
            min_length: self
                .capture_form
                .input_value(cx, "capture-min")
                .trim()
                .parse()
                .unwrap_or(0),
            window_title: self.capture_form.input_value(cx, "capture-title").trim().into(),
        };
        let mut profiles = self.profiles.clone();
        if self.capture_index < profiles.len() {
            profiles[self.capture_index] = profile;
        } else {
            profiles.push(profile);
        }
        match login_capture::save_profiles(&self.dirs, &profiles) {
            Ok(()) => {
                self.profiles = profiles;
                self.notice = Some("登录捕获档案已保存".into());
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn render_provider_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let mut editor = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface);
        if self.draft.is_none() {
            return editor.child(div().text_sm().text_color(p.text_secondary).child(
                "选择左侧供应商，或点击“新增供应商”。",
            ));
        }
        self.sync_form(window, cx);
        editor = editor.child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(if self.is_new { "新增供应商" } else { "编辑供应商" }),
        );
        let fields = [
            ("provider-id", "供应商 ID（models.yml 键）", self.is_new),
            ("provider-alias", "显示名称", false),
            ("provider-api", "线协议 API（如 openai-completions）", false),
            ("provider-base-url", "Base URL", false),
            ("provider-api-key", "API Key", false),
            ("provider-channel", "渠道 channel（如 plan / code，可空）", false),
        ];
        for (id, label, disabled) in fields {
            if let Some(input) = self.form.input_entity(id) {
                editor = editor.child(
                    my_gpui_kit::MyInput::new(&input)
                        .label(label)
                        .disabled(disabled),
                );
            }
        }
        if let Some(area) = self.form.textarea_entity("provider-models") {
            editor = editor.child(
                my_gpui_kit::MyTextArea::new(&area)
                    .rows(5)
                    .label("模型列表（每行 id|名称|上下文窗口|最大输出）"),
            );
        }
        let weak = cx.weak_entity();
        editor = editor.child(
            div()
                .flex()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("models-provider-save")
                        .label("保存供应商")
                        .primary()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save_provider(cx));
                                }
                            }
                        }),
                )
                .when(!self.is_new, |row| {
                    row.child(
                        my_gpui_kit::MyButton::new("models-provider-delete")
                            .label("删除供应商")
                            .danger()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.delete_selected(cx));
                                    }
                                }
                            }),
                    )
                }),
        );
        editor
    }

    fn render_login(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("账号登录与登录捕获"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("登录 RPC 需要活动会话；无会话时返回“会话尚未连接”。"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("models-login-providers")
                            .label("获取登录方式")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "get_login_providers",
                                                json!({}),
                                                "settings-login-providers",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-logout-accounts")
                            .label("查询已登录账号")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "get_logout_accounts",
                                                json!({}),
                                                "settings-logout-accounts",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-zai-status")
                            .label("智谱登录状态")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "zai_auth_status",
                                                json!({}),
                                                "settings-zai-status",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-zai-start")
                            .label("智谱 OAuth 开始")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "zai_oauth_start",
                                                json!({}),
                                                "settings-zai-start",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-zai-poll")
                            .label("智谱 OAuth 轮询")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "zai_oauth_poll",
                                                json!({}),
                                                "settings-zai-poll",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-minimax-status")
                            .label("MiniMax 登录状态")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "minimax_code_auth_status",
                                                json!({}),
                                                "settings-minimax-status",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-minimax-start")
                            .label("MiniMax 登录开始")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "minimax_code_login_start",
                                                json!({}),
                                                "settings-minimax-start",
                                            )
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-minimax-poll")
                            .label("MiniMax 登录轮询")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.send_rpc(
                                                cx,
                                                "minimax_code_login_poll",
                                                json!({}),
                                                "settings-minimax-poll",
                                            )
                                        });
                                    }
                                }
                            }),
                    ),
            );
        for provider in self.login_providers.clone() {
            let id = provider.clone();
            section = section.child(
                my_gpui_kit::MyButton::new(format!("models-login-{provider}"))
                    .label(format!("登录 {provider}"))
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.send_rpc(
                                        cx,
                                        "login",
                                        json!({ "providerId": id }),
                                        "settings-login",
                                    )
                                });
                            }
                        }
                    }),
            );
        }
        if !self.login_accounts.is_empty() {
            section = section.child(
                div().flex().flex_wrap().gap_2().children(
                    self.login_accounts.iter().cloned().map(|account| {
                        div()
                            .text_xs()
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(p.bg_surface)
                            .child(account)
                    }),
                ),
            );
        }
        if !self.rpc_log.is_empty() {
            section = section.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.rpc_log.iter().cloned().map(|line| {
                        div().text_xs().text_color(p.text_secondary).child(line)
                    })),
            );
        }
        // 登录捕获档案
        if !self.profiles.is_empty() {
            if self.capture_index >= self.profiles.len() {
                self.capture_index = 0;
            }
            let profile = self.profiles[self.capture_index].clone();
            let mut capture = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded(px(6.0))
                .bg(p.bg_surface)
                .child(div().text_xs().child(format!("登录捕获档案（{} 个）", self.profiles.len())))
                .child(
                    div().flex().flex_wrap().gap_2().children(
                        self.profiles
                            .iter()
                            .enumerate()
                            .map(|(index, item)| {
                                let weak = weak.clone();
                                my_gpui_kit::MyButton::new(format!("models-capture-{}", item.provider_id))
                                    .label(if item.label.is_empty() {
                                        item.provider_id.clone()
                                    } else {
                                        item.label.clone()
                                    })
                                    .on_click(move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                panel.capture_index = index;
                                                panel.capture_form.forget("capture-");
                                                cx.notify();
                                            });
                                        }
                                    })
                            }),
                    ),
                );
            self.sync_capture_inputs(window, cx);
            let fields = [
                ("capture-provider", "供应商 ID"),
                ("capture-label", "显示名称"),
                ("capture-url", "登录页 URL"),
                ("capture-keys", "Token 键（逗号分隔）"),
                ("capture-min", "最小长度"),
                ("capture-title", "窗口标题"),
            ];
            for (id, label) in fields {
                if let Some(input) = self.capture_form.input_entity(id) {
                    capture = capture.child(my_gpui_kit::MyInput::new(&input).label(label));
                }
            }
            capture = capture.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("models-capture-save")
                            .label("保存捕获档案")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_capture(cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-capture-open")
                            .label("打开登录页")
                            .on_click({
                                let url = profile.login_url.clone();
                                move |_, _| {
                                    if !url.is_empty() {
                                        crate::home_dialogs::open_external(&url);
                                    }
                                }
                            }),
                    ),
            );
            capture = capture.child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("令牌状态：{}", self.token_status)),
            );
            section = section.child(capture);
        }
        section
    }

    fn render_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let mut list = div().flex().flex_col().gap_1();
        for provider in self.providers.clone() {
            let selected = self.selected.as_deref() == Some(provider.id.as_str());
            let enabled = provider.enabled.unwrap_or(true);
            let id = provider.id.clone();
            let row = div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(if selected { p.accent } else { p.border_subtle })
                .child(
                    my_gpui_kit::MyListRow::new(format!("models-provider-row-{}", provider.id))
                        .aria_label(provider.id.clone())
                        .selected(selected)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                        .child(if provider.alias.is_empty() {
                                            provider.id.clone()
                                        } else {
                                            format!("{}（{}）", provider.alias, provider.id)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(format!(
                                            "{} · {} 个模型 · {}",
                                            provider.api,
                                            provider.models.len(),
                                            if enabled { "启用" } else { "停用" }
                                        )),
                                ),
                        )
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.select(&id, cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("models-provider-toggle-{}", provider.id))
                        .label(if enabled { "停用" } else { "启用" })
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.toggle_provider(&id, !enabled, cx)
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("models-provider-up-{}", provider.id))
                        .label("上移")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.move_provider(&id, false, cx)
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("models-provider-down-{}", provider.id))
                        .label("下移")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.move_provider(&id, true, cx)
                                    });
                                }
                            }
                        }),
                );
            list = list.child(row);
        }
        list
    }
}

impl Render for ModelsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let mut root = div()
            .id("settings-models-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3();
        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child(format!("模型供应商（{}）", self.providers.len())),
                )
                .child(
                    div().flex().gap_2().child(
                        my_gpui_kit::MyButton::new("models-provider-new")
                            .label("新增供应商")
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.start_new(cx));
                                    }
                                }
                            }),
                    ),
                ),
        );
        root = root.child(self.render_providers(window, cx));
        root = root.child(self.render_provider_editor(window, cx));
        root = root.child(self.render_login(window, cx));
        if let Some(error) = self.error.clone() {
            root = root.child(
                my_gpui_kit::MyAlert::new("models-error", error)
                    .title("模型设置错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if let Some(notice) = self.notice.clone() {
            root = root.child(
                my_gpui_kit::MyAlert::new("models-notice", notice)
                    .title("模型设置")
                    .tone(my_gpui_kit::MyTone::Success),
            );
        }
        root
    }
}

/// 上下文阈值（`compaction.modelThresholds`）。
pub struct CompactionPanel {
    dirs: AppDirs,
    form: FormState,
    snapshot_text: String,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl CompactionPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            form: FormState::default(),
            snapshot_text: String::new(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        match omp_config::read_config(&self.dirs, None) {
            Ok(snapshot) => {
                self.snapshot_text = snapshot
                    .compaction_thresholds
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.form.forget("compaction-");
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.form.textarea_value(cx, "compaction-thresholds");
        let mut records = BTreeMap::new();
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let Some((key, value)) = line.split_once('=') else {
                self.error = Some(format!("阈值行格式应为 供应商/模型=百分比：{line}"));
                cx.notify();
                return;
            };
            let key = key.trim();
            if !key.contains('/') {
                self.error = Some(format!("阈值键必须包含 /（如 provider/model）：{key}"));
                cx.notify();
                return;
            }
            records.insert(key.to_string(), value.trim().to_string());
        }
        match omp_config::save_compaction_thresholds(&self.dirs, &records) {
            Ok(snapshot) => {
                self.snapshot_text = snapshot
                    .compaction_thresholds
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.error = None;
                self.notice = Some("上下文压缩阈值已保存到 config.yml".into());
                self.form.forget("compaction-");
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }
}

impl Render for CompactionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let area = self.form.textarea(
            window,
            cx,
            "compaction-thresholds",
            &self.snapshot_text,
            "provider/model=85%",
        );
        div()
            .id("settings-compaction-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("上下文压缩阈值"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("每行一条 供应商/模型=百分比；留空保存会删除 compaction.modelThresholds。默认引擎阈值：window − max(15% window, 16384)。"),
            )
            .child(
                my_gpui_kit::MyTextArea::new(&area)
                    .rows(6)
                    .label("compaction.modelThresholds"),
            )
            .child(
                my_gpui_kit::MyButton::new("compaction-save")
                    .label("保存阈值")
                    .primary()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.save(cx));
                            }
                        }
                    }),
            )
            .when_some(self.error.clone(), |root, error| {
                root.child(
                    my_gpui_kit::MyAlert::new("compaction-error", error)
                        .title("阈值错误")
                        .tone(my_gpui_kit::MyTone::Danger),
                )
            })
            .when_some(self.notice.clone(), |root, notice| {
                root.child(
                    my_gpui_kit::MyAlert::new("compaction-notice", notice)
                        .title("上下文压缩")
                        .tone(my_gpui_kit::MyTone::Success),
                )
            })
    }
}

#[allow(dead_code)]
fn _keep_entity_type(_: Entity<ModelsPanel>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::AppContext as _;
    use omp_core::host::AppDirs;

    #[my_gpui_kit::test]
    fn compaction_panel_refresh_reads_existing_thresholds(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "compaction-view-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut records = BTreeMap::new();
        records.insert("openai/gpt-5".to_string(), "85%".to_string());
        omp_config::save_compaction_thresholds(&dirs, &records).unwrap();
        let panel = cx.new(|_| CompactionPanel::new(&dirs));
        panel.update(cx, |panel, cx| panel.refresh(cx));
        let (loaded, snapshot_text, error) = panel.update(cx, |panel, _| {
            (
                panel.loaded,
                panel.snapshot_text.clone(),
                panel.error.clone(),
            )
        });
        assert!(loaded);
        assert_eq!(snapshot_text, "openai/gpt-5=85%");
        assert!(error.is_none());
    }
}

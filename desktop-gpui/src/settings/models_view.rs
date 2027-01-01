//! 模型与对话：供应商、模型、登录/登录捕获与上下文阈值。

use std::collections::{BTreeMap, BTreeSet};

use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::ext::Draggable;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    MyEmpty, MySection, ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::local_models::{self, LocalPreset};
use omp_core::login_capture::{self, LoginCaptureProfile};
use omp_core::model_catalog::{self, ModelEntry, ProviderEntry};
use omp_core::model_discovery::{self, ModelMetadata};
use omp_core::omp_config;
use omp_core::quota::{self, QuotaMetric, QuotaQueryTrace, QuotaSource};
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

fn default_model() -> ModelEntry {
    ModelEntry {
        id: String::new(),
        alias: String::new(),
        name: String::new(),
        context_window: 0,
        max_tokens: 0,
        reasoning: false,
        thinking_levels: Vec::new(),
        input: vec!["text".into()],
        supports_tools: true,
        api: None,
        thinking: None,
        extra: BTreeMap::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelTab {
    Connection,
    Models,
    Login,
    Quota,
}

impl ModelTab {
    fn index(self) -> usize {
        match self {
            Self::Connection => 0,
            Self::Models => 1,
            Self::Login => 2,
            Self::Quota => 3,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Models,
            2 => Self::Login,
            3 => Self::Quota,
            _ => Self::Connection,
        }
    }
}

const MODEL_INPUT_TYPES: [(&str, &str); 4] = [
    ("text", "文本"),
    ("image", "图像"),
    ("audio", "音频"),
    ("video", "视频"),
];

/// 供应商级接口协议：固定下拉，不再自由输入。
const PROVIDER_APIS: [(&str, &str); 5] = [
    ("openai-completions", "OpenAI Chat Completions"),
    ("openai-responses", "OpenAI Responses"),
    ("anthropic-messages", "Anthropic Messages"),
    ("google-generative-ai", "Google Generative AI"),
    ("ollama-chat", "Ollama Chat"),
];

const QUOTA_PRESETS: [(&str, &str, &str); 6] = [
    (
        "generic-http",
        "通用 HTTP",
        "自定义请求与提取脚本；默认沿用供应商 Base URL。",
    ),
    (
        "newapi-balance",
        "New API 余额",
        "查询 /api/user/self 余额；默认沿用供应商 Base URL。",
    ),
    (
        "zhipu-coding-plan",
        "智谱 Coding Plan",
        "查询智谱 GLM Coding Plan 配额。",
    ),
    (
        "minimax-coding-plan",
        "MiniMax Coding Plan",
        "查询 MiniMax Coding Plan 配额。",
    ),
    ("step-plan", "StepFun 国内", "api.stepfun.com"),
    ("step-plan-intl", "StepFun 国际", "api.stepfun.ai"),
];

fn has_input_type(model: &ModelEntry, kind: &str) -> bool {
    model
        .input
        .iter()
        .any(|item| item.eq_ignore_ascii_case(kind))
}

fn set_input_type(model: &mut ModelEntry, kind: &str, enabled: bool) {
    let exists = has_input_type(model, kind);
    if enabled && !exists {
        model.input.push(kind.to_string());
    } else if !enabled && exists {
        model.input.retain(|item| !item.eq_ignore_ascii_case(kind));
    }
}

fn input_type_label(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "text" => "文本",
        "image" => "图像",
        "audio" => "音频",
        "video" => "视频",
        _ => "其他",
    }
}

fn format_token_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{}k", value / 1_000)
    } else {
        value.to_string()
    }
}

fn format_number(value: f64) -> String {
    if (value.fract()).abs() < f64::EPSILON {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

fn format_metric_line(metric: &QuotaMetric) -> String {
    let label = if metric.label.trim().is_empty() {
        metric.key.clone()
    } else {
        metric.label.clone()
    };
    let mut parts = Vec::new();
    if let Some(value) = metric.used_percent {
        parts.push(format!("已用 {:.1}%", value));
    }
    if let Some(value) = metric.used {
        parts.push(format!("已用 {}", format_number(value)));
    }
    if let Some(value) = metric.total {
        parts.push(format!("总额 {}", format_number(value)));
    }
    if let Some(value) = metric.remaining {
        parts.push(format!("剩余 {}", format_number(value)));
    }
    if !metric.resets_at.trim().is_empty() {
        parts.push(format!("重置 {}", metric.resets_at));
    }
    format!("{label}：{}", parts.join(" · "))
}

fn apply_model_metadata(model: &mut ModelEntry, meta: &ModelMetadata, openrouter: bool) {
    if !meta.matched {
        return;
    }
    if let Some(context) = meta.context_length {
        model.context_window = context;
    }
    if let Some(output) = meta.output_length {
        model.max_tokens =
            model_discovery::clamp_output_tokens(output, model.context_window, Some(output));
    }
    if let Some(reasoning) = meta.reasoning {
        model.reasoning = reasoning;
    }
    if !meta.input_modalities.is_empty() {
        model.input = meta.input_modalities.clone();
    }
    if meta.output_modalities.iter().any(|item| item == "image") {
        model.api = Some(
            if openrouter {
                "openrouter-images"
            } else {
                "openai-images"
            }
            .into(),
        );
    }
}

fn model_from_pulled(
    id: &str,
    meta: Option<&ModelMetadata>,
    image: bool,
    openrouter: bool,
) -> ModelEntry {
    let mut model = default_model();
    model.id = id.to_string();
    model.name = id.to_string();
    if let Some(meta) = meta {
        apply_model_metadata(&mut model, meta, openrouter);
    }
    if image {
        model.api = Some(
            if openrouter {
                "openrouter-images"
            } else {
                "openai-images"
            }
            .into(),
        );
    }
    model
}

#[derive(Clone, Default)]
struct PullDraft {
    options: Vec<String>,
    selected: Vec<String>,
    meta: BTreeMap<String, ModelMetadata>,
    image_ids: BTreeSet<String>,
    query: String,
    message: String,
}

impl PullDraft {
    fn is_selected(&self, id: &str) -> bool {
        self.selected.iter().any(|item| item == id)
    }

    fn toggle(&mut self, id: &str) {
        if let Some(index) = self.selected.iter().position(|item| item == id) {
            self.selected.remove(index);
        } else {
            self.selected.push(id.to_string());
        }
    }

    fn visible(&self) -> Vec<String> {
        let query = self.query.trim().to_lowercase();
        self.options
            .iter()
            .filter(|id| query.is_empty() || id.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    fn set_selected(&mut self, id: &str, selected: bool) {
        let exists = self.is_selected(id);
        if selected && !exists {
            self.selected.push(id.to_string());
        } else if !selected && exists {
            self.selected.retain(|item| item != id);
        }
    }

    /// 勾选当前筛选结果里的全部模型。
    fn select_visible(&mut self) {
        for id in self.visible() {
            self.set_selected(&id, true);
        }
    }

    /// 取消当前筛选结果里的全部模型（不影响筛选外的已选项）。
    fn clear_visible(&mut self) {
        for id in self.visible() {
            self.set_selected(&id, false);
        }
    }

    /// 翻转当前筛选结果里每个模型的选中状态。
    fn invert_visible(&mut self) {
        for id in self.visible() {
            self.toggle(&id);
        }
    }

    fn hint(&self, id: &str) -> String {
        if self.image_ids.contains(id) {
            return "生图模型 · 按生图协议导入".to_string();
        }
        let Some(meta) = self.meta.get(id).filter(|meta| meta.matched) else {
            return "未命中模型目录，按默认规格导入".to_string();
        };
        let mut parts = Vec::new();
        if let Some(context) = meta.context_length {
            parts.push(format!("上下文 {}", format_token_count(context)));
        }
        if let Some(output) = meta.output_length {
            parts.push(format!("最大输出 {}", format_token_count(output)));
        }
        if meta.reasoning == Some(true) {
            parts.push("推理".into());
        }
        if !meta.input_modalities.is_empty() {
            let modalities = meta
                .input_modalities
                .iter()
                .map(|kind| input_type_label(kind))
                .collect::<Vec<_>>()
                .join("/");
            parts.push(format!("输入 {modalities}"));
        }
        if parts.is_empty() {
            "已命中模型目录".to_string()
        } else {
            parts.join(" · ")
        }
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

/// 供应商列表拖动载荷。
#[derive(Clone)]
struct ProviderDrag {
    id: String,
}

/// 模型清单拖动载荷。
#[derive(Clone)]
struct ModelDrag {
    id: String,
}

/// 把 `dragged` 移到 `target` 的位置：原来在目标之前则放到目标之后，反之放到目标之前。
fn move_id_to(ids: &mut Vec<String>, dragged: &str, target: &str) {
    if dragged == target {
        return;
    }
    let Some(from) = ids.iter().position(|id| id == dragged) else {
        return;
    };
    let Some(target_index) = ids.iter().position(|id| id == target) else {
        return;
    };
    let item = ids.remove(from);
    let mut to = ids
        .iter()
        .position(|id| id == target)
        .unwrap_or(ids.len());
    if from < target_index {
        to += 1;
    }
    ids.insert(to, item);
}

pub struct ModelsPanel {
    dirs: AppDirs,
    settings: my_gpui_kit::WeakEntity<SettingsState>,
    providers: Vec<ProviderEntry>,
    selected: Option<String>,
    draft: Option<ProviderEntry>,
    is_new: bool,
    api: String,
    show_api_key: bool,
    form: FormState,
    provider_query: String,
    model_query: String,
    tab: ModelTab,
    editing_model: Option<usize>,
    model_draft: Option<ModelEntry>,
    model_form: FormState,
    model_epoch: u64,
    model_form_refresh: bool,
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
    quota_sources: Vec<QuotaSource>,
    quota_draft: Option<QuotaSource>,
    quota_configured: bool,
    quota_form: FormState,
    quota_testing: bool,
    quota_trace: Option<QuotaQueryTrace>,
    quota_vars_text: String,
    quota_error: Option<String>,
    quota_notice: Option<String>,
    quota_epoch: u64,
    pull: Option<PullDraft>,
    pulling: bool,
    local_importing: bool,
    pull_error: Option<String>,
    pull_epoch: u64,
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
            api: String::new(),
            show_api_key: false,
            form: FormState::default(),
            provider_query: String::new(),
            model_query: String::new(),
            tab: ModelTab::Connection,
            editing_model: None,
            model_draft: None,
            model_form: FormState::default(),
            model_epoch: 0,
            model_form_refresh: false,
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
            quota_sources: Vec::new(),
            quota_draft: None,
            quota_configured: false,
            quota_form: FormState::default(),
            quota_testing: false,
            quota_trace: None,
            quota_vars_text: String::new(),
            quota_error: None,
            quota_notice: None,
            quota_epoch: 0,
            pull: None,
            pulling: false,
            local_importing: false,
            pull_error: None,
            pull_epoch: 0,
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
        self.form.forget("models-provider-search");
        self.form.forget("models-model-search");
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.capture_form.forget("capture-");
        self.provider_query.clear();
        self.model_query.clear();
        self.form.forget("models-pull-search");
        self.tab = ModelTab::Connection;
        self.editing_model = None;
        self.model_draft = None;
        self.pull = None;
        self.pulling = false;
        self.pull_error = None;
        self.pull_epoch = self.pull_epoch.wrapping_add(1);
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
        let quota_load_error = match quota::load_sources(&self.dirs) {
            Ok(sources) => {
                self.quota_sources = sources;
                None
            }
            Err(error) => {
                self.quota_sources.clear();
                Some(error)
            }
        };
        self.selected = self.providers.first().map(|provider| provider.id.clone());
        self.draft = self.selected.as_ref().and_then(|id| {
            self.providers
                .iter()
                .find(|provider| &provider.id == id)
                .cloned()
        });
        self.is_new = false;
        self.api = self
            .draft
            .as_ref()
            .map(|provider| provider.api.clone())
            .unwrap_or_default();
        self.show_api_key = false;
        self.sync_capture_form();
        self.sync_quota_draft();
        if let Some(error) = quota_load_error {
            self.quota_error = Some(error);
        }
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
        self.api = self
            .draft
            .as_ref()
            .map(|provider| provider.api.clone())
            .unwrap_or_default();
        self.show_api_key = false;
        self.tab = ModelTab::Connection;
        self.editing_model = None;
        self.model_draft = None;
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.form.forget("provider-");
        self.form.forget("models-pull-search");
        self.pull = None;
        self.pulling = false;
        self.pull_error = None;
        self.pull_epoch = self.pull_epoch.wrapping_add(1);
        self.error = None;
        self.notice = None;
        self.sync_quota_draft();
        cx.notify();
    }

    fn start_new(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.draft = Some(default_provider());
        self.is_new = true;
        self.api = "openai-completions".into();
        self.show_api_key = false;
        self.tab = ModelTab::Connection;
        self.editing_model = None;
        self.model_draft = None;
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.form.forget("provider-");
        self.form.forget("models-pull-search");
        self.pull = None;
        self.pulling = false;
        self.pull_error = None;
        self.pull_epoch = self.pull_epoch.wrapping_add(1);
        self.error = None;
        self.notice = None;
        self.sync_quota_draft();
        cx.notify();
    }

    fn sync_quota_draft(&mut self) {
        self.quota_epoch = self.quota_epoch.wrapping_add(1);
        self.quota_testing = false;
        self.quota_trace = None;
        self.quota_vars_text.clear();
        self.quota_error = None;
        self.quota_notice = None;
        self.quota_form.forget("quota-");
        let provider = self.draft.clone();
        let provider_id = provider
            .as_ref()
            .map(|entry| entry.id.clone())
            .unwrap_or_default();
        let existing = self
            .quota_sources
            .iter()
            .find(|source| source.provider_id == provider_id)
            .cloned();
        self.quota_configured = existing.is_some();
        let mut source = existing.unwrap_or_else(|| {
            let base_url = provider
                .as_ref()
                .map(|entry| entry.base_url.clone())
                .unwrap_or_default();
            let preset = model_discovery::suggest_quota_preset(&base_url);
            let credential = if preset == "step-plan" || preset == "step-plan-intl" {
                "both"
            } else {
                "providerKey"
            };
            QuotaSource {
                provider_id: provider_id.clone(),
                provider_name: provider
                    .as_ref()
                    .map(|entry| {
                        if entry.alias.trim().is_empty() {
                            entry.id.clone()
                        } else {
                            entry.alias.clone()
                        }
                    })
                    .unwrap_or_default(),
                preset: preset.to_string(),
                credential: credential.to_string(),
                ..QuotaSource::default()
            }
        });
        if source.provider_id.is_empty() {
            source.provider_id = provider_id;
        }
        if source.provider_name.trim().is_empty() {
            source.provider_name = provider
                .as_ref()
                .map(|entry| {
                    if entry.alias.trim().is_empty() {
                        entry.id.clone()
                    } else {
                        entry.alias.clone()
                    }
                })
                .unwrap_or_default();
        }
        self.quota_draft = Some(source);
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let values = [
            ("provider-id", draft.id.clone()),
            ("provider-alias", draft.alias.clone()),
            ("provider-base-url", draft.base_url.clone()),
            ("provider-api-key", draft.api_key.clone()),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
    }

    fn save_provider(&mut self, cx: &mut Context<Self>) {
        if self.model_draft.is_some() {
            self.error = Some("请先应用或取消当前模型编辑".into());
            cx.notify();
            return;
        }
        let Some(mut draft) = self.draft.clone() else {
            return;
        };
        draft.id = self.form.input_value(cx, "provider-id").trim().to_string();
        draft.alias = self.form.input_value(cx, "provider-alias").trim().to_string();
        draft.api = self.api.trim().to_string();
        draft.base_url = self.form.input_value(cx, "provider-base-url").trim().to_string();
        draft.api_key = self.form.input_value(cx, "provider-api-key").trim().to_string();
        self.save_draft_provider(draft, "供应商与模型已保存到 models.yml", true, cx);
    }

    /// 把供应商草稿写入 models.yml；`reset_provider_form` 为真时重置连接设置输入框。
    /// 返回是否保存成功。
    fn save_draft_provider(
        &mut self,
        draft: ProviderEntry,
        notice: &str,
        reset_provider_form: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if draft.id.trim().is_empty() {
            self.error = Some("供应商 ID 不能为空".into());
            cx.notify();
            return false;
        }
        if draft.api.trim().is_empty() {
            self.error = Some("请选择接口协议".into());
            cx.notify();
            return false;
        }
        if draft.base_url.trim().is_empty() {
            self.error = Some("Base URL 不能为空".into());
            cx.notify();
            return false;
        }
        let saved = crate::control::execute_data(
            &self.dirs,
            "models.providers.save",
            &json!({ "provider": serde_json::to_value(&draft).unwrap_or(Value::Null) }),
            "",
        );
        match saved {
            Ok(_) => {
                let saved_id = draft.id.clone();
                self.notice = Some(notice.to_string());
                self.error = None;
                self.selected = Some(saved_id.clone());
                self.is_new = false;
                self.api = draft.api.clone();
                self.show_api_key = false;
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                    self.draft = self
                        .providers
                        .iter()
                        .find(|provider| provider.id == saved_id)
                        .cloned();
                }
                if reset_provider_form {
                    self.form.forget("provider-");
                }
                self.model_form.forget("model-draft-");
                self.model_form_refresh = false;
                self.model_epoch = self.model_epoch.wrapping_add(1);
                self.editing_model = None;
                self.model_draft = None;
                self.sync_quota_draft();
                self.emit_models_changed(cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                false
            }
        }
    }

    /// 通知工作台重读 models.yml：模型选择器按新配置/顺序实时刷新。
    fn emit_models_changed(&self, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.upgrade() else {
            return;
        };
        settings.update(cx, |settings, cx| {
            settings.on_event(SettingsEvent::ModelsChanged, cx);
        });
    }

    /// 拖动模型清单：把模型移到目标位置并立即保存顺序（编辑模型草稿/新建供应商期间禁止）。
    fn move_model_to(&mut self, id: &str, target_id: &str, cx: &mut Context<Self>) {
        if id == target_id {
            return;
        }
        if self.model_draft.is_some() {
            self.error = Some("请先应用或取消当前模型编辑".into());
            cx.notify();
            return;
        }
        if self.is_new {
            self.error = Some("请先保存供应商".into());
            cx.notify();
            return;
        }
        let Some(provider) = self.draft.clone() else {
            return;
        };
        let mut ids = provider
            .models
            .iter()
            .map(|model| model.id.clone())
            .collect::<Vec<_>>();
        let before = ids.clone();
        move_id_to(&mut ids, id, target_id);
        if ids == before {
            return;
        }
        // 按新顺序重排模型清单（保留未保存的模型增删改，随保存一并落盘）。
        let mut remaining = provider.models.clone();
        let mut models = Vec::with_capacity(remaining.len());
        for model_id in &ids {
            if let Some(pos) = remaining.iter().position(|model| &model.id == model_id) {
                models.push(remaining.remove(pos));
            }
        }
        models.append(&mut remaining);
        let mut reordered = provider;
        reordered.models = models;
        self.save_draft_provider(reordered, "模型顺序已保存", false, cx);
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        match crate::control::execute_data(
            &self.dirs,
            "models.providers.delete",
            &json!({ "id": id }),
            "",
        ) {
            Ok(_) => {
                self.notice = Some(format!("已删除供应商 {id}"));
                self.form.forget("provider-");
                self.model_form.forget("model-draft-");
                self.model_form_refresh = false;
                self.model_epoch = self.model_epoch.wrapping_add(1);
                self.editing_model = None;
                self.model_draft = None;
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.selected = self.providers.first().map(|provider| provider.id.clone());
                self.draft = self.selected.as_ref().and_then(|id| {
                    self.providers
                        .iter()
                        .find(|provider| &provider.id == id)
                        .cloned()
                });
                self.api = self
                    .draft
                    .as_ref()
                    .map(|provider| provider.api.clone())
                    .unwrap_or_default();
                self.show_api_key = false;
                self.tab = ModelTab::Connection;
                self.sync_quota_draft();
                self.emit_models_changed(cx);
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn toggle_provider(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        match crate::control::execute_data(
            &self.dirs,
            "models.providers.set_enabled",
            &json!({ "id": id, "enabled": enabled }),
            "",
        ) {
            Ok(_) => {
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                    if self.selected.as_deref() == Some(id) {
                        // 只同步启用状态，保留草稿里尚未保存的模型清单编辑。
                        if let Some(draft) = self.draft.as_mut() {
                            if draft.id == id {
                                draft.enabled = Some(enabled);
                            }
                        }
                    }
                }
                self.notice = Some(format!(
                    "供应商 {id} 已{}",
                    if enabled { "启用" } else { "停用" }
                ));
                self.emit_models_changed(cx);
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
        match crate::control::execute_data(
            &self.dirs,
            "models.providers.reorder",
            &json!({ "ids": ids }),
            "",
        ) {
            Ok(_) => {
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.notice = Some("供应商顺序已保存".into());
                self.emit_models_changed(cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// 拖动供应商：把 `id` 移到 `target_id` 的位置并保存顺序。
    fn move_provider_to(&mut self, id: &str, target_id: &str, cx: &mut Context<Self>) {
        if id == target_id {
            return;
        }
        let mut ids = self
            .providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect::<Vec<_>>();
        let before = ids.clone();
        move_id_to(&mut ids, id, target_id);
        if ids == before {
            return;
        }
        match crate::control::execute_data(
            &self.dirs,
            "models.providers.reorder",
            &json!({ "ids": ids }),
            "",
        ) {
            Ok(_) => {
                if let Ok(providers) = model_catalog::load_providers(&self.dirs) {
                    self.providers = providers;
                }
                self.notice = Some("供应商顺序已保存".into());
                self.emit_models_changed(cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn current_provider_field(&self, cx: &Context<Self>, input_id: &str, fallback: String) -> String {
        let value = self.form.input_value(cx, input_id).trim().to_string();
        if value.is_empty() {
            fallback.trim().to_string()
        } else {
            value
        }
    }

    /// 一键接入本地模型：后台探测 Ollama / LM Studio 并写入 models.yml，成功后选中该供应商。
    fn start_import_local(&mut self, preset: LocalPreset, cx: &mut Context<Self>) {
        if self.local_importing {
            return;
        }
        let dirs = self.dirs.clone();
        self.local_importing = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { local_models::import(&dirs, preset) })
                .await;
            this.update(cx, |panel, cx| {
                panel.local_importing = false;
                match result {
                    Ok(outcome) => {
                        if let Ok(providers) = model_catalog::load_providers(&panel.dirs) {
                            panel.providers = providers;
                        }
                        panel.selected = Some(outcome.provider_id.clone());
                        panel.draft = panel
                            .providers
                            .iter()
                            .find(|provider| provider.id == outcome.provider_id)
                            .cloned();
                        panel.is_new = false;
                        panel.api = outcome.provider.api.clone();
                        panel.show_api_key = false;
                        panel.editing_model = None;
                        panel.model_draft = None;
                        panel.model_epoch = panel.model_epoch.wrapping_add(1);
                        panel.form.forget("provider-");
                        panel.model_form.forget("model-draft-");
                        panel.pull = None;
                        panel.pull_error = None;
                        panel.error = None;
                        panel.notice = Some(format!(
                            "已接入 {}：新增 {} 个模型，共 {} 个",
                            outcome.label, outcome.added, outcome.total
                        ));
                        panel.sync_quota_draft();
                        panel.emit_models_changed(cx);
                    }
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_pull_models(&mut self, cx: &mut Context<Self>) {
        if self.pulling {
            return;
        }
        let provider = self.draft.clone().unwrap_or_else(default_provider);
        let base = self.current_provider_field(cx, "provider-base-url", provider.base_url.clone());
        if base.is_empty() {
            self.pull_error = Some("Base URL 不能为空".into());
            cx.notify();
            return;
        }
        let key = self.current_provider_field(cx, "provider-api-key", provider.api_key.clone());
        let api = if self.api.trim().is_empty() {
            provider.api.clone()
        } else {
            self.api.trim().to_string()
        };
        let existing: BTreeSet<String> = provider.models.iter().map(|model| model.id.clone()).collect();
        let dirs = self.dirs.clone();
        self.pull_epoch = self.pull_epoch.wrapping_add(1);
        let epoch = self.pull_epoch;
        self.pulling = true;
        self.pull = None;
        self.pull_error = None;
        self.notice = None;
        self.form.forget("models-pull-search");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let listed = model_discovery::list_provider_models(
                        &base,
                        Some(key.as_str()).filter(|value| !value.is_empty()),
                        Some(api.as_str()).filter(|value| !value.is_empty()),
                    )?;
                    if !listed.ok {
                        return Err(listed.message);
                    }
                    let fresh: Vec<String> = listed
                        .models
                        .into_iter()
                        .filter(|id| !existing.contains(id))
                        .collect();
                    let meta_result = if fresh.is_empty() {
                        model_discovery::ModelMetadataResult::default()
                    } else {
                        model_discovery::lookup_model_metadata(&dirs, &fresh, false)
                            .unwrap_or_default()
                    };
                    let meta = meta_result.models.into_iter().collect::<BTreeMap<_, _>>();
                    Ok((listed.message, listed.image_models, fresh, meta))
                })
                .await;
            this.update(cx, |panel, cx| {
                if panel.pull_epoch != epoch {
                    return;
                }
                panel.pulling = false;
                match result {
                    Ok((message, image_models, fresh, meta)) => {
                        panel.pull_error = None;
                        if fresh.is_empty() {
                            panel.notice = Some(format!("供应商返回 {message}（没有新增模型）"));
                        } else {
                            panel.pull = Some(PullDraft {
                                options: fresh,
                                selected: Vec::new(),
                                meta,
                                image_ids: image_models.into_iter().collect(),
                                query: String::new(),
                                message,
                            });
                        }
                    }
                    Err(error) => panel.pull_error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn import_pulled_models(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.clone() else {
            return;
        };
        if pull.selected.is_empty() {
            return;
        }
        let openrouter = self
            .draft
            .as_ref()
            .map(|provider| provider.base_url.to_lowercase().contains("openrouter"))
            .unwrap_or(false);
        let Some(provider) = self.draft.as_mut() else {
            return;
        };
        let mut imported = 0usize;
        for id in &pull.selected {
            if provider.models.iter().any(|model| model.id == *id) {
                continue;
            }
            provider.models.push(model_from_pulled(
                id,
                pull.meta.get(id),
                pull.image_ids.contains(id),
                openrouter,
            ));
            imported += 1;
        }
        self.pull = None;
        self.form.forget("models-pull-search");
        self.notice = Some(format!("已导入 {imported} 个模型，保存供应商后生效"));
        self.error = None;
        cx.notify();
    }

    fn fetch_model_specs(&mut self, cx: &mut Context<Self>) {
        let id = self
            .model_form
            .input_value(cx, "model-draft-id")
            .trim()
            .to_string();
        if id.is_empty() {
            self.error = Some("先填写模型 ID".into());
            cx.notify();
            return;
        }
        let epoch = self.model_epoch;
        let requested_id = id.clone();
        let openrouter = self
            .draft
            .as_ref()
            .map(|provider| provider.base_url.to_lowercase().contains("openrouter"))
            .unwrap_or(false);
        let dirs = self.dirs.clone();
        self.notice = Some("正在从模型目录获取规格…".into());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { model_discovery::lookup_model_metadata(&dirs, &[id], false) })
                .await;
            this.update(cx, |panel, cx| {
                // 草稿已切换或输入框里的模型 ID 已改：旧请求结果不能写到别的模型上。
                if panel.model_epoch != epoch
                    || panel.model_form.input_value(cx, "model-draft-id").trim() != requested_id
                {
                    return;
                }
                match result {
                    Ok(result) => {
                        let matched = result
                            .models
                            .into_iter()
                            .next()
                            .map(|(_, meta)| meta)
                            .filter(|meta| meta.matched);
                        match matched {
                            Some(meta) if panel.model_draft.is_some() => {
                                if let Some(model) = panel.model_draft.as_mut() {
                                    apply_model_metadata(model, &meta, openrouter);
                                }
                                panel.model_form_refresh = true;
                                panel.notice =
                                    Some("已从模型目录填入上下文、输出与输入类型".into());
                                panel.error = None;
                            }
                            Some(_) => {}
                            None => {
                                panel.notice = None;
                                panel.error = Some("模型目录未命中该模型，请手动填写规格".into());
                            }
                        }
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sync_quota_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.quota_draft.clone() else {
            return;
        };
        let provider_base = self
            .draft
            .as_ref()
            .map(|provider| provider.base_url.clone())
            .unwrap_or_default();
        let base_url_value = if draft.base_url.trim() == provider_base.trim() {
            String::new()
        } else {
            draft.base_url.clone()
        };
        let base_placeholder =
            if matches!(draft.preset.as_str(), "generic-http" | "newapi-balance")
                && !provider_base.trim().is_empty()
            {
                format!("默认沿用供应商 Base URL：{provider_base}")
            } else {
                "默认使用模板内置地址（可留空）".to_string()
            };
        let default_script = quota::default_script_for(&draft.preset, &draft);
        let extractor_value = if draft.extractor.trim().is_empty() {
            default_script
        } else {
            draft.extractor.clone()
        };
        let user_id = draft.extra_vars.get("userId").cloned().unwrap_or_default();
        let values = [
            ("quota-base-url", base_url_value, base_placeholder),
            (
                "quota-custom-credential",
                draft.custom_credential.clone(),
                "单独填写的凭据".to_string(),
            ),
            (
                "quota-username",
                draft.account_username.clone().unwrap_or_default(),
                "账号".to_string(),
            ),
            (
                "quota-password",
                draft.account_password.clone().unwrap_or_default(),
                "密码".to_string(),
            ),
            ("quota-user-id", user_id, "New-Api-User".to_string()),
        ];
        for (id, value, placeholder) in values {
            self.quota_form
                .input(window, cx, id, &value, &placeholder);
        }
        self.quota_form
            .textarea(window, cx, "quota-extractor", &extractor_value, "提取脚本 JS");
    }

    fn collect_quota_source(&self, cx: &Context<Self>) -> Result<QuotaSource, String> {
        let mut source = self
            .quota_draft
            .clone()
            .ok_or_else(|| "未选择供应商".to_string())?;
        let provider = self.draft.clone().unwrap_or_else(default_provider);
        let provider_id = {
            let value = self.form.input_value(cx, "provider-id").trim().to_string();
            if value.is_empty() {
                provider.id.clone()
            } else {
                value
            }
        };
        if provider_id.trim().is_empty() {
            return Err("请先填写并保存供应商 ID".into());
        }
        let alias = {
            let value = self.form.input_value(cx, "provider-alias").trim().to_string();
            if value.is_empty() {
                provider.alias.clone()
            } else {
                value
            }
        };
        let provider_base = {
            let value = self.form.input_value(cx, "provider-base-url").trim().to_string();
            if value.is_empty() {
                provider.base_url.clone()
            } else {
                value
            }
        };
        source.provider_id = provider_id;
        source.provider_name = if alias.trim().is_empty() {
            source.provider_id.clone()
        } else {
            alias.trim().to_string()
        };
        source.custom_credential = self
            .quota_form
            .input_value(cx, "quota-custom-credential")
            .trim()
            .to_string();
        let username = self
            .quota_form
            .input_value(cx, "quota-username")
            .trim()
            .to_string();
        let password = self
            .quota_form
            .input_value(cx, "quota-password")
            .trim()
            .to_string();
        source.account_username = (!username.is_empty()).then_some(username);
        source.account_password = (!password.is_empty()).then_some(password);
        let base_input = self
            .quota_form
            .input_value(cx, "quota-base-url")
            .trim()
            .to_string();
        source.base_url = if !base_input.is_empty() {
            base_input
        } else if matches!(source.preset.as_str(), "generic-http" | "newapi-balance") {
            provider_base.trim().to_string()
        } else {
            String::new()
        };
        if source.preset == "newapi-balance" {
            let user_id = self
                .quota_form
                .input_value(cx, "quota-user-id")
                .trim()
                .to_string();
            if user_id.is_empty() {
                source.extra_vars.remove("userId");
            } else {
                source.extra_vars.insert("userId".into(), user_id);
            }
        }
        if source.preset == "step-plan-intl" {
            source.international = true;
        } else if source.preset == "step-plan" {
            source.international = false;
        }
        if source.credential == "login" {
            if source
                .auth_flow
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            {
                source.auth_flow = Some("newapi-encrypted".into());
            }
        } else {
            source.auth_flow = None;
            source.account_username = None;
            source.account_password = None;
        }
        let default_script = quota::default_script_for(&source.preset, &source);
        let extractor = self.quota_form.textarea_value(cx, "quota-extractor");
        source.extractor =
            if extractor.trim().is_empty() || extractor.trim() == default_script.trim() {
                String::new()
            } else {
                extractor
            };
        Ok(source)
    }

    fn save_quota(&mut self, cx: &mut Context<Self>) {
        let source = match self.collect_quota_source(cx) {
            Ok(source) => source,
            Err(error) => {
                self.quota_error = Some(error);
                cx.notify();
                return;
            }
        };
        let mut sources = self.quota_sources.clone();
        if let Some(existing) = sources
            .iter_mut()
            .find(|item| item.provider_id == source.provider_id)
        {
            *existing = source.clone();
        } else {
            sources.push(source.clone());
        }
        match quota::save_sources(&self.dirs, &sources) {
            Ok(()) => {
                self.quota_sources = sources;
                self.quota_draft = Some(source);
                self.quota_configured = true;
                self.quota_error = None;
                self.quota_notice = Some("配额源已保存到 quota-sources.json".into());
            }
            Err(error) => {
                self.quota_error = Some(error);
                self.quota_notice = None;
            }
        }
        cx.notify();
    }

    fn test_quota(&mut self, cx: &mut Context<Self>) {
        if self.quota_testing {
            return;
        }
        let source = match self.collect_quota_source(cx) {
            Ok(source) => source,
            Err(error) => {
                self.quota_error = Some(error);
                cx.notify();
                return;
            }
        };
        self.quota_testing = true;
        self.quota_error = None;
        self.quota_notice = None;
        self.quota_trace = None;
        self.quota_epoch = self.quota_epoch.wrapping_add(1);
        let epoch = self.quota_epoch;
        cx.notify();
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { quota::query_test(&dirs, &source, true) })
                .await;
            this.update(cx, |panel, cx| {
                if panel.quota_epoch != epoch {
                    return;
                }
                panel.quota_testing = false;
                match result {
                    Ok(trace) => {
                        panel.quota_error = None;
                        panel.quota_notice = Some("试查询完成".into());
                        panel.quota_trace = Some(trace);
                    }
                    Err(error) => {
                        panel.quota_error = Some(error);
                        panel.quota_notice = None;
                        panel.quota_trace = None;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_quota_vars(&mut self, cx: &mut Context<Self>) {
        let source = match self.collect_quota_source(cx) {
            Ok(source) => source,
            Err(error) => {
                self.quota_error = Some(error);
                cx.notify();
                return;
            }
        };
        match quota::script_vars(&self.dirs, &source.preset, &source) {
            Ok(vars) => {
                let mut lines = vars
                    .vars
                    .iter()
                    .map(|item| {
                        format!(
                            "{} = {}（{}）",
                            item.name,
                            if item.secret { "<secret>" } else { &item.value },
                            item.origin
                        )
                    })
                    .collect::<Vec<_>>();
                for request in vars.requests {
                    lines.push(format!("{} {} {}", request.name, request.method, request.url));
                }
                self.quota_vars_text = lines.join("\n");
                self.quota_error = None;
            }
            Err(error) => self.quota_error = Some(error),
        }
        cx.notify();
    }

    fn reset_quota_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.quota_draft.as_mut() else {
            return;
        };
        draft.extractor.clear();
        let script = quota::default_script_for(&draft.preset, draft);
        self.quota_form
            .set_textarea(window, cx, "quota-extractor", &script);
        self.quota_trace = None;
        self.quota_error = None;
        self.quota_notice = Some("已恢复默认提取脚本".into());
        cx.notify();
    }

    fn sync_model_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.model_draft else {
            return;
        };
        let values = [
            ("model-draft-id", draft.id.clone()),
            ("model-draft-name", draft.name.clone()),
            (
                "model-draft-context",
                draft.context_window.max(0).to_string(),
            ),
            ("model-draft-max", draft.max_tokens.max(0).to_string()),
        ];
        for (id, value) in values {
            self.model_form.input(window, cx, id, &value, "");
        }
    }

    fn start_new_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_model = None;
        self.model_draft = Some(default_model());
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.sync_model_form(window, cx);
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn start_edit_model(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self
            .draft
            .as_ref()
            .and_then(|provider| provider.models.get(index))
            .cloned()
        else {
            return;
        };
        self.editing_model = Some(index);
        self.model_draft = Some(model);
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.sync_model_form(window, cx);
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn cancel_model_edit(&mut self, cx: &mut Context<Self>) {
        self.editing_model = None;
        self.model_draft = None;
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn save_model_draft(&mut self, cx: &mut Context<Self>) {
        let Some(mut model) = self.model_draft.clone() else {
            return;
        };
        model.id = self
            .model_form
            .input_value(cx, "model-draft-id")
            .trim()
            .to_string();
        model.name = self
            .model_form
            .input_value(cx, "model-draft-name")
            .trim()
            .to_string();
        if model.id.is_empty() {
            self.error = Some("模型 ID 不能为空".into());
            cx.notify();
            return;
        }
        let context = self
            .model_form
            .input_value(cx, "model-draft-context")
            .trim()
            .to_string();
        let max = self
            .model_form
            .input_value(cx, "model-draft-max")
            .trim()
            .to_string();
        model.context_window = if context.is_empty() {
            0
        } else {
            match context.parse::<u64>() {
                Ok(value) => value,
                Err(_) => {
                    self.error = Some("上下文窗口必须是数字".into());
                    cx.notify();
                    return;
                }
            }
        };
        model.max_tokens = if max.is_empty() {
            0
        } else {
            match max.parse::<u64>() {
                Ok(value) => value,
                Err(_) => {
                    self.error = Some("最大输出必须是数字".into());
                    cx.notify();
                    return;
                }
            }
        };
        let Some(provider) = self.draft.as_mut() else {
            return;
        };
        if let Some(index) = self.editing_model {
            if provider
                .models
                .iter()
                .enumerate()
                .any(|(other_index, existing)| other_index != index && existing.id == model.id)
            {
                self.error = Some(format!("模型 {} 已存在", model.id));
                cx.notify();
                return;
            }
            let Some(existing) = provider.models.get_mut(index) else {
                return;
            };
            *existing = model;
        } else {
            if provider.models.iter().any(|existing| existing.id == model.id) {
                self.error = Some(format!("模型 {} 已存在", model.id));
                cx.notify();
                return;
            }
            provider.models.push(model);
        }
        self.editing_model = None;
        self.model_draft = None;
        self.model_form.forget("model-draft-");
        self.model_form_refresh = false;
        self.model_epoch = self.model_epoch.wrapping_add(1);
        self.notice = Some("模型已加入草稿，保存供应商后生效".into());
        self.error = None;
        cx.notify();
    }

    fn remove_model(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(provider) = self.draft.as_mut() {
            if index < provider.models.len() {
                provider.models.remove(index);
            }
        }
        if let Some(editing) = self.editing_model {
            if editing == index {
                self.cancel_model_edit(cx);
                return;
            }
            // 删除前面的模型后编辑索引跟着前移，否则「应用修改」会写到另一个模型上
            if index < editing {
                self.editing_model = Some(editing - 1);
            }
        }
        self.notice = Some("模型已从草稿移除，保存供应商后生效".into());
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
        if self.draft.is_none() {
            return MyEmpty::new("选择左侧供应商，或点击“新增供应商”。")
                .compact(true)
                .into_any_element();
        }
        self.sync_form(window, cx);
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let on_input = {
            let weak = weak.clone();
            move |_: String, _: &mut Window, cx: &mut my_gpui_kit::App| {
                // 输入即视为表单有未保存草稿；下一帧 render 会按精确脏状态重算。
                crate::control::set_editor_busy("provider", true);
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |_, cx| cx.notify());
                }
            }
        };
        let mut grid = div().grid_cols(2).gap_4();
        for (id, label, disabled) in [
            ("provider-id", "供应商 ID", !self.is_new),
            ("provider-alias", "显示名称", false),
        ] {
            if let Some(input) = self.form.input_entity(id) {
                grid = grid.child(
                    my_gpui_kit::MyInput::new(&input)
                        .label(label)
                        .disabled(disabled)
                        .on_change(on_input.clone()),
                );
            }
        }
        let mut body = div().flex().flex_col().gap_4().child(grid);
        // 接口协议固定下拉；旧配置里的协议值不在内置列表时补一个选项，避免无故丢失。
        let current_api = self.api.trim().to_string();
        let mut api_select = my_gpui_kit::MySelect::new("provider-api")
            .placeholder("选择接口协议")
            .selected_value(Some(current_api.clone().into()));
        for (value, label) in PROVIDER_APIS {
            api_select = api_select.option(value, label);
        }
        if !current_api.is_empty() && !PROVIDER_APIS.iter().any(|(value, _)| *value == current_api) {
            api_select = api_select.option(current_api.clone(), current_api.clone());
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("接口协议"),
                )
                .child(api_select.on_change_value({
                    let weak = weak.clone();
                    move |value, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.api = value.to_string();
                                crate::control::set_editor_busy("provider", true);
                                cx.notify();
                            });
                        }
                    }
                })),
        );
        if let Some(input) = self.form.input_entity("provider-base-url") {
            body = body.child(
                my_gpui_kit::MyInput::new(&input)
                    .label("Base URL")
                    .placeholder("https://api.example.com/v1")
                    .on_change(on_input.clone()),
            );
        }
        if let Some(input) = self.form.input_entity("provider-api-key") {
            body = body.child(
                my_gpui_kit::MyInput::new(&input)
                    .label("API Key")
                    .masked(!self.show_api_key)
                    .placeholder("留空则保留已有密钥")
                    .suffix(
                        my_gpui_kit::MyIconButton::new(
                            "provider-api-key-toggle",
                            if self.show_api_key { "Hide" } else { "View" },
                        )
                        .label(if self.show_api_key {
                            "隐藏 API Key"
                        } else {
                            "查看 API Key"
                        })
                        .size(px(crate::ui_metrics::icon::INLINE))
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.show_api_key = !panel.show_api_key;
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                    )
                    .on_change(on_input),
            );
        }
        MySection::new()
            .title("连接信息")
            .description("配置供应商的协议、地址与凭据。保存后写入 models.yml。")
            .child(body)
            .into_any_element()
    }

    /// 从供应商获取模型列表的选择弹窗：滚动列表 + 左侧复选框 + 搜索 + 全选/反选。
    fn render_pull_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<my_gpui_kit::AnyElement> {
        let pull = self.pull.clone()?;
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let total = pull.options.len();
        let matched = pull
            .options
            .iter()
            .filter(|id| {
                pull.meta.get(*id).is_some_and(|meta| meta.matched)
                    || pull.image_ids.contains(*id)
            })
            .count();
        let visible = pull.visible();
        let selected_visible = visible.iter().filter(|id| pull.is_selected(id)).count();
        let all_visible = !visible.is_empty() && selected_visible == visible.len();
        let partial = selected_visible > 0 && !all_visible;
        let selected_count = pull.selected.len();
        let query = pull.query.clone();
        let search = self.form.input(window, cx, "models-pull-search", &query, "搜索候选模型");
        let mut body = div().flex().flex_col().gap_3();
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child(format!("已识别 {matched}/{total}")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(pull.message.clone()),
                ),
        );
        body = body.child(
            my_gpui_kit::MyInput::new(&search)
                .id("models-pull-search-input")
                .accessibility_label("搜索候选模型")
                .prefix(
                    my_gpui_kit::MyIcon::new("Search")
                        .size(px(crate::ui_metrics::icon::INLINE))
                        .color(p.text_tertiary),
                )
                .clearable(true)
                .on_change({
                    let weak = weak.clone();
                    move |value, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                if let Some(pull) = panel.pull.as_mut() {
                                    pull.query = value;
                                }
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    my_gpui_kit::MyCheckbox::new("models-pull-select-all")
                        .label("全选")
                        .checked(all_visible)
                        .indeterminate(partial)
                        .on_change({
                            let weak = weak.clone();
                            move |next, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        if let Some(pull) = panel.pull.as_mut() {
                                            if next {
                                                pull.select_visible();
                                            } else {
                                                pull.clear_visible();
                                            }
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("models-pull-invert")
                        .label("反选")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        if let Some(pull) = panel.pull.as_mut() {
                                            pull.invert_visible();
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                )
                .child(
                    div()
                        .ml_auto()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("已选 {selected_count} / {total} 个模型")),
                ),
        );
        let mut list = div()
            .id("models-pull-list")
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .h(px(340.0))
            .overflow_y_scrollbar();
        if visible.is_empty() {
            list = list.child(MyEmpty::new("没有匹配的候选模型").compact(true));
        }
        for id in &visible {
            let selected = pull.is_selected(id);
            let hint = pull.hint(id);
            let row_id = id.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .when(selected, |this| this.bg(p.accent_subtle))
                    .child(
                        my_gpui_kit::MyCheckbox::new(format!("models-pull-check-{id}"))
                            .checked(selected)
                            .on_change({
                                let weak = weak.clone();
                                let row_id = row_id.clone();
                                move |next, _, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            if let Some(pull) = panel.pull.as_mut() {
                                                pull.set_selected(&row_id, next);
                                            }
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(id.clone()),
                    )
                    .child(
                        div()
                            .max_w(px(300.0))
                            .flex_shrink_0()
                            .truncate()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(hint),
                    ),
            );
        }
        body = body.child(list);
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                my_gpui_kit::MyButton::new("models-pull-close")
                    .label("关闭")
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.pull = None;
                                    panel.form.forget("models-pull-search");
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("models-pull-import")
                    .label(format!("导入所选（{selected_count}）"))
                    .primary()
                    .disabled(selected_count == 0)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.import_pulled_models(cx));
                            }
                        }
                    }),
            );
        let close_weak = weak.clone();
        Some(
            my_gpui_kit::MyDialog::new("models-pull-dialog", "从供应商获取模型")
                .open(true)
                .size(my_gpui_kit::DialogSize::Lg)
                .on_close(move |_, cx| {
                    if let Some(panel) = close_weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.pull = None;
                            panel.form.forget("models-pull-search");
                            cx.notify();
                        });
                    }
                })
                .child(body)
                .footer(footer)
                .into_any_element(),
        )
    }

    fn render_models_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let Some(provider) = self.draft.clone() else {
            return MyEmpty::new("请选择供应商").compact(true).into_any_element();
        };
        let query = self.model_query.to_lowercase();
        let visible = provider
            .models
            .iter()
            .enumerate()
            .filter(|(_, model)| {
                query.is_empty()
                    || model.id.to_lowercase().contains(&query)
                    || model.name.to_lowercase().contains(&query)
            })
            .collect::<Vec<_>>();
        let mut section = div().flex().flex_col().gap_3();
        section = section.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child("模型清单"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("{} 个模型", provider.models.len())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            my_gpui_kit::MyButton::new("models-pull-start")
                                .label(if self.pulling {
                                    "获取中…"
                                } else {
                                    "获取模型列表"
                                })
                                .loading(self.pulling)
                                .disabled(self.pulling)
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| panel.start_pull_models(cx));
                                        }
                                    }
                                }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new("models-model-new")
                                .label("添加模型")
                                .primary()
                                .on_click({
                                    let weak = weak.clone();
                                    move |window, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                panel.start_new_model(window, cx)
                                            });
                                        }
                                    }
                                }),
                        ),
                ),
        );
        let model_query = self.model_query.clone();
        let model_search = self.form.input(
            window,
            cx,
            "models-model-search",
            &model_query,
            "搜索模型 ID 或名称",
        );
        section = section.child(
            my_gpui_kit::MyInput::new(&model_search)
            .id("models-model-search-input")
            .accessibility_label("搜索模型")
            .prefix(
                my_gpui_kit::MyIcon::new("Search")
                    .size(px(crate::ui_metrics::icon::INLINE))
                    .color(p.text_tertiary),
            )
            .clearable(true)
            .on_change({
                let weak = weak.clone();
                move |value, _, cx| {
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.model_query = value;
                            cx.notify();
                        });
                    }
                }
            }),
        );
        if let Some(error) = self.pull_error.clone() {
            section = section.child(
                my_gpui_kit::MyAlert::new("models-pull-error", error)
                    .title("获取模型列表失败")
                    .tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if self.model_draft.is_some() {
            self.sync_model_form(window, cx);
            if self.model_form_refresh {
                self.model_form_refresh = false;
                if let Some(model) = self.model_draft.as_ref() {
                    let context = model.context_window.max(0).to_string();
                    let max = model.max_tokens.max(0).to_string();
                    self.model_form.set_input(window, cx, "model-draft-context", &context);
                    self.model_form.set_input(window, cx, "model-draft-max", &max);
                }
            }
            let editing = self.editing_model.is_some();
            let mut form = div()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.accent)
                .bg(p.accent_subtle)
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child(if editing { "编辑模型" } else { "添加模型" }),
                );
            let mut grid = div().grid_cols(2).gap_3();
            for (id, label) in [
                ("model-draft-id", "模型 ID"),
                ("model-draft-name", "显示名称"),
                ("model-draft-context", "上下文窗口"),
                ("model-draft-max", "最大输出"),
            ] {
                if let Some(input) = self.model_form.input_entity(id) {
                    grid = grid.child(my_gpui_kit::MyInput::new(&input).label(label));
                }
            }
            form = form.child(grid);
            form = form.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        my_gpui_kit::MyToggle::new("model-draft-reasoning")
                            .checked(
                                self.model_draft
                                    .as_ref()
                                    .is_some_and(|model| model.reasoning),
                            )
                            .label("支持推理")
                            .on_change({
                                let weak = weak.clone();
                                move |value, _, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            if let Some(model) = panel.model_draft.as_mut() {
                                                model.reasoning = value;
                                            }
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyToggle::new("model-draft-tools")
                            .checked(
                                self.model_draft
                                    .as_ref()
                                    .is_some_and(|model| model.supports_tools),
                            )
                            .label("支持工具调用")
                            .on_change({
                                let weak = weak.clone();
                                move |value, _, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            if let Some(model) = panel.model_draft.as_mut() {
                                                model.supports_tools = value;
                                            }
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    ),
            );
            let mut input_toggles = div().flex().flex_wrap().items_center().gap_3().child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("支持输入类型"),
            );
            for (kind, label) in MODEL_INPUT_TYPES {
                let checked = self
                    .model_draft
                    .as_ref()
                    .is_some_and(|model| has_input_type(model, kind));
                input_toggles = input_toggles.child(
                    my_gpui_kit::MyToggle::new(format!("model-draft-input-{kind}"))
                        .checked(checked)
                        .label(label)
                        .on_change({
                            let weak = weak.clone();
                            move |value, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        if let Some(model) = panel.model_draft.as_mut() {
                                            set_input_type(model, kind, value);
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                );
            }
            form = form.child(input_toggles);
            form = form.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("models-model-draft-fetch")
                            .label("自动获取规格")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.fetch_model_specs(cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-model-draft-save")
                            .label(if editing { "应用修改" } else { "加入清单" })
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_model_draft(cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-model-draft-cancel")
                            .label("取消")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.cancel_model_edit(cx));
                                    }
                                }
                            }),
                    ),
            );
            section = section.child(form);
        }
        if visible.is_empty() {
            section = section.child(
                MyEmpty::new(if provider.models.is_empty() {
                    "还没有模型，点击“添加模型”创建。"
                } else {
                    "没有匹配的模型。"
                })
                .compact(true),
            );
        } else {
            let mut list = div().flex().flex_col().gap_1();
            for (index, model) in visible {
                let model_id = model.id.clone();
                let name = if model.name.is_empty() {
                    model.id.clone()
                } else {
                    model.name.clone()
                };
                let weak_drop = weak.clone();
                let drop_id = model_id.clone();
                let row = div()
                    .id(format!("models-model-drop-{}", model.id))
                    .drag_over::<ModelDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                    .can_drop(|payload, _, _| payload.is::<ModelDrag>())
                    .on_drop::<ModelDrag>(move |dragged: &ModelDrag, _, cx| {
                        if let Some(panel) = weak_drop.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.move_model_to(&dragged.id, &drop_id, cx)
                            });
                        }
                    })
                    .child(
                        Draggable::new(
                            ModelDrag {
                                id: model_id.clone(),
                            },
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .p_2()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(p.border_subtle)
                                .bg(p.bg_surface)
                                .child(
                                    my_gpui_kit::MyListRow::new(format!(
                                        "models-model-row-{}",
                                        model.id
                                    ))
                                    .aria_label(format!("{name} · {model_id}"))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                                    .child(name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text_tertiary)
                                                    .child(format!(
                                                        "{model_id} · 上下文 {} · 最大输出 {}",
                                                        if model.context_window == 0 {
                                                            "—".to_string()
                                                        } else {
                                                            model.context_window.to_string()
                                                        },
                                                        if model.max_tokens == 0 {
                                                            "—".to_string()
                                                        } else {
                                                            model.max_tokens.to_string()
                                                        }
                                                    )),
                                            ),
                                    ),
                                )
                                .when(model.reasoning, |this| {
                                    this.child(
                                        my_gpui_kit::MyTag::new("推理")
                                            .tone(my_gpui_kit::MyTone::Info),
                                    )
                                })
                                .when(has_input_type(model, "image"), |this| {
                                    this.child(my_gpui_kit::MyTag::new("图像"))
                                })
                                .when(has_input_type(model, "audio"), |this| {
                                    this.child(my_gpui_kit::MyTag::new("音频"))
                                })
                                .when(has_input_type(model, "video"), |this| {
                                    this.child(my_gpui_kit::MyTag::new("视频"))
                                })
                                .child(
                                    my_gpui_kit::MyIconButton::new(
                                        format!("models-model-edit-{}", model.id),
                                        "Edit",
                                    )
                                        .label("编辑模型")
                                        .size(px(crate::ui_metrics::icon::BUTTON))
                                        .on_click({
                                            let weak = weak.clone();
                                            move |window, cx| {
                                                if let Some(panel) = weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.start_edit_model(index, window, cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    my_gpui_kit::MyIconButton::new(
                                        format!("models-model-delete-{}", model.id),
                                        "Delete",
                                    )
                                        .label("移除模型")
                                        .size(px(crate::ui_metrics::icon::BUTTON))
                                        .color(p.danger_text)
                                        .on_click({
                                            let weak = weak.clone();
                                            move |_, cx| {
                                                if let Some(panel) = weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.remove_model(index, cx)
                                                    });
                                                }
                                            }
                                        }),
                                ),
                        )
                        .id(format!("model-drag-{}", model.id))
                        .label(name),
                    );
                list = list.child(row);
            }
            section = section.child(list);
        }
        section.into_any_element()
    }

    fn render_quota_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let provider_id = self
            .draft
            .as_ref()
            .map(|entry| entry.id.clone())
            .unwrap_or_default();
        if provider_id.trim().is_empty() {
            return MyEmpty::new("先填写并保存供应商，再配置配额查询。")
                .compact(true)
                .into_any_element();
        }
        let Some(draft) = self.quota_draft.clone() else {
            return MyEmpty::new("请选择供应商").compact(true).into_any_element();
        };
        self.sync_quota_form(window, cx);
        let mut root = div()
            .id("settings-quota-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3();
        root = root.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(if self.quota_configured {
                    "当前供应商已保存配额源配置。"
                } else {
                    "当前供应商尚未保存配额源配置。"
                }),
        );
        if let Some(error) = self.quota_error.clone() {
            root = root.child(
                my_gpui_kit::MyAlert::new("quota-error", error)
                    .title("配额错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if let Some(notice) = self.quota_notice.clone() {
            root = root.child(
                my_gpui_kit::MyAlert::new("quota-notice", notice)
                    .title("配额")
                    .tone(my_gpui_kit::MyTone::Success),
            );
        }
        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .p_3()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child("启用配额查询"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("关闭时收起配置；悬浮球与配额面板不会查询该供应商。"),
                        ),
                )
                .child(
                    my_gpui_kit::MyToggle::new("quota-enabled")
                        .checked(draft.enabled)
                        .label("启用配额源")
                        .on_change({
                            let weak = weak.clone();
                            move |checked, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        if let Some(draft) = panel.quota_draft.as_mut() {
                                            draft.enabled = checked;
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                ),
        );
        if !draft.enabled {
            root = root.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("启用后可配置查询模板、凭据与提取脚本。"),
            );
            return root.into_any_element();
        }

        let mut preset_select = my_gpui_kit::MySelect::new("quota-preset");
        for (value, label, _) in QUOTA_PRESETS {
            preset_select = preset_select.option(value, label);
        }
        let preset_index = QUOTA_PRESETS
            .iter()
            .position(|(value, _, _)| *value == draft.preset)
            .unwrap_or(0);
        let preset_hint = QUOTA_PRESETS[preset_index].2;
        root = root.child(
            MySection::new()
                .title("查询模板")
                .description(preset_hint)
                .child(
                    preset_select
                        .selected(Some(preset_index))
                        .on_change({
                            let weak = weak.clone();
                            move |index, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        let value = QUOTA_PRESETS
                                            .get(index)
                                            .map(|item| item.0)
                                            .unwrap_or("generic-http");
                                        if let Some(draft) = panel.quota_draft.as_mut() {
                                            draft.preset = value.to_string();
                                            if value == "step-plan-intl" {
                                                draft.international = true;
                                            } else if value == "step-plan" {
                                                draft.international = false;
                                            }
                                            if value == "newapi-balance"
                                                && !draft.extra_vars.contains_key("userId")
                                            {
                                                draft
                                                    .extra_vars
                                                    .insert("userId".into(), String::new());
                                            }
                                            if value != "newapi-balance"
                                                && draft.credential == "login"
                                            {
                                                draft.credential = "providerKey".into();
                                                draft.auth_flow = None;
                                            }
                                            if value != "newapi-balance"
                                                && draft.credential == "both"
                                                && !matches!(
                                                    value,
                                                    "step-plan" | "step-plan-intl"
                                                )
                                            {
                                                draft.credential = "providerKey".into();
                                            }
                                            draft.extractor.clear();
                                            panel.quota_form.forget("quota-extractor");
                                            panel.quota_trace = None;
                                            panel.quota_vars_text.clear();
                                            panel.quota_error = None;
                                            panel.quota_notice = None;
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                ),
        );
        if matches!(
            draft.preset.as_str(),
            "zhipu-coding-plan" | "minimax-coding-plan"
        ) {
            root = root.child(
                my_gpui_kit::MyToggle::new("quota-international")
                    .checked(draft.international)
                    .label("国际站")
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    if let Some(draft) = panel.quota_draft.as_mut() {
                                        draft.international = checked;
                                    }
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );
        }
        if let Some(input) = self.quota_form.input_entity("quota-base-url") {
            root = root.child(
                my_gpui_kit::MyInput::new(&input).label("查询地址覆盖（可空）"),
            );
        }
        if draft.preset == "newapi-balance" && draft.credential != "login" {
            if let Some(input) = self.quota_form.input_entity("quota-user-id") {
                root = root.child(
                    my_gpui_kit::MyInput::new(&input)
                        .label("New-Api-User（用户 ID，可空）"),
                );
            }
        }

        let login_mode = draft.credential == "login"
            || !draft.auth_flow.as_deref().unwrap_or("").trim().is_empty();
        let mut credential_options: Vec<(&str, &str)> = vec![
            ("providerKey", "沿用供应商 API Key"),
            ("accountToken", "登录抓取 token"),
            ("custom", "单独填写"),
        ];
        if matches!(
            draft.preset.as_str(),
            "step-plan" | "step-plan-intl"
        ) {
            credential_options.push(("both", "API Key + 登录 token"));
        }
        if login_mode {
            credential_options.push(("login", "账号密码登录（现有配置）"));
        }
        let current_credential = if login_mode {
            "login"
        } else if credential_options
            .iter()
            .any(|(value, _)| *value == draft.credential)
        {
            draft.credential.as_str()
        } else {
            "providerKey"
        };
        let credential_index = credential_options
            .iter()
            .position(|(value, _)| *value == current_credential)
            .unwrap_or(0);
        let mut credential_select = my_gpui_kit::MySelect::new("quota-credential");
        for (value, label) in &credential_options {
            credential_select = credential_select.option(*value, *label);
        }
        let options_for_handler = credential_options.clone();
        root = root.child(
            MySection::new()
                .title("凭据")
                .description("默认沿用供应商在 models.yml 中保存的 API Key。")
                .child(
                    credential_select
                        .selected(Some(credential_index))
                        .on_change({
                            let weak = weak.clone();
                            let options = options_for_handler;
                            move |index, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        let value = options
                                            .get(index)
                                            .map(|(value, _)| *value)
                                            .unwrap_or("providerKey");
                                        if let Some(draft) = panel.quota_draft.as_mut() {
                                            draft.credential = value.to_string();
                                            if value == "login" {
                                                if draft
                                                    .auth_flow
                                                    .as_deref()
                                                    .unwrap_or("")
                                                    .trim()
                                                    .is_empty()
                                                {
                                                    draft.auth_flow =
                                                        Some("newapi-encrypted".into());
                                                }
                                            } else {
                                                draft.auth_flow = None;
                                            }
                                        }
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                ),
        );
        if current_credential == "custom" {
            if let Some(input) = self.quota_form.input_entity("quota-custom-credential") {
                root = root.child(
                    my_gpui_kit::MyInput::new(&input)
                        .label("自定义凭据")
                        .masked(true),
                );
            }
        }
        if current_credential == "login" {
            if let Some(input) = self.quota_form.input_entity("quota-username") {
                root = root.child(my_gpui_kit::MyInput::new(&input).label("账号用户名"));
            }
            if let Some(input) = self.quota_form.input_entity("quota-password") {
                root = root.child(
                    my_gpui_kit::MyInput::new(&input)
                        .label("账号密码")
                        .masked(true),
                );
            }
            root = root.child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("账号密码登录沿用现有登录配置；GPUI 版暂无内置登录器。"),
            );
        }
        if matches!(current_credential, "accountToken" | "both") {
            root = root.child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("账号令牌状态：{}", self.token_status)),
            );
        }

        if let Some(area) = self.quota_form.textarea_entity("quota-extractor") {
            root = root.child(
                MySection::new()
                    .title("提取脚本")
                    .description("默认脚本由查询模板生成；改动后保存为自定义脚本，可随时恢复默认。")
                    .child(my_gpui_kit::MyTextArea::new(&area).rows(10).label("提取脚本 JS"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                my_gpui_kit::MyButton::new("quota-extractor-reset")
                                    .label("恢复默认脚本")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |window, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.reset_quota_script(window, cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new("quota-vars")
                                    .label("查看脚本变量")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.show_quota_vars(cx)
                                                });
                                            }
                                        }
                                    }),
                            ),
                    ),
            );
        }
        root = root.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("quota-test")
                        .label(if self.quota_testing {
                            "查询中…"
                        } else {
                            "试查询"
                        })
                        .loading(self.quota_testing)
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.test_quota(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("quota-save")
                        .label("保存配额源")
                        .primary()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save_quota(cx));
                                }
                            }
                        }),
                ),
        );
        if !self.quota_vars_text.is_empty() {
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("脚本变量与请求预览"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(self.quota_vars_text.clone()),
                    ),
            );
        }
        if let Some(trace) = self.quota_trace.clone() {
            let mut result = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("试查询结果"),
                );
            if !trace.snapshot.plan_name.trim().is_empty() {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!(
                            "套餐：{} · 账号：{}",
                            trace.snapshot.plan_name, trace.snapshot.account_label
                        )),
                );
            }
            if !trace.snapshot.error.trim().is_empty() {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(format!("配额快照错误：{}", trace.snapshot.error)),
                );
            }
            if let Some(error) = trace.script_error.clone() {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(format!(
                            "脚本错误：{}（行 {}）",
                            error.message,
                            error
                                .line
                                .map(|line| line.to_string())
                                .unwrap_or_else(|| "—".to_string())
                        )),
                );
            }
            if trace.snapshot.metrics.is_empty()
                && trace.snapshot.supplements.is_empty()
                && trace.snapshot.error.trim().is_empty()
            {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("未解析出配额档位"),
                );
            }
            for metric in &trace.snapshot.metrics {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.text_primary)
                        .child(format_metric_line(metric)),
                );
            }
            if !trace.snapshot.supplements.is_empty() {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("补充指标"),
                );
                for metric in &trace.snapshot.supplements {
                    result = result.child(
                        div()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(format_metric_line(metric)),
                    );
                }
            }
            for request in &trace.requests {
                result = result.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!(
                            "{} {} {}",
                            request.name, request.method, request.url
                        )),
                );
            }
            root = root.child(result);
        }
        root.into_any_element()
    }

    fn render_login(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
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
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let mut pane = div()
            .w(px(300.0))
            .flex_none()
            .min_h_0()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .overflow_y_scrollbar();
        pane = pane.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child("供应商"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(self.providers.len().to_string()),
                        ),
                )
                .child(
                    my_gpui_kit::MyButton::new("models-provider-new")
                        .label("新增")
                        .primary()
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.start_new(cx));
                                }
                            }
                        }),
                ),
        );
        pane = pane.child(
            div().flex().items_center().gap_2().children(
                LocalPreset::ALL.into_iter().map(|preset| {
                    let weak = weak.clone();
                    my_gpui_kit::MyButton::new(format!("models-local-{}", preset.id()))
                        .label(format!("接入 {}", preset.label()))
                        .ghost()
                        .small()
                        .loading(self.local_importing)
                        .disabled(self.local_importing)
                        .on_click(move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.start_import_local(preset, cx));
                            }
                        })
                }),
            ),
        );
        let provider_query = self.provider_query.clone();
        let provider_search = self.form.input(
            window,
            cx,
            "models-provider-search",
            &provider_query,
            "搜索供应商或模型",
        );
        pane = pane.child(
            my_gpui_kit::MyInput::new(&provider_search)
            .id("models-provider-search-input")
            .accessibility_label("搜索供应商")
            .prefix(
                my_gpui_kit::MyIcon::new("Search")
                    .size(px(crate::ui_metrics::icon::INLINE))
                    .color(p.text_tertiary),
            )
            .clearable(true)
            .on_change({
                let weak = weak.clone();
                move |value, _, cx| {
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.provider_query = value;
                            cx.notify();
                        });
                    }
                }
            }),
        );
        let query = self.provider_query.to_lowercase();
        let mut list = div().flex().flex_col().gap_1();
        let mut visible_count = 0usize;
        for provider in self.providers.clone() {
            let matches = query.is_empty()
                || provider.id.to_lowercase().contains(&query)
                || provider.alias.to_lowercase().contains(&query)
                || provider.api.to_lowercase().contains(&query)
                || provider.models.iter().any(|model| {
                    model.id.to_lowercase().contains(&query)
                        || model.name.to_lowercase().contains(&query)
                });
            if !matches {
                continue;
            }
            let selected = self.selected.as_deref() == Some(provider.id.as_str());
            let enabled = provider.enabled.unwrap_or(true);
            let status_color = if enabled { p.success_text } else { p.text_tertiary };
            let id = provider.id.clone();
            let drag_label = if provider.alias.is_empty() {
                provider.id.clone()
            } else {
                provider.alias.clone()
            };
            let weak_drop = weak.clone();
            let drop_id = provider.id.clone();
            let row = div()
                .id(format!("models-provider-row-{}", provider.id))
                .test_support()
                .drag_over::<ProviderDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<ProviderDrag>())
                .on_drop::<ProviderDrag>(move |dragged: &ProviderDrag, _, cx| {
                    if let Some(panel) = weak_drop.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.move_provider_to(&dragged.id, &drop_id, cx)
                        });
                    }
                })
                .child(
                    Draggable::new(
                        ProviderDrag { id: id.clone() },
                        my_gpui_kit::MyListRow::new(format!("models-provider-select-{}", provider.id))
                        .aria_label(format!("{} · {}", provider.alias, provider.id))
                        .selected(selected)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded(px(999.0))
                                        .bg(status_color),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                                .truncate()
                                                .child(if provider.alias.is_empty() {
                                                    provider.id.clone()
                                                } else {
                                                    provider.alias.clone()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_tertiary)
                                                .child(format!(
                                                    "{} · {} 个模型",
                                                    provider.api,
                                                    provider.models.len()
                                                )),
                                        ),
                                )
                                .child(
                                    my_gpui_kit::MyTag::new(if enabled { "启用" } else { "停用" })
                                        .tone(if enabled {
                                            my_gpui_kit::MyTone::Success
                                        } else {
                                            my_gpui_kit::MyTone::Neutral
                                        }),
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
                    .id(format!("provider-drag-{}", provider.id))
                    .label(drag_label),
                );
            list = list.child(row);
            visible_count += 1;
        }
        if visible_count == 0 {
            list = list.child(MyEmpty::new("没有匹配的供应商").compact(true));
        }
        pane.child(list)
    }

    fn render_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let mut detail = div()
            .id("models-provider-detail")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex_col()
            .gap_3();
        if let Some(error) = self.error.clone() {
            detail = detail.child(
                my_gpui_kit::MyAlert::new("models-error", error)
                    .title("模型设置错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if let Some(notice) = self.notice.clone() {
            detail = detail.child(
                my_gpui_kit::MyAlert::new("models-notice", notice)
                    .title("模型设置")
                    .tone(my_gpui_kit::MyTone::Success),
            );
        }
        let Some(draft) = self.draft.clone() else {
            return detail.child(
                MyEmpty::new("选择左侧供应商，或点击“新增”创建。")
                    .compact(true),
            );
        };
        let enabled = draft.enabled.unwrap_or(true);
        let title = if draft.alias.is_empty() {
            if self.is_new {
                "新增供应商".to_string()
            } else {
                draft.id.clone()
            }
        } else {
            draft.alias.clone()
        };
        let selected_id = self.selected.clone().unwrap_or_default();
        let selected_index = self
            .providers
            .iter()
            .position(|provider| provider.id == selected_id);
        let can_up = selected_index.is_some_and(|index| index > 0);
        let can_down = selected_index
            .is_some_and(|index| index + 1 < self.providers.len());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(if draft.id.is_empty() {
                                        "尚未设置 ID".to_string()
                                    } else {
                                        draft.id.clone()
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyTag::new(if enabled { "启用" } else { "停用" })
                                    .tone(if enabled {
                                        my_gpui_kit::MyTone::Success
                                    } else {
                                        my_gpui_kit::MyTone::Neutral
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        my_gpui_kit::MyButton::new("models-provider-save")
                            .label("保存更改")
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
                    .when(!self.is_new, |this| {
                        this.child(
                            my_gpui_kit::MyButton::new(format!(
                                "models-provider-toggle-{}",
                                selected_id
                            ))
                            .label(if enabled { "停用" } else { "启用" })
                            .on_click({
                                let weak = weak.clone();
                                let id = selected_id.clone();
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
                            my_gpui_kit::MyIconButton::new(format!(
                                "models-provider-up-{}",
                                selected_id
                            ), "ArrowUp")
                            .label("上移供应商")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .disabled(!can_up)
                            .on_click({
                                let weak = weak.clone();
                                let id = selected_id.clone();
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
                            my_gpui_kit::MyIconButton::new(format!(
                                "models-provider-down-{}",
                                selected_id
                            ), "ArrowDown")
                            .label("下移供应商")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .disabled(!can_down)
                            .on_click({
                                let weak = weak.clone();
                                let id = selected_id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.move_provider(&id, true, cx)
                                        });
                                    }
                                }
                            }),
                        )
                    }),
            );
        detail = detail.child(header);
        let tabs = my_gpui_kit::MyTabs::new(
            "models-provider-tabs",
            [
                my_gpui_kit::MyTab::new("连接设置").icon("Setting"),
                my_gpui_kit::MyTab::new("模型").icon("Cpu"),
                my_gpui_kit::MyTab::new("登录").icon("User"),
                my_gpui_kit::MyTab::new("配额").icon("Odometer"),
            ],
        )
        .selected(self.tab.index())
        .on_change({
            let weak = weak.clone();
            move |index, _, cx| {
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| {
                        panel.tab = ModelTab::from_index(index);
                        cx.notify();
                    });
                }
            }
        });
        detail = detail.child(tabs);
        // 标题与 tabs 固定，仅当前 tab 的内容区滚动。
        let mut tab_body = div()
            .flex_1()
            .min_h_0()
            .flex_col()
            .gap_3()
            .overflow_y_scrollbar()
            .child(match self.tab {
                ModelTab::Connection => self.render_provider_editor(window, cx).into_any_element(),
                ModelTab::Models => self.render_models_editor(window, cx).into_any_element(),
                ModelTab::Login => self.render_login(window, cx).into_any_element(),
                ModelTab::Quota => self.render_quota_tab(window, cx).into_any_element(),
            });
        if self.tab == ModelTab::Connection && !self.is_new {
            tab_body = tab_body.child(
                my_gpui_kit::MySection::new()
                    .title("危险操作")
                    .description("删除供应商会同时移除其模型配置，可在回收站恢复。")
                    .child(
                        my_gpui_kit::MyButton::new("models-provider-delete")
                            .label("删除供应商")
                            .danger()
                            .on_click({
                                let weak = weak.clone();
                                let id = selected_id.clone();
                                move |_, cx| {
                                    let Some(panel) = weak.upgrade() else {
                                        return;
                                    };
                                    let confirm_panel = panel.clone();
                                    let confirm_id = id.clone();
                                    my_gpui_kit::confirm_dialog(
                                        cx,
                                        my_gpui_kit::ConfirmDialogOptions {
                                            title: "删除供应商".into(),
                                            message: format!("确定删除供应商 {confirm_id}？其模型配置将一并移除。"),
                                            confirm_button_text: Some("删除".into()),
                                            cancel_button_text: None,
                                            danger: true,
                                            checkbox: None,
                                            content: None,
                                        },
                                        move |_, cx| {
                                            confirm_panel.update(cx, |panel, cx| {
                                                panel.delete_selected(cx)
                                            });
                                        },
                                    );
                                }
                            }),
                    ),
            );
        }
        detail.child(tab_body)
    }
}

impl Drop for ModelsPanel {
    fn drop(&mut self) {
        crate::control::set_editor_busy("provider", false);
    }
}

impl ModelsPanel {
    /// 供应商表单存在未保存编辑（新增供应商、连接字段改动或模型清单/草稿改动）。
    fn provider_form_dirty(&self, cx: &Context<Self>) -> bool {
        if self.is_new || self.model_draft.is_some() {
            return true;
        }
        let Some(draft) = &self.draft else {
            return false;
        };
        let saved = self.providers.iter().find(|provider| provider.id == draft.id);
        if saved.is_none_or(|saved| saved != draft) {
            return true;
        }
        let api = if self.api.trim().is_empty() {
            draft.api.as_str()
        } else {
            self.api.trim()
        };
        if api != draft.api.trim() {
            return true;
        }
        [
            ("provider-alias", draft.alias.as_str()),
            ("provider-base-url", draft.base_url.as_str()),
            ("provider-api-key", draft.api_key.as_str()),
        ]
        .iter()
        .any(|(id, expected)| {
            self.form.input_entity(id).is_some()
                && self.form.input_value(cx, id).trim() != expected.trim()
        })
    }
}

impl Render for ModelsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::control::set_editor_busy("provider", self.provider_form_dirty(cx));
        div()
            .id("settings-models-panel")
            .test_support()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .p_4()
            .child(self.render_providers(window, cx))
            .child(self.render_detail(window, cx))
            .children(self.render_pull_dialog(window, cx))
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
        let p = my_gpui_kit::palette(cx).clone();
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
    use my_gpui_kit::test::TestWindowExt as _;
    use omp_core::host::AppDirs;

    /// `editor_busy("provider")` 是进程级状态：并行的其它 Panel 测试 drop ModelsPanel 时会清零，
    /// 创建 ModelsPanel 的测试必须串行执行。
    static PROVIDER_EDITOR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn test_status(dirs: &AppDirs) -> crate::StatusSnapshot {
        crate::StatusSnapshot {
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
        }
    }

    #[my_gpui_kit::test]
    fn model_draft_add_edit_remove_updates_provider(cx: &mut my_gpui_kit::TestAppContext) {
        let _provider_lock = PROVIDER_EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "models-view-draft-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let settings = cx.new(|_| SettingsState::new(dirs.clone(), test_status(&dirs)));
        let panel = cx.new(|_| ModelsPanel::new(&dirs, settings.downgrade()));
        panel.update(cx, |panel, _| {
            let mut provider = default_provider();
            provider.id = "provider-a".into();
            provider.alias = "供应商 A".into();
            provider.models.push(ModelEntry {
                id: "old-model".into(),
                name: "旧模型".into(),
                ..default_model()
            });
            panel.selected = Some(provider.id.clone());
            panel.draft = Some(provider);
        });
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(960.0), my_gpui_kit::px(720.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            panel.update(cx, |panel, cx| panel.start_new_model(window, cx));
            let inputs = panel.update(cx, |panel, _| {
                (
                    panel.model_form.input_entity("model-draft-id").unwrap(),
                    panel.model_form.input_entity("model-draft-name").unwrap(),
                    panel.model_form.input_entity("model-draft-context").unwrap(),
                    panel.model_form.input_entity("model-draft-max").unwrap(),
                )
            });
            inputs.0.update(cx, |input, cx| input.set_value("new-model", window, cx));
            inputs.1.update(cx, |input, cx| input.set_value("新模型", window, cx));
            inputs.2.update(cx, |input, cx| input.set_value("128000", window, cx));
            inputs.3.update(cx, |input, cx| input.set_value("8192", window, cx));
            panel.update(cx, |panel, cx| panel.save_model_draft(cx));
            panel.update(cx, |panel, _| {
                assert_eq!(panel.draft.as_ref().unwrap().models.len(), 2);
                assert_eq!(panel.draft.as_ref().unwrap().models[1].id, "new-model");
                assert_eq!(panel.draft.as_ref().unwrap().models[1].context_window, 128000);
            });

            panel.update(cx, |panel, cx| panel.start_edit_model(1, window, cx));
            let name = panel
                .update(cx, |panel, _| panel.model_form.input_entity("model-draft-name").unwrap());
            name.update(cx, |input, cx| input.set_value("新模型改名", window, cx));
            panel.update(cx, |panel, cx| panel.save_model_draft(cx));
            panel.update(cx, |panel, _| {
                assert_eq!(panel.draft.as_ref().unwrap().models[1].name, "新模型改名");
            });

            panel.update(cx, |panel, cx| panel.remove_model(0, cx));
            panel.update(cx, |panel, _| {
                assert_eq!(panel.draft.as_ref().unwrap().models.len(), 1);
                assert_eq!(panel.draft.as_ref().unwrap().models[0].id, "new-model");
            });
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn provider_form_marks_editor_busy_when_draft_differs(cx: &mut my_gpui_kit::TestAppContext) {
        let _provider_lock = PROVIDER_EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "models-view-busy-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let settings = cx.new(|_| SettingsState::new(dirs.clone(), test_status(&dirs)));
        let panel = cx.new(|_| ModelsPanel::new(&dirs, settings.downgrade()));
        panel.update(cx, |panel, cx| {
            let mut provider = default_provider();
            provider.id = "provider-a".into();
            provider.alias = "供应商 A".into();
            panel.selected = Some(provider.id.clone());
            panel.providers = vec![provider.clone()];
            panel.draft = Some(provider);
            panel.sync_quota_draft();
            assert!(!panel.provider_form_dirty(cx), "未修改时不算脏");
        });
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(1100.0), my_gpui_kit::px(760.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            panel.update(cx, |panel, cx| {
                panel.draft.as_mut().unwrap().alias = "改过的名称".into();
                cx.notify();
            });
            window.render_frame(cx);
            assert!(crate::control::editor_busy("provider"), "有未保存修改时必须占用草稿锁");
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn drag_reorder_persists_provider_and_model_order(cx: &mut my_gpui_kit::TestAppContext) {
        let _provider_lock = PROVIDER_EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "models-view-drag-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let model = |id: &str| ModelEntry {
            id: id.into(),
            name: id.into(),
            ..default_model()
        };
        let mut provider_a = default_provider();
        provider_a.id = "provider-a".into();
        provider_a.alias = "供应商 A".into();
        provider_a.base_url = "https://a.example/v1".into();
        provider_a.models = vec![model("m1"), model("m2"), model("m3")];
        let mut provider_b = default_provider();
        provider_b.id = "provider-b".into();
        provider_b.alias = "供应商 B".into();
        provider_b.base_url = "https://b.example/v1".into();
        model_catalog::save_provider(&dirs, provider_a.clone()).unwrap();
        model_catalog::save_provider(&dirs, provider_b.clone()).unwrap();
        let settings = cx.new(|_| SettingsState::new(dirs.clone(), test_status(&dirs)));
        let events = std::rc::Rc::new(std::cell::RefCell::new(0usize));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&settings, move |_, event: &SettingsEvent, _| {
                if matches!(event, SettingsEvent::ModelsChanged) {
                    *captured.borrow_mut() += 1;
                }
            })
        });
        let panel = cx.new(|_| ModelsPanel::new(&dirs, settings.downgrade()));
        panel.update(cx, |panel, _| {
            panel.providers = model_catalog::load_providers(&dirs).unwrap();
            panel.selected = Some("provider-a".into());
            panel.draft = Some(provider_a);
            panel.sync_quota_draft();
        });
        let disk_models = || -> Vec<String> {
            model_catalog::load_providers(&dirs)
                .unwrap()
                .into_iter()
                .find(|provider| provider.id == "provider-a")
                .map(|provider| provider.models.into_iter().map(|model| model.id).collect())
                .unwrap_or_default()
        };

        // 向下拖到 m3：放到目标之后并立即落盘、通知模型选择器刷新。
        panel.update(cx, |panel, cx| panel.move_model_to("m1", "m3", cx));
        assert_eq!(disk_models(), ["m2", "m3", "m1"]);
        let draft_order: Vec<String> = cx.update(|cx| {
            panel
                .read(cx)
                .draft
                .as_ref()
                .unwrap()
                .models
                .iter()
                .map(|model| model.id.clone())
                .collect()
        });
        assert_eq!(draft_order, ["m2", "m3", "m1"]);
        assert!(*events.borrow() >= 1);
        // 向上拖到 m2：放到目标之前。
        panel.update(cx, |panel, cx| panel.move_model_to("m1", "m2", cx));
        assert_eq!(disk_models(), ["m1", "m2", "m3"]);

        // 编辑模型草稿期间、新建供应商未保存时禁止拖动。
        panel.update(cx, |panel, cx| {
            panel.model_draft = Some(default_model());
            panel.move_model_to("m1", "m3", cx);
            assert!(panel
                .error
                .as_deref()
                .is_some_and(|error| error.contains("当前模型编辑")));
            panel.model_draft = None;
            panel.is_new = true;
            panel.move_model_to("m1", "m3", cx);
            assert!(panel
                .error
                .as_deref()
                .is_some_and(|error| error.contains("请先保存供应商")));
            panel.is_new = false;
        });
        assert_eq!(disk_models(), ["m1", "m2", "m3"]);

        // 供应商拖动：把 provider-b 拖到 provider-a → 放到 a 之前并落盘。
        panel.update(cx, |panel, cx| panel.move_provider_to("provider-b", "provider-a", cx));
        let disk_provider_ids = || -> Vec<String> {
            model_catalog::load_providers(&dirs)
                .unwrap()
                .into_iter()
                .map(|provider| provider.id)
                .collect()
        };
        assert_eq!(disk_provider_ids(), ["provider-b", "provider-a"]);
        let panel_provider_ids: Vec<String> =
            cx.update(|cx| panel.read(cx).providers.iter().map(|p| p.id.clone()).collect());
        assert_eq!(panel_provider_ids, ["provider-b", "provider-a"]);
    }

    #[my_gpui_kit::test]
    fn models_panel_renders_master_detail_and_tabs(cx: &mut my_gpui_kit::TestAppContext) {
        let _provider_lock = PROVIDER_EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "models-view-render-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let settings = cx.new(|_| SettingsState::new(dirs.clone(), test_status(&dirs)));
        let panel = cx.new(|_| ModelsPanel::new(&dirs, settings.downgrade()));
        panel.update(cx, |panel, _| {
            let mut provider = default_provider();
            provider.id = "provider-a".into();
            provider.alias = "供应商 A".into();
            panel.selected = Some(provider.id.clone());
            panel.providers = vec![provider.clone()];
            panel.draft = Some(provider);
            panel.sync_quota_draft();
        });
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(1100.0), my_gpui_kit::px(760.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("settings-models-panel").is_some());
            assert!(window.try_find("models-provider-search-input").is_some());
            assert!(window.try_find("models-local-ollama").is_some());
            assert!(window.try_find("models-local-lmstudio").is_some());
            assert!(window.try_find("models-provider-detail").is_some());
            assert!(window.try_find("models-provider-save").is_some());
            assert!(window.try_find("models-provider-tabs-tab-0").is_some());
            let provider_row = window.find("models-provider-row-provider-a").bounds();
            let detail = window.find("models-provider-detail").bounds();
            assert!(
                provider_row.origin.x < detail.origin.x,
                "供应商列表应位于详情左侧"
            );
            window.click("models-provider-tabs-tab-1", cx);
            window.render_frame(cx);
            assert!(window.try_find("models-model-new").is_some());
            assert!(window.try_find("models-model-search-input").is_some());
            assert!(window.try_find("models-pull-start").is_some());
            window.click("models-provider-tabs-tab-3", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-quota-panel").is_some());
            assert!(window.try_find("quota-enabled").is_some());
            panel.update(cx, |panel, cx| {
                if let Some(draft) = panel.quota_draft.as_mut() {
                    draft.enabled = true;
                }
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find("quota-preset-trigger").is_some());
            assert!(window.try_find("quota-credential-trigger").is_some());
            panel.update(cx, |panel, cx| {
                panel.pull = Some(PullDraft {
                    options: vec!["model-a".into(), "model-b".into()],
                    selected: Vec::new(),
                    meta: BTreeMap::new(),
                    image_ids: BTreeSet::new(),
                    query: String::new(),
                    message: "2 个模型".into(),
                });
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find("models-pull-dialog").is_some());
            assert!(window.try_find("models-pull-search-input").is_some());
            window.click("models-pull-invert", cx);
            window.render_frame(cx);
            assert_eq!(
                panel.update(cx, |panel, _| panel.pull.as_ref().unwrap().selected.clone()),
                vec!["model-a".to_string(), "model-b".to_string()]
            );
            window.click("models-pull-invert", cx);
            window.render_frame(cx);
            assert!(panel
                .update(cx, |panel, _| panel.pull.as_ref().unwrap().selected.is_empty()));
        })
        .unwrap();
    }

    #[test]
    fn pulled_models_apply_metadata_and_toggle_selection() {
        let meta = ModelMetadata {
            matched: true,
            context_length: Some(1_048_576),
            output_length: Some(500_000),
            images: Some(true),
            reasoning: Some(true),
            input_modalities: vec!["text".into(), "image".into()],
            output_modalities: vec!["text".into()],
        };
        let model = model_from_pulled("glm-5.3-flash", Some(&meta), false, false);
        assert_eq!(model.context_window, 1_048_576);
        assert_eq!(model.max_tokens, 349_525);
        assert!(model.reasoning);
        assert_eq!(model.input, vec!["text", "image"]);
        assert!(model.api.is_none());

        let image = model_from_pulled("gpt-image-2", None, true, true);
        assert_eq!(image.api.as_deref(), Some("openrouter-images"));
        assert!(has_input_type(&image, "text"));

        let mut draft = PullDraft {
            options: vec!["glm-5.3-flash".into(), "qwen3-max".into()],
            selected: Vec::new(),
            meta: BTreeMap::from([("glm-5.3-flash".into(), meta)]),
            image_ids: BTreeSet::new(),
            query: String::new(),
            message: "2 个模型".into(),
        };
        assert!(draft.hint("glm-5.3-flash").contains("上下文"));
        assert!(draft.hint("qwen3-max").contains("未命中"));
        draft.toggle("glm-5.3-flash");
        assert!(draft.is_selected("glm-5.3-flash"));
        draft.query = "QWEN".into();
        assert_eq!(draft.visible(), vec!["qwen3-max"]);
        draft.toggle("glm-5.3-flash");
        assert!(!draft.is_selected("glm-5.3-flash"));

        // 全选/反选/取消只作用于当前筛选可见的模型。
        draft.select_visible();
        assert_eq!(draft.selected, vec!["qwen3-max"]);
        draft.invert_visible();
        assert!(draft.selected.is_empty());
        draft.query.clear();
        draft.select_visible();
        assert_eq!(draft.selected, vec!["glm-5.3-flash", "qwen3-max"]);
        draft.clear_visible();
        assert!(draft.selected.is_empty());
    }

    #[my_gpui_kit::test]
    fn quota_tab_saves_source_inheriting_provider_fields(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let _provider_lock = PROVIDER_EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "models-view-quota-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut provider = default_provider();
        provider.id = "provider-a".into();
        provider.alias = "供应商 A".into();
        provider.base_url = "https://relay.example.com/v1".into();
        model_catalog::save_provider(&dirs, provider).unwrap();
        cx.update(|app| my_gpui_kit::init(app));
        let settings = cx.new(|_| SettingsState::new(dirs.clone(), test_status(&dirs)));
        let panel = cx.new(|_| ModelsPanel::new(&dirs, settings.downgrade()));
        panel.update(cx, |panel, cx| panel.refresh(cx));
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(1100.0), my_gpui_kit::px(760.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("models-provider-tabs-tab-3", cx);
            window.render_frame(cx);
            panel.update(cx, |panel, cx| {
                if let Some(draft) = panel.quota_draft.as_mut() {
                    draft.enabled = true;
                    draft.preset = "newapi-balance".into();
                }
                panel.quota_form.forget("quota-extractor");
                cx.notify();
            });
            window.render_frame(cx);
            panel.update(cx, |panel, cx| panel.save_quota(cx));
            let saved = quota::load_sources(&dirs).unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].provider_id, "provider-a");
            assert_eq!(saved[0].provider_name, "供应商 A");
            assert_eq!(saved[0].base_url, "https://relay.example.com/v1");
            assert_eq!(saved[0].preset, "newapi-balance");
            assert!(saved[0].extractor.is_empty());
            assert!(saved[0].enabled);
        })
        .unwrap();
    }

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

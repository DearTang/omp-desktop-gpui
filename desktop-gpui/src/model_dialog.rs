//! Real omp model catalog management. API keys live only in the secure input.

use std::collections::BTreeMap;
use std::rc::Rc;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::model_catalog::{self, ModelEntry, ModelInfo, ProviderEntry};

pub(super) fn diagnostics_snapshot(
    dirs: &AppDirs,
    status: &super::StatusSnapshot,
) -> super::DiagnosticsSnapshot {
    let writer_lock = omp_core::app_state::state_dir(dirs)
        .map(|dir| dir.join("writer.lock"))
        .ok();
    let log_tail = status
        .log_dir
        .read_dir()
        .ok()
        .and_then(|files| {
            let mut paths: Vec<_> = files
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file())
                .collect();
            paths.sort_by_key(|path| {
                std::fs::metadata(path)
                    .and_then(|meta| meta.modified())
                    .ok()
            });
            paths.pop()
        })
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| text.lines().last().map(ToOwned::to_owned));
    super::DiagnosticsSnapshot {
        status: status.clone(),
        writer_lock,
        writer_read_only: omp_core::app_state::is_read_only(dirs),
        log_tail,
        rpc_protocol_version: None,
        rpc_degraded: Vec::new(),
    }
}

pub(super) fn redact_key(value: &str) -> String {
    let chars: Vec<_> = value.chars().collect();
    match chars.len() {
        0 => String::new(),
        1..=4 => "•".repeat(chars.len()),
        _ => format!("{}••••{}", chars[0], chars[chars.len() - 1]),
    }
}

pub(super) fn capability_tags(model: &ModelEntry) -> Vec<&'static str> {
    let mut tags = Vec::new();
    if model.context_window > 0 {
        tags.push("上下文");
    }
    if model.max_tokens > 0 {
        tags.push("输出");
    }
    if model.reasoning {
        tags.push("推理");
    }
    for input in &model.input {
        let tag = match input.as_str() {
            "text" => Some("文本"),
            "image" => Some("图像"),
            "audio" => Some("音频"),
            "video" => Some("视频"),
            "pdf" => Some("PDF"),
            _ => None,
        };
        if let Some(tag) = tag {
            tags.push(tag);
        }
    }
    if model.supports_tools {
        tags.push("工具");
    }
    if !model.thinking_levels.is_empty() || model.thinking.is_some() {
        tags.push("思考");
    }
    tags
}

fn info_tags(model: &ModelInfo) -> Vec<&'static str> {
    let mut tags = Vec::new();
    if model.context_window > 0 {
        tags.push("上下文");
    }
    if model.max_tokens > 0 {
        tags.push("输出");
    }
    if model.reasoning {
        tags.push("推理");
    }
    for input in &model.input {
        let tag = match input.as_str() {
            "text" => Some("文本"),
            "image" => Some("图像"),
            "audio" => Some("音频"),
            "video" => Some("视频"),
            "pdf" => Some("PDF"),
            _ => None,
        };
        if let Some(tag) = tag {
            tags.push(tag);
        }
    }
    if model.thinking.is_some() {
        tags.push("思考");
    }
    tags
}

fn configured_tags(model: &ModelEntry) -> Vec<&'static str> {
    let mut tags = capability_tags(model);
    if model.supports_tools {
        tags.push("工具");
    }
    tags
}

/// One group per configured provider, in on-disk priority order.
pub(super) fn filter_models(
    providers: &[ProviderEntry],
    available: &[ModelInfo],
    query: &str,
) -> Vec<(String, Vec<ModelInfo>)> {
    let query = query.trim().to_lowercase();
    providers
        .iter()
        .map(|provider| {
            let mut models: Vec<ModelInfo> = provider
                .models
                .iter()
                .map(|model| ModelInfo {
                    id: model.id.clone(),
                    provider: provider.id.clone(),
                    name: if model.name.is_empty() {
                        model.alias.clone()
                    } else {
                        model.name.clone()
                    },
                    selector: model.id.clone(),
                    kind: "chat".into(),
                    context_window: model.context_window,
                    max_tokens: model.max_tokens,
                    reasoning: model.reasoning,
                    input: model.input.clone(),
                    thinking: model.thinking.clone(),
                    extra: model.extra.clone(),
                })
                .collect();
            for model in available
                .iter()
                .filter(|model| model.provider == provider.id)
            {
                if !models.iter().any(|known| known.id == model.id) {
                    models.push(model.clone());
                }
            }
            models.sort_by(|a, b| a.id.cmp(&b.id));
            models.retain(|model| {
                query.is_empty()
                    || model.id.to_lowercase().contains(&query)
                    || model.name.to_lowercase().contains(&query)
                    || model.selector.to_lowercase().contains(&query)
                    || info_tags(model)
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
                    || provider
                        .models
                        .iter()
                        .find(|configured| configured.id == model.id)
                        .is_some_and(|configured| {
                            configured_tags(configured)
                                .iter()
                                .any(|tag| tag.to_lowercase().contains(&query))
                        })
            });
            (provider.id.clone(), models)
        })
        .collect()
}

pub(super) struct ModelDialog {
    dirs: AppDirs,
    project_cwd: Option<String>,
    providers: Vec<ProviderEntry>,
    available: Vec<ModelInfo>,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    query: String,
    editor: Option<ProviderEditor>,
    pending_delete: Option<String>,
    revision: u64,
    key_hint: Option<String>,
    search_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    search_subscription: Option<Subscription>,
}

struct ProviderEditor {
    original_id: Option<String>,
    draft: ProviderEntry,
    fields: BTreeMap<String, Entity<my_gpui_kit::component::input::InputState>>,
    /// Exists only while the editor is mounted, and is cleared on close/cancel.
    api_key_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    model_fields: BTreeMap<String, Entity<my_gpui_kit::component::input::InputState>>,
    editing_model: Option<usize>,
    draft_reasoning: Option<bool>,
    draft_tools: Option<bool>,
}

impl ProviderEditor {
    fn new() -> Self {
        Self {
            original_id: None,
            draft: ProviderEntry::default(),
            fields: BTreeMap::new(),
            api_key_input: None,
            model_fields: BTreeMap::new(),
            editing_model: None,
            draft_reasoning: None,
            draft_tools: None,
        }
    }
}

impl ModelDialog {
    pub(super) fn new(dirs: AppDirs, project_cwd: Option<String>, _cx: &mut Context<Self>) -> Self {
        Self {
            dirs,
            project_cwd,
            providers: Vec::new(),
            available: Vec::new(),
            loading: false,
            error: None,
            notice: None,
            query: String::new(),
            editor: None,
            pending_delete: None,
            revision: 0,
            key_hint: None,
            search_input: None,
            search_subscription: None,
        }
    }

    pub(super) fn set_project(&mut self, cwd: Option<String>) {
        if self.project_cwd != cwd {
            self.project_cwd = cwd;
            self.revision += 1;
        }
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        self.pending_delete = None;
        self.revision += 1;
        let revision = self.revision;
        let dirs = self.dirs.clone();
        let cwd = self.project_cwd.clone().unwrap_or_else(|| ".".into());
        let task: my_gpui_kit::Task<
            Result<
                (
                    u64,
                    Result<Vec<ProviderEntry>, String>,
                    Result<Vec<ModelInfo>, String>,
                ),
                (),
            >,
        > = cx.background_executor().spawn(async move {
            let providers = model_catalog::load_providers(&dirs);
            let available = model_catalog::list_models(&dirs, &cwd);
            Ok((revision, providers, available))
        });
        cx.spawn(async move |this, cx| {
            if let Ok((revision, providers, available)) = task.await {
                this.update(cx, |this, cx| {
                    if this.revision != revision {
                        return;
                    }
                    this.loading = false;
                    match providers {
                        Ok(providers) => this.providers = providers,
                        Err(error) => this.error = Some(error),
                    }
                    match available {
                        Ok(available) => this.available = available,
                        Err(error) => this.notice = Some(format!("CLI 模型目录暂不可用：{error}")),
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn active_editor(&mut self) -> &mut ProviderEditor {
        self.editor.get_or_insert_with(ProviderEditor::new)
    }

    pub(super) fn begin_edit(&mut self, mut provider: ProviderEntry) {
        self.key_hint = (!provider.api_key.is_empty()).then(|| redact_key(&provider.api_key));
        provider.api_key.clear();
        self.active_editor().original_id = Some(provider.id.clone());
        self.active_editor().draft = provider;
    }

    pub(super) fn cancel_editor(&mut self) {
        self.editor = None;
        self.key_hint = None;
    }

    pub(super) fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        for (key, input) in &editor.fields {
            let value = input.read(cx).value().to_string();
            match key.as_str() {
                "provider-id" => editor.draft.id = value,
                "provider-alias" => editor.draft.alias = value,
                "provider-base-url" => editor.draft.base_url = value,
                "provider-api" => editor.draft.api = value,
                _ => {}
            }
        }
        for (key, input) in &editor.model_fields {
            let value = input.read(cx).value().to_string();
            match key.as_str() {
                "model-id" => editor
                    .editing_model
                    .as_mut()
                    .and_then(|index| editor.draft.models.get_mut(*index))
                    .map(|model| model.id = value),
                "model-name" => editor
                    .editing_model
                    .as_mut()
                    .and_then(|index| editor.draft.models.get_mut(*index))
                    .map(|model| model.name = value),
                "model-context" => editor
                    .editing_model
                    .as_mut()
                    .and_then(|index| editor.draft.models.get_mut(*index))
                    .map(|model| model.context_window = value.parse().unwrap_or(0)),
                "model-max-tokens" => editor
                    .editing_model
                    .as_mut()
                    .and_then(|index| editor.draft.models.get_mut(*index))
                    .map(|model| model.max_tokens = value.parse().unwrap_or(0)),
                "model-input" => editor
                    .editing_model
                    .as_mut()
                    .and_then(|index| editor.draft.models.get_mut(*index))
                    .map(|model| {
                        model.input = value
                            .split(',')
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(ToOwned::to_owned)
                            .collect()
                    }),
                _ => None,
            };
        }
        // Read the secret once, only for this save; never copy it into draft/status.
        let key = editor
            .api_key_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        if !key.is_empty() {
            editor.draft.api_key = key;
        }
        let Some(editor) = self.editor.take() else {
            return;
        };
        let result = model_catalog::save_provider(&self.dirs, editor.draft);
        if let Some(input) = editor.api_key_input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.finish(result.map(|_| "供应商与模型已保存".into()), cx);
    }

    fn finish(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(message) => {
                self.notice = Some(message.clone());
                self.error = None;
                my_gpui_kit::services::toast(
                    cx,
                    message,
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                        ..Default::default()
                    },
                );
            }
            Err(error) => {
                self.error = Some(error.clone());
                my_gpui_kit::services::toast(
                    cx,
                    error,
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                        ..Default::default()
                    },
                );
            }
        }
        self.refresh(cx);
    }

    pub(super) fn set_editor_enabled(&mut self, enabled: bool) {
        self.active_editor().draft.enabled = Some(enabled);
    }

    pub(super) fn toggle(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let result = model_catalog::set_provider_enabled(&self.dirs, &id, enabled);
        self.finish(
            result.map(|_| format!("已{}供应商 {id}", if enabled { "启用" } else { "停用" })),
            cx,
        );
    }

    pub(super) fn move_provider(&mut self, index: usize, down: bool, cx: &mut Context<Self>) {
        let target = if down {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        if target == index || target >= self.providers.len() {
            return;
        }
        let mut ids: Vec<String> = self
            .providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect();
        ids.swap(index, target);
        let result = model_catalog::reorder_providers(&self.dirs, &ids);
        self.finish(result.map(|_| "供应商顺序已保存".into()), cx);
    }

    pub(super) fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let result = model_catalog::delete_provider(&self.dirs, &id);
        self.finish(result.map(|_| format!("已删除供应商 {id}")), cx);
    }

    pub(super) fn field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        key: &'static str,
    ) -> Entity<my_gpui_kit::component::input::InputState> {
        if let Some(input) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.fields.get(key))
            .cloned()
        {
            return input;
        }
        let input = window.use_keyed_state(key, cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        self.editor
            .as_mut()
            .unwrap()
            .fields
            .insert(key.into(), input.clone());
        input
    }
}

impl Render for ModelDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let weak = Rc::new(cx.weak_entity());
        let search = window.use_keyed_state("models-search", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        if self.search_input.as_ref().map(Entity::entity_id) != Some(search.entity_id()) {
            let query = self.query.clone();
            self.search_input = Some(search.clone());
            window.defer(cx, {
                let search = search.clone();
                move |window, cx| search.update(cx, |input, cx| input.set_value(query, window, cx))
            });
            self.search_subscription = Some(cx.subscribe(&search, {
                let search = search.clone();
                move |this: &mut Self,
                      _: Entity<my_gpui_kit::component::input::InputState>,
                      _: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<Self>| {
                    this.query = search.read(cx).value().to_string();
                    cx.notify();
                }
            }));
        }
        let groups = filter_models(&self.providers, &self.available, &self.query);
        let mut body = div()
            .id("dialog-models")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&search)
                                .id("dialog-models-search")
                                .label("搜索模型")
                                .placeholder("供应商、模型、能力")
                                .accessibility_label("搜索模型"),
                        ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-models-refresh")
                            .label("刷新")
                            .disabled(self.loading)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, cx| this.refresh(cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-models-add")
                            .label("新增供应商")
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.active_editor().draft = ProviderEntry::default();
                                        });
                                    }
                                }
                            }),
                    ),
            )
            .when(self.loading, |this| {
                this.child(
                    div()
                        .id("dialog-models-loading")
                        .test_support()
                        .text_xs()
                        .child("正在加载模型目录…"),
                )
            })
            .children(self.error.clone().map(|error| {
                div()
                    .id("dialog-models-error")
                    .test_support()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
            }))
            .children(self.notice.clone().map(|notice| {
                div()
                    .id("dialog-models-notice")
                    .test_support()
                    .text_xs()
                    .text_color(p.success_text)
                    .child(notice)
            }));
        if self.providers.is_empty() && !self.loading && self.error.is_none() {
            body = body.child(
                div()
                    .id("dialog-models-empty")
                    .test_support()
                    .py_6()
                    .text_center()
                    .child("暂无供应商，请新增或检查 ~/.omp/agent/models.yml"),
            );
        }
        for (index, provider) in self.providers.iter().enumerate() {
            let id = provider.id.clone();
            body = body.child(
                div()
                    .id(format!("dialog-models-provider-{id}"))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .child(if provider.alias.is_empty() {
                                        id.clone()
                                    } else {
                                        format!("{} ({id})", provider.alias)
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if provider.enabled.unwrap_or(true) {
                                        p.success_text
                                    } else {
                                        p.text_tertiary
                                    })
                                    .child(if provider.enabled.unwrap_or(true) {
                                        "已启用"
                                    } else {
                                        "已停用"
                                    }),
                            )
                            .child(div().flex_1())
                            .child(
                                my_gpui_kit::MyButton::new(format!("models-up-{id}"))
                                    .label("上移")
                                    .small()
                                    .disabled(index == 0)
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                entity.update(cx, |this, cx| {
                                                    this.move_provider(index, false, cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("models-down-{id}"))
                                    .label("下移")
                                    .small()
                                    .disabled(index + 1 == self.providers.len())
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                entity.update(cx, |this, cx| {
                                                    this.move_provider(index, true, cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("models-toggle-{id}"))
                                    .label(if provider.enabled.unwrap_or(true) {
                                        "停用"
                                    } else {
                                        "启用"
                                    })
                                    .small()
                                    .on_click({
                                        let weak = weak.clone();
                                        let id = id.clone();
                                        move |_, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                let enabled = entity
                                                    .read(cx)
                                                    .providers
                                                    .iter()
                                                    .find(|p| p.id == id)
                                                    .and_then(|p| p.enabled)
                                                    .unwrap_or(true);
                                                entity.update(cx, |this, cx| {
                                                    this.toggle(id.clone(), !enabled, cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("models-edit-{id}"))
                                    .label("编辑")
                                    .small()
                                    .on_click({
                                        let weak = weak.clone();
                                        let provider = provider.clone();
                                        move |_, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                entity.update(cx, |this, _| {
                                                    this.begin_edit(provider.clone())
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("models-delete-{id}"))
                                    .label("删除")
                                    .small()
                                    .ghost_danger()
                                    .on_click({
                                        let weak = weak.clone();
                                        let id = id.clone();
                                        move |_, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                entity.update(cx, |this, _| {
                                                    this.pending_delete = Some(id.clone())
                                                });
                                            }
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .whitespace_normal()
                            .child(provider.base_url.clone()),
                    )
                    .children(groups[index].1.iter().map(|model| {
                        div()
                            .id(format!("models-model-{}-{}", id, model.id))
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .py_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                            .child(model.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child(model.id.clone()),
                                    )
                                    .children(info_tags(model).into_iter().map(|tag| {
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded(px(4.0))
                                            .bg(p.bg_surface)
                                            .text_xs()
                                            .child(tag)
                                    })),
                            )
                            .child(div().text_xs().text_color(p.text_tertiary).child(
                                if model.context_window > 0 || model.max_tokens > 0 {
                                    format!(
                                        "上下文 {} · 输出 {}",
                                        model.context_window, model.max_tokens
                                    )
                                } else {
                                    "未声明容量".into()
                                },
                            ))
                    })),
            );
        }
        if self.pending_delete.is_some() {
            body = body.child(
                div()
                    .id("dialog-models-delete-confirm")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(p.danger_fg)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .child("确认删除该供应商及其模型配置？"),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-delete-cancel")
                            .label("取消")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| this.pending_delete = None);
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-delete-confirm-button")
                            .label("确认删除")
                            .small()
                            .ghost_danger()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        let id = entity
                                            .update(cx, |this, _| this.pending_delete.take())
                                            .unwrap();
                                        entity.update(cx, |this, cx| this.delete(id, cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        if self.editor.is_some() {
            body = body.child(self.render_model_editor_body(window, cx));
        }
        body
    }
}

impl ModelDialog {
    pub(super) fn render_model_editor_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<ModelDialog>,
    ) -> my_gpui_kit::AnyElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let weak = Rc::new(cx.weak_entity());
        let id = ModelDialog::field(self, window, cx, "provider-id");
        let alias = ModelDialog::field(self, window, cx, "provider-alias");
        let base_url = ModelDialog::field(self, window, cx, "provider-base-url");
        let api = ModelDialog::field(self, window, cx, "provider-api");
        let key = window.use_keyed_state("provider-api-key", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx).masked(true)
        });
        self.editor.as_mut().unwrap().api_key_input = Some(key.clone());
        let editor = self.editor.as_ref().unwrap();
        let existing = editor.draft.models.clone();
        let key_hint = self
            .key_hint
            .clone()
            .map(|hint| format!("已配置 {hint}；留空保留"))
            .unwrap_or_else(|| "输入 API Key".into());
        let editing = editor.editing_model;
        let mut body = div()
            .id("dialog-models-editor")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.accent)
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child(if editor.original_id.is_some() {
                        "编辑供应商"
                    } else {
                        "新增供应商"
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&id)
                                .id("models-provider-id")
                                .label("供应商 ID")
                                .placeholder("例如 openai"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&alias)
                                .id("models-provider-alias")
                                .label("显示名称"),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&base_url)
                                .id("models-provider-base-url")
                                .label("Base URL")
                                .placeholder("https://api.example.com/v1"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&api)
                                .id("models-provider-api")
                                .label("API 协议")
                                .placeholder("例如 openai-completions"),
                        ),
                    ),
            )
            .child(
                div().flex().items_end().gap_2().flex_wrap().child(
                    my_gpui_kit::MyCheckbox::new("models-provider-enabled")
                        .label("启用供应商")
                        .checked(editor.draft.enabled.unwrap_or(true))
                        .on_change({
                            let weak = weak.clone();
                            move |checked, _, cx| {
                                if let Some(entity) = weak.upgrade() {
                                    entity.update(cx, |this, _| this.set_editor_enabled(checked));
                                }
                            }
                        }),
                ),
            )
            .child(
                div().flex_1().min_w_0().child(
                    my_gpui_kit::MyInput::new(&key)
                        .id("models-provider-api-key")
                        .label("API Key（保存时读取）")
                        .placeholder(key_hint)
                        .masked(true)
                        .accessibility_label("API Key 安全输入"),
                ),
            )
            .child(
                my_gpui_kit::MyButton::new("models-editor-clear-key")
                    .label("清空密钥输入")
                    .small()
                    .on_click(move |window, cx| {
                        key.update(cx, |input, cx| input.set_value("", window, cx));
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_sm().child("模型"))
                    .child(
                        my_gpui_kit::MyButton::new("models-add-model")
                            .label("新增模型")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.editor.as_mut().unwrap().editing_model = None;
                                            this.editor.as_mut().unwrap().model_fields.clear();
                                        });
                                    }
                                }
                            }),
                    ),
            );
        for (index, model) in existing.iter().enumerate() {
            body = body.child(
                div()
                    .id(format!("models-draft-model-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(div().flex_1().min_w_0().text_xs().child(format!(
                        "{} ({}) · {} · {}",
                        model.id, model.name, model.context_window, model.max_tokens
                    )))
                    .children(capability_tags(model).into_iter().map(|tag| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(p.bg_surface)
                            .text_xs()
                            .child(tag)
                    }))
                    .child(
                        my_gpui_kit::MyButton::new(format!("models-edit-model-{index}"))
                            .label("编辑")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.editor.as_mut().unwrap().editing_model =
                                                Some(index);
                                            this.editor.as_mut().unwrap().model_fields.clear();
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("models-remove-model-{index}"))
                            .label("移除")
                            .small()
                            .ghost_danger()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.editor
                                                .as_mut()
                                                .unwrap()
                                                .draft
                                                .models
                                                .remove(index);
                                            this.editor.as_mut().unwrap().editing_model = None;
                                        });
                                    }
                                }
                            }),
                    ),
            );
        }
        let model_id = window.use_keyed_state("model-id", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let name = window.use_keyed_state("model-name", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let context = window.use_keyed_state("model-context", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let max_tokens = window.use_keyed_state("model-max-tokens", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let inputs = window.use_keyed_state("model-input", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let fields = [
            ("model-id", model_id),
            ("model-name", name),
            ("model-context", context),
            ("model-max-tokens", max_tokens),
            ("model-input", inputs),
        ];
        for (name, input) in &fields {
            self.editor
                .as_mut()
                .unwrap()
                .model_fields
                .insert((*name).into(), input.clone());
        }
        if let Some(index) = editing {
            if let Some(model) = self.editor.as_ref().unwrap().draft.models.get(index) {
                window.defer(cx, {
                    let fields: Vec<_> = fields.iter().map(|(_, input)| input.clone()).collect();
                    let model = model.clone();
                    move |window, cx| {
                        for (input, value) in fields.into_iter().zip([
                            model.id,
                            model.name,
                            model.context_window.to_string(),
                            model.max_tokens.to_string(),
                            model.input.join(","),
                        ]) {
                            input.update(cx, |input, cx| input.set_value(value, window, cx));
                        }
                    }
                });
            }
        }
        let mut body = body
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if editing.is_some() {
                        "编辑模型（修改后点“应用模型”）"
                    } else {
                        "新增模型"
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        my_gpui_kit::MyCheckbox::new("models-model-reasoning")
                            .label("推理")
                            .checked(
                                editing
                                    .and_then(|index| existing.get(index))
                                    .map(|model| model.reasoning)
                                    .unwrap_or(false),
                            )
                            .on_change({
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.editor.as_mut().unwrap().draft_reasoning =
                                                Some(checked)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyCheckbox::new("models-model-tools")
                            .label("工具")
                            .checked(
                                editing
                                    .and_then(|index| existing.get(index))
                                    .map(|model| model.supports_tools)
                                    .unwrap_or(false),
                            )
                            .on_change({
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.editor.as_mut().unwrap().draft_tools =
                                                Some(checked)
                                        });
                                    }
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&fields[0].1)
                                .id("models-model-id")
                                .label("模型 ID"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&fields[1].1)
                                .id("models-model-name")
                                .label("模型名称"),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&fields[2].1)
                                .id("models-model-context")
                                .label("上下文窗口"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&fields[3].1)
                                .id("models-model-max-tokens")
                                .label("最大输出"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&fields[4].1)
                                .id("models-model-input")
                                .label("输入能力（逗号分隔）")
                                .placeholder("text,image"),
                        ),
                    ),
            )
            .child(
                my_gpui_kit::MyButton::new("models-model-apply")
                    .label("应用模型")
                    .small()
                    .primary()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(entity) = weak.upgrade() {
                                entity.update(cx, |this, cx| {
                                    let mut draft = ModelEntry::default();
                                    for (key, input) in &this.editor.as_ref().unwrap().model_fields
                                    {
                                        let value = input.read(cx).value().to_string();
                                        match key.as_str() {
                                            "model-id" => draft.id = value,
                                            "model-name" => draft.name = value,
                                            "model-context" => {
                                                draft.context_window = value.parse().unwrap_or(0)
                                            }
                                            "model-max-tokens" => {
                                                draft.max_tokens = value.parse().unwrap_or(0)
                                            }
                                            "model-input" => {
                                                draft.input = value
                                                    .split(',')
                                                    .map(str::trim)
                                                    .filter(|v| !v.is_empty())
                                                    .map(ToOwned::to_owned)
                                                    .collect()
                                            }
                                            _ => {}
                                        }
                                    }
                                    if !draft.id.trim().is_empty() {
                                        let reasoning =
                                            this.editor.as_ref().unwrap().draft_reasoning;
                                        let tools = this.editor.as_ref().unwrap().draft_tools;
                                        if let Some(index) =
                                            this.editor.as_ref().unwrap().editing_model
                                        {
                                            if let Some(old) = this
                                                .editor
                                                .as_ref()
                                                .unwrap()
                                                .draft
                                                .models
                                                .get(index)
                                            {
                                                draft.reasoning =
                                                    reasoning.unwrap_or(old.reasoning);
                                                draft.supports_tools =
                                                    tools.unwrap_or(old.supports_tools);
                                                draft.thinking_levels = old.thinking_levels.clone();
                                                draft.thinking = old.thinking.clone();
                                                draft.api = old.api.clone();
                                                draft.alias = old.alias.clone();
                                            }
                                            this.editor.as_mut().unwrap().draft.models[index] =
                                                draft;
                                        } else {
                                            draft.reasoning = reasoning.unwrap_or(false);
                                            draft.supports_tools = tools.unwrap_or(false);
                                            this.editor.as_mut().unwrap().draft.models.push(draft);
                                        }
                                        this.editor.as_mut().unwrap().editing_model = None;
                                        this.editor.as_mut().unwrap().model_fields.clear();
                                        this.editor.as_mut().unwrap().draft_reasoning = None;
                                        this.editor.as_mut().unwrap().draft_tools = None;
                                        cx.notify();
                                    }
                                });
                            }
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("models-editor-cancel")
                            .label("取消")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| this.cancel_editor());
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("models-editor-save")
                            .label("保存供应商与模型")
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |window, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, cx| this.save_editor(window, cx));
                                    }
                                }
                            }),
                    ),
            )
            .into_any_element();
        body
    }
}

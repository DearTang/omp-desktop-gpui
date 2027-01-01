//! Local prompt, persona and session-memory settings.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use my_gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use my_gpui_kit::input_state;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyElement, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::prompt_data::{self, BuiltinPrompt, Memory, Persona, PromptEntry, ResolvedPrompt};
use serde_json::{Map, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Prompts,
    Personas,
    Memories,
}

impl Page {
    fn index(self) -> usize {
        match self {
            Self::Prompts => 0,
            Self::Personas => 1,
            Self::Memories => 2,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemoryKind {
    Memory,
    Guardrail,
}

#[derive(Clone)]
enum PromptTarget {
    /// 新增条目及其目标作用域（「全部」视图默认落到 global）。
    New(String),
    Custom { id: String, scope: String },
    Builtin { id: String, scope: String },
}

#[derive(Clone, Default)]
struct PromptDraft {
    icon: String,
    label: String,
    prompt: String,
    enabled: bool,
}

#[derive(Clone, Default)]
struct MemoryDraft {
    id: String,
    name: String,
    body: String,
    allow: String,
}

pub struct PromptsPanel {
    root: PathBuf,
    dirs: AppDirs,
    workspace: String,
    page: Page,
    scope: String,
    business_type: String,
    prompts: Map<String, Value>,
    personas: Map<String, Value>,
    memories: Map<String, Value>,
    prompt_target: Option<PromptTarget>,
    prompt_draft: PromptDraft,
    persona_id: String,
    persona_draft: Persona,
    memory_kind: MemoryKind,
    memory_id: String,
    memory_draft: MemoryDraft,
    session: String,
    binding_draft: String,
    inputs: BTreeMap<String, Entity<InputState>>,
    textareas: BTreeMap<String, Entity<TextareaState>>,
    subscriptions: Vec<Subscription>,
    programmatic: bool,
    errors: [Option<String>; 3],
    notice: Option<String>,
    loaded: bool,
    transfer_request: Option<bool>,
    sync_request: bool,
    sync_error: Option<String>,
    settings_changed: bool,
    last_sync: Option<String>,
}

impl PromptsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            root: dirs.data_dir().join("ompdesktop"),
            dirs: dirs.clone(),
            workspace: String::new(),
            page: Page::Prompts,
            // 空串 = 全部：默认展示所有内置与自建提示词，带作用域徽标。
            scope: String::new(),
            business_type: "dev".into(),
            prompts: Map::new(),
            personas: Map::new(),
            memories: Map::new(),
            prompt_target: None,
            prompt_draft: PromptDraft::default(),
            persona_id: String::new(),
            persona_draft: Persona::default(),
            memory_kind: MemoryKind::Memory,
            memory_id: String::new(),
            memory_draft: MemoryDraft::default(),
            session: String::new(),
            binding_draft: String::new(),
            inputs: BTreeMap::new(),
            textareas: BTreeMap::new(),
            subscriptions: Vec::new(),
            programmatic: false,
            errors: [None, None, None],
            notice: None,
            loaded: false,
            transfer_request: None,
            sync_request: false,
            sync_error: None,
            settings_changed: false,
            last_sync: None,
        }
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.reload(cx);
        cx.notify();
    }

    pub fn set_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        self.workspace = path;
        self.reload(cx);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.last_sync = sync_time_label(&self.dirs);
        match prompt_data::load_prompts(&self.root) {
            Ok(state) => self.prompts = state,
            Err(error) => self.errors[0] = Some(error),
        }
        match prompt_data::load_personas(&self.root) {
            Ok(state) => self.personas = state,
            Err(error) => self.errors[1] = Some(error),
        }
        match prompt_data::load_memories(&self.root) {
            Ok(state) => self.memories = state,
            Err(error) => self.errors[2] = Some(error),
        }
        cx.notify();
    }

    fn current_scope(&self) -> String {
        match self.scope.as_str() {
            "project" => prompt_data::project_scope_of(&self.workspace),
            "" | "global" => "global".into(),
            _ => self.business_type.clone(),
        }
    }

    fn new_prompt_scope(&self) -> String {
        if self.scope.is_empty() {
            "global".into()
        } else {
            self.current_scope()
        }
    }

    fn prompt_candidates(&self) -> Vec<ResolvedPrompt> {
        if self.scope.is_empty() {
            prompt_data::all_prompt_candidates(&self.prompts, &builtins(), None)
        } else {
            prompt_data::prompt_candidates(
                &self.prompts,
                &self.current_scope(),
                (!self.workspace.trim().is_empty()).then_some(self.workspace.as_str()),
                &builtins(),
                None,
            )
        }
    }

    fn scope_label(&self, scope: &str) -> String {
        if scope == "global" {
            return "全局".into();
        }
        if let Some(path) = prompt_data::project_path_of_scope(scope) {
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|value| value.to_str())
                .filter(|value| !value.is_empty())
                .unwrap_or(path);
            return format!("项目 · {name}");
        }
        match scope {
            "dev" => "开发".into(),
            "design" => "设计".into(),
            "daily" => "日常".into(),
            other => self
                .prompts
                .get("businessTypeNames")
                .and_then(|names| names.get(other))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| other.to_string()),
        }
    }

    fn scope_options(&self) -> Vec<(String, String)> {
        let mut options = vec![
            (String::new(), "全部".to_string()),
            ("global".to_string(), "全局".to_string()),
        ];
        for code in prompt_data::business_types(&self.prompts) {
            options.push((code.clone(), self.scope_label(&code)));
        }
        options.push(("project".to_string(), "项目（当前工作区）".to_string()));
        options
    }

    fn select_prompt(&mut self, target: PromptTarget, cx: &mut Context<Self>) {
        let candidates = self.prompt_candidates();
        if let Some(candidate) = target.candidate(&candidates) {
            self.prompt_draft = PromptDraft {
                icon: candidate.icon,
                label: candidate.label,
                prompt: candidate.prompt,
                enabled: candidate.enabled,
            };
        } else {
            self.prompt_draft = PromptDraft {
                enabled: true,
                ..Default::default()
            };
        }
        self.prompt_target = Some(target);
        self.notice = None;
        self.errors[0] = None;
        cx.notify();
    }

    fn select_persona(&mut self, id: String, cx: &mut Context<Self>) {
        self.persona_id = id;
        self.persona_draft = self
            .personas
            .get("personas")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|value| value["id"].as_str() == Some(&self.persona_id))
            })
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_else(|| Persona {
                id: new_id("persona"),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            });
        self.errors[1] = None;
        self.notice = None;
        cx.notify();
    }

    fn select_memory(&mut self, id: String, cx: &mut Context<Self>) {
        self.memory_id = id;
        self.memory_draft = self
            .memory_values()
            .into_iter()
            .find(|value| value["id"].as_str() == Some(&self.memory_id))
            .map(|value| {
                if self.memory_kind == MemoryKind::Memory {
                    let memory: Memory = serde_json::from_value(value).unwrap_or_default();
                    MemoryDraft {
                        id: memory.id,
                        name: memory.name,
                        body: memory.body,
                        allow: String::new(),
                    }
                } else {
                    let guard: prompt_data::Guardrail =
                        serde_json::from_value(value).unwrap_or_default();
                    MemoryDraft {
                        id: guard.id,
                        name: guard.name,
                        body: String::new(),
                        allow: guard.allow.join("\n"),
                    }
                }
            })
            .unwrap_or_default();
        self.errors[2] = None;
        self.notice = None;
        self.sync_binding_draft();
        cx.notify();
    }

    fn memory_values(&self) -> Vec<Value> {
        let project = self.workspace.clone();
        self.memories
            .get("byProject")
            .and_then(|projects| projects.get(project))
            .map(|project| {
                let field = if self.memory_kind == MemoryKind::Memory {
                    "memories"
                } else {
                    "guardrails"
                };
                project
                    .get(field)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn sync_binding_draft(&mut self) {
        if self.session.is_empty() {
            self.binding_draft.clear();
            return;
        }
        let field = if self.memory_kind == MemoryKind::Memory {
            "memories"
        } else {
            "guardrails"
        };
        let ids = self
            .memories
            .get("bySession")
            .and_then(|sessions| sessions.get(&self.session))
            .and_then(|binding| binding.get(field))
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        self.binding_draft = ids;
    }

    fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self.editor_fields();
        for (id, value, multiline) in fields {
            if multiline {
                if !self.textareas.contains_key(&id) {
                    let area = cx.new(|cx| TextareaState::new(window, cx));
                    let subscription = cx.subscribe(&area, {
                        let id = id.clone();
                        move |this: &mut Self, area, event: &InputEvent, cx| {
                            if this.programmatic || !matches!(event, InputEvent::Change) {
                                return;
                            }
                            let value = area.read(cx).value().to_string();
                            this.edit_field(&id, value);
                        }
                    });
                    self.textareas.insert(id.clone(), area);
                    self.subscriptions.push(subscription);
                }
                let area = self.textareas[&id].clone();
                if self.textarea_value(&id, cx) != value {
                    area.update(cx, |area, cx| area.set_value(value, window, cx));
                }
            } else {
                if !self.inputs.contains_key(&id) {
                    self.programmatic = true;
                    let input = input_state::input(window, cx, &value, "");
                    let subscription = cx.subscribe(&input, {
                        let id = id.clone();
                        move |this: &mut Self, input, event: &InputEvent, cx| {
                            if this.programmatic || !matches!(event, InputEvent::Change) {
                                return;
                            }
                            let value = input_state::value(&input, cx);
                            this.edit_field(&id, value);
                        }
                    });
                    self.inputs.insert(id.clone(), input);
                    self.subscriptions.push(subscription);
                }
                let input = self.inputs[&id].clone();
                if input_state::value(&input, cx) != value {
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
            }
        }
        self.programmatic = false;
    }

    fn textarea_value(&self, id: &str, cx: &Context<Self>) -> String {
        self.textareas
            .get(id)
            .map_or_else(String::new, |area| area.read(cx).value().to_string())
    }

    fn editor_fields(&self) -> Vec<(String, String, bool)> {
        match self.page {
            Page::Prompts => vec![
                ("prompt-icon".into(), self.prompt_draft.icon.clone(), false),
                (
                    "prompt-label".into(),
                    self.prompt_draft.label.clone(),
                    false,
                ),
                ("prompt-body".into(), self.prompt_draft.prompt.clone(), true),
            ],
            Page::Personas => vec![
                (
                    "persona-name".into(),
                    self.persona_draft.name.clone(),
                    false,
                ),
                (
                    "persona-summary".into(),
                    self.persona_draft.summary.clone().unwrap_or_default(),
                    false,
                ),
                ("persona-body".into(), self.persona_draft.body.clone(), true),
            ],
            Page::Memories => {
                let mut fields =
                    vec![("memory-name".into(), self.memory_draft.name.clone(), false)];
                if self.memory_kind == MemoryKind::Memory {
                    fields.push(("memory-body".into(), self.memory_draft.body.clone(), true));
                } else {
                    fields.push(("memory-allow".into(), self.memory_draft.allow.clone(), true));
                }
                fields.push(("session-id".into(), self.session.clone(), false));
                fields.push(("session-bindings".into(), self.binding_draft.clone(), true));
                fields
            }
        }
    }

    fn edit_field(&mut self, id: &str, value: String) {
        self.notice = None;
        match (self.page, id) {
            (Page::Prompts, "prompt-icon") => self.prompt_draft.icon = value,
            (Page::Prompts, "prompt-label") => self.prompt_draft.label = value,
            (Page::Prompts, "prompt-body") => self.prompt_draft.prompt = value,
            (Page::Personas, "persona-name") => self.persona_draft.name = value,
            (Page::Personas, "persona-summary") => {
                self.persona_draft.summary = (!value.trim().is_empty()).then_some(value);
            }
            (Page::Personas, "persona-body") => self.persona_draft.body = value,
            (Page::Memories, "memory-name") => self.memory_draft.name = value,
            (Page::Memories, "memory-body") => self.memory_draft.body = value,
            (Page::Memories, "memory-allow") => self.memory_draft.allow = value,
            (Page::Memories, "session-id") => {
                self.session = value;
            }
            (Page::Memories, "session-bindings") => self.binding_draft = value,
            _ => {}
        }
    }

    fn report<T>(
        &mut self,
        page: Page,
        result: Result<T, String>,
        success: &str,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(_) => {
                self.errors = [None, None, None];
                self.notice = Some(success.into());
                self.reload(cx);
            }
            Err(error) => self.errors[page as usize] = Some(error),
        }
    }

    fn save_prompt(&mut self, cx: &mut Context<Self>) {
        if self.errors[0].is_some() {
            return;
        }
        let Some(target) = self.prompt_target.clone() else {
            return;
        };
        let created = matches!(target, PromptTarget::New(_));
        let result = match target {
            PromptTarget::Builtin { id: key, .. } => prompt_data::edit_builtin(
                &self.root,
                &key,
                (!self.prompt_draft.label.trim().is_empty())
                    .then_some(self.prompt_draft.label.trim()),
                (!self.prompt_draft.prompt.trim().is_empty())
                    .then_some(self.prompt_draft.prompt.trim()),
            )
            .map(|_| PromptEntry::default()),
            PromptTarget::New(scope) | PromptTarget::Custom { scope, .. } => {
                let id = match &self.prompt_target {
                    Some(PromptTarget::Custom { id, .. }) => id.clone(),
                    _ => new_id("p"),
                };
                prompt_data::upsert_prompt(
                    &self.root,
                    &scope,
                    PromptEntry {
                        id,
                        icon: self.prompt_draft.icon.clone(),
                        label: self.prompt_draft.label.clone(),
                        prompt: self.prompt_draft.prompt.clone(),
                        enabled: self.prompt_draft.enabled,
                    },
                )
            }
        };
        if created {
            if let Ok(entry) = &result {
                let scope = match &self.prompt_target {
                    Some(PromptTarget::New(scope)) => scope.clone(),
                    _ => self.new_prompt_scope(),
                };
                self.prompt_target = Some(PromptTarget::Custom {
                    id: entry.id.clone(),
                    scope,
                });
            }
        }
        self.report(Page::Prompts, result, "提示词已保存", cx);
    }

    fn toggle_prompt(&mut self, candidate: ResolvedPrompt, cx: &mut Context<Self>) {
        if self.errors[0].is_some() {
            return;
        }
        let enabled = !candidate.enabled;
        let result = if candidate.key.is_some() {
            prompt_data::toggle_builtin(&self.root, &candidate.id, enabled)
        } else {
            prompt_data::toggle_prompt(&self.root, &candidate.scope, &candidate.id, enabled)
                .map(|_| ())
        };
        self.report(Page::Prompts, result, "提示词启停已更新", cx);
    }

    fn move_prompt(&mut self, id: String, down: bool, cx: &mut Context<Self>) {
        if self.errors[0].is_some() {
            return;
        }
        let candidates = self.prompt_candidates();
        let Some(index) = candidates.iter().position(|item| item.id == id) else {
            return;
        };
        let builtin = candidates[index].key.is_some();
        // 只在同类（内置 / 自建）之间移动：两者分别写 builtinOrder / sessionOrder。
        let neighbor = if down {
            candidates
                .iter()
                .enumerate()
                .skip(index + 1)
                .find(|(_, item)| item.key.is_some() == builtin)
                .map(|(next, _)| next)
        } else {
            candidates
                .iter()
                .enumerate()
                .take(index)
                .rev()
                .find(|(_, item)| item.key.is_some() == builtin)
                .map(|(next, _)| next)
        };
        let Some(next) = neighbor else {
            return;
        };
        let mut ids = candidates
            .iter()
            .filter(|item| item.key.is_some() == builtin)
            .map(|item| item.id.clone())
            .collect::<Vec<_>>();
        let Some(position) = ids.iter().position(|item| item == &id) else {
            return;
        };
        let Some(neighbor_position) = ids.iter().position(|item| item == &candidates[next].id)
        else {
            return;
        };
        ids.swap(position, neighbor_position);
        let result = if builtin {
            prompt_data::reorder_builtins(&self.root, &ids)
        } else {
            prompt_data::reorder_all_prompts(&self.root, &ids)
        };
        self.report(Page::Prompts, result, "提示词顺序已保存", cx);
    }

    fn save_persona(&mut self, cx: &mut Context<Self>) {
        if self.errors[1].is_some() {
            return;
        }
        if self.persona_id.is_empty() {
            self.persona_draft.id = new_id("persona");
        }
        let result = prompt_data::upsert_persona(&self.root, self.persona_draft.clone());
        self.report(Page::Personas, result, "人格已保存", cx);
    }

    fn toggle_persona(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.errors[1].is_some() {
            return;
        }
        let result = prompt_data::set_persona_enabled(&self.root, &id, enabled);
        self.report(Page::Personas, result, "人格启停已更新", cx);
    }

    fn set_default_persona(&mut self, id: String, cx: &mut Context<Self>) {
        if self.errors[1].is_some() {
            return;
        }
        let result = prompt_data::set_active_persona(&self.root, &id);
        self.report(Page::Personas, result, "无人值守默认人格已设置", cx);
    }

    fn bind_persona(&mut self, cx: &mut Context<Self>) {
        if self.errors[1].is_some() || self.session.trim().is_empty() {
            return;
        }
        let id = self.persona_draft.id.clone();
        let result = prompt_data::bind_persona_session(&self.root, self.session.trim(), &id);
        self.report(Page::Personas, result, "会话人格绑定已保存", cx);
    }

    fn save_memory(&mut self, cx: &mut Context<Self>) {
        if self.errors[2].is_some() || self.workspace.trim().is_empty() {
            return;
        }
        let created = self.memory_draft.id.is_empty();
        let result: Result<Memory, String> = if self.memory_kind == MemoryKind::Memory {
            prompt_data::upsert_memory(
                &self.root,
                &self.workspace,
                Memory {
                    id: self.memory_draft.id.clone(),
                    name: self.memory_draft.name.clone(),
                    body: self.memory_draft.body.clone(),
                    updated_at: 0,
                },
            )
        } else {
            prompt_data::upsert_guardrail(
                &self.root,
                &self.workspace,
                prompt_data::Guardrail {
                    id: self.memory_draft.id.clone(),
                    name: self.memory_draft.name.clone(),
                    allow: parse_lines(&self.memory_draft.allow),
                    updated_at: 0,
                },
            )
            .map(|guard| Memory {
                id: guard.id,
                ..Memory::default()
            })
        };
        if created {
            if let Ok(memory) = &result {
                self.memory_draft.id = memory.id.clone();
            }
        }
        self.report(Page::Memories, result, "项目条目已保存", cx);
    }

    fn remove(&mut self, page: Page, id: String, cx: &mut Context<Self>) {
        if self.errors[page as usize].is_some() {
            return;
        }
        let result = match page {
            Page::Prompts => {
                let scope = self
                    .prompt_candidates()
                    .into_iter()
                    .find(|candidate| candidate.id == id)
                    .map(|candidate| candidate.scope)
                    .unwrap_or_else(|| self.current_scope());
                prompt_data::remove_prompt(&self.root, &scope, &id).map(|_| ())
            }
            Page::Personas => prompt_data::remove_persona(&self.root, &id).map(|_| ()),
            Page::Memories if self.memory_kind == MemoryKind::Memory => {
                prompt_data::remove_memory(&self.root, &self.workspace, &id).map(|_| ())
            }
            Page::Memories => {
                prompt_data::remove_guardrail(&self.root, &self.workspace, &id).map(|_| ())
            }
        };
        if result.is_ok() {
            match page {
                Page::Prompts => self.prompt_target = None,
                Page::Personas if self.persona_id == id => self.persona_id.clear(),
                Page::Memories if self.memory_id == id => self.memory_id.clear(),
                _ => {}
            }
        }
        self.report(page, result, "已删除", cx);
    }

    fn save_binding(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self.inputs.get("session-id") {
            self.session = my_gpui_kit::input_state::value(input, cx);
        }
        if let Some(area) = self.textareas.get("session-bindings") {
            self.binding_draft = area.read(cx).value().to_string();
        }
        if self.errors[2].is_some() || self.session.trim().is_empty() {
            return;
        }
        let ids = parse_lines(&self.binding_draft);
        let result = if self.memory_kind == MemoryKind::Memory {
            prompt_data::set_session_memories(&self.root, self.session.trim(), &ids)
        } else {
            prompt_data::set_session_guardrails(&self.root, self.session.trim(), &ids)
        };
        self.report(Page::Memories, result, "会话绑定已保存", cx);
    }
}

impl PromptTarget {
    fn candidate(&self, candidates: &[ResolvedPrompt]) -> Option<ResolvedPrompt> {
        let id = match self {
            Self::New(_) => return None,
            Self::Custom { id, .. } | Self::Builtin { id, .. } => id,
        };
        candidates
            .iter()
            .find(|candidate| &candidate.id == id)
            .cloned()
    }
}

fn new_id(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{prefix}-{:x}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn parse_lines(text: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| seen.insert((*line).to_string()))
        .map(str::to_string)
        .collect()
}

/// 列表摘要用正文首行：跳过空行与单独的 enter（自动发送标记，不是内容）。
fn prompt_preview(prompt: &str) -> String {
    prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.eq_ignore_ascii_case("enter"))
        .unwrap_or_default()
        .to_string()
}

pub fn welcome_prompts(
    state: &Map<String, Value>,
    scope: &str,
    cwd: Option<&str>,
) -> Vec<(String, String)> {
    let builtins = builtins();
    let satisfied = cwd.map(|cwd| {
        builtins
            .iter()
            .flat_map(|entry| entry.requires_project_files.iter())
            .filter(|path| std::path::Path::new(cwd).join(path).exists())
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    });
    prompt_data::prompt_candidates(state, scope, cwd, &builtins, satisfied.as_ref())
        .into_iter()
        .filter(|entry| entry.enabled && !entry.prompt.trim().is_empty())
        .map(|entry| (entry.label, entry.prompt))
        .collect()
}

fn builtins() -> Vec<BuiltinPrompt> {
    let common = vec![
        (
            "common-assist",
            "Ai",
            "通用助手",
            "请基于当前项目上下文协助我：先梳理现状与关键问题，再给出可直接执行的建议与下一步行动。",
            vec![],
        ),
        (
            "manual-qa-test",
            "CircleCheck",
            "真机测试",
            "请执行 ompDesktop 真机测试。先读取 docs/15-manual-qa.md，再运行 pnpm test:manual -- --json；核对 desktop-gpui/Cargo.toml 与实际运行版本，版本不一致时停止。只测试登记版本严格小于当前运行版本的条目；仅 X.Y.Z-test 包可测同核心版本 X.Y.Z 登记项，更高版本仍不可测。逐项按前置条件、步骤和预期结果实测，保存证据，再用 pnpm test:manual -- record 记录实际测试版本、结果、omp 版本、环境和证据；记录版本必须与运行版本完整一致，不能省略 -test 后缀。通过项归档，失败或阻塞项保留；核心回归项在后续版本复测。最后列出通过、失败、阻塞及版本限制未测的数量。",
            vec!["docs/manual-qa.json"],
        ),
    ];
    let groups = [
        (
            "dev",
            [
                (
                    "dev-review",
                    "View",
                    "代码审查",
                    "请审查当前工作区的最近改动（git diff），从正确性、安全性、性能与可维护性四个维度给出问题清单与修复建议。",
                ),
                (
                    "dev-bug",
                    "Warning",
                    "修复缺陷",
                    "我要修复一个缺陷。请先定位相关代码并分析根因，说明结论后给出最小改动的修复方案，并实施与验证。",
                ),
                (
                    "dev-tests",
                    "CircleCheck",
                    "补充测试",
                    "请为核心模块补充单元测试，覆盖主要路径与边界情况，并运行测试确保全部通过。",
                ),
                (
                    "dev-arch",
                    "Compass",
                    "解读项目",
                    "请梳理当前项目的整体架构：目录结构、技术栈、核心模块与数据流，输出一份简明的项目导读。",
                ),
            ],
        ),
        (
            "design",
            [
                (
                    "design-ui",
                    "Brush",
                    "界面方案",
                    "请根据当前项目需求设计一套界面方案：信息架构、布局示意、配色与字体建议，并给出可落地的组件清单。",
                ),
                (
                    "design-review",
                    "View",
                    "设计走查",
                    "请对当前界面做一次设计走查：视觉一致性、信息层级、间距与可访问性问题，按优先级输出改进建议。",
                ),
                (
                    "design-spec",
                    "DocumentChecked",
                    "设计规范",
                    "请为当前项目整理一份设计规范：色彩、字体、间距、圆角、阴影与组件状态定义，并标注使用场景。",
                ),
                (
                    "design-palette",
                    "Picture",
                    "配色方案",
                    "请为该项目生成一套配色方案（主色、辅色、中性色、语义色），说明使用场景并给出对比度检查结果。",
                ),
            ],
        ),
        (
            "daily",
            [
                (
                    "daily-report",
                    "Calendar",
                    "工作周报",
                    "请把我补充的本周要点整理成一份结构清晰的工作周报：进展、数据、问题与下周计划。",
                ),
                (
                    "daily-meeting",
                    "ChatDotRound",
                    "会议纪要",
                    "请把以下会议内容整理成纪要：结论、待办（负责人/截止时间）、风险与后续安排。",
                ),
                (
                    "daily-polish",
                    "EditPen",
                    "文案润色",
                    "请润色以下文字，使其更清晰、专业、简洁，保持原意并简要说明修改点。",
                ),
                (
                    "daily-summary",
                    "Document",
                    "文档总结",
                    "请阅读我提供的文档或文件，输出：一句话摘要、核心要点、值得注意的细节与建议行动。",
                ),
            ],
        ),
    ];
    let mut result = common
        .into_iter()
        .map(|(key, icon, label, prompt, requires)| BuiltinPrompt {
            key: key.into(),
            icon: icon.into(),
            label: label.into(),
            prompt: prompt.into(),
            requires_project_files: requires.into_iter().map(str::to_string).collect(),
        })
        .collect::<Vec<_>>();
    for (kind, entries) in groups {
        for (key, icon, label, prompt) in entries {
            result.push(BuiltinPrompt {
                key: key.into(),
                icon: icon.into(),
                label: label.into(),
                prompt: prompt.into(),
                requires_project_files: vec![],
            });
        }
        let _ = kind;
    }
    result
}

impl Render for PromptsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editors(window, cx);
        if let Some(export) = self.transfer_request.take() {
            if export {
                self.export_shared(window, cx);
            } else {
                self.import_shared(window, cx);
            }
        }
        if self.sync_request {
            self.sync_request = false;
            self.sync_webview(cx);
        }
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let tabs =
            my_gpui_kit::MyTabs::new("prompt-settings-tabs", ["提示词", "人格", "记忆与护栏"])
                .selected(self.page.index())
                .on_change({
                    let weak = weak.clone();
                    move |index, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.page = match index {
                                    1 => Page::Personas,
                                    2 => Page::Memories,
                                    _ => Page::Prompts,
                                };
                                panel.notice = None;
                                cx.notify();
                            });
                        }
                    }
                });
        let body = match self.page {
            Page::Prompts => self.render_prompts(cx),
            Page::Personas => self.render_personas(cx),
            Page::Memories => self.render_memories(cx),
        };
        div()
            .id("prompts-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(div().text_lg().child("提示词、人格与记忆"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("prompts-import-shared")
                            .label("导入共享数据")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, _| panel.request_import());
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("prompts-export-shared")
                            .label("导出共享数据")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, _| panel.request_export());
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("prompts-sync-webview")
                            .label("从 omp desktop 同步")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, _| panel.request_sync());
                                    }
                                }
                            }),
                    )
                    .when_some(self.last_sync.clone(), |row, label| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("上次同步：{label}")),
                        )
                    }),
            )
            .when_some(self.sync_error.clone(), |view, error| {
                view.child(
                    my_gpui_kit::MyAlert::new("prompts-sync-error", error)
                        .title("同步失败")
                        .tone(my_gpui_kit::MyTone::Danger),
                )
            })
            .child(tabs)
            .child(body)
            .when_some(self.notice.clone(), |view, notice| {
                view.child(
                    div()
                        .id("prompts-notice")
                        .test_support()
                        .text_sm()
                        .text_color(p.success)
                        .child(notice),
                )
            })
            .into_any_element()
    }
}

fn sync_time_label(dirs: &AppDirs) -> Option<String> {
    let status = omp_core::desktop_transfer::load_sync_status(dirs);
    let ms = status.get("lastSyncAt").and_then(Value::as_i64)?;
    let time = chrono::DateTime::from_timestamp_millis(ms)?;
    Some(
        time.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

impl PromptsPanel {
    pub fn request_import(&mut self) {
        self.transfer_request = Some(false);
    }

    pub fn request_export(&mut self) {
        self.transfer_request = Some(true);
    }

    pub fn request_sync(&mut self) {
        self.sync_request = true;
    }

    /// 设置项同步后置位，由设置页宿主读取并刷新内存中的已保存值。
    pub fn take_settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_changed)
    }

    pub fn sync_webview(&mut self, cx: &mut Context<Self>) {
        self.sync_error = None;
        let result = omp_core::desktop_transfer::sync_from_webview(&self.dirs);
        let settings = match crate::settings::store::sync_settings_from_webview(&self.dirs) {
            Ok(fields) => fields,
            Err(error) => {
                self.sync_error = Some(format!("设置项同步失败：{error}"));
                Vec::new()
            }
        };
        match result {
            Ok(report) => {
                let details = report.get("details").cloned().unwrap_or(Value::Null);
                let count = |key: &str| details.get(key).and_then(Value::as_u64).unwrap_or(0);
                let mut parts = Vec::new();
                for (key, label) in [
                    ("prompts", "提示词"),
                    ("personas", "人格"),
                    ("memories", "记忆"),
                    ("welcomeDrafts", "欢迎草稿"),
                    ("worktreeOwners", "worktree 归属"),
                ] {
                    let value = count(key);
                    if value > 0 {
                        parts.push(format!("{label} {value}"));
                    }
                }
                if !settings.is_empty() {
                    parts.push(format!("设置项 {}", settings.len()));
                }
                self.notice = Some(if parts.is_empty() {
                    "已从 omp desktop 同步：没有需要导入的新数据".into()
                } else {
                    format!("已从 omp desktop 同步：{}", parts.join("、"))
                });
                if !settings.is_empty() {
                    self.settings_changed = true;
                }
                self.errors = [None, None, None];
                self.reload(cx);
            }
            Err(error) => {
                self.notice = None;
                self.sync_error = Some(format!("从 omp desktop 同步失败：{error}"));
                cx.notify();
            }
        }
    }

    pub fn import_shared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirs = self.dirs.clone();
        let weak = cx.weak_entity();
        my_gpui_kit::ext::file_dialog::open_file(
            window,
            cx,
            my_gpui_kit::ext::OpenFileOptions::new()
                .extensions(["json"])
                .prompt("导入桌面共享数据"),
            move |path, _, cx| {
                let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) = path else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let result = std::fs::read(&path)
                    .map_err(|error| format!("读取导入文件失败：{error}"))
                    .and_then(|bytes| {
                        let payload: Value = serde_json::from_slice(&bytes)
                            .map_err(|error| format!("解析导入文件失败：{error}"))?;
                        omp_core::desktop_transfer::import(&dirs, &payload)
                    });
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| match result {
                        Ok(report) => {
                            panel.notice = Some(format!(
                                "已导入 {} 项共享数据",
                                report["imported"].as_array().map_or(0, Vec::len)
                            ));
                            panel.errors = [None, None, None];
                            panel.reload(cx);
                        }
                        Err(error) => {
                            panel.errors = [None, None, Some(format!("导入失败：{error}"))];
                            cx.notify();
                        }
                    });
                }
            },
        );
    }

    pub fn export_shared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirs = self.dirs.clone();
        let weak = cx.weak_entity();
        my_gpui_kit::ext::file_dialog::save_file(
            window,
            cx,
            my_gpui_kit::ext::SaveFileOptions::new()
                .suggested_name("ompdesktop-shared.json")
                .extensions(["json"])
                .prompt("导出桌面共享数据"),
            move |path, _, cx| {
                let my_gpui_kit::ext::FileDialogOutcome::Picked(path) = path else { return };
                let result = omp_core::desktop_transfer::export(&dirs).and_then(|payload| {
                    let bytes = serde_json::to_vec_pretty(&payload)
                        .map_err(|error| format!("序列化导出文件失败：{error}"))?;
                    omp_core::file_storage::atomic_write(&path, &bytes)
                });
                if let Some(panel) = weak.upgrade() {
                    let _ = panel.update(cx, |panel, panel_cx| {
                        match result {
                            Ok(()) => {
                                panel.notice = Some("共享数据已导出".into());
                                panel.errors = [None, None, None];
                            }
                            Err(error) => {
                                panel.errors = [None, None, Some(format!("导出失败：{error}"))];
                            }
                        }
                        panel_cx.notify();
                    });
                }
            },
        );
    }

    fn render_prompts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let candidates = self.prompt_candidates();
        let scope_options = self.scope_options();
        let scope_values = scope_options
            .iter()
            .map(|(value, _)| value.clone())
            .collect::<Vec<_>>();
        let selected_scope = self.scope.clone();
        let mut scope_select = my_gpui_kit::MySelect::new("prompt-scope");
        for (value, label) in &scope_options {
            scope_select = scope_select.option(value.clone(), label.clone());
        }
        let scope_select = scope_select
            .selected(Some(
                scope_options
                    .iter()
                    .position(|(value, _)| value == &selected_scope)
                    .unwrap_or(0),
            ))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some(panel) = weak.upgrade() {
                        let Some(scope) = scope_values.get(index).cloned() else {
                            return;
                        };
                        panel.update(cx, |panel, cx| {
                            panel.scope = scope.clone();
                            panel.business_type =
                                if !scope.is_empty()
                                    && scope != "global"
                                    && scope != "project"
                                {
                                    scope
                                } else {
                                    panel.business_type.clone()
                                };
                            panel.prompt_target = None;
                            panel.notice = None;
                            panel.sync_binding_draft();
                            cx.notify();
                        });
                    }
                }
            });
        let mut list = div().flex().flex_col().gap_2();
        for candidate in &candidates {
            let id = candidate.id.clone();
            let selected = self
                .prompt_target
                .as_ref()
                .is_some_and(|target| match target {
                    PromptTarget::Custom { id: target, .. }
                    | PromptTarget::Builtin { id: target, .. } => target == &id,
                    PromptTarget::New(_) => false,
                });
            let scope_badge = self.scope_label(&candidate.scope);
            let preview = prompt_preview(&candidate.prompt);
            let preview = if preview.is_empty() {
                "（空正文）".to_string()
            } else {
                preview
            };
            let mut actions = div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    my_gpui_kit::MyButton::new(format!("prompt-select-{id}"))
                        .label(format!(
                            "{} {} [{}]",
                            candidate.icon,
                            candidate.label,
                            if candidate.enabled {
                                "启用"
                            } else {
                                "停用"
                            }
                        ))
                        .when(selected, |button| button.primary())
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                let target = weak.upgrade().and_then(|panel| {
                                    let panel = panel.read(cx);
                                    panel
                                        .prompt_candidates()
                                        .into_iter()
                                        .find(|item| item.id == id)
                                        .map(|item| {
                                            if item.key.is_some() {
                                                PromptTarget::Builtin {
                                                    id: item.id,
                                                    scope: item.scope,
                                                }
                                            } else {
                                                PromptTarget::Custom {
                                                    id: item.id,
                                                    scope: item.scope,
                                                }
                                            }
                                        })
                                });
                                if let (Some(panel), Some(target)) = (weak.upgrade(), target) {
                                    panel.update(cx, |panel, cx| panel.select_prompt(target, cx));
                                }
                            }
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(scope_badge),
                )
                .when(candidate.key.is_some(), |this| {
                    this.child(div().text_xs().text_color(p.accent).child("内置"))
                })
                .child(
                    my_gpui_kit::MyButton::new(format!("prompt-toggle-{id}"))
                        .label(if candidate.enabled {
                            "停用"
                        } else {
                            "启用"
                        })
                        .on_click({
                            let weak = weak.clone();
                            let candidate = candidate.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.toggle_prompt(candidate.clone(), cx)
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("prompt-up-{id}"))
                        .label("上移")
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.move_prompt(id.clone(), false, cx)
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("prompt-down-{id}"))
                        .label("下移")
                        .on_click({
                            let weak = weak.clone();
                            let id = id.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.move_prompt(id.clone(), true, cx)
                                    });
                                }
                            }
                        }),
                );
            if candidate.key.is_none() {
                let remove_id = id.clone();
                actions = actions.child(
                    my_gpui_kit::MyButton::new(format!("prompt-remove-{id}"))
                        .label("删除")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.remove(Page::Prompts, remove_id.clone(), cx)
                                    });
                                }
                            }
                        }),
                );
            }
            let row = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .child(actions)
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .truncate()
                        .child(preview),
                );
            list = list.child(row);
        }
        let mut editor = div()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.0))
            .bg(p.bg_surface);
        match &self.prompt_target {
            Some(PromptTarget::Builtin { id: key, scope }) => {
                editor = editor.child(
                    div()
                        .text_sm()
                        .child(format!("内置覆盖：{key}（{}）正文留空恢复内置定义", self.scope_label(scope))),
                );
                if self.inputs.contains_key("prompt-icon") {
                    editor = editor.child(
                        my_gpui_kit::MyInput::new(&self.inputs["prompt-icon"])
                            .label("图标（内置图标不可覆盖）")
                            .disabled(true),
                    );
                }
            }
            Some(PromptTarget::Custom { id, scope }) => {
                editor = editor.child(
                    div()
                        .text_xs()
                        .child(format!("自建条目：{id}（{}）", self.scope_label(scope))),
                )
            }
            None => {
                editor = editor.child(div().text_sm().child("选择上方条目，或新增一条提示词。"))
            }
            Some(PromptTarget::New(scope)) => {
                editor = editor.child(
                    div()
                        .text_xs()
                        .child(format!("新增提示词（保存到：{}）", self.scope_label(scope))),
                );
            }
        }
        if self.prompt_target.is_some() {
            if let Some(input) = self.inputs.get("prompt-label") {
                editor = editor.child(my_gpui_kit::MyInput::new(input).label("名称"));
            }
            if let Some(area) = self.textareas.get("prompt-body") {
                editor = editor.child(my_gpui_kit::MyTextArea::new(area).rows(6).label("正文"));
            }
            let toggle_label = if self.prompt_draft.enabled {
                "停用此草稿"
            } else {
                "启用此草稿"
            };
            editor = editor.child(
                my_gpui_kit::MyToggle::new("prompt-draft-enabled")
                    .label(toggle_label)
                    .checked(self.prompt_draft.enabled)
                    .on_change({
                        let weak = weak.clone();
                        move |enabled, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, _| panel.prompt_draft.enabled = enabled);
                            }
                        }
                    }),
            );
            editor = editor.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("prompt-save")
                            .label("保存提示词")
                            .primary()
                            .disabled(self.errors[0].is_some())
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_prompt(cx));
                                    }
                                }
                            }),
                    )
                    .when_some(
                        self.prompt_target.as_ref().and_then(|target| match target {
                            PromptTarget::Custom { id, .. } => Some(id.clone()),
                            _ => None,
                        }),
                        |view, id| {
                            view.child(
                                my_gpui_kit::MyButton::new("prompt-delete")
                                    .label("删除")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.remove(Page::Prompts, id.clone(), cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                        },
                    ),
            );
        }
        div()
            .id("prompt-settings")
            .test_support()
            .flex_col()
            .gap_3()
            .child(scope_select)
            .child(div().text_xs().child(
                if self.scope == "project" && self.workspace.trim().is_empty() {
                    "尚未选择项目；项目作用域不可保存。"
                } else {
                    "默认展示全部提示词；内置条目可直接覆盖、启停与排序，自建条目按作用域保存。"
                },
            ))
            .child(div().text_xs().child(
                "人格来源 origin 由 core 保留；此页创建和维护本地 manual 人格，不提供市场功能。",
            ))
            .child(
                div().flex().gap_2().child(
                    my_gpui_kit::MyButton::new("prompt-add")
                        .label("新增提示词")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        let scope = panel.new_prompt_scope();
                                        panel.select_prompt(PromptTarget::New(scope), cx)
                                    });
                                }
                            }
                        }),
                ),
            )
            .child(list)
            .child(editor)
            .when_some(self.errors[0].clone(), |view, error| {
                view.child(
                    div()
                        .id("prompts-error")
                        .test_support()
                        .text_sm()
                        .text_color(p.danger)
                        .child(error),
                )
            })
            .into_any_element()
    }

    fn render_personas(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let values = self
            .personas
            .get("personas")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let active = self
            .personas
            .get("activeId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut list = div().flex().flex_col().gap_2();
        for value in values {
            let Ok(persona) = serde_json::from_value::<Persona>(value) else {
                continue;
            };
            let id = persona.id.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(
                        my_gpui_kit::MyButton::new(format!("persona-select-{id}"))
                            .label(format!(
                                "{}（{}）{}",
                                persona.name,
                                if persona.enabled { "启用" } else { "停用" },
                                if active == id { "默认" } else { "" }
                            ))
                            .when(self.persona_id == id, |button| button.primary())
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.select_persona(id.clone(), cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("persona-toggle-{id}"))
                            .label(if persona.enabled { "停用" } else { "启用" })
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.toggle_persona(id.clone(), !persona.enabled, cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("persona-default-{id}"))
                            .label("设无人值守默认")
                            .disabled(!persona.enabled || active == id)
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.set_default_persona(id.clone(), cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("persona-delete-{id}"))
                            .label("删除")
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.remove(Page::Personas, id.clone(), cx)
                                        });
                                    }
                                }
                            }),
                    ),
            );
        }
        let mut editor = div().flex_col().gap_2();
        if let Some(input) = self.inputs.get("persona-name") {
            editor = editor.child(my_gpui_kit::MyInput::new(input).label("名称"));
        }
        if let Some(input) = self.inputs.get("persona-summary") {
            editor = editor.child(my_gpui_kit::MyInput::new(input).label("简介"));
        }
        if let Some(area) = self.textareas.get("persona-body") {
            editor = editor.child(my_gpui_kit::MyTextArea::new(area).rows(8).label("人格正文"));
        }
        editor = editor.child(
            my_gpui_kit::MyToggle::new("persona-enabled")
                .label("启用")
                .checked(self.persona_draft.enabled)
                .on_change({
                    let weak = weak.clone();
                    move |enabled, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, _| panel.persona_draft.enabled = enabled);
                        }
                    }
                }),
        );
        if let Some(input) = self.inputs.get("session-id") {
            editor =
                editor.child(my_gpui_kit::MyInput::new(input).label("会话 ID（绑定当前编辑人格）"));
        }
        editor = editor.child(
            div()
                .flex()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("persona-save")
                        .label("保存人格")
                        .primary()
                        .disabled(self.errors[1].is_some())
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save_persona(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("persona-bind")
                        .label("绑定当前会话")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.bind_persona(cx));
                                }
                            }
                        }),
                ),
        );
        div()
            .id("persona-settings")
            .test_support()
            .flex_col()
            .gap_3()
            .child(
                div().flex().gap_2().child(
                    my_gpui_kit::MyButton::new("persona-add")
                        .label("新增人格")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.persona_id.clear();
                                        panel.select_persona(String::new(), cx);
                                    });
                                }
                            }
                        }),
                ),
            )
            .child(list)
            .child(editor)
            .when_some(self.errors[1].clone(), |view, error| {
                view.child(
                    div()
                        .id("personas-error")
                        .test_support()
                        .text_sm()
                        .text_color(p.danger)
                        .child(error),
                )
            })
            .into_any_element()
    }

    fn render_memories(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let kind = self.memory_kind;
        let tabs = my_gpui_kit::MyTabs::new("memory-tabs", ["项目记忆", "路径护栏"])
            .selected(if kind == MemoryKind::Memory { 0 } else { 1 })
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.memory_kind = if index == 1 {
                                MemoryKind::Guardrail
                            } else {
                                MemoryKind::Memory
                            };
                            panel.memory_id.clear();
                            panel.memory_draft = MemoryDraft::default();
                            panel.select_memory(String::new(), cx);
                        });
                    }
                }
            });
        let values = self.memory_values();
        let mut list = div().flex().flex_col().gap_2();
        for value in values {
            let id = value["id"].as_str().unwrap_or_default().to_string();
            let name = value["name"].as_str().unwrap_or_default();
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new(format!("memory-select-{id}"))
                            .label(name)
                            .when(self.memory_id == id, |button| button.primary())
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.select_memory(id.clone(), cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("memory-delete-{id}"))
                            .label("删除")
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.remove(Page::Memories, id.clone(), cx)
                                        });
                                    }
                                }
                            }),
                    ),
            );
        }
        let mut editor = div().flex_col().gap_2();
        if let Some(input) = self.inputs.get("memory-name") {
            editor = editor.child(my_gpui_kit::MyInput::new(input).label("名称"));
        }
        if let Some(area) = self.textareas.get("memory-body") {
            editor = editor.child(my_gpui_kit::MyTextArea::new(area).rows(8).label("记忆正文"));
        }
        if let Some(area) = self.textareas.get("memory-allow") {
            editor = editor.child(
                my_gpui_kit::MyTextArea::new(area)
                    .rows(5)
                    .label("护栏 allow 路径（每行一个）"),
            );
        }
        if let Some(input) = self.inputs.get("session-id") {
            editor =
                editor.child(my_gpui_kit::MyInput::new(input).label("会话 ID（可使用 @pending）"));
        }
        if let Some(area) = self.textareas.get("session-bindings") {
            editor = editor.child(my_gpui_kit::MyTextArea::new(area).rows(4).label(
                if kind == MemoryKind::Memory {
                    "绑定的记忆 ID（每行一个）"
                } else {
                    "绑定的护栏 ID（每行一个）"
                },
            ));
        }
        let has_project = !self.workspace.trim().is_empty();
        editor = editor.child(
            div()
                .flex()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("memory-save")
                        .label("保存项目条目")
                        .primary()
                        .disabled(!has_project || self.errors[2].is_some())
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save_memory(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("memory-binding-save")
                        .label("保存会话绑定")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save_binding(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("memory-session-refresh")
                        .label("读取会话绑定")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.sync_binding_draft();
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                ),
        );
        div().id("memory-settings").test_support().flex_col().gap_3()
            .child(tabs)
            .child(div().text_xs().child(format!("项目工作区：{}", if has_project { &self.workspace } else { "未选择" })))
            .child(div().text_xs().child("@pending 是欢迎页预选绑定：创建临时会话时由 core 消费并迁移；此处可直接编辑。记忆只对新会话注入，护栏 allow 是额外放行路径，不会扩大默认项目边界。"))
            .child(div().flex().gap_2().child(my_gpui_kit::MyButton::new("memory-add").label("新增条目").disabled(!has_project).on_click({
                let weak = weak.clone();
                move |_, cx| { if let Some(panel) = weak.upgrade() { panel.update(cx, |panel, cx| panel.select_memory(String::new(), cx)); } }
            })))
            .child(list).child(editor)
            .when_some(self.errors[2].clone(), |view, error| view.child(div().id("memories-error").test_support().text_sm().text_color(p.danger).child(error)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;

    #[test]
    fn builtin_definitions_cover_global_and_each_business_type() {
        let builtins = builtins();
        let state = Map::new();
        assert!(
            prompt_data::prompt_candidates(&state, "global", None, &builtins, None)
                .iter()
                .any(|item| item.id == "common-assist")
        );
        assert!(
            prompt_data::prompt_candidates(&state, "global", None, &builtins, None)
                .iter()
                .any(|item| item.id == "manual-qa-test")
        );
        for scope in ["dev", "design", "daily"] {
            assert_eq!(
                prompt_data::prompt_candidates(&state, scope, None, &builtins, None)
                    .iter()
                    .filter(|item| item.key.is_some() && item.id.starts_with(&format!("{scope}-")))
                    .count(),
                4
            );
        }
    }

    #[my_gpui_kit::test]
    fn binding_save_reads_current_editor_values_without_change_event(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "prompt-binding-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        cx.update(|app| my_gpui_kit::init(app));
        let panel = cx.new(|_| PromptsPanel::new(&dirs));
        panel.update(cx, |panel, _| panel.page = Page::Memories);
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(800.0), my_gpui_kit::px(600.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let (input, area) = panel.update(cx, |panel, _| {
                (
                    panel.inputs.get("session-id").cloned().unwrap(),
                    panel.textareas.get("session-bindings").cloned().unwrap(),
                )
            });
            input.update(cx, |input, cx| input.set_value("@pending", window, cx));
            area.update(cx, |area, cx| area.set_value("memory-1", window, cx));
            panel.update(cx, |panel, cx| panel.save_binding(cx));
            panel.update(cx, |panel, _| {
                assert_eq!(panel.session, "@pending");
                assert_eq!(panel.binding_draft, "memory-1");
            });
        })
        .unwrap();
        let root = dirs.data_dir().join("ompdesktop");
        let state = prompt_data::load_memories(&root).unwrap();
        assert_eq!(
            state["bySession"]["@pending"]["memories"],
            serde_json::json!(["memory-1"])
        );
    }

    #[test]
    fn welcome_prompts_resolve_project_and_type_and_skip_unmet_file_requirements() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        prompt_data::upsert_prompt(
            root,
            "project:F:/demo",
            prompt_data::PromptEntry {
                id: "project-only".into(),
                label: "项目提示".into(),
                prompt: "项目正文".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        let state = prompt_data::load_prompts(root).unwrap();
        let project = welcome_prompts(&state, "dev", Some("F:/demo"));
        assert!(project
            .iter()
            .any(|(label, text)| label == "项目提示" && text == "项目正文"));
        assert!(project.iter().any(|(label, _)| label == "通用助手"));
        assert!(project.iter().any(|(label, _)| label == "代码审查"));
        assert!(!project.iter().any(|(label, _)| label == "真机测试"));

        let global = welcome_prompts(&state, "global", None);
        assert!(global.iter().any(|(label, _)| label == "通用助手"));
        assert!(global.iter().any(|(label, _)| label == "真机测试"));
        assert!(!global.iter().any(|(label, _)| label == "项目提示"));
        assert!(!global.iter().any(|(label, _)| label == "代码审查"));
    }

    #[test]
    fn welcome_prompts_include_every_enabled_prompt_beyond_six() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for index in 0..8 {
            prompt_data::upsert_prompt(
                root,
                "dev",
                prompt_data::PromptEntry {
                    id: format!("custom-{index}"),
                    label: format!("自定义{index}"),
                    prompt: format!("正文{index}"),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let state = prompt_data::load_prompts(root).unwrap();
        let prompts = welcome_prompts(&state, "dev", None);
        for index in 0..8 {
            assert!(
                prompts
                    .iter()
                    .any(|(label, _)| label == &format!("自定义{index}")),
                "第 {index} 条自定义提示词被截断"
            );
        }
    }

    #[test]
    fn draft_fields_are_independent_and_allow_lines_are_cleaned() {
        let mut panel = PromptsPanel::new(&AppDirs::new("test", ".", ".", ".", None));
        panel.edit_field("prompt-label", "保留我".into());
        panel.page = Page::Personas;
        panel.edit_field("persona-name", "另一个人格".into());
        assert_eq!(panel.prompt_draft.label, "保留我");
        assert_eq!(panel.persona_draft.name, "另一个人格");
        panel.page = Page::Memories;
        panel.edit_field("session-id", "@pending".into());
        panel.edit_field("session-bindings", "memory-1".into());
        assert_eq!(panel.session, "@pending");
        assert_eq!(panel.binding_draft, "memory-1");
        assert_eq!(parse_lines(" a \n\n a\r\nb"), vec!["a", "b"]);
    }
}

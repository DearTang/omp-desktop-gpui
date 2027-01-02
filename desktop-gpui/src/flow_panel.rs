//! 流程库面板：统一入口（技能 / 命令 / 工作流 / 定时任务），含搜索、5 档分段、
//! 卡片、运行并回填，以及工作流 DAG 编辑器（图形/JSON 双模式、依赖连线、属性面板、
//! 结构化诊断、动态工作流脚本编译与运行）。

use std::collections::{HashMap, HashSet};

use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::{InputEvent, InputState, TextareaState};
use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::services::copy_text;
use my_gpui_kit::{
    div, px, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, MyBadge, MyButton,
    MyCheckbox, MyDialog, MyInput, MySegmented, MySelect, MyTextArea, MyTone,
};
use omp_core::flow_library::{
    self, FlowEntry, FlowKind, FlowScope, WorkflowFile, STEP_KINDS,
};
use omp_core::host::AppDirs;
use omp_core::workflow_dag::{
    self, WorkflowAnalysis, ARTIFACT_TYPES, NODE_HEIGHT, NODE_WIDTH,
};
use serde_json::Value;

use crate::workbench::Workbench;

pub const FILTER_SEGMENTS: [&str; 5] = ["全部", "技能", "命令", "工作流", "定时任务"];

pub fn flow_kind_label(kind: FlowKind) -> &'static str {
    match kind {
        FlowKind::Skill => "技能",
        FlowKind::Command => "命令",
        FlowKind::Workflow => "工作流",
        FlowKind::Schedule => "定时任务",
    }
}

pub fn flow_scope_label(scope: &str) -> &'static str {
    match scope {
        "project" => "项目",
        _ => "用户",
    }
}

/// 5 档分段索引 → 类型过滤；0 为全部。
pub fn filter_kind_index(filter: usize) -> Option<FlowKind> {
    match filter {
        1 => Some(FlowKind::Skill),
        2 => Some(FlowKind::Command),
        3 => Some(FlowKind::Workflow),
        4 => Some(FlowKind::Schedule),
        _ => None,
    }
}

/// 流程命中评分；查询为空返回 0，未命中返回 None。标题/名称/标签权重高于描述。
pub fn flow_match_score(
    query: &str,
    title: &str,
    name: &str,
    description: &str,
    tags: &[String],
    kind_label: &str,
) -> Option<i32> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let title = title.to_lowercase();
    let name = name.to_lowercase();
    let description = description.to_lowercase();
    let kind_label = kind_label.to_lowercase();
    let tags_lower: Vec<String> = tags.iter().map(|tag| tag.to_lowercase()).collect();
    let mut score = 0;
    for token in query.split_whitespace() {
        let mut token_score = 0;
        if title.contains(token) {
            token_score += 3;
            if title.starts_with(token) {
                token_score += 2;
            }
        }
        if name.contains(token) {
            token_score += 3;
        }
        if tags_lower.iter().any(|tag| tag.contains(token)) {
            token_score += 2;
        }
        if kind_label.contains(token) {
            token_score += 2;
        }
        if description.contains(token) {
            token_score += 1;
        }
        if token_score == 0 {
            return None;
        }
        score += token_score;
    }
    Some(score)
}

/// 运行并回填到输入框的文本：技能 `/skill:name `、命令 `/name `。
pub fn flow_run_text(entry: &FlowEntry) -> Option<String> {
    match entry.kind {
        FlowKind::Skill => Some(format!("/skill:{} ", entry.name)),
        FlowKind::Command => Some(format!("/{} ", entry.name)),
        _ => None,
    }
}

/// 统一后的流程库卡片（技能/命令/定时任务来自 flow-library；工作流来自文件扫描）。
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryCard {
    pub key: String,
    pub kind: FlowKind,
    pub name: String,
    pub title: String,
    pub description: String,
    pub scope: String,
    pub tags: Vec<String>,
    pub source: String,
    pub path: String,
    pub detail: String,
    pub missing: bool,
    pub disabled: bool,
    pub error: Option<String>,
    pub last_used_at: i64,
    pub updated_at: i64,
    pub max_parallelism: usize,
    pub topology: String,
}

pub fn library_cards(
    entries: &[FlowEntry],
    files: &[WorkflowFile],
    filter: usize,
    query: &str,
) -> Vec<LibraryCard> {
    let wanted = filter_kind_index(filter);
    let mut cards: Vec<(i32, LibraryCard)> = Vec::new();
    for entry in entries.iter().filter(|entry| !entry.hidden) {
        // 工作流以磁盘文件为唯一真相源，跳过 store 里的旧工作流条目避免重复。
        if matches!(entry.kind, FlowKind::Workflow) {
            continue;
        }
        if wanted.is_some_and(|kind| kind != entry.kind) {
            continue;
        }
        let title = if entry.title.trim().is_empty() {
            entry.name.clone()
        } else {
            entry.title.clone()
        };
        let Some(score) = flow_match_score(
            query,
            &title,
            &entry.name,
            &entry.description,
            &entry.tags,
            flow_kind_label(entry.kind),
        ) else {
            continue;
        };
        let detail = match entry.kind {
            FlowKind::Skill => format!("/skill:{}", entry.name),
            FlowKind::Command => format!("/{}", entry.name),
            FlowKind::Schedule => format!("定时任务：{}", entry.name),
            FlowKind::Workflow => "工作流定义".into(),
        };
        cards.push((
            score,
            LibraryCard {
                key: entry.id.clone(),
                kind: entry.kind,
                name: entry.name.clone(),
                title,
                description: entry.description.clone(),
                scope: match entry.scope {
                    FlowScope::Project => "project",
                    FlowScope::User => "user",
                }
                .into(),
                tags: entry.tags.clone(),
                source: entry.source.clone(),
                path: entry.path.clone(),
                detail,
                missing: entry.missing,
                disabled: entry.disabled,
                error: None,
                last_used_at: entry.last_used_at,
                updated_at: entry.updated_at,
                max_parallelism: 0,
                topology: String::new(),
            },
        ));
    }
    for file in files {
        if wanted.is_some_and(|kind| kind != FlowKind::Workflow) {
            continue;
        }
        let title = file
            .definition
            .as_ref()
            .and_then(|value| value.get("title"))
            .and_then(|value| value.as_str())
            .filter(|title| !title.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| file.name.clone());
        let description = file
            .definition
            .as_ref()
            .and_then(|value| value.get("description"))
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_owned();
        let tags: Vec<String> = file
            .definition
            .as_ref()
            .and_then(|value| value.get("tags"))
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let Some(score) = flow_match_score(
            query,
            &title,
            &file.name,
            &description,
            &tags,
            flow_kind_label(FlowKind::Workflow),
        ) else {
            continue;
        };
        let analysis = file
            .definition
            .as_ref()
            .map(workflow_dag::analyze_workflow_definition);
        cards.push((
            score,
            LibraryCard {
                key: format!("workflow:{}:{}", file.scope, file.name),
                kind: FlowKind::Workflow,
                name: file.name.clone(),
                title,
                description,
                scope: file.scope.clone(),
                tags,
                source: "file".into(),
                path: file.path.clone(),
                detail: file.summary.clone(),
                missing: false,
                disabled: false,
                error: file.error.clone(),
                last_used_at: 0,
                updated_at: 0,
                max_parallelism: analysis.as_ref().map(|item| item.max_parallelism).unwrap_or(0),
                topology: analysis
                    .as_ref()
                    .map(|item| item.topological_order.join(" → "))
                    .unwrap_or_default(),
            },
        ));
    }
    cards.sort_by(|(score_a, a), (score_b, b)| {
        a.missing
            .cmp(&b.missing)
            .then(score_b.cmp(score_a))
            .then(b.last_used_at.cmp(&a.last_used_at))
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.title.cmp(&b.title))
    });
    cards.into_iter().map(|(_, card)| card).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorMode {
    Graph,
    Json,
}

/// 画布拖拽连线载荷：从源节点右侧圆点拖到目标节点。
#[derive(Clone)]
struct WorkflowConnectDrag {
    source: String,
}

/// 拖拽连线时跟随指针的幽灵点。
pub struct WorkflowConnectGhost;

impl Render for WorkflowConnectGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .w(px(12.0))
            .h(px(12.0))
            .rounded(px(6.0))
            .bg(p.accent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InspectorField {
    Name,
    Prompt,
    Agent,
    Model,
    Thinking,
    Content,
    ArtifactName,
}

fn find_step<'a>(definition: &'a Value, step_id: &str) -> Option<&'a Value> {
    definition
        .get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| {
            steps
                .iter()
                .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        })
}

fn step_depends_on(step: Option<&Value>) -> Vec<String> {
    step.and_then(|step| step.get("dependsOn"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn json_integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|number| number.is_finite() && number.fract() == 0.0)
            .map(|number| number as i64)
    })
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn default_definition() -> Value {
    serde_json::json!({
        "schemaVersion": 1,
        "name": "",
        "description": "",
        "steps": [{
            "id": "research",
            "name": "Research",
            "kind": "agent",
            "prompt": "Research the requested topic and return a concise evidence-backed result.",
            "outputSchema": {
                "type": "object",
                "properties": {"summary": {"type": "string"}},
                "required": ["summary"],
                "additionalProperties": false
            }
        }]
    })
}

fn diagnostics_text(definition: &Value, analysis: &WorkflowAnalysis) -> (String, bool) {
    let empty = definition
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| steps.is_empty())
        .unwrap_or(true);
    if empty {
        return ("画布为空，点击上方按钮添加步骤。".into(), false);
    }
    if analysis.diagnostics.is_empty() {
        let mut text = "定义校验通过。".to_string();
        if analysis.max_parallelism > 0 {
            text.push_str(&format!("最大并行 {}。", analysis.max_parallelism));
        }
        if !analysis.topological_order.is_empty() {
            text.push_str(&format!("拓扑顺序：{}。", analysis.topological_order.join(" → ")));
        }
        (text, false)
    } else {
        (
            analysis
                .diagnostics
                .iter()
                .map(|item| item.message.clone())
                .collect::<Vec<_>>()
                .join("；"),
            true,
        )
    }
}

pub struct FlowPanel {
    workbench: Entity<Workbench>,
    files: Vec<WorkflowFile>,
    entries: Vec<FlowEntry>,
    loaded_cwd: Option<String>,
    query_input: Entity<InputState>,
    _query_subscription: Option<my_gpui_kit::Subscription>,
    kind_filter: usize,
    editor_open: bool,
    editing_scope: FlowScope,
    editing_original: Option<(FlowScope, String)>,
    name_input: Entity<InputState>,
    description_input: Entity<InputState>,
    definition_input: Entity<TextareaState>,
    definition: Option<Value>,
    editor_mode: EditorMode,
    selected_step: Option<String>,
    connect_from: Option<String>,
    step_id_input: Entity<InputState>,
    step_name_input: Entity<InputState>,
    step_prompt_input: Entity<TextareaState>,
    step_agent_input: Entity<InputState>,
    step_model_input: Entity<InputState>,
    step_thinking_input: Entity<InputState>,
    step_max_repairs_input: Entity<InputState>,
    step_schema_input: Entity<TextareaState>,
    step_content_input: Entity<TextareaState>,
    step_artifact_name_input: Entity<InputState>,
    schema_error: Option<String>,
    json_parse_error: Option<String>,
    compile_preview: Option<Result<workflow_dag::CompiledWorkflow, String>>,
    _editor_subscriptions: Vec<my_gpui_kit::Subscription>,
    error: Option<String>,
    pending_editor: Option<Option<WorkflowFile>>,
    pending_delete: Option<WorkflowFile>,
    pending_close_after_delete: bool,
    /// 模板列表：(名称, 标题, 定义)；新建时选中的模板定义。
    templates: Vec<(String, String, Value)>,
    pending_template: Option<Value>,
    /// 运行参数弹窗：待运行的流程索引。
    pending_run: Option<usize>,
    /// 生成草稿：说明输入、等待记录与错误。
    compose_input: Entity<InputState>,
    compose_instruction: String,
    _compose_subscription: Option<my_gpui_kit::Subscription>,
    compose_busy: bool,
    compose_known_ids: Vec<String>,
    compose_error: Option<String>,
    /// 侧问记录（订阅工作台 Frame 维护，用于生成草稿）。
    compose_records: Vec<crate::btw_dialog::BtwRecord>,
    _compose_events: Option<my_gpui_kit::Subscription>,
}

impl FlowPanel {
    pub fn new(workbench: Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query_input = window.use_keyed_state("flow-query-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let compose_input = window.use_keyed_state("flow-compose-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let compose_subscription = cx.subscribe(
            &compose_input,
            |this: &mut FlowPanel,
             input: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.compose_instruction = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let compose_events = cx.subscribe(
            &workbench,
            |this: &mut FlowPanel,
             _: Entity<Workbench>,
             event: &crate::workbench::UiEvent,
             cx: &mut Context<FlowPanel>| {
                if let crate::workbench::UiEvent::Frame { frame, .. } = event {
                    if crate::btw_dialog::merge_frame(&mut this.compose_records, frame) {
                        cx.notify();
                    }
                }
            },
        );
        let subscription = cx.subscribe(
            &query_input,
            |_: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let name_input = window.use_keyed_state("flow-name-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let description_input = window.use_keyed_state("flow-description-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let definition_input = window.use_keyed_state("flow-definition-input", cx, |window, cx| {
            TextareaState::new(window, cx)
        });
        let step_id_input = window.use_keyed_state("flow-step-id-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let step_name_input = window.use_keyed_state("flow-step-name-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let step_prompt_input = window.use_keyed_state("flow-step-prompt-input", cx, |window, cx| {
            TextareaState::new(window, cx)
        });
        let step_agent_input = window.use_keyed_state("flow-step-agent-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let step_model_input = window.use_keyed_state("flow-step-model-input", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let step_thinking_input =
            window.use_keyed_state("flow-step-thinking-input", cx, |window, cx| {
                InputState::new(window, cx)
            });
        let step_max_repairs_input =
            window.use_keyed_state("flow-step-repairs-input", cx, |window, cx| {
                InputState::new(window, cx)
            });
        let step_schema_input = window.use_keyed_state("flow-step-schema-input", cx, |window, cx| {
            TextareaState::new(window, cx)
        });
        let step_content_input =
            window.use_keyed_state("flow-step-content-input", cx, |window, cx| {
                TextareaState::new(window, cx)
            });
        let step_artifact_name_input =
            window.use_keyed_state("flow-step-artifact-input", cx, |window, cx| {
                InputState::new(window, cx)
            });

        let mut editor_subscriptions = Vec::new();
        editor_subscriptions.push(cx.subscribe(
            &name_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    let text = this.name_input.read(cx).value().to_string();
                    this.on_header_text_change("name", text, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &description_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    let text = this.description_input.read(cx).value().to_string();
                    this.on_header_text_change("description", text, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe_in(
            &definition_input,
            window,
            |this: &mut FlowPanel,
             _: &Entity<TextareaState>,
             event: &InputEvent,
             window: &mut Window,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) && this.editor_mode == EditorMode::Json {
                    this.on_json_editor_changed(window, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe_in(
            &step_id_input,
            window,
            |this: &mut FlowPanel,
             _: &Entity<InputState>,
             event: &InputEvent,
             window: &mut Window,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_id_changed(window, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_name_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Name, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_prompt_input,
            |this: &mut FlowPanel,
             _: Entity<TextareaState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Prompt, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_agent_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Agent, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_model_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Model, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_thinking_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Thinking, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_max_repairs_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_max_repairs_changed(cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_schema_input,
            |this: &mut FlowPanel,
             _: Entity<TextareaState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_schema_changed(cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_content_input,
            |this: &mut FlowPanel,
             _: Entity<TextareaState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::Content, cx);
                }
            },
        ));
        editor_subscriptions.push(cx.subscribe(
            &step_artifact_name_input,
            |this: &mut FlowPanel,
             _: Entity<InputState>,
             event: &InputEvent,
             cx: &mut Context<FlowPanel>| {
                if matches!(event, InputEvent::Change) {
                    this.on_step_text_changed(InspectorField::ArtifactName, cx);
                }
            },
        ));

        Self {
            workbench,
            files: Vec::new(),
            entries: Vec::new(),
            loaded_cwd: None,
            query_input,
            _query_subscription: Some(subscription),
            kind_filter: 0,
            editor_open: false,
            editing_scope: FlowScope::User,
            editing_original: None,
            name_input,
            description_input,
            definition_input,
            definition: None,
            editor_mode: EditorMode::Graph,
            selected_step: None,
            connect_from: None,
            step_id_input,
            step_name_input,
            step_prompt_input,
            step_agent_input,
            step_model_input,
            step_thinking_input,
            step_max_repairs_input,
            step_schema_input,
            step_content_input,
            step_artifact_name_input,
            schema_error: None,
            json_parse_error: None,
            compile_preview: None,
            _editor_subscriptions: editor_subscriptions,
            error: None,
            pending_editor: None,
            pending_delete: None,
            pending_close_after_delete: false,
            templates: Vec::new(),
            pending_template: None,
            pending_run: None,
            compose_input,
            compose_instruction: String::new(),
            _compose_subscription: Some(compose_subscription),
            compose_busy: false,
            compose_known_ids: Vec::new(),
            compose_error: None,
            compose_records: Vec::new(),
            _compose_events: Some(compose_events),
        }
    }

    fn dirs(&self, cx: &App) -> AppDirs {
        self.workbench.read(cx).dirs.clone()
    }

    fn cwd(&self, cx: &App) -> String {
        self.workbench
            .read(cx)
            .active_cwd
            .clone()
            .unwrap_or_default()
    }

    fn show_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error.clone());
        my_gpui_kit::services::toast_error(cx, error);
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let dirs = self.dirs(cx);
        let cwd = self.cwd(cx);
        self.loaded_cwd = Some(cwd.clone());
        match flow_library::list_workflows(&dirs, &cwd) {
            Ok(files) => {
                self.files = files;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        match crate::management::load_flows(&dirs) {
            Ok(state) => {
                self.entries = state.entries;
            }
            Err(error) => self.show_error(error, cx),
        }
        self.templates = flow_library::list_workflow_templates(&dirs, &cwd).unwrap_or_default();
        cx.notify();
    }

    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd(cx);
        if self.loaded_cwd.as_deref() != Some(cwd.as_str()) {
            self.refresh(cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, cx| {
            wb.flow_open = false;
            cx.notify();
        });
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.editor_open = false;
        self.editing_original = None;
        self.definition = None;
        self.selected_step = None;
        self.connect_from = None;
        self.schema_error = None;
        self.json_parse_error = None;
        self.compile_preview = None;
        self.error = None;
        cx.notify();
    }

    fn on_header_text_change(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        if let Some(definition) = self.definition.as_mut() {
            if let Some(object) = definition.as_object_mut() {
                object.insert(key.into(), Value::String(text));
            }
        }
        cx.notify();
    }

    fn on_json_editor_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.definition_input.read(cx).value().to_string();
        match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.is_object() => {
                let name = value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let description = value
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.definition = Some(value);
                self.json_parse_error = None;
                if self.name_input.read(cx).value().to_string() != name {
                    self.name_input
                        .update(cx, |input, cx| input.set_value(name, window, cx));
                }
                if self.description_input.read(cx).value().to_string() != description {
                    self.description_input.update(cx, |input, cx| {
                        input.set_value(description, window, cx)
                    });
                }
            }
            Ok(_) => {
                self.json_parse_error = Some("工作流定义必须是 JSON 对象".into());
            }
            Err(error) => {
                self.json_parse_error = Some(format!("解析流程 JSON 失败：{error}"));
            }
        }
        cx.notify();
    }

    fn on_step_id_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let raw = self.step_id_input.read(cx).value().to_string();
        if flow_library::sanitize_step_id(&raw).is_empty() {
            return;
        }
        match workflow_dag::rename_step(&definition, &old_id, &raw) {
            Ok((next, new_id)) => {
                self.definition = Some(next);
                self.selected_step = Some(new_id);
                self.error = None;
                self.sync_inspector_inputs(window, cx);
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn on_step_text_changed(&mut self, field: InspectorField, cx: &mut Context<Self>) {
        let Some(step_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let (key, text) = match field {
            InspectorField::Name => ("name", self.step_name_input.read(cx).value().to_string()),
            InspectorField::Prompt => (
                "prompt",
                self.step_prompt_input.read(cx).value().to_string(),
            ),
            InspectorField::Agent => ("agent", self.step_agent_input.read(cx).value().to_string()),
            InspectorField::Model => ("model", self.step_model_input.read(cx).value().to_string()),
            InspectorField::Thinking => (
                "thinking",
                self.step_thinking_input.read(cx).value().to_string(),
            ),
            InspectorField::Content => (
                "content",
                self.step_content_input.read(cx).value().to_string(),
            ),
            InspectorField::ArtifactName => (
                "artifactName",
                self.step_artifact_name_input.read(cx).value().to_string(),
            ),
        };
        match workflow_dag::set_step_string(&definition, &step_id, key, &text) {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn on_step_max_repairs_changed(&mut self, cx: &mut Context<Self>) {
        let Some(step_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let raw = self.step_max_repairs_input.read(cx).value().to_string();
        match workflow_dag::set_step_max_repairs(&definition, &step_id, &raw) {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn on_step_schema_changed(&mut self, cx: &mut Context<Self>) {
        let Some(step_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let raw = self.step_schema_input.read(cx).value().to_string();
        match workflow_dag::set_step_output_schema(&definition, &step_id, &raw) {
            Ok(next) => {
                self.definition = Some(next);
                self.schema_error = None;
                self.error = None;
                cx.notify();
            }
            Err(_) => {
                self.schema_error = Some("JSON 无效，修正后自动写入".into());
                cx.notify();
            }
        }
    }

    fn sync_inspector_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = self
            .selected_step
            .clone()
            .and_then(|id| self.definition.as_ref().and_then(|definition| find_step(definition, &id)))
            .cloned();
        let text = |key: &str| {
            step.as_ref()
                .and_then(|step| step.get(key))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let id = self.selected_step.clone().unwrap_or_default();
        let schema = step
            .as_ref()
            .and_then(|step| step.get("outputSchema"))
            .filter(|value| !value.is_null())
            .map(|value| serde_json::to_string_pretty(value).unwrap_or_default())
            .unwrap_or_default();
        let repairs = step
            .as_ref()
            .and_then(|step| step.get("maxRepairs"))
            .and_then(json_integer)
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.step_id_input
            .update(cx, |input, cx| input.set_value(id, window, cx));
        self.step_name_input
            .update(cx, |input, cx| input.set_value(text("name"), window, cx));
        self.step_prompt_input
            .update(cx, |input, cx| input.set_value(text("prompt"), window, cx));
        self.step_agent_input
            .update(cx, |input, cx| input.set_value(text("agent"), window, cx));
        self.step_model_input
            .update(cx, |input, cx| input.set_value(text("model"), window, cx));
        self.step_thinking_input
            .update(cx, |input, cx| input.set_value(text("thinking"), window, cx));
        self.step_max_repairs_input
            .update(cx, |input, cx| input.set_value(repairs, window, cx));
        self.step_schema_input
            .update(cx, |input, cx| input.set_value(schema, window, cx));
        self.step_content_input
            .update(cx, |input, cx| input.set_value(text("content"), window, cx));
        self.step_artifact_name_input
            .update(cx, |input, cx| input.set_value(text("artifactName"), window, cx));
        self.schema_error = None;
    }

    fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self.pending_editor.take() else {
            return;
        };
        let (name, definition, scope) = match choice.as_ref() {
            Some(file) => (
                file.name.clone(),
                file.definition
                    .clone()
                    .unwrap_or_else(|| serde_json::json!({ "name": file.name, "steps": [] })),
                if file.scope == "project" {
                    FlowScope::Project
                } else {
                    FlowScope::User
                },
            ),
            None => (
                String::new(),
                self.pending_template.take().unwrap_or_else(default_definition),
                FlowScope::User,
            ),
        };
        self.editing_scope = scope;
        self.editing_original = choice
            .as_ref()
            .map(|file| (scope, file.name.clone()));
        self.error = None;
        self.editor_open = true;
        self.editor_mode = EditorMode::Graph;
        self.selected_step = workflow_dag::step_ids(&definition).into_iter().next();
        self.connect_from = None;
        self.schema_error = None;
        self.json_parse_error = None;
        self.compile_preview = None;
        self.definition = Some(definition.clone());
        let description = definition
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pretty = serde_json::to_string_pretty(&definition).unwrap_or_default();
        self.name_input
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.description_input
            .update(cx, |input, cx| input.set_value(description, window, cx));
        self.definition_input
            .update(cx, |input, cx| input.set_value(pretty, window, cx));
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn switch_editor_mode(&mut self, mode: EditorMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == self.editor_mode {
            return;
        }
        match mode {
            EditorMode::Json => {
                if let Some(definition) = &self.definition {
                    let text = serde_json::to_string_pretty(definition).unwrap_or_default();
                    self.definition_input
                        .update(cx, |input, cx| input.set_value(text, window, cx));
                }
                self.editor_mode = EditorMode::Json;
                self.json_parse_error = None;
                self.error = None;
            }
            EditorMode::Graph => {
                let text = self.definition_input.read(cx).value().to_string();
                match serde_json::from_str::<Value>(&text) {
                    Ok(value) if value.is_object() => {
                        self.definition = Some(value.clone());
                        self.editor_mode = EditorMode::Graph;
                        self.json_parse_error = None;
                        self.error = None;
                        let name = value
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let description = value
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.name_input
                            .update(cx, |input, cx| input.set_value(name, window, cx));
                        self.description_input
                            .update(cx, |input, cx| input.set_value(description, window, cx));
                        let ids = workflow_dag::step_ids(&value);
                        if let Some(selected) = &self.selected_step {
                            if !ids.iter().any(|id| id == selected) {
                                self.selected_step = ids.first().cloned();
                            }
                        } else {
                            self.selected_step = ids.first().cloned();
                        }
                        self.sync_inspector_inputs(window, cx);
                    }
                    Ok(_) => {
                        self.error = Some("工作流定义必须是 JSON 对象".into());
                    }
                    Err(error) => {
                        self.error = Some(format!("解析流程 JSON 失败：{error}"));
                    }
                }
            }
        }
        cx.notify();
    }

    fn current_definition(&mut self, cx: &mut Context<Self>) -> Option<Value> {
        if self.editor_mode == EditorMode::Json {
            let text = self.definition_input.read(cx).value().to_string();
            match serde_json::from_str::<Value>(&text) {
                Ok(value) if value.is_object() => {
                    self.definition = Some(value.clone());
                    self.json_parse_error = None;
                    Some(value)
                }
                Ok(_) => {
                    self.show_error("工作流定义必须是 JSON 对象".into(), cx);
                    None
                }
                Err(error) => {
                    self.show_error(format!("解析流程 JSON 失败：{error}"), cx);
                    None
                }
            }
        } else {
            match self.definition.clone() {
                Some(value) => Some(value),
                None => {
                    self.show_error("工作流定义尚未加载".into(), cx);
                    None
                }
            }
        }
    }

    fn validate_draft(&mut self, cx: &mut Context<Self>) {
        let Some(value) = self.current_definition(cx) else {
            return;
        };
        let analysis = workflow_dag::analyze_workflow_definition(&value);
        if analysis.valid {
            self.error = None;
            my_gpui_kit::services::toast_success(cx, "流程定义校验通过");
        } else {
            let detail = analysis
                .diagnostics
                .iter()
                .map(|item| item.message.clone())
                .collect::<Vec<_>>()
                .join("；");
            self.show_error(format!("工作流定义不合法：{detail}"), cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(mut value) = self.current_definition(cx) else {
            return;
        };
        let raw_name = self.name_input.read(cx).value().to_string();
        let name = match flow_library::sanitize_workflow_name(&raw_name) {
            Ok(name) => name,
            Err(error) => return self.show_error(error, cx),
        };
        let description = self.description_input.read(cx).value().to_string();
        if let Some(object) = value.as_object_mut() {
            object.insert("description".into(), Value::String(description));
            object.insert("name".into(), Value::String(name.clone()));
            object.entry("schemaVersion").or_insert(serde_json::json!(1));
        }
        let analysis = workflow_dag::analyze_workflow_definition(&value);
        if !analysis.valid {
            let detail = analysis
                .diagnostics
                .iter()
                .map(|item| item.message.clone())
                .collect::<Vec<_>>()
                .join("；");
            return self.show_error(format!("工作流定义不合法：{detail}"), cx);
        }
        let dirs = self.dirs(cx);
        let cwd = self.cwd(cx);
        let scope = match self.editing_scope {
            FlowScope::Project => "project",
            FlowScope::User => "user",
        };
        match crate::control::execute_data(
            &dirs,
            "flows.save",
            &serde_json::json!({
                "name": name,
                "scope": scope,
                "cwd": cwd,
                "definition": value,
            }),
            &cwd,
        ) {
            Ok(_) => {
                if let Some((old_scope, old_name)) = self.editing_original.clone() {
                    if old_scope != self.editing_scope || old_name != name {
                        // 改名/换 scope 后清理旧文件（进入回收站）；失败不阻塞新文件保存。
                        let scope = match old_scope {
                            FlowScope::Project => "project",
                            FlowScope::User => "user",
                        };
                        let _ = crate::control::execute_data(
                            &dirs,
                            "flows.delete",
                            &serde_json::json!({ "name": old_name, "scope": scope, "cwd": cwd }),
                            &cwd,
                        );
                    }
                }
                self.close_editor(cx);
                self.refresh(cx);
                my_gpui_kit::services::toast_success(cx, "流程已保存");
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn delete(&mut self, file: &WorkflowFile, cx: &mut Context<Self>) {
        let dirs = self.dirs(cx);
        let cwd = self.cwd(cx);
        // 损坏的 JSON 或非规范文件名无法经控制接口解析/定位：回退按路径直接删除，
        // 否则这类文件在界面上永远删不掉。
        let can_use_control = file.error.is_none()
            && flow_library::sanitize_workflow_name(&file.name)
                .is_ok_and(|name| name == file.name);
        let result: Result<(), String> = if can_use_control {
            crate::control::execute_data(
                &dirs,
                "flows.delete",
                &serde_json::json!({ "name": file.name, "scope": file.scope, "cwd": cwd }),
                &cwd,
            )
            .map(|_| ())
        } else {
            // control-gate-ignore: 损坏 JSON / 非规范文件名无法经能力目录定位，只能按路径删除。
            flow_library::delete_workflow_file(std::path::Path::new(&file.path))
        };
        match result {
            Ok(()) => {
                self.error = None;
                self.refresh(cx);
                my_gpui_kit::services::toast_success(cx, "流程已删除");
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.pending_delete.take() else {
            return;
        };
        self.delete(&file, cx);
        if self.pending_close_after_delete {
            self.pending_close_after_delete = false;
            self.close(cx);
        }
    }

    fn export(&mut self, file: &WorkflowFile, cx: &mut Context<Self>) {
        let dest = self
            .dirs(cx)
            .data_dir()
            .join("exports")
            .join(format!("{}.json", file.name));
        match flow_library::export_workflow(std::path::Path::new(&file.path), &dest) {
            Ok(path) => my_gpui_kit::services::toast_success(cx, format!("已导出到 {}", path.display())),
            Err(error) => self.show_error(error, cx),
        }
    }

    /// 运行并回填：只把命令文本写入当前会话/欢迎页输入框，不自动发送。
    fn run_and_fill(&mut self, card: &LibraryCard, cx: &mut Context<Self>) {
        if card.missing {
            return self.show_error(format!("流程文件缺失：{}", card.name), cx);
        }
        if card.disabled {
            return self.show_error(format!("流程已禁用：{}", card.name), cx);
        }
        let text = match card.kind {
            FlowKind::Skill => format!("/skill:{} ", card.name),
            FlowKind::Command => format!("/{} ", card.name),
            _ => return self.show_error("该类型不支持回填到输入框".into(), cx),
        };
        self.workbench.update(cx, |wb, cx| {
            wb.set_draft(text.clone(), cx);
            wb.flow_open = false;
            cx.notify();
        });
        self.error = None;
        my_gpui_kit::services::toast_success(cx, "已回填到输入框");
    }

    /// 编译 DAG 为动态工作流脚本、写入 `.pi/workflows/pending/` 并在当前会话提交
    /// `/workflows exec <脚本> [参数]`。与 Tauri 版一致：没有活动会话时不启动。
    fn run_workflow(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index).cloned() else {
            return;
        };
        if let Some(error) = file.error.clone() {
            return self.show_error(error, cx);
        }
        let Some(definition) = file.definition.clone() else {
            return self.show_error("工作流定义缺失".into(), cx);
        };
        let analysis = workflow_dag::analyze_workflow_definition(&definition);
        if !analysis.valid {
            let detail = analysis
                .diagnostics
                .iter()
                .map(|item| item.message.clone())
                .collect::<Vec<_>>()
                .join("；");
            return self.show_error(format!("工作流定义不合法：{detail}"), cx);
        }
        let has_params = definition
            .get("parameters")
            .and_then(Value::as_object)
            .is_some_and(|map| !map.is_empty());
        if has_params {
            self.pending_run = Some(index);
            self.error = None;
            cx.notify();
            return;
        }
        self.start_run_with_inputs(index, None, cx);
    }

    fn start_run_with_inputs(
        &mut self,
        index: usize,
        inputs: Option<&std::collections::BTreeMap<String, String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.get(index).cloned() else {
            return;
        };
        if let Some(error) = file.error.clone() {
            return self.show_error(error, cx);
        }
        let Some(definition) = file.definition.clone() else {
            return self.show_error("工作流定义缺失".into(), cx);
        };
        let (has_session, cwd) = {
            let workbench = self.workbench.read(cx);
            (
                workbench.active_id.is_some(),
                workbench.active_cwd.clone().unwrap_or_default(),
            )
        };
        if !has_session {
            return self.show_error("请先打开一个会话，工作流需要在该会话里执行".into(), cx);
        }
        if cwd.trim().is_empty() {
            return self.show_error("当前没有可用项目目录".into(), cx);
        }
        let plan = match inputs {
            Some(inputs) => workflow_dag::plan_workflow_run_with_inputs(
                &definition,
                &file.name,
                &cwd,
                now_millis(),
                inputs,
            ),
            None => workflow_dag::plan_workflow_run(&definition, &file.name, &cwd, now_millis()),
        };
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => return self.show_error(error, cx),
        };
        if !plan.compiled.warnings.is_empty() {
            my_gpui_kit::services::toast_warning(cx, plan.compiled.warnings.join("\n"));
        }
        self.workbench.update(cx, |wb, cx| {
            wb.submit_text(&plan.command, cx);
            wb.flow_open = false;
            cx.notify();
        });
        self.error = None;
        my_gpui_kit::services::toast_success(cx, "工作流已启动");
    }

    fn confirm_run_params(
        &mut self,
        inputs: std::collections::BTreeMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.pending_run.take() else {
            return;
        };
        self.start_run_with_inputs(index, Some(&inputs), cx);
        cx.notify();
    }

    fn params_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<my_gpui_kit::AnyElement> {
        let index = self.pending_run?;
        let file = self.files.get(index)?.clone();
        let definition = file.definition.clone()?;
        let defaults = workflow_dag::default_parameter_inputs(&definition);
        let parameters = definition
            .get("parameters")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let names: Vec<String> = defaults.keys().cloned().collect();
        let mut rows: Vec<Entity<InputState>> = Vec::new();
        let mut body = div().flex().flex_col().gap_2().p_2();
        for name in &names {
            let default = defaults.get(name).cloned().unwrap_or_default();
            let description = parameters
                .get(name)
                .and_then(|parameter| parameter.get("description"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let input = window.use_keyed_state(
                format!("flow-param-{}-{name}", file.name),
                cx,
                |window, cx| InputState::new(window, cx).default_value(default),
            );
            rows.push(input.clone());
            body = body.child(MyInput::new(&input).label(if description.is_empty() {
                name.clone()
            } else {
                format!("{name}（{description}）")
            }));
        }
        let weak = cx.weak_entity();
        let cancel_weak = cx.weak_entity();
        let names_for_ok = names.clone();
        Some(
            MyDialog::new("flow-params-dialog", format!("运行参数 · {}", file.name))
                .open(true)
                .confirm_text("运行")
                .cancel_text("取消")
                .on_confirm(move |_, cx| {
                    if let Some(entity) = weak.upgrade() {
                        let values: Vec<String> = rows
                            .iter()
                            .map(|input| input.read(cx).value().to_string())
                            .collect();
                        let inputs: std::collections::BTreeMap<String, String> =
                            names_for_ok.iter().cloned().zip(values).collect();
                        entity.update(cx, |this, cx| this.confirm_run_params(inputs, cx));
                    }
                })
                .on_cancel(move |_, cx| {
                    if let Some(entity) = cancel_weak.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.pending_run = None;
                            cx.notify();
                        });
                    }
                })
                .child(body)
                .into_any_element(),
        )
    }

    /// 发起流程草稿生成：把会话摘要 + 用途说明作为侧问发给当前会话。
    fn start_compose(&mut self, cx: &mut Context<Self>) {
        if self.compose_busy {
            return;
        }
        let instruction = self.compose_instruction.trim().to_string();
        if instruction.is_empty() {
            return self.show_error("请填写流程用途说明".into(), cx);
        }
        let (task_id, digest, known_ids) = {
            let wb = self.workbench.read(cx);
            let Some(task_id) = wb.active_id.clone() else {
                return self.show_error("请先打开一个会话".into(), cx);
            };
            if wb.is_remote_active() {
                return self.show_error("远程会话不支持侧问生成草稿".into(), cx);
            }
            let messages: Vec<omp_core::flow_compose::ComposeMessage> = wb
                .transcripts
                .get(&task_id)
                .map(|transcript| {
                    transcript
                        .messages
                        .iter()
                        .map(|message| omp_core::flow_compose::ComposeMessage {
                            role: message.role.clone(),
                            text: message.text.clone(),
                            tools: Vec::new(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let digest = omp_core::flow_compose::build_session_digest(
                &messages,
                omp_core::flow_compose::DIGEST_LIMIT,
            );
            let known_ids: Vec<String> = self
                .compose_records
                .iter()
                .map(|record| record.id.clone())
                .collect();
            (task_id, digest, known_ids)
        };
        let prompt = omp_core::flow_compose::build_flow_compose_prompt(&digest, &instruction);
        self.compose_busy = true;
        self.compose_error = None;
        self.compose_known_ids = known_ids;
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "btw".into(),
                params: serde_json::json!({ "question": prompt }),
                tag: "flow-compose".into(),
            });
        cx.notify();
    }

    /// 轮询侧问记录：完成时解析草稿（workflow 预填编辑器，skill 提示去技能页）。
    fn poll_compose(&mut self, cx: &mut Context<Self>) {
        if !self.compose_busy {
            return;
        }
        let record = self
            .compose_records
            .iter()
            .rev()
            .find(|record| !self.compose_known_ids.contains(&record.id))
            .cloned();
        let Some(record) = record else {
            return;
        };
        let status = record.latest_status().to_string();
        match status.as_str() {
            "complete" => {
                let answer = record.latest_answer().to_string();
                self.compose_busy = false;
                match omp_core::flow_compose::parse_flow_compose_answer(&answer) {
                    Ok(draft) => {
                        if draft.kind == "workflow" {
                            if let Some(definition) = draft.definition.clone() {
                                self.pending_template = Some(definition);
                                self.pending_editor = Some(None);
                                self.compose_error = None;
                            }
                        } else {
                            self.compose_error = Some(format!(
                                "模型建议做成技能「{}」：请到扩展-技能页新建（正文：{}）",
                                draft.title,
                                draft.content.clone().unwrap_or_default()
                            ));
                        }
                    }
                    Err(error) => self.compose_error = Some(error.message),
                }
                cx.notify();
            }
            "error" | "interrupted" | "cancelled" => {
                self.compose_busy = false;
                self.compose_error = Some(format!("生成失败：{status}"));
                cx.notify();
            }
            _ => {}
        }
    }

    fn open_schedules(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        crate::sidebar_view::open_sidebar_panel(crate::sidebar_view::Panel::Schedules, cx);
    }

    fn open_new_editor(&mut self, cx: &mut Context<Self>) {
        self.pending_editor = Some(None);
        cx.notify();
    }

    fn open_edit_editor(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index).cloned() else {
            return;
        };
        self.pending_editor = Some(Some(file));
        cx.notify();
    }

    fn request_delete(&mut self, index: usize, close_after: bool, cx: &mut Context<Self>) {
        if let Some(file) = self.files.get(index).cloned() {
            self.pending_delete = Some(file);
            self.pending_close_after_delete = close_after;
            cx.notify();
        }
    }

    fn select_step(&mut self, step_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_step = Some(step_id.to_string());
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn handle_node_click(&mut self, step_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(source) = self.connect_from.clone() {
            if source != step_id {
                self.connect_nodes(&source, step_id, window, cx);
                return;
            }
            self.connect_from = None;
        }
        self.select_step(step_id, window, cx);
    }

    fn start_connect(&mut self, step_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_from = if self.connect_from.as_deref() == Some(step_id) {
            None
        } else {
            Some(step_id.to_string())
        };
        self.selected_step = Some(step_id.to_string());
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn on_target_handle_click(
        &mut self,
        target_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(source) = self.connect_from.clone() {
            if source != target_id {
                self.connect_nodes(&source, target_id, window, cx);
                return;
            }
        }
        self.select_step(target_id, window, cx);
    }

    fn connect_nodes(
        &mut self,
        source: &str,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        match workflow_dag::add_step_dependency(&definition, target, source) {
            Ok(next) => {
                self.definition = Some(next);
                self.connect_from = None;
                self.selected_step = Some(target.to_string());
                self.error = None;
                self.sync_inspector_inputs(window, cx);
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn add_step(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        match flow_library::add_step(&definition, kind) {
            Ok((next, id)) => {
                self.definition = Some(next);
                self.selected_step = Some(id);
                self.connect_from = None;
                self.error = None;
                self.sync_inspector_inputs(window, cx);
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn remove_selected_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        match flow_library::remove_step(&definition, &step_id) {
            Ok(next) => {
                self.selected_step = workflow_dag::step_ids(&next).into_iter().next();
                self.definition = Some(next);
                self.connect_from = None;
                self.error = None;
                self.sync_inspector_inputs(window, cx);
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn move_selected_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(step_id) = self.selected_step.clone() else {
            return;
        };
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let ids = workflow_dag::step_ids(&definition);
        let Some(index) = ids.iter().position(|id| id == &step_id) else {
            return;
        };
        match flow_library::move_step(&definition, index, delta) {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn set_step_kind(
        &mut self,
        step_id: &str,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        match workflow_dag::set_step_string(&definition, step_id, "kind", kind) {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                if self.selected_step.as_deref() == Some(step_id) {
                    self.sync_inspector_inputs(window, cx);
                }
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn set_artifact_type(&mut self, step_id: &str, value: &str, cx: &mut Context<Self>) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        match workflow_dag::set_step_string(&definition, step_id, "artifactType", value) {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn set_dependency(
        &mut self,
        step_id: &str,
        dep: &str,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let result = if checked {
            workflow_dag::add_step_dependency(&definition, step_id, dep)
        } else {
            workflow_dag::remove_step_dependency(&definition, step_id, dep)
        };
        match result {
            Ok(next) => {
                self.definition = Some(next);
                self.error = None;
                cx.notify();
            }
            Err(error) => self.show_error(error, cx),
        }
    }

    fn preview_compile(&mut self, cx: &mut Context<Self>) {
        let Some(definition) = self.current_definition(cx) else {
            return;
        };
        self.compile_preview = Some(workflow_dag::compile_workflow_to_script(&definition));
        cx.notify();
    }

    fn library_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let query = self.query_input.read(cx).value().to_string();
        let cards = library_cards(&self.entries, &self.files, self.kind_filter, &query);
        let query_input = self.query_input.clone();
        let new_flow = weak.clone();
        let close = weak.clone();
        let refresh = weak.clone();
        let filter = weak.clone();
        let card_rows = cards.iter().enumerate().map(|(index, card)| {
            let card_for_run = card.clone();
            let weak_run = weak.clone();
            let weak_run_workflow = weak.clone();
            let weak_open = weak.clone();
            let weak_edit = weak.clone();
            let weak_export = weak.clone();
            let weak_delete = weak.clone();
            let file_index = self
                .files
                .iter()
                .position(|file| format!("workflow:{}:{}", file.scope, file.name) == card.key);
            let mut row = div()
                .id(format!("flow-card-{}", index))
                .p_2()
                .border_1()
                .border_color(p.border_subtle)
                .rounded(px(8.0))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(card.title.clone()),
                        )
                        .child(
                            MyBadge::new()
                                .label(flow_kind_label(card.kind))
                                .tone(MyTone::Info),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!(
                            "{} · 来源：{} · {}",
                            flow_scope_label(&card.scope),
                            if card.source.is_empty() {
                                "未标注".to_string()
                            } else {
                                card.source.clone()
                            },
                            card.detail
                        )),
                );
            if card.kind == FlowKind::Workflow && !card.topology.is_empty() {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!(
                            "最大并行 {} · 拓扑顺序：{}",
                            card.max_parallelism, card.topology
                        )),
                );
            }
            if !card.description.is_empty() {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(card.description.clone()),
                );
            }
            if !card.tags.is_empty() {
                row = row.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(card.tags.iter().map(|tag| {
                            MyBadge::new().label(tag.clone()).tone(MyTone::Neutral)
                        })),
                );
            }
            if !card.path.is_empty() {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .truncate()
                        .child(card.path.clone()),
                );
            }
            if card.missing {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child("流程文件缺失"),
                );
            }
            if card.disabled {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child("流程已禁用"),
                );
            }
            if let Some(error) = card.error.clone() {
                row = row.child(div().text_xs().text_color(p.danger_text).child(error));
            }
            let mut actions = div().flex().items_center().gap_1();
            match card.kind {
                FlowKind::Skill | FlowKind::Command => {
                    actions = actions.child(
                        MyButton::new(format!("flow-run-{index}"))
                            .label("运行并回填")
                            .disabled(card.missing || card.disabled)
                            .on_click(move |_, cx| {
                                if let Some(entity) = weak_run.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.run_and_fill(&card_for_run, cx);
                                    });
                                }
                            }),
                    );
                }
                FlowKind::Schedule => {
                    actions = actions.child(
                        MyButton::new(format!("flow-schedule-{index}"))
                            .label("打开定时任务")
                            .on_click(move |_, cx| {
                                if let Some(entity) = weak_open.upgrade() {
                                    entity.update(cx, |this, cx| this.open_schedules(cx));
                                }
                            }),
                    );
                }
                FlowKind::Workflow => {
                    if let Some(file_index) = file_index {
                        actions = actions
                            .child(
                                MyButton::new(format!("flow-run-{index}"))
                                    .label("运行")
                                    .disabled(card.missing || card.error.is_some())
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_run_workflow.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.run_workflow(file_index, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new(format!("flow-edit-{index}"))
                                    .label("编辑")
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_edit.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.open_edit_editor(file_index, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new(format!("flow-export-{index}"))
                                    .label("导出")
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_export.upgrade() {
                                            let file = entity
                                                .update(cx, |this, cx| {
                                                    this.files.get(file_index).cloned().map(|file| {
                                                        this.export(&file, cx);
                                                        file
                                                    })
                                                });
                                            let _ = file;
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new(format!("flow-delete-{index}"))
                                    .label("删除")
                                    .danger()
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_delete.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.request_delete(file_index, false, cx);
                                            });
                                        }
                                    }),
                            );
                    }
                }
            }
            row.child(actions)
        });
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(360.0))
            .overflow_y_scrollbar();
        if cards.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if query.trim().is_empty() {
                        "暂无流程，点击新建流程"
                    } else {
                        "没有匹配的流程"
                    }),
            );
        }
        list = list.children(card_rows);
        let mut template_row = div().flex().flex_wrap().gap_1().items_center();
        if !self.templates.is_empty() {
            template_row = template_row.child(
                div().text_xs().text_color(p.text_tertiary).child("从模板新建："),
            );
        }
        for (name, title, definition) in self.templates.clone() {
            let weak_template = weak.clone();
            template_row = template_row.child(
                MyButton::new(format!("flow-template-{name}"))
                    .label(if title.is_empty() { name.clone() } else { title.clone() })
                    .small()
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak_template.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.pending_template = Some(definition.clone());
                                this.pending_editor = Some(None);
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        let compose_input = self.compose_input.clone();
        let weak_compose = weak.clone();
        let compose_row = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("从当前会话生成流程草稿（侧问，不进入主转录）"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(MyInput::new(&compose_input).placeholder("这个流程的用途说明…")),
                    )
                    .child(
                        MyButton::new("flow-compose-run")
                            .label(if self.compose_busy { "生成中…" } else { "生成草稿" })
                            .on_click(move |_, cx| {
                                if let Some(entity) = weak_compose.upgrade() {
                                    entity.update(cx, |this, cx| this.start_compose(cx));
                                }
                            }),
                    ),
            )
            .when_some(self.compose_error.clone(), |row, error| {
                row.child(div().text_xs().text_color(p.danger_text).child(error))
            });
        let error = self.error.clone();
        MyDialog::new("workflow-panel-dialog", "流程库")
            .open(true)
            .size(my_gpui_kit::DialogSize::Lg)
            .confirm_text("新建")
            .cancel_text("关闭")
            .on_confirm(move |_, cx| {
                if let Some(entity) = new_flow.upgrade() {
                    entity.update(cx, |this, cx| this.open_new_editor(cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = close.upgrade() {
                    entity.update(cx, |this, cx| this.close(cx));
                }
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when_some(error, |this, error| {
                        this.child(div().text_xs().text_color(p.danger_text).child(error))
                    })
                    .child(MyInput::new(&query_input).placeholder("搜索流程名称、标题、标签…"))
                    .child(
                        MySegmented::new("flow-kind-filter", FILTER_SEGMENTS)
                            .selected(self.kind_filter)
                            .size(my_gpui_kit::ControlSize::Small)
                            .fill()
                            .on_change(move |index, _, cx| {
                                if let Some(entity) = filter.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.kind_filter = index;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                MyButton::new("flow-refresh")
                                    .label("刷新")
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = refresh.upgrade() {
                                            entity.update(cx, |this, cx| this.refresh(cx));
                                        }
                                    }),
                            ),
                    )
                    .child(template_row)
                    .child(compose_row)
                    .child(list),
            )
    }

    fn graph_editor_body(
        &mut self,
        definition: &Value,
        analysis: &WorkflowAnalysis,
        error_step_ids: &HashSet<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let nodes = workflow_dag::graph_layout(definition);
        let edges = workflow_dag::graph_edges(definition);
        let selected = self.selected_step.clone();
        let connect_from = self.connect_from.clone();
        let content_w = nodes
            .iter()
            .map(|node| node.x + NODE_WIDTH)
            .fold(360.0_f32, f32::max)
            + 28.0;
        let content_h = nodes
            .iter()
            .map(|node| node.y + NODE_HEIGHT)
            .fold(240.0_f32, f32::max)
            + 28.0;

        let mut toolbar = div().flex().items_center().gap_1().flex_wrap();
        for kind in STEP_KINDS {
            let weak_add = weak.clone();
            toolbar = toolbar.child(
                MyButton::new(format!("flow-add-{kind}"))
                    .label(format!("+ {kind}"))
                    .small()
                    .on_click(move |window, cx| {
                        if let Some(entity) = weak_add.upgrade() {
                            entity.update(cx, |this, cx| this.add_step(kind, window, cx));
                        }
                    }),
            );
        }
        let hint = if let Some(source) = &connect_from {
            format!("正在从「{source}」连线：点击目标节点完成依赖")
        } else {
            "从节点右侧圆点拖到目标节点建立依赖，或点击圆点再点目标节点；点击节点编辑属性".to_string()
        };
        toolbar = toolbar.child(div().text_xs().text_color(p.text_tertiary).child(hint));
        if connect_from.is_some() {
            let weak_cancel = weak.clone();
            toolbar = toolbar.child(
                MyButton::new("flow-connect-cancel")
                    .label("取消连线")
                    .small()
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak_cancel.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.connect_from = None;
                                cx.notify();
                            });
                        }
                    }),
            );
        }

        let paint_positions: HashMap<String, (f32, f32)> = nodes
            .iter()
            .map(|node| (node.id.clone(), (node.x, node.y)))
            .collect();
        let paint_edges = edges.clone();
        let paint_selected = selected.clone();
        let accent = p.accent;
        let muted = p.text_tertiary;
        let edge_canvas = my_gpui_kit::canvas(
            move |_, _, _| (),
            move |bounds, (), window, _| {
                let origin_x = bounds.origin.x.as_f32();
                let origin_y = bounds.origin.y.as_f32();
                for (source, target) in &paint_edges {
                    let (Some(&(sx, sy)), Some(&(tx, ty))) =
                        (paint_positions.get(source), paint_positions.get(target))
                    else {
                        continue;
                    };
                    let from = my_gpui_kit::point(
                        px(origin_x + sx + NODE_WIDTH),
                        px(origin_y + sy + NODE_HEIGHT / 2.0),
                    );
                    let to = my_gpui_kit::point(
                        px(origin_x + tx),
                        px(origin_y + ty + NODE_HEIGHT / 2.0),
                    );
                    let span = (to.x.as_f32() - from.x.as_f32()).abs().max(40.0) * 0.5;
                    let control_a = my_gpui_kit::point(px(from.x.as_f32() + span), from.y);
                    let control_b = my_gpui_kit::point(px(to.x.as_f32() - span), to.y);
                    let highlight = paint_selected.as_deref() == Some(source.as_str())
                        || paint_selected.as_deref() == Some(target.as_str());
                    let color = if highlight { accent } else { muted };
                    let mut path =
                        my_gpui_kit::PathBuilder::stroke(px(if highlight { 2.0 } else { 1.5 }));
                    path.move_to(from);
                    path.cubic_bezier_to(to, control_a, control_b);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                    let mut head = my_gpui_kit::PathBuilder::fill();
                    head.move_to(to);
                    head.line_to(my_gpui_kit::point(
                        px(to.x.as_f32() - 7.0),
                        px(to.y.as_f32() - 4.0),
                    ));
                    head.line_to(my_gpui_kit::point(
                        px(to.x.as_f32() - 7.0),
                        px(to.y.as_f32() + 4.0),
                    ));
                    head.close();
                    if let Ok(path) = head.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .w(px(content_w))
        .h(px(content_h));

        let mut node_elements: Vec<my_gpui_kit::AnyElement> = Vec::new();
        for node in &nodes {
            let step = find_step(definition, &node.id);
            let name = step
                .and_then(|step| step.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| node.id.clone());
            let kind = step
                .and_then(|step| step.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("agent")
                .to_string();
            let is_selected = selected.as_deref() == Some(node.id.as_str());
            let is_error = error_step_ids.contains(&node.id);
            let is_connect_source = connect_from.as_deref() == Some(node.id.as_str());
            let kind_color = match kind.as_str() {
                "report" => p.success,
                "artifact" => p.warning,
                "join" => p.text_tertiary,
                _ => p.accent,
            };
            let weak_node = weak.clone();
            let id_click = node.id.clone();
            let weak_source = weak.clone();
            let id_source = node.id.clone();
            let weak_target = weak.clone();
            let id_target = node.id.clone();
            let weak_drop = weak.clone();
            let id_drop = node.id.clone();
            let id_drag = node.id.clone();
            node_elements.push(
                div()
                    .id(format!("flow-node-{}", node.id))
                    .absolute()
                    .left(px(node.x))
                    .top(px(node.y))
                    .w(px(NODE_WIDTH))
                    .h(px(NODE_HEIGHT))
                    .p_2()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if is_error {
                        p.danger
                    } else if is_selected || is_connect_source {
                        p.accent
                    } else {
                        p.border_base
                    })
                    .bg(p.bg_surface)
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .px_1()
                                    .rounded(px(4.0))
                                    .bg(kind_color)
                                    .text_color(p.solid_fg)
                                    .text_xs()
                                    .child(kind.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            ),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .truncate()
                            .child(node.id.clone()),
                    )
                    .child(
                        div()
                            .id(format!("flow-node-in-{}", node.id))
                            .absolute()
                            .left(px(-7.0))
                            .top(px(NODE_HEIGHT / 2.0 - 7.0))
                            .w(px(14.0))
                            .h(px(14.0))
                            .rounded(px(7.0))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.accent)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(entity) = weak_target.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.on_target_handle_click(&id_target, window, cx)
                                    });
                                }
                            })
                            .test_support(),
                    )
                    .child(
                        div()
                            .id(format!("flow-node-out-{}", node.id))
                            .absolute()
                            .right(px(-7.0))
                            .top(px(NODE_HEIGHT / 2.0 - 7.0))
                            .w(px(14.0))
                            .h(px(14.0))
                            .rounded(px(7.0))
                            .bg(p.accent)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(entity) = weak_source.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.start_connect(&id_source, window, cx)
                                    });
                                }
                            })
                            .on_drag(
                                WorkflowConnectDrag { source: id_drag.clone() },
                                |_, _, _, cx| cx.new(|_| WorkflowConnectGhost),
                            )
                            .test_support(),
                    )
                    .can_drop(|payload, _, _| payload.is::<WorkflowConnectDrag>())
                    .drag_over::<WorkflowConnectDrag>(move |style, _, _, _| {
                        style.border_color(p.accent)
                    })
                    .on_drop::<WorkflowConnectDrag>(move |drag: &WorkflowConnectDrag, window, cx| {
                        if let Some(entity) = weak_drop.upgrade() {
                            let source = drag.source.clone();
                            let target = id_drop.clone();
                            entity.update(cx, |this, cx| {
                                this.connect_nodes(&source, &target, window, cx)
                            });
                        }
                    })
                    .on_click(move |_, window, cx| {
                        if let Some(entity) = weak_node.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.handle_node_click(&id_click, window, cx)
                            });
                        }
                    })
                    .test_support()
                    .into_any_element(),
            );
        }

        let canvas_area = div()
            .id("flow-graph-canvas")
            .test_support()
            .flex_1()
            .min_w_0()
            .h(px(380.0))
            .child(
                div()
                    .size_full()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_base)
                    .overflow_scrollbar()
                    .child(
                        div()
                            .relative()
                            .w(px(content_w))
                            .h(px(content_h))
                            .child(edge_canvas)
                            .children(node_elements),
                    ),
            );

        let inspector = if let Some(selected_id) = selected.clone() {
            self.inspector_panel(definition, &selected_id, cx)
        } else {
            div()
                .w(px(280.0))
                .h(px(380.0))
                .p_3()
                .border_1()
                .border_color(p.border_subtle)
                .rounded(px(8.0))
                .bg(p.bg_surface)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("点击节点编辑步骤属性。"),
                )
                .into_any_element()
        };

        let (diag, is_error) = diagnostics_text(definition, analysis);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_start()
                    .child(canvas_area)
                    .child(inspector),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(p.bg_surface)
                    .text_xs()
                    .text_color(if is_error { p.danger_text } else { p.text_secondary })
                    .child(diag),
            )
    }

    fn inspector_panel(
        &mut self,
        definition: &Value,
        selected_id: &str,
        cx: &mut Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let Some(step) = find_step(definition, selected_id).cloned() else {
            return div().into_any_element();
        };
        let kind = step
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("agent")
            .to_string();
        let dependencies = step_depends_on(Some(&step));
        let ids = workflow_dag::step_ids(definition);
        let others: Vec<String> = ids
            .iter()
            .filter(|id| id.as_str() != selected_id)
            .cloned()
            .collect();
        let index = ids.iter().position(|id| id == selected_id).unwrap_or(0);
        let can_move_up = index > 0;
        let can_move_down = index + 1 < ids.len();
        let schema_error = self.schema_error.clone();
        let weak_up = weak.clone();
        let weak_down = weak.clone();
        let weak_delete = weak.clone();
        let weak_kind = weak.clone();
        let weak_artifact_type = weak.clone();
        let selected_for_kind = selected_id.to_string();
        let selected_for_artifact = selected_id.to_string();

        let mut panel = div()
            .size_full()
            .p_3()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_2();

        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child("步骤属性"),
                )
                .child(
                    MyButton::new("flow-step-up")
                        .label("上移")
                        .small()
                        .disabled(!can_move_up)
                        .on_click(move |_, cx| {
                            if let Some(entity) = weak_up.upgrade() {
                                entity.update(cx, |this, cx| this.move_selected_step(-1, cx));
                            }
                        }),
                )
                .child(
                    MyButton::new("flow-step-down")
                        .label("下移")
                        .small()
                        .disabled(!can_move_down)
                        .on_click(move |_, cx| {
                            if let Some(entity) = weak_down.upgrade() {
                                entity.update(cx, |this, cx| this.move_selected_step(1, cx));
                            }
                        }),
                )
                .child(
                    MyButton::new("flow-step-delete")
                        .label("删除步骤")
                        .small()
                        .danger()
                        .on_click(move |window, cx| {
                            if let Some(entity) = weak_delete.upgrade() {
                                entity.update(cx, |this, cx| this.remove_selected_step(window, cx));
                            }
                        }),
                ),
        );

        panel = panel
            .child(div().text_xs().text_color(p.text_tertiary).child("ID"))
            .child(
                MyInput::new(&self.step_id_input)
                    .id("flow-step-id")
                    .placeholder("step-id"),
            )
            .child(div().text_xs().text_color(p.text_tertiary).child("步骤名称"))
            .child(
                MyInput::new(&self.step_name_input)
                    .id("flow-step-name")
                    .placeholder("步骤名称"),
            )
            .child(div().text_xs().text_color(p.text_tertiary).child("类型"))
            .child(
                MySelect::new("flow-step-kind")
                    .option("agent", "agent")
                    .option("report", "report")
                    .option("artifact", "artifact")
                    .option("join", "join")
                    .selected_value(Some(kind.clone().into()))
                    .size(my_gpui_kit::ControlSize::Small)
                    .on_change(move |index, window, cx| {
                        if let Some(entity) = weak_kind.upgrade() {
                            let step_id = selected_for_kind.clone();
                            let kind = STEP_KINDS.get(index).copied().unwrap_or("agent");
                            entity.update(cx, |this, cx| {
                                this.set_step_kind(&step_id, kind, window, cx)
                            });
                        }
                    }),
            );

        if kind == "agent" {
            panel = panel
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("提示词 *"),
                )
                .child(
                    MyTextArea::new(&self.step_prompt_input)
                        .rows(4)
                        .placeholder("Agent 提示词"),
                )
                .child(div().text_xs().text_color(p.text_tertiary).child("Agent"))
                .child(
                    MyInput::new(&self.step_agent_input)
                        .id("flow-step-agent")
                        .placeholder("coder / reviewer / …"),
                )
                .child(div().text_xs().text_color(p.text_tertiary).child("模型"))
                .child(MyInput::new(&self.step_model_input).id("flow-step-model"))
                .child(div().text_xs().text_color(p.text_tertiary).child("思考级别"))
                .child(
                    MyInput::new(&self.step_thinking_input)
                        .id("flow-step-thinking"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("最大修复次数"),
                )
                .child(
                    MyInput::new(&self.step_max_repairs_input)
                        .id("flow-step-repairs"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("outputSchema (JSON)"),
                )
                .child(
                    MyTextArea::new(&self.step_schema_input)
                        .rows(5)
                        .placeholder("{\"type\":\"object\",...}"),
                );
            if let Some(error) = schema_error {
                panel = panel.child(div().text_xs().text_color(p.danger_text).child(error));
            }
        }
        if kind == "report" || kind == "artifact" {
            panel = panel
                .child(div().text_xs().text_color(p.text_tertiary).child("内容"))
                .child(MyTextArea::new(&self.step_content_input).rows(4));
        }
        if kind == "artifact" {
            let artifact_type = step
                .get("artifactType")
                .and_then(Value::as_str)
                .unwrap_or("markdown")
                .to_string();
            panel = panel
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("产物名称 *"),
                )
                .child(
                    MyInput::new(&self.step_artifact_name_input)
                        .id("flow-step-artifact-name"),
                )
                .child(div().text_xs().text_color(p.text_tertiary).child("产物类型"))
                .child(
                    MySelect::new("flow-step-artifact-type")
                        .option(ARTIFACT_TYPES[0], ARTIFACT_TYPES[0])
                        .option(ARTIFACT_TYPES[1], ARTIFACT_TYPES[1])
                        .option(ARTIFACT_TYPES[2], ARTIFACT_TYPES[2])
                        .option(ARTIFACT_TYPES[3], ARTIFACT_TYPES[3])
                        .selected_value(Some(artifact_type.into()))
                        .size(my_gpui_kit::ControlSize::Small)
                        .on_change(move |index, _, cx| {
                            if let Some(entity) = weak_artifact_type.upgrade() {
                                let step_id = selected_for_artifact.clone();
                                let value =
                                    ARTIFACT_TYPES.get(index).copied().unwrap_or("markdown");
                                entity.update(cx, |this, cx| {
                                    this.set_artifact_type(&step_id, value, cx)
                                });
                            }
                        }),
                );
        }

        if !others.is_empty() {
            let mut rows = div().flex().flex_wrap().gap_1();
            for dep in others {
                let checked = dependencies.iter().any(|item| item == &dep);
                let weak_dep = weak.clone();
                let step_id = selected_id.to_string();
                let dep_for_check = dep.clone();
                rows = rows.child(
                    MyCheckbox::new(format!("flow-dep-{}-{}", selected_id, dep))
                        .label(dep)
                        .checked(checked)
                        .on_change(move |checked, _, cx| {
                            if let Some(entity) = weak_dep.upgrade() {
                                let step_id = step_id.clone();
                                let dep = dep_for_check.clone();
                                entity.update(cx, |this, cx| {
                                    this.set_dependency(&step_id, &dep, checked, cx)
                                });
                            }
                        }),
                );
            }
            panel = panel
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("依赖（前置步骤）"),
                )
                .child(rows);
        }
        div()
            .id("flow-inspector")
            .test_support()
            .w(px(280.0))
            .h(px(380.0))
            .flex_shrink_0()
            .border_1()
            .border_color(p.border_subtle)
            .rounded(px(8.0))
            .bg(p.bg_surface)
            .child(
                panel.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("依赖关系由画布连线或上方勾选决定。"),
                ),
            )
            .into_any_element()
    }

    fn compile_preview_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak_copy = cx.weak_entity();
        let weak_close = cx.weak_entity();
        let preview = self.compile_preview.clone();
        let (script, warnings, error) = match preview {
            Some(Ok(compiled)) => (compiled.script, compiled.warnings, None),
            Some(Err(error)) => (String::new(), Vec::new(), Some(error)),
            None => (String::new(), Vec::new(), Some("未生成脚本".into())),
        };
        let mut body = div().flex().flex_col().gap_2();
        if let Some(error) = error {
            body = body.child(div().text_xs().text_color(p.danger_text).child(error));
        } else {
            if !warnings.is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(warnings.iter().map(|warning| {
                            div()
                                .text_xs()
                                .text_color(p.warning_text)
                                .child(format!("⚠ {warning}"))
                        })),
                );
            }
            let mut lines = div()
                .p_2()
                .max_h(px(320.0))
                .overflow_y_scrollbar()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_xs()
                .text_color(p.text_secondary);
            for line in script.lines() {
                lines = lines.child(div().child(line.to_string()));
            }
            body = body.child(
                div()
                    .id("flow-compile-script")
                    .test_support()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_base)
                    .child(lines),
            );
        }
        MyDialog::new("flow-compile-dialog", "动态工作流脚本")
            .open(true)
            .size(my_gpui_kit::DialogSize::Lg)
            .custom_width(px(760.0))
            .confirm_text("复制脚本")
            .cancel_text("关闭")
            .on_confirm(move |_, cx| {
                if let Some(entity) = weak_copy.upgrade() {
                    entity.update(cx, |this, cx| {
                        if let Some(Ok(compiled)) = &this.compile_preview {
                            copy_text(cx, compiled.script.clone());
                            my_gpui_kit::services::toast_success(cx, "已复制脚本");
                        }
                    });
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = weak_close.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.compile_preview = None;
                        cx.notify();
                    });
                }
            })
            .child(body)
    }

    fn editor_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let definition = self
            .definition
            .clone()
            .unwrap_or_else(|| serde_json::json!({ "steps": [] }));
        let analysis = workflow_dag::analyze_workflow_definition(&definition);
        let error_step_ids: HashSet<String> = analysis
            .diagnostics
            .iter()
            .filter_map(|item| item.step_id.clone())
            .collect();
        let mode = self.editor_mode;
        let mode_index = if mode == EditorMode::Json { 1 } else { 0 };
        let scope_selected = if self.editing_scope == FlowScope::Project { 1 } else { 0 };
        let error = self.error.clone();
        let name = self.name_input.clone();
        let description = self.description_input.clone();
        let definition_input = self.definition_input.clone();
        let weak_save = weak.clone();
        let weak_cancel = weak.clone();
        let weak_validate = weak.clone();
        let weak_scope = weak.clone();
        let weak_mode = weak.clone();
        let weak_compile_now = weak.clone();

        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                MyInput::new(&name)
                    .id("flow-name-field")
                    .placeholder("流程名称"),
            )
            .child(
                MyInput::new(&description)
                    .id("flow-description-field")
                    .placeholder("说明"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(p.text_tertiary).child("scope"))
                    .child(
                        MySegmented::new("flow-scope", ["用户", "项目"])
                            .selected(scope_selected)
                            .size(my_gpui_kit::ControlSize::Small)
                            .on_change(move |index, _, cx| {
                                if let Some(entity) = weak_scope.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.editing_scope = if index == 1 {
                                            FlowScope::Project
                                        } else {
                                            FlowScope::User
                                        };
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        MySegmented::new("flow-editor-mode", ["图形", "JSON"])
                            .selected(mode_index)
                            .size(my_gpui_kit::ControlSize::Small)
                            .on_change(move |index, window, cx| {
                                if let Some(entity) = weak_mode.upgrade() {
                                    let mode = if index == 1 {
                                        EditorMode::Json
                                    } else {
                                        EditorMode::Graph
                                    };
                                    entity.update(cx, |this, cx| {
                                        this.switch_editor_mode(mode, window, cx)
                                    });
                                }
                            }),
                    )
                    .child(
                        MyButton::new("flow-compile-preview")
                            .label("编译预览")
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(entity) = weak_compile_now.upgrade() {
                                    entity.update(cx, |this, cx| this.preview_compile(cx));
                                }
                            }),
                    )
                    .child(
                        MyButton::new("flow-validate")
                            .label("校验 JSON")
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(entity) = weak_validate.upgrade() {
                                    entity.update(cx, |this, cx| this.validate_draft(cx));
                                }
                            }),
                    ),
            );

        if mode == EditorMode::Graph {
            body = body.child(self.graph_editor_body(&definition, &analysis, &error_step_ids, cx));
        } else {
            let (diag, is_error) = match self.json_parse_error.clone() {
                Some(error) => (error, true),
                None => diagnostics_text(&definition, &analysis),
            };
            body = body
                .child(
                    MyTextArea::new(&definition_input)
                        .rows(16)
                        .placeholder("工作流 JSON 定义"),
                )
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(6.0))
                        .bg(p.bg_surface)
                        .text_xs()
                        .text_color(if is_error { p.danger_text } else { p.text_secondary })
                        .child(diag),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("支持 agent、report、artifact、join；依赖关系必须构成有向无环图。"),
                );
        }
        if let Some(error) = error {
            body = body.child(div().text_xs().text_color(p.danger_text).child(error));
        }

        MyDialog::new("flow-editor-dialog", "编辑流程")
            .open(true)
            .size(my_gpui_kit::DialogSize::Xl)
            .custom_width(px(1040.0))
            .confirm_text("保存")
            .cancel_text("取消")
            .on_confirm(move |_, cx| {
                if let Some(entity) = weak_save.upgrade() {
                    entity.update(cx, |this, cx| this.save(cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = weak_cancel.upgrade() {
                    entity.update(cx, |this, cx| this.close_editor(cx));
                }
            })
            .child(body)
    }

    fn delete_confirm_dialog(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let file = self.pending_delete.clone()?;
        let weak_confirm = cx.weak_entity();
        let weak_cancel = cx.weak_entity();
        let p = my_gpui_kit::palette(cx);
        Some(
            MyDialog::new("flow-delete-confirm", "删除流程")
                .open(true)
                .size(my_gpui_kit::DialogSize::Sm)
                .confirm_text("删除")
                .cancel_text("取消")
                .on_confirm(move |_, cx| {
                    if let Some(entity) = weak_confirm.upgrade() {
                        entity.update(cx, |this, cx| this.confirm_delete(cx));
                    }
                })
                .on_close(move |_, cx| {
                    if let Some(entity) = weak_cancel.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.pending_delete = None;
                            this.pending_close_after_delete = false;
                            cx.notify();
                        });
                    }
                })
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_secondary)
                        .child(format!("确认删除工作流「{}」？此操作不可撤销。", file.name)),
                ),
        )
    }
}

impl Render for FlowPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::control::set_editor_busy("flow", self.editor_open || self.pending_delete.is_some());
        self.ensure_loaded(cx);
        self.apply_pending(window, cx);
        self.poll_compose(cx);
        let open = self.workbench.read(cx).flow_open;
        if !open
            && !self.editor_open
            && self.pending_delete.is_none()
            && self.compile_preview.is_none()
            && self.pending_run.is_none()
        {
            return div().into_any_element();
        }
        let mut root = div().id("flow-panel");
        if open {
            root = root.child(self.library_dialog(cx));
        }
        if self.editor_open {
            root = root.child(self.editor_dialog(cx));
        }
        if self.compile_preview.is_some() {
            root = root.child(self.compile_preview_dialog(cx));
        }
        if let Some(dialog) = self.delete_confirm_dialog(cx) {
            root = root.child(dialog);
        }
        if let Some(dialog) = self.params_dialog(window, cx) {
            root = root.child(dialog);
        }
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: FlowKind, name: &str, title: &str, tags: &[&str]) -> FlowEntry {
        FlowEntry {
            id: id.into(),
            kind,
            name: name.into(),
            title: title.into(),
            description: format!("{title} 描述"),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            source: "adopted".into(),
            ..Default::default()
        }
    }

    fn workflow(name: &str, title: &str, scope: &str) -> WorkflowFile {
        WorkflowFile {
            name: name.into(),
            path: format!("F:/demo/.pi/workflows/{name}.json"),
            scope: scope.into(),
            definition: Some(serde_json::json!({
                "name": name,
                "title": title,
                "description": "工作流描述",
                "steps": []
            })),
            summary: "0 步".into(),
            error: None,
        }
    }

    #[test]
    fn library_cards_filter_five_segments_and_hide_store_workflows() {
        let entries = vec![
            entry("skill:user:a", FlowKind::Skill, "review", "代码评审", &["质量"]),
            entry("command:user:b", FlowKind::Command, "deploy", "发布", &["运维"]),
            entry("schedule:user:c", FlowKind::Schedule, "daily", "每日日报", &["日报"]),
            entry("workflow:user:d", FlowKind::Workflow, "legacy", "旧工作流", &[]),
            FlowEntry {
                hidden: true,
                ..entry("skill:user:h", FlowKind::Skill, "hidden", "隐藏", &[])
            },
        ];
        let files = vec![workflow("flow-a", "发布流程", "project")];
        let all = library_cards(&entries, &files, 0, "");
        assert_eq!(all.len(), 4);
        assert!(all.iter().all(|card| card.name != "legacy" && card.name != "hidden"));
        assert_eq!(library_cards(&entries, &files, 1, "").len(), 1);
        assert_eq!(library_cards(&entries, &files, 2, "").len(), 1);
        let workflows = library_cards(&entries, &files, 3, "");
        assert_eq!(workflows.len(), 1);
        assert_eq!(workflows[0].title, "发布流程");
        assert_eq!(workflows[0].scope, "project");
        assert_eq!(library_cards(&entries, &files, 4, "").len(), 1);
        assert_eq!(flow_kind_label(FlowKind::Schedule), "定时任务");
        assert_eq!(filter_kind_index(0), None);
        assert_eq!(filter_kind_index(3), Some(FlowKind::Workflow));
    }

    #[test]
    fn library_cards_search_matches_title_tags_and_sorts_missing_last() {
        let entries = vec![
            entry("skill:user:a", FlowKind::Skill, "review", "代码评审", &["质量"]),
            entry("command:user:b", FlowKind::Command, "deploy", "发布", &["运维"]),
        ];
        let files = vec![workflow("flow-a", "评审流", "user")];
        let hit = library_cards(&entries, &files, 0, "评审");
        assert_eq!(hit.len(), 2);
        assert!(hit.iter().all(|card| card.title.contains("评审")));
        let by_tag = library_cards(&entries, &files, 0, "运维");
        assert_eq!(by_tag.len(), 1);
        assert_eq!(by_tag[0].name, "deploy");
        assert!(library_cards(&entries, &files, 0, "不存在的词").is_empty());
        let mut missing = entries.clone();
        missing[0].missing = true;
        let sorted = library_cards(&missing, &files, 0, "评审");
        assert!(!sorted.first().unwrap().missing);
        assert!(sorted.last().unwrap().missing);
        let only_missing = library_cards(&missing, &[], 1, "");
        assert!(only_missing[0].missing);
        assert!(flow_match_score("标题 描述", "标题", "x", "描述", &[], "").is_some());
        assert!(flow_match_score("标题 缺失", "标题", "x", "描述", &[], "").is_none());
    }

    #[test]
    fn run_text_prefixes_skill_and_command_only() {
        let skill = entry("skill:user:a", FlowKind::Skill, "review", "评审", &[]);
        let command = entry("command:user:b", FlowKind::Command, "deploy", "发布", &[]);
        let schedule = entry("schedule:user:c", FlowKind::Schedule, "daily", "日报", &[]);
        assert_eq!(flow_run_text(&skill).as_deref(), Some("/skill:review "));
        assert_eq!(flow_run_text(&command).as_deref(), Some("/deploy "));
        assert_eq!(flow_run_text(&schedule), None);
    }

    #[test]
    fn library_cards_expose_workflow_topology_and_parallelism() {
        let files = vec![WorkflowFile {
            name: "demo".into(),
            path: "F:/demo/.pi/workflows/demo.json".into(),
            scope: "project".into(),
            definition: Some(serde_json::json!({
                "name": "demo",
                "steps": [
                    {"id": "a", "kind": "agent", "prompt": "x"},
                    {"id": "b", "kind": "agent", "prompt": "x"},
                    {"id": "c", "kind": "report", "dependsOn": ["a", "b"]}
                ]
            })),
            summary: "3 步".into(),
            error: None,
        }];
        let cards = library_cards(&[], &files, 3, "");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].max_parallelism, 2);
        assert!(cards[0].topology.contains("a → b → c") || cards[0].topology.contains("b → a → c"));
    }
}

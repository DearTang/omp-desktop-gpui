//! 工作流 DAG 开发逻辑：定义分析诊断、依赖分层布局、步骤编辑与动态工作流脚本编译。
//!
//! 移植自 Tauri 版 `workflow-definition.ts` / `workflow-graph.ts` / `workflow-compile.ts`。
//! 这里只做纯逻辑与待执行脚本落盘，界面与交互由 `desktop-gpui/src/flow_panel.rs` 负责。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const STEP_KINDS: [&str; 4] = ["agent", "report", "artifact", "join"];
pub const ARTIFACT_TYPES: [&str; 4] = ["file", "markdown", "json", "text"];
pub const MAX_REPAIRS: i64 = 2;
/// 插件 `parallel()` 的硬上限：与 workflow 扩展的 concurrency 上限一致。
pub const MAX_LAYER_FANOUT: usize = 16;

/// 图形编辑器分层布局常量（与 Tauri 版 workflow-graph.ts 一致）。
pub const LAYER_GAP: f32 = 300.0;
pub const ROW_GAP: f32 = 120.0;
pub const LAYOUT_ORIGIN: f32 = 28.0;
pub const NODE_WIDTH: f32 = 200.0;
pub const NODE_HEIGHT: f32 = 76.0;

const STRING_FIELDS: [&str; 10] = [
    "name",
    "description",
    "kind",
    "prompt",
    "agent",
    "model",
    "thinking",
    "content",
    "artifactName",
    "artifactType",
];

const SCHEMA_TYPES: [&str; 7] = [
    "object", "array", "string", "number", "integer", "boolean", "null",
];

fn id_pattern() -> Option<&'static Regex> {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$").ok())
        .as_ref()
}

fn template_pattern() -> Option<&'static Regex> {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r"\{\{\s*([A-Za-z0-9_.-]+)\s*\}\}").ok())
        .as_ref()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDiagnostic {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkflowAnalysis {
    pub valid: bool,
    pub diagnostics: Vec<WorkflowDiagnostic>,
    pub topological_order: Vec<String>,
    pub max_parallelism: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledWorkflow {
    pub script: String,
    /// 编译期需要提示给用户的降级项（超并发、schema 修复循环等）。
    pub warnings: Vec<String>,
}

fn steps_of(value: &Value) -> Vec<&Value> {
    value
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| steps.iter().collect())
        .unwrap_or_default()
}

pub fn step_ids(value: &Value) -> Vec<String> {
    steps_of(value)
        .into_iter()
        .filter_map(|step| step.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

fn step_id_of(step: &Value) -> &str {
    step.get("id").and_then(Value::as_str).unwrap_or("")
}

fn step_name_of(step: &Value) -> &str {
    step.get("name").and_then(Value::as_str).unwrap_or("")
}

fn step_kind_of(step: &Value) -> &str {
    step.get("kind").and_then(Value::as_str).unwrap_or("agent")
}

fn text_field<'a>(step: &'a Value, key: &str) -> &'a str {
    step.get(key).and_then(Value::as_str).unwrap_or("")
}

fn depends_on_of(step: &Value) -> Vec<String> {
    step.get("dependsOn")
        .and_then(Value::as_array)
        .map(|deps| {
            deps.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 诊断里用于指代步骤的显示名：有名称用名称，否则退回 id。
fn step_label(step: &Value) -> String {
    let name = step_name_of(step).trim();
    if !name.is_empty() {
        name.to_string()
    } else {
        step_id_of(step).to_string()
    }
}

fn diagnostic(
    code: &str,
    message: String,
    step_id: Option<&str>,
    dependency: Option<&str>,
) -> WorkflowDiagnostic {
    WorkflowDiagnostic {
        code: code.to_string(),
        message,
        step_id: step_id.map(str::to_owned),
        dependency: dependency.map(str::to_owned),
    }
}

fn integer_value(value: &Value) -> Option<i64> {
    if let Some(number) = value.as_i64() {
        return Some(number);
    }
    value
        .as_f64()
        .filter(|number| number.is_finite() && number.fract() == 0.0)
        .map(|number| number as i64)
}

fn validate_schema(schema: &Value, step: &Value) -> Option<WorkflowDiagnostic> {
    if schema.is_null() {
        return None;
    }
    let label = step_label(step);
    let id = step_id_of(step);
    let Some(object) = schema.as_object() else {
        return Some(diagnostic(
            "invalid_schema",
            format!("步骤「{label}」的 outputSchema.type 无效"),
            Some(id),
            None,
        ));
    };
    let schema_type = object.get("type").and_then(Value::as_str).unwrap_or("");
    if !SCHEMA_TYPES.contains(&schema_type) {
        return Some(diagnostic(
            "invalid_schema",
            format!("步骤「{label}」的 outputSchema.type 无效"),
            Some(id),
            None,
        ));
    }
    if schema_type == "object" {
        if object.get("additionalProperties").and_then(Value::as_bool) != Some(false) {
            return Some(diagnostic(
                "invalid_schema",
                format!("步骤「{label}」的 object schema 必须显式设置 additionalProperties=false"),
                Some(id),
                None,
            ));
        }
        let empty = serde_json::Map::new();
        let properties = object
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        if let Some(required) = object.get("required").and_then(Value::as_array) {
            for field in required.iter().filter_map(Value::as_str) {
                if !properties.contains_key(field) {
                    return Some(diagnostic(
                        "invalid_schema",
                        format!("步骤「{label}」的 required 字段 {field} 未定义"),
                        Some(id),
                        Some(field),
                    ));
                }
            }
        }
        for child in properties.values() {
            if let Some(error) = validate_schema(child, step) {
                return Some(error);
            }
        }
    }
    if schema_type == "array" && object.get("items").map(Value::is_null).unwrap_or(true) {
        return Some(diagnostic(
            "invalid_schema",
            format!("步骤「{label}」的 array schema 缺少 items"),
            Some(id),
            None,
        ));
    }
    None
}

/// 完整分析工作流定义：结构诊断、拓扑顺序与最大并行度。
pub fn analyze_workflow_definition(value: &Value) -> WorkflowAnalysis {
    let mut diagnostics: Vec<WorkflowDiagnostic> = Vec::new();
    let name = value.get("name").and_then(Value::as_str).unwrap_or("");
    if name.trim().is_empty() {
        diagnostics.push(diagnostic("empty_name", "工作流名称不能为空".into(), None, None));
    }
    let steps = steps_of(value);
    if steps.is_empty() {
        diagnostics.push(diagnostic("empty_steps", "工作流至少需要一个步骤".into(), None, None));
    }

    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (index, step) in steps.iter().enumerate() {
        let id = step_id_of(step);
        if !id_pattern().is_some_and(|pattern| pattern.is_match(id)) {
            diagnostics.push(diagnostic(
                "invalid_id",
                format!("步骤 ID「{id}」不稳定"),
                Some(id),
                None,
            ));
        }
        if by_id.contains_key(id) {
            diagnostics.push(diagnostic(
                "duplicate_id",
                format!("步骤 ID「{id}」重复"),
                Some(id),
                None,
            ));
        }
        by_id.insert(id.to_string(), index);
        let label = step_label(step);
        let kind = step_kind_of(step);
        if !STEP_KINDS.contains(&kind) {
            diagnostics.push(diagnostic(
                "invalid_kind",
                format!("步骤「{label}」类型无效"),
                Some(id),
                None,
            ));
        }
        if kind == "agent" && text_field(step, "prompt").trim().is_empty() {
            diagnostics.push(diagnostic(
                "missing_prompt",
                format!("Agent 步骤「{label}」缺少提示词"),
                Some(id),
                None,
            ));
        }
        if kind == "artifact" && text_field(step, "artifactName").trim().is_empty() {
            diagnostics.push(diagnostic(
                "missing_artifact_name",
                format!("产物步骤「{label}」缺少产物名称"),
                Some(id),
                None,
            ));
        }
        if let Some(repairs) = step.get("maxRepairs").filter(|value| !value.is_null()) {
            let valid = integer_value(repairs)
                .map(|number| (0..=MAX_REPAIRS).contains(&number))
                .unwrap_or(false);
            if !valid {
                diagnostics.push(diagnostic(
                    "invalid_repair_budget",
                    format!("步骤「{label}」的 maxRepairs 必须在 0~2 之间"),
                    Some(id),
                    None,
                ));
            }
        }
        if let Some(schema) = step.get("outputSchema").filter(|value| !value.is_null()) {
            if let Some(error) = validate_schema(schema, step) {
                diagnostics.push(error);
            }
        }
    }

    for step in &steps {
        let id = step_id_of(step);
        for dependency in depends_on_of(step) {
            if dependency == id {
                diagnostics.push(diagnostic(
                    "self_dependency",
                    format!("步骤「{id}」不能依赖自己"),
                    Some(id),
                    Some(dependency.as_str()),
                ));
            } else if !by_id.contains_key(&dependency) {
                diagnostics.push(diagnostic(
                    "missing_dependency",
                    format!("步骤「{id}」依赖不存在的步骤 {dependency}"),
                    Some(id),
                    Some(dependency.as_str()),
                ));
            }
        }
    }

    let mut indegree: HashMap<String, usize> = HashMap::new();
    let mut outgoing: HashMap<String, Vec<String>> = HashMap::new();
    for step in &steps {
        indegree.insert(step_id_of(step).to_string(), 0);
    }
    for step in &steps {
        let id = step_id_of(step).to_string();
        for dependency in depends_on_of(step) {
            if dependency == id || !by_id.contains_key(&dependency) {
                continue;
            }
            *indegree.entry(id.clone()).or_insert(0) += 1;
            outgoing.entry(dependency).or_default().push(id.clone());
        }
    }
    let mut queue: VecDeque<String> = steps
        .iter()
        .map(|step| step_id_of(step).to_string())
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();
    let mut topological_order: Vec<String> = Vec::new();
    while let Some(id) = queue.pop_front() {
        if let Some(nexts) = outgoing.get(&id) {
            for next in nexts {
                let remaining = {
                    let entry = indegree.entry(next.clone()).or_insert(0);
                    *entry = entry.saturating_sub(1);
                    *entry
                };
                if remaining == 0 {
                    queue.push_back(next.clone());
                }
            }
        }
        topological_order.push(id);
    }
    if topological_order.len() != steps.len() {
        let cyclic: Vec<String> = steps
            .iter()
            .map(|step| step_id_of(step).to_string())
            .filter(|id| !topological_order.contains(id))
            .collect();
        for id in &cyclic {
            diagnostics.push(diagnostic(
                "cycle",
                format!("步骤「{id}」位于依赖环中"),
                Some(id),
                None,
            ));
        }
    }

    // 深度从 1 开始，仅用于计算最大并行度；图形布局另用 compute_step_depths（0 起始）。
    let mut depth: HashMap<String, usize> = HashMap::new();
    for id in &topological_order {
        let dependencies = by_id
            .get(id)
            .map(|index| depends_on_of(&steps[*index]))
            .unwrap_or_default();
        let value = if dependencies.is_empty() {
            1
        } else {
            dependencies
                .iter()
                .map(|dependency| depth.get(dependency).copied().unwrap_or(0) + 1)
                .max()
                .unwrap_or(1)
        };
        depth.insert(id.clone(), value);
    }
    let mut width_by_depth: HashMap<usize, usize> = HashMap::new();
    for value in depth.values() {
        *width_by_depth.entry(*value).or_insert(0) += 1;
    }
    let max_parallelism = width_by_depth.values().copied().max().unwrap_or(0);

    WorkflowAnalysis {
        valid: diagnostics.is_empty(),
        diagnostics,
        topological_order,
        max_parallelism,
    }
}

/// 最长路分层：无依赖第 0 层，否则 max(依赖层)+1；环上节点回退第 0 层。
pub fn compute_step_depths(value: &Value) -> HashMap<String, usize> {
    let steps = steps_of(value);
    let mut by_id: HashMap<String, &Value> = HashMap::new();
    for step in &steps {
        by_id.insert(step_id_of(step).to_string(), *step);
    }
    let mut depths: HashMap<String, usize> = HashMap::new();
    let mut visiting: HashSet<String> = HashSet::new();

    fn depth_of(
        id: &str,
        by_id: &HashMap<String, &Value>,
        depths: &mut HashMap<String, usize>,
        visiting: &mut HashSet<String>,
    ) -> usize {
        if let Some(cached) = depths.get(id) {
            return *cached;
        }
        if !visiting.insert(id.to_string()) {
            return 0;
        }
        let mut depth = 0;
        if let Some(step) = by_id.get(id) {
            for dependency in depends_on_of(step) {
                if by_id.contains_key(&dependency) {
                    depth = depth.max(depth_of(&dependency, by_id, depths, visiting) + 1);
                }
            }
        }
        visiting.remove(id);
        depths.insert(id.to_string(), depth);
        depth
    }

    for step in &steps {
        let id = step_id_of(step);
        depth_of(id, &by_id, &mut depths, &mut visiting);
    }
    depths
}

/// 步骤数组 → 按依赖分层的节点坐标（列 = 层，行 = 同层顺序）。
pub fn graph_layout(value: &Value) -> Vec<GraphNode> {
    let depths = compute_step_depths(value);
    let mut layer_index: HashMap<usize, usize> = HashMap::new();
    let mut nodes = Vec::new();
    for step in steps_of(value) {
        let id = step_id_of(step).to_string();
        let depth = depths.get(&id).copied().unwrap_or(0);
        let row = layer_index.entry(depth).or_insert(0);
        let y_index = *row;
        *row += 1;
        nodes.push(GraphNode {
            id,
            x: LAYOUT_ORIGIN + depth as f32 * LAYER_GAP,
            y: LAYOUT_ORIGIN + y_index as f32 * ROW_GAP,
            depth,
        });
    }
    nodes
}

/// 由 dependsOn 展开的依赖边（source=被依赖步，target=依赖步），过滤悬空与自环。
pub fn graph_edges(value: &Value) -> Vec<(String, String)> {
    let ids: HashSet<String> = step_ids(value).into_iter().collect();
    let mut edges = Vec::new();
    for step in steps_of(value) {
        let target = step_id_of(step);
        for dependency in depends_on_of(step) {
            if dependency != target && ids.contains(&dependency) {
                edges.push((dependency, target.to_string()));
            }
        }
    }
    edges
}

/// 生成不冲突的步骤 id：step-1、step-2…
pub fn next_step_id(value: &Value, base: &str) -> String {
    let ids: HashSet<String> = step_ids(value).into_iter().collect();
    let mut index = 1;
    loop {
        let candidate = format!("{base}-{index}");
        if !ids.contains(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

/// 图形编辑：重命名步骤 id，并同步更新其他步骤对它的依赖。
pub fn rename_step(value: &Value, old_id: &str, raw_new_id: &str) -> Result<(Value, String), String> {
    let new_id = crate::flow_library::sanitize_step_id(raw_new_id);
    if new_id.is_empty() {
        return Err("步骤 ID 不能为空".into());
    }
    if new_id == old_id {
        return Ok((value.clone(), new_id));
    }
    let mut next = value.clone();
    let steps = next
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?;
    let existing: Vec<String> = steps
        .iter()
        .map(|step| step_id_of(step).to_string())
        .collect();
    if !existing.iter().any(|id| id == old_id) {
        return Err(format!("找不到步骤：{old_id}"));
    }
    if existing.iter().any(|id| id == &new_id) {
        return Err(format!("ID「{new_id}」已被占用"));
    }
    for step in steps.iter_mut() {
        if step_id_of(step) == old_id {
            if let Some(object) = step.as_object_mut() {
                object.insert("id".into(), Value::String(new_id.clone()));
            }
        }
        if let Some(dependencies) = step.get_mut("dependsOn").and_then(Value::as_array_mut) {
            for dependency in dependencies.iter_mut() {
                if dependency.as_str() == Some(old_id) {
                    *dependency = Value::String(new_id.clone());
                }
            }
        }
    }
    Ok((next, new_id))
}

fn find_step_mut<'a>(value: &'a mut Value, step_id: &str) -> Result<&'a mut Value, String> {
    value
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?
        .iter_mut()
        .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        .ok_or_else(|| format!("找不到步骤：{step_id}"))
}

/// 图形编辑：设置步骤的字符串字段（name/prompt/agent/model/thinking/content/artifactName/artifactType/kind/description）。
pub fn set_step_string(value: &Value, step_id: &str, field: &str, text: &str) -> Result<Value, String> {
    if !STRING_FIELDS.contains(&field) {
        return Err(format!("不支持的步骤字段：{field}"));
    }
    let mut next = value.clone();
    let step = find_step_mut(&mut next, step_id)?;
    let object = step
        .as_object_mut()
        .ok_or_else(|| "步骤定义必须是对象".to_string())?;
    object.insert(field.into(), Value::String(text.to_string()));
    Ok(next)
}

/// 图形编辑：maxRepairs 输入收敛——空移除、整数写入（越界由诊断兜底）、非整数忽略。
pub fn set_step_max_repairs(value: &Value, step_id: &str, raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    let mut next = value.clone();
    let step = find_step_mut(&mut next, step_id)?;
    let object = step
        .as_object_mut()
        .ok_or_else(|| "步骤定义必须是对象".to_string())?;
    if trimmed.is_empty() {
        object.remove("maxRepairs");
        return Ok(next);
    }
    if let Some(number) = trimmed
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && number.fract() == 0.0)
    {
        object.insert("maxRepairs".into(), json!(number as i64));
    }
    Ok(next)
}

/// 图形编辑：outputSchema 以 JSON 文本写入；空移除，非法 JSON 报错且不写入。
pub fn set_step_output_schema(value: &Value, step_id: &str, raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    let mut next = value.clone();
    let step = find_step_mut(&mut next, step_id)?;
    let object = step
        .as_object_mut()
        .ok_or_else(|| "步骤定义必须是对象".to_string())?;
    if trimmed.is_empty() {
        object.remove("outputSchema");
        return Ok(next);
    }
    let parsed: Value =
        serde_json::from_str(trimmed).map_err(|_| "outputSchema 不是合法 JSON".to_string())?;
    object.insert("outputSchema".into(), parsed);
    Ok(next)
}

/// 图形编辑：新增一条依赖（已存在则不变；拒绝自依赖与未知步骤）。
pub fn add_step_dependency(value: &Value, step_id: &str, dep: &str) -> Result<Value, String> {
    if step_id == dep {
        return Err("步骤不能依赖自身".into());
    }
    let ids = step_ids(value);
    if !ids.iter().any(|id| id == dep) {
        return Err(format!("找不到步骤：{dep}"));
    }
    if !ids.iter().any(|id| id == step_id) {
        return Err(format!("找不到步骤：{step_id}"));
    }
    let current: Vec<String> = value
        .get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| {
            steps
                .iter()
                .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        })
        .map(depends_on_of)
        .unwrap_or_default();
    if current.iter().any(|item| item == dep) {
        return Ok(value.clone());
    }
    let mut dependencies = current;
    dependencies.push(dep.to_owned());
    crate::flow_library::set_step_dependencies(value, step_id, &dependencies)
}

/// 图形编辑：移除一条依赖（不存在则不变）。
pub fn remove_step_dependency(value: &Value, step_id: &str, dep: &str) -> Result<Value, String> {
    let current: Vec<String> = value
        .get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| {
            steps
                .iter()
                .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        })
        .map(depends_on_of)
        .unwrap_or_default();
    let remaining: Vec<String> = current.into_iter().filter(|item| item != dep).collect();
    crate::flow_library::set_step_dependencies(value, step_id, &remaining)
}

/// 默认运行参数输入：与 Tauri 版 `parameterDefault` 一致（字符串原样，其余 JSON，布尔缺省 "false"）。
pub fn default_parameter_inputs(value: &Value) -> BTreeMap<String, String> {
    let mut inputs = BTreeMap::new();
    let Some(parameters) = value.get("parameters").and_then(Value::as_object) else {
        return inputs;
    };
    for (name, parameter) in parameters {
        let raw = match parameter.get("default").filter(|item| !item.is_null()) {
            Some(Value::String(text)) => text.clone(),
            Some(other) => serde_json::to_string(other).unwrap_or_default(),
            None => {
                if parameter.get("type").and_then(Value::as_str) == Some("boolean") {
                    "false".to_string()
                } else {
                    String::new()
                }
            }
        };
        inputs.insert(name.clone(), raw);
    }
    inputs
}

/// 校验并解析运行参数；错误文案与 Tauri 版一致。
pub fn parse_workflow_parameters(
    value: &Value,
    inputs: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Value>, String> {
    let mut args = BTreeMap::new();
    let Some(parameters) = value.get("parameters").and_then(Value::as_object) else {
        return Ok(args);
    };
    for (name, parameter) in parameters {
        let raw = inputs
            .get(name)
            .map(String::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let required = parameter
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default = parameter.get("default").filter(|item| !item.is_null());
        if raw.is_empty() {
            if required {
                return Err(format!("请填写必填参数「{name}」"));
            }
            if let Some(default) = default {
                args.insert(name.clone(), default.clone());
            }
            continue;
        }
        let parameter_type = parameter
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("string");
        let parsed = match parameter_type {
            "number" => {
                let number: f64 = raw
                    .parse()
                    .map_err(|_| format!("参数「{name}」格式无效"))?;
                serde_json::Number::from_f64(number)
                    .map(Value::Number)
                    .ok_or_else(|| format!("参数「{name}」格式无效"))?
            }
            "integer" => {
                let number: f64 = raw
                    .parse()
                    .map_err(|_| format!("参数「{name}」格式无效"))?;
                if !number.is_finite()
                    || number.fract() != 0.0
                    || number < i64::MIN as f64
                    || number > i64::MAX as f64
                {
                    return Err(format!("参数「{name}」格式无效"));
                }
                Value::Number(serde_json::Number::from(number as i64))
            }
            "boolean" => match raw.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => return Err(format!("参数「{name}」格式无效")),
            },
            "object" | "array" | "json" => {
                serde_json::from_str(&raw).map_err(|_| format!("参数「{name}」格式无效"))?
            }
            _ => Value::String(raw),
        };
        args.insert(name.clone(), parsed);
    }
    Ok(args)
}

/// 把编译好的脚本写进 `<cwd>/.pi/workflows/pending/`，返回相对 cwd 的路径。
pub fn write_pending_script(cwd: &str, name: &str, script: &str) -> Result<String, String> {
    if cwd.trim().is_empty() {
        return Err("项目工作区为空，无法写入待执行脚本".into());
    }
    let safe = crate::flow_library::sanitize_step_id(name);
    if safe.is_empty() {
        return Err("脚本名称不能为空".into());
    }
    let dir = Path::new(cwd).join(".pi").join("workflows").join("pending");
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建待执行脚本目录失败：{error}"))?;
    let path = dir.join(format!("{safe}.js"));
    std::fs::write(&path, script).map_err(|error| format!("写入待执行脚本失败：{error}"))?;
    Ok(format!(".pi/workflows/pending/{safe}.js"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunPlan {
    pub compiled: CompiledWorkflow,
    /// 相对 cwd 的待执行脚本路径。
    pub script_path: String,
    /// 交给当前会话的 `/workflows exec ...` 命令。
    pub command: String,
}

/// 一次完整的「DAG → 动态工作流」启动准备：编译、解析默认参数、写待执行脚本、拼命令。
pub fn plan_workflow_run(
    value: &Value,
    file_name: &str,
    cwd: &str,
    stamp: u128,
) -> Result<WorkflowRunPlan, String> {
    let inputs = default_parameter_inputs(value);
    plan_workflow_run_with_inputs(value, file_name, cwd, stamp, &inputs)
}

/// 与 [`plan_workflow_run`] 相同，但使用调用方传入的参数输入（运行前参数弹窗）。
pub fn plan_workflow_run_with_inputs(
    value: &Value,
    file_name: &str,
    cwd: &str,
    stamp: u128,
    inputs: &std::collections::BTreeMap<String, String>,
) -> Result<WorkflowRunPlan, String> {
    let compiled = compile_workflow_to_script(value)?;
    let args = parse_workflow_parameters(value, inputs)?;
    let script_name = format!("wf-{}-{}", crate::flow_library::sanitize_step_id(file_name), stamp);
    let script_path = write_pending_script(cwd, &script_name, &compiled.script)?;
    let args_json = if args.is_empty() {
        String::new()
    } else {
        format!(" {}", serde_json::to_string(&args).unwrap_or_default())
    };
    let command = format!("/workflows exec {script_path}{args_json}");
    Ok(WorkflowRunPlan {
        compiled,
        script_path,
        command,
    })
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

fn escape_template(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '$' => {
                if chars.peek() == Some(&'{') {
                    out.push_str("\\$");
                } else {
                    out.push('$');
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// 把 prompt/content 渲染成 JS 模板字符串：静态片段转义，`{{name}}` 变成运行时取 `args` 的表达式。
fn render_template(text: &str) -> String {
    let mut out = String::from("`");
    let mut last = 0;
    let Some(pattern) = template_pattern() else {
        return text.to_string();
    };
    for captures in pattern.captures_iter(text) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        out.push_str(&escape_template(&text[last..whole.start()]));
        let key = captures.get(1).map(|item| item.as_str()).unwrap_or("");
        out.push_str(&format!("${{String(args?.[{}] ?? \"\")}}", json_string(key)));
        last = whole.end();
    }
    out.push_str(&escape_template(&text[last..]));
    out.push('`');
    out
}

fn step_variable(steps: &[&Value], step: &Value) -> String {
    let index = steps
        .iter()
        .position(|item| std::ptr::eq(*item, step))
        .unwrap_or(0);
    let cleaned: String = step_id_of(step)
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("s{index}_{cleaned}")
}

fn agent_options(step: &Value) -> String {
    let label = step_label(step);
    let mut parts: Vec<(String, String)> = Vec::new();
    parts.push(("label".into(), json_string(&label)));
    parts.push(("phase".into(), json_string(&label)));
    if let Some(schema) = step.get("outputSchema").filter(|item| !item.is_null()) {
        parts.push((
            "schema".into(),
            serde_json::to_string(schema).unwrap_or_else(|_| "null".into()),
        ));
    }
    let agent = text_field(step, "agent").trim();
    if !agent.is_empty() {
        parts.push(("agentType".into(), json_string(agent)));
    }
    let model = text_field(step, "model").trim();
    if !model.is_empty() {
        parts.push(("model".into(), json_string(model)));
    }
    let thinking = text_field(step, "thinking").trim();
    if !thinking.is_empty() {
        parts.push(("thinking".into(), json_string(thinking)));
    }
    let body = parts
        .into_iter()
        .map(|(key, value)| format!("{}:{}", json_string(&key), value))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{body}}}")
}

fn dependency_refs(step: &Value, variables: &HashMap<String, String>) -> Vec<(String, String)> {
    depends_on_of(step)
        .into_iter()
        .filter_map(|dependency| {
            variables
                .get(&dependency)
                .map(|variable| (dependency, variable.clone()))
        })
        .collect()
}

fn step_expression(step: &Value, variables: &HashMap<String, String>) -> Result<String, String> {
    let deps = dependency_refs(step, variables);
    match step_kind_of(step) {
        "agent" => Ok(format!(
            "agent({}, {})",
            render_template(text_field(step, "prompt")),
            agent_options(step)
        )),
        "report" => {
            let entries = deps
                .iter()
                .map(|(id, variable)| format!("{}: {variable}", json_string(id)))
                .collect::<Vec<_>>()
                .join(", ");
            Ok(format!("JSON.stringify({{ {entries} }}, null, 2)"))
        }
        "join" => {
            let entries = deps
                .iter()
                .map(|(id, variable)| format!("{}: {variable}", json_string(id)))
                .collect::<Vec<_>>()
                .join(", ");
            Ok(format!("{{ {entries} }}"))
        }
        "artifact" => {
            let fallback = deps
                .first()
                .map(|(_, variable)| variable.clone())
                .unwrap_or_else(|| "null".into());
            let content = match step.get("content").and_then(Value::as_str) {
                Some(content) if !content.is_empty() => render_template(content),
                _ => fallback,
            };
            let name = {
                let artifact = text_field(step, "artifactName").trim();
                let step_name = step_name_of(step).trim();
                if !artifact.is_empty() {
                    artifact.to_string()
                } else if !step_name.is_empty() {
                    step_name.to_string()
                } else {
                    step_id_of(step).to_string()
                }
            };
            let artifact_type = step
                .get("artifactType")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| "markdown".into());
            Ok(format!(
                "{{ name: {}, type: {}, content: {content} }}",
                json_string(&name),
                json_string(&artifact_type)
            ))
        }
        other => Err(format!("unsupported step kind: {other}")),
    }
}

fn normalize_meta_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join("_")
}

/// 编译 DAG 定义为可执行脚本（omp-dynamic-workflows）。定义不合法时直接返回中文错误。
pub fn compile_workflow_to_script(value: &Value) -> Result<CompiledWorkflow, String> {
    let analysis = analyze_workflow_definition(value);
    if !analysis.valid {
        let detail = analysis
            .diagnostics
            .iter()
            .map(|item| item.message.clone())
            .collect::<Vec<_>>()
            .join("；");
        return Err(format!("工作流定义不合法：{detail}"));
    }
    let steps = steps_of(value);
    let depths = compute_step_depths(value);
    let mut layers: BTreeMap<usize, Vec<&Value>> = BTreeMap::new();
    for step in &steps {
        let depth = depths.get(step_id_of(step)).copied().unwrap_or(0);
        layers.entry(depth).or_default().push(*step);
    }
    let ordered_depths: Vec<usize> = layers.keys().copied().collect();
    let layer_title = |depth: usize| -> String {
        if let Some(first) = layers.get(&depth).and_then(|layer| layer.first()) {
            let name = step_name_of(first).trim();
            if !name.is_empty() {
                return name.to_string();
            }
            let id = step_id_of(first);
            if !id.is_empty() {
                return id.to_string();
            }
        }
        format!("phase-{}", depth + 1)
    };

    let name_source = value
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| value.get("name").and_then(Value::as_str))
        .unwrap_or("");
    let meta_name = normalize_meta_name(name_source.trim());
    let description = value
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| value.get("name").and_then(Value::as_str).unwrap_or("").to_string());
    let phases = ordered_depths
        .iter()
        .map(|depth| format!("{{\"title\":{}}}", json_string(&layer_title(*depth))))
        .collect::<Vec<_>>()
        .join(",");
    let meta = format!(
        "{{\"name\":{},\"description\":{},\"phases\":[{phases}]}}",
        json_string(&meta_name),
        json_string(&description)
    );

    let mut warnings: Vec<String> = Vec::new();
    let mut variables: HashMap<String, String> = HashMap::new();
    let mut lines: Vec<String> = vec![
        format!("export const meta = {meta};"),
        String::new(),
        "const artifacts = [];".into(),
    ];

    for depth in &ordered_depths {
        let layer = layers.get(depth).cloned().unwrap_or_default();
        let title = layer_title(*depth);
        lines.push(format!("phase({});", json_string(&title)));
        let agent_steps: Vec<&Value> = layer
            .iter()
            .copied()
            .filter(|step| step_kind_of(step) == "agent")
            .collect();
        let non_agent_steps: Vec<&Value> = layer
            .iter()
            .copied()
            .filter(|step| step_kind_of(step) != "agent")
            .collect();
        if agent_steps.len() > MAX_LAYER_FANOUT {
            warnings.push(format!(
                "第 {} 层有 {} 个并发 agent，超过扩展上限 {}，超出的会排队执行。",
                depth + 1,
                agent_steps.len(),
                MAX_LAYER_FANOUT
            ));
        }
        if agent_steps.len() > 1 {
            let variables_list = agent_steps
                .iter()
                .map(|step| step_variable(&steps, step))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("const [{variables_list}] = await parallel(["));
            for step in &agent_steps {
                lines.push(format!("  () => {},", step_expression(step, &variables)?));
            }
            lines.push("]);".into());
        } else {
            for step in &agent_steps {
                let variable = step_variable(&steps, step);
                lines.push(format!(
                    "const {variable} = await {};",
                    step_expression(step, &variables)?
                ));
            }
        }
        for step in &non_agent_steps {
            let variable = step_variable(&steps, step);
            lines.push(format!(
                "const {variable} = {};",
                step_expression(step, &variables)?
            ));
            if step_kind_of(step) == "artifact" {
                lines.push(format!("artifacts.push({variable});"));
            }
        }
        for step in &layer {
            let variable = step_variable(&steps, step);
            variables.insert(step_id_of(step).to_string(), variable);
            if step_kind_of(step) == "agent"
                && step
                    .get("maxRepairs")
                    .and_then(integer_value)
                    .unwrap_or(0)
                    > 0
            {
                warnings.push(format!(
                    "步骤 {} 的 maxRepairs 在脚本引擎中没有对应能力，已降级为单次 schema 校验。",
                    step_id_of(step)
                ));
            }
        }
    }

    let step_entries = steps
        .iter()
        .map(|step| {
            let id = step_id_of(step);
            format!(
                "{}: {}",
                json_string(id),
                variables.get(id).cloned().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(String::new());
    lines.push(format!("return {{ steps: {{ {step_entries} }}, artifacts }};"));
    lines.push(String::new());

    Ok(CompiledWorkflow {
        script: lines.join("\n"),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition() -> Value {
        json!({
            "schemaVersion": 1,
            "name": "demo flow",
            "description": "演示 DAG",
            "steps": [
                {"id": "plan", "name": "规划", "kind": "agent", "prompt": "列步骤"},
                {"id": "research", "name": "调研", "kind": "agent", "prompt": "查资料"},
                {"id": "build", "name": "实现", "kind": "agent", "prompt": "写 {{topic}}", "dependsOn": ["plan", "research"], "maxRepairs": 1},
                {"id": "report", "name": "汇报", "kind": "report", "dependsOn": ["build"]},
                {"id": "join", "name": "汇总", "kind": "join", "dependsOn": ["plan", "build"]},
                {"id": "artifact", "name": "产物", "kind": "artifact", "dependsOn": ["build"], "artifactName": "result.md", "artifactType": "markdown", "content": "# {{topic}}"}
            ]
        })
    }

    #[test]
    fn analyzes_valid_definition_with_topology_and_parallelism() {
        let analysis = analyze_workflow_definition(&definition());
        assert!(analysis.valid, "{:?}", analysis.diagnostics);
        assert!(analysis.diagnostics.is_empty());
        assert_eq!(analysis.topological_order.first().map(String::as_str), Some("plan"));
        assert_eq!(analysis.topological_order.last().map(String::as_str), Some("artifact"));
        // plan/research 同层；build 次层；report/join/artifact 第三层 → 最大并行 3
        assert_eq!(analysis.max_parallelism, 3);
    }

    #[test]
    fn reports_structural_diagnostics() {
        let invalid = json!({
            "name": "",
            "steps": [
                {"id": "bad id", "kind": "shell"},
                {"id": "dup", "kind": "agent"},
                {"id": "dup", "kind": "agent", "prompt": "x"},
                {"id": "artifact", "kind": "artifact"},
                {"id": "repair", "kind": "agent", "prompt": "x", "maxRepairs": 3},
                {"id": "schema1", "kind": "agent", "prompt": "x", "outputSchema": {"type": "object", "properties": {"a": {"type": "string"}}}},
                {"id": "schema2", "kind": "agent", "prompt": "x", "outputSchema": {"type": "object", "additionalProperties": false, "properties": {"a": {"type": "string"}}, "required": ["b"]}},
                {"id": "schema3", "kind": "agent", "prompt": "x", "outputSchema": {"type": "array"}},
                {"id": "schema4", "kind": "agent", "prompt": "x", "outputSchema": {"type": "bogus"}},
                {"id": "missing", "kind": "agent", "prompt": "x", "dependsOn": ["ghost"]},
                {"id": "self", "kind": "agent", "prompt": "x", "dependsOn": ["self"]}
            ]
        });
        let analysis = analyze_workflow_definition(&invalid);
        assert!(!analysis.valid);
        let codes: Vec<&str> = analysis.diagnostics.iter().map(|item| item.code.as_str()).collect();
        for expected in [
            "empty_name",
            "invalid_id",
            "invalid_kind",
            "duplicate_id",
            "missing_prompt",
            "missing_artifact_name",
            "invalid_repair_budget",
            "invalid_schema",
            "missing_dependency",
            "self_dependency",
        ] {
            assert!(codes.contains(&expected), "缺少诊断 {expected}: {codes:?}");
        }
        let schema_messages: Vec<&str> = analysis
            .diagnostics
            .iter()
            .filter(|item| item.code == "invalid_schema")
            .map(|item| item.message.as_str())
            .collect();
        assert!(schema_messages.iter().any(|text| text.contains("additionalProperties=false")));
        assert!(schema_messages.iter().any(|text| text.contains("required 字段 b 未定义")));
        assert!(schema_messages.iter().any(|text| text.contains("缺少 items")));
        assert!(schema_messages.iter().any(|text| text.contains("type 无效")));
    }

    #[test]
    fn detects_cycles_and_empty_steps() {
        let cycle = json!({"name": "c", "steps": [
            {"id": "a", "kind": "agent", "prompt": "x", "dependsOn": ["b"]},
            {"id": "b", "kind": "agent", "prompt": "x", "dependsOn": ["a"]}
        ]});
        let analysis = analyze_workflow_definition(&cycle);
        assert!(!analysis.valid);
        assert_eq!(analysis.diagnostics.iter().filter(|item| item.code == "cycle").count(), 2);
        assert!(analysis.topological_order.is_empty());

        let empty = json!({"name": "e", "steps": []});
        let analysis = analyze_workflow_definition(&empty);
        assert!(analysis.diagnostics.iter().any(|item| item.code == "empty_steps"));
        // 环上节点不能死循环：回退深度仍能返回（与 Tauri 版最长路递归一致）。
        let depths = compute_step_depths(&cycle);
        assert_eq!(depths.len(), 2);
    }

    #[test]
    fn computes_depths_and_layer_layout() {
        let depths = compute_step_depths(&definition());
        assert_eq!(depths.get("plan"), Some(&0));
        assert_eq!(depths.get("research"), Some(&0));
        assert_eq!(depths.get("build"), Some(&1));
        assert_eq!(depths.get("report"), Some(&2));
        assert_eq!(depths.get("join"), Some(&2));
        assert_eq!(depths.get("artifact"), Some(&2));

        let nodes = graph_layout(&definition());
        let plan = nodes.iter().find(|node| node.id == "plan").unwrap();
        let research = nodes.iter().find(|node| node.id == "research").unwrap();
        let build = nodes.iter().find(|node| node.id == "build").unwrap();
        let report = nodes.iter().find(|node| node.id == "report").unwrap();
        assert_eq!(plan.x, LAYOUT_ORIGIN);
        assert_eq!(build.x, LAYOUT_ORIGIN + LAYER_GAP);
        assert_eq!(report.x, LAYOUT_ORIGIN + LAYER_GAP * 2.0);
        assert_eq!(report.y, plan.y);
        assert!(research.y > plan.y);
        let edges = graph_edges(&definition());
        assert!(edges.contains(&("plan".into(), "build".into())));
        assert!(edges.contains(&("research".into(), "build".into())));
        assert!(!edges.iter().any(|(source, target)| source == target));
        assert_eq!(next_step_id(&definition(), "step"), "step-1");
    }

    #[test]
    fn edits_steps_and_dependencies() {
        let value = definition();
        let (renamed, id) = rename_step(&value, "plan", "plan-2").unwrap();
        assert_eq!(id, "plan-2");
        assert_eq!(renamed["steps"][0]["id"], "plan-2");
        let build = renamed["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == "build")
            .unwrap();
        assert_eq!(build["dependsOn"], json!(["plan-2", "research"]));
        assert!(rename_step(&value, "plan", "build").unwrap_err().contains("已被占用"));
        assert!(rename_step(&value, "plan", "!!!").is_err());
        assert!(rename_step(&value, "ghost", "x").is_err());

        let updated = set_step_string(&value, "plan", "prompt", "新提示").unwrap();
        assert_eq!(updated["steps"][0]["prompt"], "新提示");
        assert!(set_step_string(&value, "plan", "dependsOn", "x").is_err());

        let repairs = set_step_max_repairs(&updated, "plan", "2").unwrap();
        assert_eq!(repairs["steps"][0]["maxRepairs"], json!(2));
        let repaired_cleared = set_step_max_repairs(&repairs, "plan", " ").unwrap();
        assert!(repaired_cleared["steps"][0].get("maxRepairs").is_none());
        let repaired_ignored = set_step_max_repairs(&updated, "plan", "abc").unwrap();
        assert!(repaired_ignored["steps"][0].get("maxRepairs").is_none());
        let repaired_float = set_step_max_repairs(&updated, "plan", "1.0").unwrap();
        assert_eq!(repaired_float["steps"][0]["maxRepairs"], json!(1));

        let schema = set_step_output_schema(&updated, "plan", "{\"type\":\"string\"}").unwrap();
        assert_eq!(schema["steps"][0]["outputSchema"]["type"], "string");
        assert!(set_step_output_schema(&updated, "plan", "{bad").is_err());
        let cleared = set_step_output_schema(&schema, "plan", "").unwrap();
        assert!(cleared["steps"][0].get("outputSchema").is_none());

        let linked = add_step_dependency(&updated, "research", "build").unwrap();
        assert_eq!(linked["steps"][1]["dependsOn"], json!(["build"]));
        assert!(add_step_dependency(&updated, "research", "research").is_err());
        assert!(add_step_dependency(&updated, "research", "ghost").is_err());
        let unlinked = remove_step_dependency(&updated, "build", "plan").unwrap();
        let build = unlinked["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == "build")
            .unwrap();
        assert_eq!(build["dependsOn"], json!(["research"]));
    }

    #[test]
    fn compiles_dag_to_dynamic_workflow_script() {
        let compiled = compile_workflow_to_script(&definition()).unwrap();
        let script = &compiled.script;
        assert!(script.starts_with("export const meta = {\"name\":\"demo_flow\",\"description\":\"演示 DAG\",\"phases\":[{\"title\":\"规划\"},{\"title\":\"实现\"},{\"title\":\"汇报\"}]};"));
        assert!(script.contains("const artifacts = [];"));
        assert!(script.contains("phase(\"规划\");"));
        assert!(script.contains("const [s0_plan, s1_research] = await parallel(["));
        assert!(script.contains("() => agent(`列步骤`, {\"label\":\"规划\",\"phase\":\"规划\"}),"));
        assert!(script.contains("const s2_build = await agent(`写 ${String(args?.[\"topic\"] ?? \"\")}`, {\"label\":\"实现\",\"phase\":\"实现\"})"));
        assert!(script.contains("const s3_report = JSON.stringify({ \"build\": s2_build }, null, 2);"));
        assert!(script.contains("const s4_join = { \"plan\": s0_plan, \"build\": s2_build };"));
        assert!(script.contains("const s5_artifact = { name: \"result.md\", type: \"markdown\", content: `# ${String(args?.[\"topic\"] ?? \"\")}` };"));
        assert!(script.contains("artifacts.push(s5_artifact);"));
        assert!(script.contains("return { steps: { \"plan\": s0_plan, \"research\": s1_research, \"build\": s2_build, \"report\": s3_report, \"join\": s4_join, \"artifact\": s5_artifact }, artifacts };"));
        assert!(compiled.warnings.iter().any(|warning| warning.contains("maxRepairs")));
    }

    #[test]
    fn compile_rejects_invalid_and_warns_on_fanout() {
        let invalid = json!({"name": "x", "steps": [{"id": "a", "kind": "agent", "prompt": ""}]});
        let error = compile_workflow_to_script(&invalid).unwrap_err();
        assert!(error.starts_with("工作流定义不合法："));
        assert!(error.contains("缺少提示词"));

        let mut steps = Vec::new();
        for index in 0..17 {
            steps.push(json!({"id": format!("s{index}"), "kind": "agent", "prompt": "x"}));
        }
        let wide = json!({"name": "wide", "steps": steps});
        let compiled = compile_workflow_to_script(&wide).unwrap();
        assert!(compiled.warnings.iter().any(|warning| warning.contains("超过扩展上限 16")));
        assert!(compiled.script.contains("await parallel(["));
    }

    #[test]
    fn parameter_defaults_and_parsing() {
        let value = json!({
            "name": "p",
            "steps": [{"id": "a", "kind": "agent", "prompt": "x"}],
            "parameters": {
                "topic": {"type": "string", "required": true, "default": "rust"},
                "count": {"type": "integer", "default": 3},
                "flag": {"type": "boolean", "required": true},
                "payload": {"type": "object"}
            }
        });
        let defaults = default_parameter_inputs(&value);
        assert_eq!(defaults.get("topic").map(String::as_str), Some("rust"));
        assert_eq!(defaults.get("count").map(String::as_str), Some("3"));
        assert_eq!(defaults.get("flag").map(String::as_str), Some("false"));
        assert_eq!(defaults.get("payload").map(String::as_str), Some(""));
        let args = parse_workflow_parameters(&value, &defaults).unwrap();
        assert_eq!(args.get("topic"), Some(&json!("rust")));
        assert_eq!(args.get("count"), Some(&json!(3)));
        assert_eq!(args.get("flag"), Some(&json!(false)));
        assert!(!args.contains_key("payload"));

        let mut inputs = defaults.clone();
        inputs.insert("count".into(), "1.5".into());
        assert_eq!(parse_workflow_parameters(&value, &inputs).unwrap_err(), "参数「count」格式无效");
        let mut missing = defaults.clone();
        missing.insert("topic".into(), "".into());
        assert_eq!(parse_workflow_parameters(&value, &missing).unwrap_err(), "请填写必填参数「topic」");
        let mut payload = defaults.clone();
        payload.insert("payload".into(), "{\"a\":1}".into());
        assert_eq!(parse_workflow_parameters(&value, &payload).unwrap().get("payload"), Some(&json!({"a": 1})));
    }

    #[test]
    fn writes_pending_script_under_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path().display().to_string();
        let relative = write_pending_script(&cwd, "wf-demo-123", "return 1;\n").unwrap();
        assert_eq!(relative, ".pi/workflows/pending/wf-demo-123.js");
        let content = std::fs::read_to_string(temp.path().join(&relative)).unwrap();
        assert_eq!(content, "return 1;\n");
        assert!(write_pending_script("", "x", "y").is_err());
        assert!(write_pending_script(&cwd, "!!!", "y").is_err());
    }

    #[test]
    fn plans_dynamic_workflow_run_command() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path().display().to_string();
        let value = json!({
            "name": "demo flow",
            "steps": [
                {"id": "plan", "name": "规划", "kind": "agent", "prompt": "列步骤 {{topic}}"}
            ],
            "parameters": {
                "topic": {"type": "string", "required": true, "default": "rust"},
                "flag": {"type": "boolean", "required": true}
            }
        });
        let plan = plan_workflow_run(&value, "demo-flow", &cwd, 42).unwrap();
        assert_eq!(plan.script_path, ".pi/workflows/pending/wf-demo-flow-42.js");
        assert_eq!(
            plan.command,
            "/workflows exec .pi/workflows/pending/wf-demo-flow-42.js {\"flag\":false,\"topic\":\"rust\"}"
        );
        assert!(temp.path().join(&plan.script_path).exists());
        assert!(plan.compiled.script.contains("args?.[\"topic\"]"));

        let missing_required = json!({
            "name": "demo",
            "steps": [{"id": "plan", "kind": "agent", "prompt": "x"}],
            "parameters": {"topic": {"type": "string", "required": true}}
        });
        assert_eq!(
            plan_workflow_run(&missing_required, "demo", &cwd, 43).unwrap_err(),
            "请填写必填参数「topic」"
        );
        assert!(plan_workflow_run(&value, "demo", "", 44).is_err());
    }
}

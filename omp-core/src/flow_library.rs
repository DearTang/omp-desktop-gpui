//! 流程库文件层：工作流定义校验、DAG 顺序、项目/用户文件读写、导出与摘要。
//!
//! 技能/命令/定时任务的元数据仍由会话与调度模块持有；这里只提供工作流的
//! 原生 JSON 文件操作与图形编辑器所需的纯逻辑。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::AppDirs;

pub const STEP_KINDS: [&str; 4] = ["agent", "report", "artifact", "join"];
pub const MAX_REPAIRS: u8 = 2;
pub const MAX_STEPS: usize = 64;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FlowKind {
    #[default]
    Skill,
    Command,
    Workflow,
    Schedule,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FlowScope {
    #[default]
    User,
    Project,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowEntry {
    pub id: String,
    pub kind: FlowKind,
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub scope: FlowScope,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub uses: u64,
    #[serde(default)]
    pub last_used_at: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowDraftItem {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub definition: Option<Value>,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub instruction: String,
    #[serde(rename = "createdAt")]
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowLibraryState {
    #[serde(default)]
    pub entries: Vec<FlowEntry>,
    #[serde(default)]
    pub dismissed: Vec<String>,
    #[serde(default)]
    pub pending_drafts: Vec<FlowDraftItem>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStep {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_step_kind")]
    pub kind: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub output_schema: Option<Value>,
    #[serde(default)]
    pub max_repairs: Option<u8>,
}

fn default_step_kind() -> String {
    "agent".into()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinition {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub steps: Vec<WorkflowStep>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowFile {
    pub name: String,
    pub path: String,
    pub scope: String,
    pub definition: Option<Value>,
    pub summary: String,
    pub error: Option<String>,
}

/// 把步骤名规整成允许的 id：非 `[A-Za-z0-9._-]` 连续段合并成 `-`，最长 64。
pub fn sanitize_step_id(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            if pending_dash && !out.is_empty() && out.len() < 64 {
                out.push('-');
            }
            pending_dash = false;
            if out.len() < 64 {
                out.push(ch);
            }
        } else {
            pending_dash = true;
        }
    }
    while out.ends_with('-') && out.len() > 1 {
        out.pop();
    }
    out.trim_matches('-').chars().take(64).collect()
}

pub fn sanitize_workflow_name(raw: &str) -> Result<String, String> {
    let name = sanitize_step_id(raw.trim());
    if name.is_empty() {
        return Err("流程名称不能为空，且只能包含字母、数字、点、下划线或连字符".into());
    }
    Ok(name)
}

pub fn validate_workflow_definition(value: &Value) -> Result<WorkflowDefinition, String> {
    let definition: WorkflowDefinition = serde_json::from_value(value.clone())
        .map_err(|error| format!("工作流定义格式错误：{error}"))?;
    if definition.steps.is_empty() {
        return Err("工作流至少需要一个步骤".into());
    }
    if definition.steps.len() > MAX_STEPS {
        return Err(format!("工作流步骤不能超过 {MAX_STEPS} 个"));
    }
    let mut seen = HashSet::new();
    for step in &definition.steps {
        if step.id.trim().is_empty() {
            return Err("步骤 id 不能为空".into());
        }
        if step.id != sanitize_step_id(&step.id) {
            return Err(format!(
                "步骤 id 非法（只允许字母、数字、点、下划线、连字符，最长 64）：{}",
                step.id
            ));
        }
        if !seen.insert(step.id.clone()) {
            return Err(format!("步骤 id 重复：{}", step.id));
        }
        if !STEP_KINDS.contains(&step.kind.as_str()) {
            return Err(format!(
                "步骤 {} 的类型非法：{}（可选：{}）",
                step.id,
                step.kind,
                STEP_KINDS.join(" / ")
            ));
        }
        if let Some(repairs) = step.max_repairs {
            if repairs > MAX_REPAIRS {
                return Err(format!(
                    "步骤 {} 的 maxRepairs 不能超过 {MAX_REPAIRS}",
                    step.id
                ));
            }
        }
        if let Some(schema) = &step.output_schema {
            if !schema.is_object() {
                return Err(format!("步骤 {} 的 outputSchema 必须是 JSON Schema 对象", step.id));
            }
        }
    }
    for step in &definition.steps {
        let mut deps = HashSet::new();
        for dep in &step.depends_on {
            if dep == &step.id {
                return Err(format!("步骤 {} 不能依赖自身", step.id));
            }
            if !seen.contains(dep) {
                return Err(format!("步骤 {} 依赖了不存在的步骤：{}", step.id, dep));
            }
            if !deps.insert(dep.as_str()) {
                return Err(format!("步骤 {} 重复声明依赖：{}", step.id, dep));
            }
        }
    }
    topological_order(&definition.steps)?;
    Ok(definition)
}

/// 稳定的拓扑排序；存在环时返回中文错误。
pub fn topological_order(steps: &[WorkflowStep]) -> Result<Vec<String>, String> {
    let mut indegree: HashMap<&str, usize> = HashMap::new();
    let mut edges: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut ids: Vec<&str> = Vec::new();
    for step in steps {
        indegree.insert(step.id.as_str(), 0);
        ids.push(step.id.as_str());
    }
    for step in steps {
        for dep in &step.depends_on {
            if !indegree.contains_key(dep.as_str()) {
                return Err(format!("步骤 {} 依赖了不存在的步骤：{dep}", step.id));
            }
            edges.entry(dep.as_str()).or_default().push(step.id.as_str());
            if let Some(entry) = indegree.get_mut(step.id.as_str()) {
                *entry += 1;
            }
        }
    }
    let mut queue: VecDeque<&str> = ids
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();
    let mut order = Vec::with_capacity(steps.len());
    while let Some(id) = queue.pop_front() {
        order.push(id.to_string());
        if let Some(nexts) = edges.get(id) {
            for next in nexts {
                if let Some(entry) = indegree.get_mut(next) {
                    *entry -= 1;
                    if *entry == 0 {
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    if order.len() != steps.len() {
        return Err("工作流依赖存在环".into());
    }
    Ok(order)
}

/// 图形编辑：把某一步在定义里的顺序上移/下移一位（不改变依赖关系）。
pub fn move_step(value: &Value, index: usize, delta: i32) -> Result<Value, String> {
    let mut next = value.clone();
    let steps = next
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?;
    let target = index as i32 + delta;
    if index >= steps.len() || target < 0 || target >= steps.len() as i32 {
        return Ok(next);
    }
    steps.swap(index, target as usize);
    Ok(next)
}

/// 图形编辑：设置一步的依赖列表（自动去重、去自环）。
pub fn set_step_dependencies(
    value: &Value,
    step_id: &str,
    depends_on: &[String],
) -> Result<Value, String> {
    let mut next = value.clone();
    let steps = next
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?;
    let step = steps
        .iter_mut()
        .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        .ok_or_else(|| format!("找不到步骤：{step_id}"))?;
    let mut seen = HashSet::new();
    let deps: Vec<Value> = depends_on
        .iter()
        .filter(|dep| dep.as_str() != step_id && seen.insert((*dep).clone()))
        .map(|dep| Value::String(dep.clone()))
        .collect();
    let object = step
        .as_object_mut()
        .ok_or_else(|| "步骤定义必须是对象".to_string())?;
    object.insert("dependsOn".into(), Value::Array(deps));
    Ok(next)
}

/// 定义里的步骤 id 顺序列表；定义缺 steps 时返回空。
pub fn step_ids(value: &Value) -> Vec<String> {
    value
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(|step| step.get("id").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 图形编辑：追加一个空步骤，返回新定义与生成的步骤 id。
pub fn add_step(value: &Value, kind: &str) -> Result<(Value, String), String> {
    if !STEP_KINDS.contains(&kind) {
        return Err(format!("未知步骤类型：{kind}"));
    }
    let mut next = value.clone();
    let steps = next
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?;
    if steps.len() >= MAX_STEPS {
        return Err(format!("步骤数量已达上限 {MAX_STEPS}"));
    }
    let existing: HashSet<&str> = steps
        .iter()
        .filter_map(|step| step.get("id").and_then(Value::as_str))
        .collect();
    let mut index = 1;
    let id = loop {
        let candidate = format!("step-{index}");
        if !existing.contains(candidate.as_str()) {
            break candidate;
        }
        index += 1;
    };
    steps.push(serde_json::json!({
        "id": id,
        "name": "",
        "kind": kind,
        "prompt": "",
        "dependsOn": []
    }));
    Ok((next, id))
}

/// 图形编辑：删除一步，同时清理其他步骤对它的依赖。
pub fn remove_step(value: &Value, step_id: &str) -> Result<Value, String> {
    let mut next = value.clone();
    let steps = next
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "工作流定义缺少 steps 数组".to_string())?;
    let before = steps.len();
    steps.retain(|step| step.get("id").and_then(Value::as_str) != Some(step_id));
    if steps.len() == before {
        return Err(format!("找不到步骤：{step_id}"));
    }
    for step in steps.iter_mut() {
        if let Some(deps) = step.get_mut("dependsOn").and_then(Value::as_array_mut) {
            deps.retain(|dep| dep.as_str() != Some(step_id));
        }
    }
    Ok(next)
}

/// 图形编辑：在已有步骤之间切换一条依赖（互斥 toggle，拒绝自依赖与未知步骤）。
pub fn toggle_step_dependency(value: &Value, step_id: &str, dep: &str) -> Result<Value, String> {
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
    let mut deps: Vec<String> = value
        .get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| {
            steps
                .iter()
                .find(|step| step.get("id").and_then(Value::as_str) == Some(step_id))
        })
        .and_then(|step| step.get("dependsOn"))
        .and_then(Value::as_array)
        .map(|deps| {
            deps.iter()
                .filter_map(|dep| dep.as_str())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if let Some(position) = deps.iter().position(|item| item == dep) {
        deps.remove(position);
    } else {
        deps.push(dep.to_owned());
    }
    set_step_dependencies(value, step_id, &deps)
}

/// 单行流程摘要：标题 · N 步：a → b。
pub fn workflow_summary(value: &Value) -> String {
    match validate_workflow_definition(value) {
        Ok(definition) => {
            let title = if definition.title.trim().is_empty() {
                definition.name.trim()
            } else {
                definition.title.trim()
            };
            let order = topological_order(&definition.steps).unwrap_or_default();
            let title = if title.is_empty() { "未命名流程" } else { title };
            if order.is_empty() {
                format!("{title} · {} 步", definition.steps.len())
            } else {
                format!("{title} · {} 步：{}", definition.steps.len(), order.join(" → "))
            }
        }
        Err(error) => format!("无效工作流：{error}"),
    }
}

fn user_workflow_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join("workflows"))
}

fn project_workflow_dir(cwd: &str) -> Result<PathBuf, String> {
    if cwd.trim().is_empty() {
        return Err("项目工作区为空，无法定位流程目录".into());
    }
    Ok(Path::new(cwd).join(".pi").join("workflows"))
}

pub fn workflow_dir(dirs: &AppDirs, scope: FlowScope, cwd: &str) -> Result<PathBuf, String> {
    match scope {
        FlowScope::User => user_workflow_dir(dirs),
        FlowScope::Project => project_workflow_dir(cwd),
    }
}

fn load_workflow_file(path: &Path, scope: &str) -> WorkflowFile {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("workflow")
        .to_string();
    let base = WorkflowFile {
        name: name.clone(),
        path: path.display().to_string(),
        scope: scope.to_string(),
        definition: None,
        summary: String::new(),
        error: None,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            return WorkflowFile {
                error: Some(format!("读取流程文件失败：{error}")),
                ..base
            }
        }
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            return WorkflowFile {
                error: Some(format!("解析流程 JSON 失败：{error}")),
                ..base
            }
        }
    };
    match validate_workflow_definition(&value) {
        Ok(_) => WorkflowFile {
            summary: workflow_summary(&value),
            definition: Some(value),
            ..base
        },
        Err(error) => WorkflowFile {
            error: Some(error),
            definition: Some(value),
            ..base
        },
    }
}

pub fn list_workflows_in(dir: &Path, scope: &str) -> Result<Vec<WorkflowFile>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取流程目录失败：{error}")),
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        files.push(load_workflow_file(&path, scope));
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// 列出用户与当前项目两个作用域的流程文件。
pub fn list_workflows(dirs: &AppDirs, cwd: &str) -> Result<Vec<WorkflowFile>, String> {
    let mut files = list_workflows_in(&user_workflow_dir(dirs)?, "user")?;
    if !cwd.trim().is_empty() {
        files.extend(list_workflows_in(&project_workflow_dir(cwd)?, "project")?);
    }
    Ok(files)
}

/// 内置工作流模板（不落盘；用户/项目 `workflows/templates/*.json` 可覆盖同名模板）。
pub fn builtin_workflow_templates() -> Vec<(String, Value)> {
    vec![
        (
            "research".to_string(),
            serde_json::json!({
                "schemaVersion": 1,
                "name": "research",
                "title": "研究汇总",
                "description": "单步研究并输出结构化摘要。",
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
            }),
        ),
        (
            "research-summary".to_string(),
            serde_json::json!({
                "schemaVersion": 1,
                "name": "research-summary",
                "title": "并行研究 → 汇总",
                "description": "两个并行研究步骤汇总为报告（带 topic 参数）。",
                "parameters": {
                    "topic": {"type": "string", "description": "研究主题", "default": ""}
                },
                "steps": [
                    {
                        "id": "angle-a",
                        "name": "角度 A",
                        "kind": "agent",
                        "prompt": "从正反两面调研 {{topic}}，给出证据与要点。",
                        "outputSchema": {"type": "object", "properties": {"summary": {"type": "string"}}, "required": ["summary"]}
                    },
                    {
                        "id": "angle-b",
                        "name": "角度 B",
                        "kind": "agent",
                        "prompt": "调研 {{topic}} 的替代方案与风险。",
                        "outputSchema": {"type": "object", "properties": {"summary": {"type": "string"}}, "required": ["summary"]}
                    },
                    {
                        "id": "merge",
                        "name": "汇总",
                        "kind": "report",
                        "dependsOn": ["angle-a", "angle-b"],
                        "prompt": "汇总两个研究步骤的结果。"
                    }
                ]
            }),
        ),
    ]
}

fn list_template_files(dir: &Path) -> Result<Vec<(String, String, Value)>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取模板目录失败：{error}")),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if validate_workflow_definition(&value).is_err() {
            continue;
        }
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .or_else(|| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let title = value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        out.push((name, title, value));
    }
    Ok(out)
}

/// 列出模板：内置模板 + 用户/项目 `workflows/templates/*.json`；目录模板同名时覆盖内置。
/// 返回 `(名称, 标题, 定义)`，按名称排序。
pub fn list_workflow_templates(
    dirs: &AppDirs,
    cwd: &str,
) -> Result<Vec<(String, String, Value)>, String> {
    let mut map: BTreeMap<String, (String, String, Value)> = BTreeMap::new();
    for (name, value) in builtin_workflow_templates() {
        let title = value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        map.insert(name.clone(), (name, title, value));
    }
    let mut dirs_to_scan = Vec::new();
    if let Ok(dir) = user_workflow_dir(dirs) {
        dirs_to_scan.push(dir.join("templates"));
    }
    if !cwd.trim().is_empty() {
        if let Ok(dir) = project_workflow_dir(cwd) {
            dirs_to_scan.push(dir.join("templates"));
        }
    }
    for dir in dirs_to_scan {
        for (name, title, value) in list_template_files(&dir)? {
            map.insert(name.clone(), (name, title, value));
        }
    }
    Ok(map.into_values().collect())
}

pub fn save_workflow(
    dirs: &AppDirs,
    scope: FlowScope,
    cwd: &str,
    name: &str,
    value: &Value,
) -> Result<PathBuf, String> {
    let name = sanitize_workflow_name(name)?;
    validate_workflow_definition(value)?;
    let dir = workflow_dir(dirs, scope, cwd)?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建流程目录失败：{error}"))?;
    let path = dir.join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("序列化流程定义失败：{error}"))?;
    std::fs::write(&path, format!("{text}\n")).map_err(|error| format!("保存流程失败：{error}"))?;
    Ok(path)
}

pub fn delete_workflow_in(
    dirs: &AppDirs,
    scope: FlowScope,
    cwd: &str,
    name: &str,
) -> Result<(), String> {
    let name = sanitize_workflow_name(name)?;
    let dir = workflow_dir(dirs, scope, cwd)?;
    let path = dir.join(format!("{name}.json"));
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("流程文件不存在：{}", path.display()))
        }
        Err(error) => Err(format!("删除流程失败：{error}")),
    }
}

pub fn delete_workflow_file(path: &Path) -> Result<(), String> {
    if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
        return Err("只能删除 .json 流程文件".into());
    }
    std::fs::remove_file(path).map_err(|error| format!("删除流程失败：{error}"))
}

pub fn export_workflow(source: &Path, dest: &Path) -> Result<PathBuf, String> {
    if source == dest {
        return Err("导出目标不能与原文件相同".into());
    }
    let text = std::fs::read_to_string(source).map_err(|error| format!("读取流程失败：{error}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析流程 JSON 失败：{error}"))?;
    validate_workflow_definition(&value)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建导出目录失败：{error}"))?;
    }
    std::fs::write(dest, text).map_err(|error| format!("导出流程失败：{error}"))?;
    Ok(dest.to_path_buf())
}

/// 流程库条目稳定键：`kind:scope:name`。
pub fn entry_id(kind: FlowKind, scope: &str, cwd: &str, name: &str) -> String {
    let kind = match kind {
        FlowKind::Skill => "skill",
        FlowKind::Command => "command",
        FlowKind::Workflow => "workflow",
        FlowKind::Schedule => "schedule",
    };
    let scope = if scope == "project" { cwd } else { "user" };
    format!("{kind}:{scope}:{name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let dirs = AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(home),
        );
        (temp, dirs)
    }

    #[test]
    fn templates_include_builtin_and_override_from_dirs() {
        let (_temp, dirs) = temp_dirs();
        let templates = list_workflow_templates(&dirs, "").unwrap();
        assert!(templates.iter().any(|(name, _, _)| name == "research"));
        assert!(templates.iter().any(|(name, _, _)| name == "research-summary"));

        let template_dir = dirs.omp_dir().unwrap().join("workflows").join("templates");
        std::fs::create_dir_all(&template_dir).unwrap();
        std::fs::write(
            template_dir.join("custom.json"),
            r#"{"name":"custom","title":"自定义模板","steps":[{"id":"s1","kind":"agent","prompt":"do it"}]}"#,
        )
        .unwrap();
        std::fs::write(template_dir.join("broken.json"), "not json").unwrap();
        let templates = list_workflow_templates(&dirs, "").unwrap();
        let custom = templates.iter().find(|(name, _, _)| name == "custom").unwrap();
        assert_eq!(custom.1, "自定义模板");
        // 模板目录不是流程文件：list_workflows 不会把模板当流程列出。
        let workflows = list_workflows(&dirs, "").unwrap();
        assert!(workflows.iter().all(|file| file.name != "custom"));
    }

    fn definition() -> Value {
        json!({
            "name": "demo",
            "title": "演示流程",
            "steps": [
                {"id": "plan", "name": "规划", "kind": "agent", "prompt": "列步骤"},
                {"id": "build", "name": "实现", "kind": "agent", "prompt": "写代码", "dependsOn": ["plan"]},
                {"id": "report", "name": "汇报", "kind": "report", "prompt": "总结", "dependsOn": ["build"], "maxRepairs": 1}
            ]
        })
    }

    #[test]
    fn validates_and_orders_steps() {
        let value = definition();
        let parsed = validate_workflow_definition(&value).unwrap();
        assert_eq!(parsed.steps.len(), 3);
        let order = topological_order(&parsed.steps).unwrap();
        assert_eq!(order, vec!["plan", "build", "report"]);
        assert!(workflow_summary(&value).contains("plan → build → report"));
    }

    #[test]
    fn rejects_cycles_unknown_dependencies_and_bad_kind() {
        let cycle = json!({"steps": [
            {"id": "a", "kind": "agent", "dependsOn": ["b"]},
            {"id": "b", "kind": "agent", "dependsOn": ["a"]}
        ]});
        assert!(validate_workflow_definition(&cycle).unwrap_err().contains("环"));
        let unknown = json!({"steps": [{"id": "a", "kind": "agent", "dependsOn": ["x"]}]});
        assert!(validate_workflow_definition(&unknown).unwrap_err().contains("不存在"));
        let kind = json!({"steps": [{"id": "a", "kind": "shell"}]});
        assert!(validate_workflow_definition(&kind).unwrap_err().contains("类型非法"));
        let repairs = json!({"steps": [{"id": "a", "kind": "agent", "maxRepairs": 3}]});
        assert!(validate_workflow_definition(&repairs).unwrap_err().contains("maxRepairs"));
        let empty = json!({"steps": []});
        assert!(validate_workflow_definition(&empty).is_err());
    }

    #[test]
    fn step_ids_are_sanitized_and_graph_edits_work() {
        assert_eq!(sanitize_step_id(" a b/c  d "), "a-b-c-d");
        assert_eq!(sanitize_step_id("---abc---"), "abc");
        assert!(sanitize_step_id("!@#").is_empty());
        let reordered = move_step(&definition(), 1, -1).unwrap();
        assert_eq!(reordered["steps"][0]["id"], "build");
        let deps = set_step_dependencies(&definition(), "plan", &["report".into(), "plan".into(), "report".into()]).unwrap();
        assert_eq!(deps["steps"][0]["dependsOn"], json!(["report"]));
    }

    #[test]
    fn save_list_export_delete_round_trip() {
        let (temp, dirs) = temp_dirs();
        let cwd = temp.path().join("proj");
        std::fs::create_dir_all(&cwd).unwrap();
        let cwd_text = cwd.display().to_string();
        let path = save_workflow(&dirs, FlowScope::Project, &cwd_text, "demo flow", &definition()).unwrap();
        assert!(path.ends_with("demo-flow.json"));
        let files = list_workflows(&dirs, &cwd_text).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].scope, "project");
        assert!(files[0].definition.is_some());
        let dest = temp.path().join("out").join("copy.json");
        export_workflow(&path, &dest).unwrap();
        assert!(dest.exists());
        delete_workflow_file(&path).unwrap();
        assert!(!path.exists());
        assert!(delete_workflow_file(&dest.with_extension("txt")).is_err());
    }

    #[test]
    fn list_reports_invalid_json_without_failing() {
        let (temp, dirs) = temp_dirs();
        let dir = workflow_dir(&dirs, FlowScope::User, "").unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("broken.json"), "{not json").unwrap();
        let files = list_workflows(&dirs, "").unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].error.as_ref().unwrap().contains("解析"));
    }

    #[test]
    fn add_and_remove_step_cleans_dependencies() {
        let value = definition();
        let (added, id) = add_step(&value, "agent").unwrap();
        assert_eq!(id, "step-1");
        assert_eq!(step_ids(&added), vec!["plan", "build", "report", "step-1"]);
        let linked = toggle_step_dependency(&added, "step-1", "build").unwrap();
        let added_step = linked["steps"].as_array().unwrap().last().unwrap();
        assert_eq!(added_step["dependsOn"], json!(["build"]));
        let removed = remove_step(&linked, "build").unwrap();
        assert!(!step_ids(&removed).contains(&"build".to_string()));
        let report = removed["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == "report")
            .unwrap();
        assert_eq!(report["dependsOn"], json!([]));
        assert!(remove_step(&removed, "missing").is_err());
    }

    #[test]
    fn toggle_dependency_is_mutual_and_rejects_bad_input() {
        let value = definition();
        let added = toggle_step_dependency(&value, "report", "plan").unwrap();
        let report = added["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == "report")
            .unwrap();
        assert_eq!(report["dependsOn"], json!(["build", "plan"]));
        let removed = toggle_step_dependency(&added, "report", "plan").unwrap();
        let report = removed["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == "report")
            .unwrap();
        assert_eq!(report["dependsOn"], json!(["build"]));
        assert_eq!(
            toggle_step_dependency(&value, "plan", "plan").unwrap_err(),
            "步骤不能依赖自身"
        );
        assert!(toggle_step_dependency(&value, "plan", "ghost").is_err());
        assert!(add_step(&value, "unknown").is_err());
    }

    #[test]
    fn entry_id_matches_store_convention() {
        assert_eq!(entry_id(FlowKind::Workflow, "project", "/p", "a"), "workflow:/p:a");
        assert_eq!(entry_id(FlowKind::Skill, "user", "/p", "a"), "skill:user:a");
    }
}

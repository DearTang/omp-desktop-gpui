//! 流程生成（对齐 Tauri `flow-compose.ts`）：会话摘要 → 侧问提示词 → 模型回答解析为草稿。
//! 纯逻辑，不发起 RPC；侧问由桌面层走 btw 通道。

use serde_json::{json, Value};

use crate::workflow_dag;

pub const DIGEST_LIMIT: usize = 12_000;
pub const DIGEST_MESSAGE_LIMIT: usize = 1_200;
const DIGEST_HEAD_RATIO: f32 = 0.3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionDigest {
    pub text: String,
    pub messages: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposeMessage {
    pub role: String,
    pub text: String,
    /// (工具名, 是否成功)
    pub tools: Vec<(String, bool)>,
}

fn clip(text: &str, limit: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = joined.chars().collect();
    if chars.len() > limit {
        let mut out: String = chars.into_iter().take(limit).collect();
        out.push('…');
        out
    } else {
        joined
    }
}

fn digest_line(message: &ComposeMessage) -> String {
    match message.role.as_str() {
        "user" => format!("【用户】{}", clip(&message.text, DIGEST_MESSAGE_LIMIT)),
        "assistant" => {
            let mut parts = Vec::new();
            if !message.text.trim().is_empty() {
                parts.push(format!("【助手】{}", clip(&message.text, DIGEST_MESSAGE_LIMIT)));
            }
            let tools: Vec<String> = message
                .tools
                .iter()
                .take(8)
                .map(|(name, ok)| format!("{name}({})", if *ok { "完成" } else { "失败" }))
                .collect();
            if !tools.is_empty() {
                parts.push(format!("【工具】{}", tools.join("、")));
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

/// 会话 → 处理摘要：头尾都保留，中间按条数省略。
pub fn build_session_digest(messages: &[ComposeMessage], limit: usize) -> SessionDigest {
    let lines: Vec<String> = messages
        .iter()
        .map(digest_line)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return SessionDigest::default();
    }
    let head_budget = (limit as f32 * DIGEST_HEAD_RATIO) as usize;
    let tail_budget = limit.saturating_sub(head_budget);
    let mut head: Vec<String> = Vec::new();
    let mut head_size = 0usize;
    let mut index = 0usize;
    while index < lines.len() {
        let size = lines[index].chars().count() + 1;
        if head_size + size > head_budget {
            break;
        }
        head.push(lines[index].clone());
        head_size += size;
        index += 1;
    }
    if index == lines.len() {
        return SessionDigest {
            text: head.join("\n"),
            messages: lines.len(),
            truncated: false,
        };
    }
    let mut tail: Vec<String> = Vec::new();
    let mut tail_size = 0usize;
    let mut end = lines.len();
    while end > index {
        let size = lines[end - 1].chars().count() + 1;
        if tail_size + size > tail_budget {
            break;
        }
        tail.insert(0, lines[end - 1].clone());
        tail_size += size;
        end -= 1;
    }
    let omitted = end - index;
    let marker = if omitted > 0 {
        format!("…（中间省略 {omitted} 条消息）…")
    } else {
        String::new()
    };
    let covered = head.len() + tail.len();
    let mut parts = head;
    if !marker.is_empty() {
        parts.push(marker);
    }
    parts.extend(tail);
    SessionDigest {
        text: parts.join("\n"),
        messages: covered,
        truncated: true,
    }
}

pub fn build_flow_compose_prompt(digest: &SessionDigest, instruction: &str) -> String {
    let digest_text = if digest.text.is_empty() {
        "（会话里还没有可用的处理内容）"
    } else {
        digest.text.as_str()
    };
    [
        "请把这个会话里已经完成的工作沉淀成可复用的「流程」。",
        "依据只有下面两段内容：会话处理摘要，以及用户对流程用途的说明。不要编造摘要里没有的工具、命令或结论。",
        "",
        "## 会话处理摘要",
        digest_text,
        "",
        "## 用户对流程的说明",
        instruction.trim(),
        "",
        "## 输出要求",
        "判断它更适合「技能」还是「动态工作流」：",
        "- 技能：一段可复用的任务说明与步骤（单轮任务，模型按描述自动匹配）。",
        "- 动态工作流：有明确步骤依赖、需要参数或多步编排的任务。",
        "只输出一个 JSON 对象，不要解释，不要输出 JSON 之外的文字。两种形状二选一：",
        r#"{"kind":"skill","name":"lowercase-ascii-slug","title":"短标题","description":"一句话用途，将进入模型系统提示，必须具体","content":"Markdown 正文：何时使用 / 步骤 / 验证"}"#,
        r#"{"kind":"workflow","name":"lowercase-ascii-slug","title":"短标题","description":"一句话用途","definition":{"schemaVersion":1,"name":"lowercase-ascii-slug","description":"一句话用途","steps":[{"id":"step-1","kind":"agent","prompt":"自包含的执行指令"}]}}"#,
        "",
        "约束：name 只能包含小写字母、数字、点、下划线和连字符；工作流步骤 id 唯一；每个 agent 步骤的 prompt 必须自包含、可独立执行；技能正文与工作流步骤都要写成以后能直接复用的形式。",
    ]
    .join("\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowComposeError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for FlowComposeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

impl std::error::Error for FlowComposeError {}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowComposeDraft {
    pub kind: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub content: Option<String>,
    pub definition: Option<Value>,
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn base36(mut value: u128) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while value > 0 {
        out.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// 名称转 ASCII 标识符；中文等无法转写时退回时间戳兜底。
pub fn compose_slug(raw: &str) -> String {
    let lowered = raw.trim().to_lowercase();
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in lowered.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-') {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch);
        } else {
            pending_dash = true;
        }
    }
    let slug = slug
        .trim_matches(|ch| ch == '-' || ch == '.' || ch == '_')
        .chars()
        .take(60)
        .collect::<String>();
    if slug.is_empty() {
        format!("flow-{}", base36(now_ms()))
    } else {
        slug
    }
}

fn string_of(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or("")
}

fn parse_error(code: &str, message: impl Into<String>) -> FlowComposeError {
    FlowComposeError {
        code: code.to_string(),
        message: message.into(),
    }
}

/// 从模型回答里找出 JSON：优先代码块（后面的优先），其次括号平衡的裸对象。
pub fn extract_flow_compose_json(answer: &str) -> Result<Value, FlowComposeError> {
    let mut blocks: Vec<String> = Vec::new();
    let mut rest = answer;
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let after = after.strip_prefix("json").unwrap_or(after);
        let after = after.strip_prefix("JSON").unwrap_or(after);
        let after = after.trim_start();
        let Some(end) = after.find("```") else {
            break;
        };
        blocks.push(after[..end].to_string());
        rest = &after[end + 3..];
    }
    let mut candidates: Vec<&str> = blocks.iter().rev().map(String::as_str).collect();
    candidates.push(answer);
    for candidate in candidates {
        let Some(start) = candidate.find('{') else {
            continue;
        };
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        for (offset, ch) in candidate[start..].char_indices() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            match ch {
                '"' => in_string = true,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let slice = &candidate[start..start + offset + 1];
                        if let Ok(value) = serde_json::from_str::<Value>(slice) {
                            return Ok(value);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    Err(parse_error(
        "unparsable",
        "模型回答里没有可解析的 JSON 对象",
    ))
}

fn normalize_step(raw: &Value, index: usize) -> Option<Value> {
    let step = raw.as_object()?;
    let kind_raw = string_of(step.get("kind"));
    let kind = if kind_raw.is_empty() {
        "agent"
    } else {
        kind_raw
    };
    if !matches!(kind, "agent" | "report" | "artifact" | "join") {
        return None;
    }
    let id_raw = string_of(step.get("id")).trim();
    let id = if id_raw.is_empty() {
        format!("step-{}", index + 1)
    } else {
        id_raw.to_string()
    };
    let prompt = string_of(step.get("prompt")).trim().to_string();
    if kind == "agent" && prompt.is_empty() {
        return None;
    }
    let mut out = serde_json::Map::new();
    out.insert("id".into(), json!(id));
    out.insert("kind".into(), json!(kind));
    for key in ["name", "description", "agent"] {
        let text = string_of(step.get(key)).trim();
        if !text.is_empty() {
            out.insert(key.into(), json!(text));
        }
    }
    if let Some(depends) = step.get("dependsOn").and_then(Value::as_array) {
        let items: Vec<Value> = depends
            .iter()
            .filter_map(Value::as_str)
            .map(|item| json!(item))
            .collect();
        out.insert("dependsOn".into(), Value::Array(items));
    }
    if !prompt.is_empty() {
        out.insert("prompt".into(), json!(prompt));
    }
    Some(Value::Object(out))
}

/// 模型回答 → 待审核草稿；结构不合法时报错（不猜测、不静默兜底）。
pub fn parse_flow_compose_answer(answer: &str) -> Result<FlowComposeDraft, FlowComposeError> {
    let value = extract_flow_compose_json(answer)?;
    let root = value
        .as_object()
        .ok_or_else(|| parse_error("unparsable", "JSON 根节点不是对象"))?;
    let kind = string_of(root.get("kind"));
    let title = string_of(root.get("title")).trim().to_string();
    let description = string_of(root.get("description")).trim().to_string();
    let raw_name = string_of(root.get("name"));
    let name_source = if raw_name.trim().is_empty() {
        title.as_str()
    } else {
        raw_name
    };
    let name = compose_slug(name_source);
    if kind == "skill" {
        let content = string_of(root.get("content")).trim().to_string();
        if title.is_empty() || description.is_empty() || content.chars().count() < 20 {
            return Err(parse_error(
                "invalid-skill",
                "技能缺少标题、描述或足够正文",
            ));
        }
        return Ok(FlowComposeDraft {
            kind: "skill".into(),
            name,
            title,
            description,
            content: Some(content),
            definition: None,
        });
    }
    if kind == "workflow" {
        let source = root
            .get("definition")
            .and_then(Value::as_object)
            .ok_or_else(|| parse_error("invalid-workflow", "工作流缺少定义、标题或描述"))?;
        if title.is_empty() || description.is_empty() {
            return Err(parse_error("invalid-workflow", "工作流缺少定义、标题或描述"));
        }
        let steps: Vec<Value> = source
            .get("steps")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, step)| normalize_step(step, index))
                    .collect()
            })
            .unwrap_or_default();
        if steps.is_empty() {
            return Err(parse_error("invalid-workflow", "工作流没有可用步骤"));
        }
        let source_name = string_of(source.get("name"));
        let definition_name = compose_slug(if source_name.trim().is_empty() {
            name.as_str()
        } else {
            source_name
        });
        let source_desc = string_of(source.get("description")).trim();
        let definition = json!({
            "schemaVersion": 1,
            "name": definition_name,
            "description": if source_desc.is_empty() { description.as_str() } else { source_desc },
            "steps": steps,
        });
        let analysis = workflow_dag::analyze_workflow_definition(&definition);
        if !analysis.valid {
            let detail = analysis
                .diagnostics
                .iter()
                .map(|item| item.message.clone())
                .collect::<Vec<_>>()
                .join("；");
            return Err(parse_error("invalid-workflow", detail));
        }
        return Ok(FlowComposeDraft {
            kind: "workflow".into(),
            name: definition_name,
            title,
            description,
            content: None,
            definition: Some(definition),
        });
    }
    Err(parse_error(
        "unparsable",
        format!(
            "未知的流程类型：{}",
            if kind.is_empty() { "（空）" } else { kind }
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_keeps_head_and_tail_with_marker() {
        let messages: Vec<ComposeMessage> = (0..20)
            .map(|index| ComposeMessage {
                role: "user".into(),
                text: format!("消息 {index} 内容"),
                tools: Vec::new(),
            })
            .collect();
        let digest = build_session_digest(&messages, 60);
        assert!(digest.truncated);
        assert!(digest.text.contains("消息 0"));
        assert!(digest.text.contains("消息 19"));
        assert!(digest.text.contains("中间省略"));
        assert!(digest.messages < 20);
        assert!(digest.messages > 0);
        let small = build_session_digest(&messages[..2], 1000);
        assert!(!small.truncated);
        assert_eq!(small.messages, 2);
    }

    #[test]
    fn compose_slug_sanitizes_and_falls_back() {
        assert_eq!(compose_slug("My Flow_v1"), "my-flow_v1");
        assert_eq!(compose_slug("  --Hello World--  "), "hello-world");
        let fallback = compose_slug("中文名称");
        assert!(fallback.starts_with("flow-"), "{fallback}");
    }

    #[test]
    fn parse_skill_and_workflow_answers() {
        let skill = parse_flow_compose_answer(
            "说明文字\n```json\n{\"kind\":\"skill\",\"name\":\"Release Helper\",\"title\":\"发布助手\",\"description\":\"生成发布说明\",\"content\":\"何时使用：准备发版时。\\n步骤：收集变更并生成说明。\"}\n```",
        )
        .unwrap();
        assert_eq!(skill.kind, "skill");
        assert_eq!(skill.name, "release-helper");
        assert!(skill.content.unwrap().chars().count() >= 20);

        let workflow = parse_flow_compose_answer(
            r#"{"kind":"workflow","name":"research-flow","title":"研究","description":"多步研究","definition":{"schemaVersion":1,"steps":[{"id":"a","kind":"agent","prompt":"调研主题"},{"id":"b","kind":"report","dependsOn":["a"],"prompt":"汇总"}]}}"#,
        )
        .unwrap();
        assert_eq!(workflow.kind, "workflow");
        assert_eq!(workflow.name, "research-flow");
        let definition = workflow.definition.unwrap();
        assert_eq!(definition["steps"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn parse_rejects_invalid_shapes() {
        assert_eq!(
            parse_flow_compose_answer("没有 JSON").unwrap_err().code,
            "unparsable"
        );
        assert_eq!(
            parse_flow_compose_answer(r#"{"kind":"skill","title":"x","description":"y","content":"短"}"#)
                .unwrap_err()
                .code,
            "invalid-skill"
        );
        assert_eq!(
            parse_flow_compose_answer(r#"{"kind":"workflow","title":"x","description":"y","definition":{"steps":[]}}"#)
                .unwrap_err()
                .code,
            "invalid-workflow"
        );
        assert_eq!(
            parse_flow_compose_answer(r#"{"kind":"other"}"#).unwrap_err().code,
            "unparsable"
        );
    }

    #[test]
    fn prompt_includes_digest_and_instruction() {
        let digest = SessionDigest {
            text: "摘要正文".into(),
            messages: 1,
            truncated: false,
        };
        let prompt = build_flow_compose_prompt(&digest, " 做成发布流程 ");
        assert!(prompt.contains("摘要正文"));
        assert!(prompt.contains("做成发布流程"));
        assert!(prompt.contains("动态工作流"));
    }
}

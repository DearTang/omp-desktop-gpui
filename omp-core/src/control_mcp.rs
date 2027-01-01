//! 应用控制接口的 MCP（Model Context Protocol）stdio 适配层。
//!
//! 把 `docs/app-control/capabilities.json` 里的能力逐个暴露为 MCP 工具：
//! 工具名 `omp_` + 能力名（`.`/`-` → `_`），`tools/call` 转发到控制传输层，
//! 权限、确认弹窗、审计、作业、回收站全部复用既有实现，不新增绕过路径。

use serde_json::{json, Map, Value};

use crate::control::{Access, Capability};

/// 支持的 MCP 协议版本（新→旧）；客户端请求在列表内则原样回显。
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
pub const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";

/// 能力名 → MCP 工具名：`models.providers.save` → `omp_models_providers_save`。
pub fn tool_name(action: &str) -> String {
    format!("omp_{}", action.replace(['.', '-'], "_"))
}

/// MCP 工具名 → 能力名；只认能力目录里存在且可用的能力。
pub fn action_for_tool(capabilities: &[Capability], tool: &str) -> Option<String> {
    capabilities
        .iter()
        .find(|capability| capability.available && tool_name(&capability.name) == tool)
        .map(|capability| capability.name.clone())
}

fn schema_type(kind: &str) -> &'static str {
    match kind {
        "number" => "number",
        "boolean" => "boolean",
        "object" => "object",
        "array" => "array",
        _ => "string",
    }
}

/// 单个能力的 JSON Schema（object + 参数属性 + required）。
pub fn tool_schema(capability: &Capability) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in &capability.params {
        let mut spec = Map::new();
        spec.insert("type".into(), json!(schema_type(&param.kind)));
        spec.insert("description".into(), json!(param.description));
        if param.sensitive {
            spec.insert("writeOnly".into(), json!(true));
        }
        properties.insert(param.name.clone(), Value::Object(spec));
        if param.required {
            required.push(param.name.clone());
        }
    }
    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".into(), json!(required));
    }
    schema.insert("additionalProperties".into(), json!(false));
    Value::Object(schema)
}

fn access_label(access: Access) -> &'static str {
    access.as_str()
}

/// `tools/list` 的工具清单（只列 available 的能力）。
pub fn tools_json(capabilities: &[Capability]) -> Vec<Value> {
    capabilities
        .iter()
        .filter(|capability| capability.available)
        .map(|capability| {
            let mut description = format!(
                "{}（能力 {}，权限 {}",
                capability.summary,
                capability.name,
                access_label(capability.access)
            );
            if capability.confirmation {
                description.push_str("，调用时需在桌面确认");
            }
            if capability.execution == "job" {
                description.push_str("，异步作业：返回 jobId 后用 control.jobs.get 查询");
            }
            description.push_str("）");
            if !capability.result.trim().is_empty() {
                description.push_str(&format!("。返回：{}", capability.result));
            }
            json!({
                "name": tool_name(&capability.name),
                "description": description,
                "inputSchema": tool_schema(capability),
            })
        })
        .collect()
}

pub fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

pub fn parse_error_response(message: &str) -> Value {
    error_response(&Value::Null, -32700, message)
}

fn ok_response(id: &Value, result: Value) -> Option<Value> {
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn tool_error(id: &Value, message: &str) -> Option<Value> {
    ok_response(
        id,
        json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true
        }),
    )
}

fn initialize_result(params: &Value, server_version: &str) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    let version = requested
        .filter(|version| PROTOCOL_VERSIONS.contains(version))
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "omp-desktop-control", "version": server_version },
        "instructions": "OMP Desktop 应用控制接口：工具名 omp_<能力名>。只读工具可直接调用；写入/管理类按设置可能弹桌面确认或返回权限错误；异步能力返回 jobId，用 omp_control_jobs_get 查询；密钥字段不可从接口读回；审计记录 app-control-audit.jsonl。"
    })
}

fn call_tool(
    id: &Value,
    params: &Value,
    capabilities: &[Capability],
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let Some(tool) = params.get("name").and_then(Value::as_str) else {
        return Some(error_response(id, -32602, "tools/call 缺少 name"));
    };
    let Some(action) = action_for_tool(capabilities, tool) else {
        return tool_error(id, &format!("未知或不可用的工具：{tool}"));
    };
    let arguments = match params.get("arguments") {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        None | Some(Value::Null) => json!({}),
        Some(_) => return Some(error_response(id, -32602, "arguments 必须是对象")),
    };
    let Some(capability) = capabilities.iter().find(|item| item.name == action) else {
        return tool_error(id, &format!("未知工具：{tool}"));
    };
    let missing: Vec<&str> = capability
        .params
        .iter()
        .filter(|param| {
            param.required
                && arguments
                    .get(&param.name)
                    .is_none_or(Value::is_null)
        })
        .map(|param| param.name.as_str())
        .collect();
    if !missing.is_empty() {
        return tool_error(id, &format!("缺少必填参数：{}", missing.join("、")));
    }
    match call(&action, arguments) {
        Ok(value) => {
            let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
            ok_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }),
            )
        }
        Err(error) => tool_error(id, &error),
    }
}

/// 处理一条 JSON-RPC 请求；通知（无 id）返回 None，其余返回响应对象。
pub fn handle_request(
    request: &Value,
    server_version: &str,
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let id = request.get("id").cloned();
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    // 通知（notifications/*、无 id）不需要响应。
    if method.starts_with("notifications/") || id.is_none() {
        return None;
    }
    let id = id.unwrap_or(Value::Null);
    match method {
        "initialize" => ok_response(&id, initialize_result(&params, server_version)),
        "ping" => ok_response(&id, json!({})),
        "tools/list" => ok_response(&id, json!({ "tools": tools_json(&crate::control::capabilities()) })),
        "tools/call" => {
            let capabilities = crate::control::capabilities();
            call_tool(&id, &params, &capabilities, call)
        }
        other => Some(error_response(
            &id,
            -32601,
            &format!("不支持的方法：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_capability() -> Capability {
        Capability {
            name: "models.providers.save".into(),
            summary: "保存模型供应商".into(),
            access: Access::Write,
            confirmation: false,
            available: true,
            unavailable_reason: None,
            params: vec![
                crate::control::ParamSpec {
                    name: "provider".into(),
                    kind: "object".into(),
                    required: true,
                    description: "供应商配置".into(),
                    sensitive: false,
                },
                crate::control::ParamSpec {
                    name: "apiKey".into(),
                    kind: "string".into(),
                    required: false,
                    description: "密钥".into(),
                    sensitive: true,
                },
            ],
            result: "供应商列表".into(),
            example: json!({}),
            execution: "sync".into(),
        }
    }

    #[test]
    fn tool_names_round_trip_for_all_catalog_capabilities() {
        let capabilities = crate::control::capabilities();
        let mut names = std::collections::HashSet::new();
        for capability in &capabilities {
            let name = tool_name(&capability.name);
            assert!(names.insert(name.clone()), "工具名冲突：{name}");
            assert!(name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'), "{name}");
            if capability.available {
                assert_eq!(action_for_tool(&capabilities, &name), Some(capability.name.clone()));
            }
        }
        assert_eq!(tool_name("models.providers.save"), "omp_models_providers_save");
        assert_eq!(action_for_tool(&capabilities, "not_a_tool"), None);
    }

    #[test]
    fn schema_maps_kinds_required_and_sensitive() {
        let schema = tool_schema(&sample_capability());
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["provider"]["type"], "object");
        assert_eq!(schema["properties"]["apiKey"]["writeOnly"], true);
        assert_eq!(schema["required"], json!(["provider"]));
        assert_eq!(schema["additionalProperties"], false);
    }

    #[test]
    fn initialize_negotiates_supported_protocol_version() {
        let mut call = |_: &str, _: Value| Ok(json!({}));
        let supported = handle_request(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(supported["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(supported["result"]["serverInfo"]["name"], "omp-desktop-control");
        assert_eq!(supported["result"]["serverInfo"]["version"], "2.23.0");
        assert!(supported["result"]["capabilities"]["tools"].is_object());

        let unknown = handle_request(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION);
    }

    #[test]
    fn tools_list_contains_every_available_capability() {
        let mut call = |_: &str, _: Value| Ok(json!({}));
        let response = handle_request(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        let tools = response["result"]["tools"].as_array().unwrap();
        let expected = crate::control::capabilities()
            .iter()
            .filter(|capability| capability.available)
            .count();
        assert_eq!(tools.len(), expected);
        let first = &tools[0];
        assert!(first["name"].as_str().unwrap().starts_with("omp_"));
        assert!(first["description"].as_str().unwrap().contains("能力 "));
        assert_eq!(first["inputSchema"]["type"], "object");
    }

    #[test]
    fn tools_call_forwards_arguments_and_reports_errors() {
        let seen = std::cell::RefCell::new(Vec::<(String, Value)>::new());
        let mut call = |action: &str, args: Value| {
            seen.borrow_mut().push((action.to_string(), args.clone()));
            if args.get("fail").is_some() {
                Err("权限不足：需要管理员".into())
            } else {
                Ok(json!({"ok": true}))
            }
        };
        let ok = handle_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {"name": "omp_control_status", "arguments": {"verbose": true}}
            }),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(ok["id"], 7);
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"].as_str().unwrap().contains("\"ok\": true"));
        {
            let seen = seen.borrow();
            assert_eq!(seen[0].0, "control.status");
            assert_eq!(seen[0].1, json!({"verbose": true}));
        }

        let failed = handle_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {"name": "omp_control_status", "arguments": {"fail": true}}
            }),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert!(failed["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("权限不足"));

        let unknown = handle_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {"name": "omp_nope", "arguments": {}}
            }),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(unknown["result"]["isError"], true);

        // 缺少必填参数：不触发回调。
        let before = seen.borrow().len();
        let missing = handle_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {"name": "omp_models_providers_save", "arguments": {}}
            }),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(missing["result"]["isError"], true);
        assert!(missing["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("provider"));
        assert_eq!(seen.borrow().len(), before);
    }

    #[test]
    fn notifications_get_no_response_and_unknown_methods_error() {
        let mut call = |_: &str, _: Value| Ok(json!({}));
        assert!(handle_request(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            "2.23.0",
            &mut call
        )
        .is_none());
        assert!(handle_request(
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}),
            "2.23.0",
            &mut call
        )
        .is_none());
        let ping = handle_request(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}), "2.23.0", &mut call)
            .unwrap();
        assert_eq!(ping["result"], json!({}));
        let unknown = handle_request(
            &json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}),
            "2.23.0",
            &mut call,
        )
        .unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        assert_eq!(parse_error_response("坏 JSON")["error"]["code"], -32700);
    }
}

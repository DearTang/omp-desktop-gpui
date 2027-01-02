//! MCP 服务器本地配置（项目 `.omp/mcp.json` 与用户 `~/.omp/agent/mcp.json`）读写。
//!
//! 只操作本地 JSON 文件，不启动进程、不访问网络；探活与工具枚举由会话侧完成。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as JsonValue};

use crate::file_storage::atomic_write;
use crate::host::AppDirs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerEntry {
    pub name: String,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub url: String,
    pub env: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerDraft {
    pub name: String,
    pub transport: String,
    pub command: String,
    pub args: String,
    pub url: String,
    pub env: String,
    pub scope: String,
}

impl McpServerEntry {
    /// 列表页展示用的一行端点描述。
    pub fn endpoint_label(&self) -> String {
        if self.transport == "stdio" {
            let mut parts = vec![self.command.clone()];
            parts.extend(self.args.iter().cloned());
            let joined = parts
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            format!("stdio · {joined}")
        } else {
            format!("{} · {}", self.transport, self.url)
        }
    }
}

/// 与 Tauri `mcp-args.ts` 等价的参数格式化：含空白、引号、逗号或以反斜杠结尾时加双引号。
pub fn format_mcp_arg(arg: &str) -> String {
    let needs_quote = arg.is_empty()
        || arg
            .chars()
            .any(|ch| ch.is_whitespace() || ch == ',' || ch == '\'' || ch == '"')
        || arg.ends_with('\\');
    if !needs_quote {
        return arg.to_string();
    }
    let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

pub fn format_mcp_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| format_mcp_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 与 Tauri `mcp-args.ts` 等价的状态机解析：支持单/双引号与 `\"`、`\\` 转义。
pub fn parse_mcp_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(active) => {
                if ch == '\\' {
                    match chars.peek().copied() {
                        Some('\\') => {
                            chars.next();
                            current.push('\\');
                        }
                        Some('"') if active == '"' => {
                            chars.next();
                            current.push('"');
                        }
                        _ => current.push('\\'),
                    }
                } else if ch == active {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    started = true;
                } else if ch == ',' || ch.is_whitespace() {
                    if started {
                        args.push(std::mem::take(&mut current));
                        started = false;
                    }
                } else {
                    current.push(ch);
                    started = true;
                }
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// 解析 `KEY=VALUE` 行；忽略空行与无 `=` 的行。
pub fn parse_env_lines(text: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            if !key.is_empty() {
                env.insert(key.to_string(), value.trim().to_string());
            }
        }
    }
    env
}

pub fn format_env_lines(env: &Map<String, JsonValue>) -> String {
    let mut lines: Vec<String> = env
        .iter()
        .filter_map(|(key, value)| value.as_str().map(|value| format!("{key}={value}")))
        .collect();
    lines.sort();
    lines.join("\n")
}

fn omp_root(dirs: &AppDirs) -> Result<PathBuf, String> {
    dirs.home_dir()
        .map(|home| home.join(".omp"))
        .ok_or_else(|| "无法确定用户主目录".to_string())
}

pub fn user_mcp_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join("mcp.json"))
}

pub fn project_mcp_path(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".omp").join("mcp.json")
}

pub fn mcp_path(dirs: &AppDirs, scope: &str, cwd: Option<&str>) -> Result<PathBuf, String> {
    if scope == "project" {
        let cwd = cwd
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "项目级 MCP 需要先选择工作区".to_string())?;
        return Ok(project_mcp_path(cwd));
    }
    let _ = omp_root(dirs)?;
    user_mcp_path(dirs)
}

fn read_root(path: &Path) -> Result<JsonValue, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(JsonValue::Object(Map::new()));
        }
        Err(error) => return Err(format!("读取 MCP 配置失败：{error}")),
    };
    if text.trim().is_empty() {
        return Ok(JsonValue::Object(Map::new()));
    }
    serde_json::from_str(&text).map_err(|error| format!("解析 MCP 配置失败：{error}"))
}

fn write_root(path: &Path, root: &JsonValue) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建 MCP 配置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(root)
        .map_err(|error| format!("序列化 MCP 配置失败：{error}"))?;
    atomic_write(path, text.as_bytes())
}

fn parse_entry(name: &str, value: &JsonValue, source: &str) -> Option<McpServerEntry> {
    let object = value.as_object()?;
    let command = object
        .get("command")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string();
    let transport = object
        .get("type")
        .or_else(|| object.get("transport"))
        .and_then(JsonValue::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if command.is_empty() {
                "sse".to_string()
            } else {
                "stdio".to_string()
            }
        });
    let args = match object.get("args") {
        Some(JsonValue::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        Some(JsonValue::String(text)) => parse_mcp_args(text),
        _ => Vec::new(),
    };
    let url = object
        .get("url")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string();
    let enabled = object
        .get("enabled")
        .and_then(JsonValue::as_bool)
        .unwrap_or(true);
    let env = object
        .get("env")
        .and_then(JsonValue::as_object)
        .map(format_env_lines)
        .unwrap_or_default();
    Some(McpServerEntry {
        name: name.trim().to_string(),
        transport,
        command,
        args,
        url,
        env,
        enabled,
        source: source.to_string(),
    })
}

fn servers_in_file(path: &Path, source: &str) -> Vec<McpServerEntry> {
    let Ok(root) = read_root(path) else {
        return Vec::new();
    };
    let Some(map) = root.get("mcpServers").and_then(JsonValue::as_object) else {
        return Vec::new();
    };
    let mut entries: Vec<McpServerEntry> = map
        .iter()
        .filter_map(|(name, value)| parse_entry(name, value, source))
        .filter(|entry| !entry.name.is_empty())
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries
}

/// 列出项目级与用户级 MCP 服务器；项目级同名条目遮蔽用户级。
pub fn list_servers(dirs: &AppDirs, cwd: Option<&str>) -> Result<Vec<McpServerEntry>, String> {
    let mut entries: Vec<McpServerEntry> = Vec::new();
    if let Some(cwd) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        entries.extend(servers_in_file(&project_mcp_path(cwd), "project"));
    }
    entries.extend(servers_in_file(&user_mcp_path(dirs)?, "user"));
    let mut seen = std::collections::BTreeSet::new();
    entries.retain(|entry| seen.insert(entry.name.clone()));
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}

pub fn validate_draft(draft: &McpServerDraft, cwd: Option<&str>) -> Result<(), String> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("MCP 服务器名称不能为空".into());
    }
    if draft.scope == "project"
        && cwd.map(str::trim).filter(|value| !value.is_empty()).is_none()
    {
        return Err("项目级 MCP 需要先选择工作区".into());
    }
    if draft.transport == "stdio" {
        if draft.command.trim().is_empty() {
            return Err("stdio 服务器必须填写启动命令".into());
        }
    } else if draft.url.trim().is_empty() {
        return Err("远程服务器必须填写 URL".into());
    }
    Ok(())
}

/// 新增或更新一台 MCP 服务器；`args` 按 shell 风格解析，`env` 按 `KEY=VALUE` 行解析。
pub fn save_server(
    dirs: &AppDirs,
    cwd: Option<&str>,
    draft: &McpServerDraft,
) -> Result<(), String> {
    validate_draft(draft, cwd)?;
    let path = mcp_path(dirs, &draft.scope, cwd)?;
    let mut root = read_root(&path)?;
    if !root.is_object() {
        root = JsonValue::Object(Map::new());
    }
    let Some(object) = root.as_object_mut() else {
        return Err("MCP 配置根节点必须是对象".into());
    };
    let servers = object
        .entry("mcpServers")
        .or_insert_with(|| JsonValue::Object(Map::new()));
    if !servers.is_object() {
        *servers = JsonValue::Object(Map::new());
    }
    // 以既有条目为底保留 headers / enabled 等表单之外的字段。
    let mut entry = servers
        .as_object()
        .and_then(|map| map.get(draft.name.trim()))
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    entry.insert("type".into(), JsonValue::String(draft.transport.clone()));
    if draft.transport == "stdio" {
        entry.insert(
            "command".into(),
            JsonValue::String(draft.command.trim().to_string()),
        );
        entry.insert(
            "args".into(),
            JsonValue::Array(
                parse_mcp_args(&draft.args)
                    .into_iter()
                    .map(JsonValue::String)
                    .collect(),
            ),
        );
        let env = parse_env_lines(&draft.env);
        if !env.is_empty() {
            entry.insert(
                "env".into(),
                JsonValue::Object(
                    env.into_iter()
                        .map(|(key, value)| (key, JsonValue::String(value)))
                        .collect(),
                ),
            );
        } else {
            entry.remove("env");
        }
        entry.remove("url");
    } else {
        entry.insert("url".into(), JsonValue::String(draft.url.trim().to_string()));
        entry.remove("command");
        entry.remove("args");
        entry.remove("env");
    }
    let Some(servers) = servers.as_object_mut() else {
        return Err("MCP 配置 mcpServers 必须是对象".into());
    };
    servers.insert(draft.name.trim().to_string(), JsonValue::Object(entry));
    write_root(&path, &root)
}

pub fn delete_server(
    dirs: &AppDirs,
    cwd: Option<&str>,
    scope: &str,
    name: &str,
) -> Result<(), String> {
    let path = mcp_path(dirs, scope, cwd)?;
    let mut root = read_root(&path)?;
    let Some(servers) = root
        .get_mut("mcpServers")
        .and_then(JsonValue::as_object_mut)
    else {
        return Ok(());
    };
    if servers.remove(name).is_none() {
        return Err(format!("未找到 MCP 服务器：{name}"));
    }
    write_root(&path, &root)
}

pub fn set_server_enabled(
    dirs: &AppDirs,
    cwd: Option<&str>,
    scope: &str,
    name: &str,
    enabled: bool,
) -> Result<(), String> {
    let path = mcp_path(dirs, scope, cwd)?;
    let mut root = read_root(&path)?;
    let Some(server) = root
        .get_mut("mcpServers")
        .and_then(JsonValue::as_object_mut)
        .and_then(|map| map.get_mut(name))
        .and_then(JsonValue::as_object_mut)
    else {
        return Err(format!("未找到 MCP 服务器：{name}"));
    };
    server.insert("enabled".into(), JsonValue::Bool(enabled));
    write_root(&path, &root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn args_parse_and_format_roundtrip() {
        assert_eq!(
            parse_mcp_args(r#"serve --vault "argus=G:\obsidian" 'a b' tail\"#),
            vec!["serve", "--vault", r"argus=G:\obsidian", "a b", r"tail\"]
        );
        assert_eq!(parse_mcp_args(r#""a\"b" "c\\d""#), vec![r#"a"b"#, r"c\d"]);
        assert_eq!(parse_mcp_args("  one   two  "), vec!["one", "two"]);
        assert!(parse_mcp_args("   ").is_empty());
        let args = vec!["plain".to_string(), "with space".to_string(), r#"q"uote"#.to_string(), String::new()];
        let formatted = format_mcp_args(&args);
        assert_eq!(formatted, r#"plain "with space" "q\"uote" """#);
        assert_eq!(parse_mcp_args(&formatted), args);
        assert_eq!(format_mcp_arg(r"tail\"), r#""tail\\""#);
    }

    #[test]
    fn save_list_toggle_delete_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&project).unwrap();
        let dirs = dirs(&home);
        let cwd = project.to_string_lossy().to_string();

        let user = McpServerDraft {
            name: "dbx".into(),
            transport: "stdio".into(),
            command: "dbx-mcp-server".into(),
            args: r#"--root "a b""#.into(),
            url: String::new(),
            env: "TOKEN=x\n# comment\nBAD\nEMPTY=\n".into(),
            scope: "user".into(),
        };
        save_server(&dirs, Some(&cwd), &user).unwrap();
        let remote = McpServerDraft {
            name: "remote".into(),
            transport: "sse".into(),
            command: String::new(),
            args: String::new(),
            url: "https://example.test/sse".into(),
            env: String::new(),
            scope: "project".into(),
        };
        save_server(&dirs, Some(&cwd), &remote).unwrap();

        let entries = list_servers(&dirs, Some(&cwd)).unwrap();
        assert_eq!(entries.len(), 2);
        let dbx = entries.iter().find(|entry| entry.name == "dbx").unwrap();
        assert_eq!(dbx.source, "user");
        assert_eq!(dbx.args, vec!["--root", "a b"]);
        assert!(dbx.enabled);
        assert!(dbx.endpoint_label().starts_with("stdio · dbx-mcp-server"));
        let remote = entries.iter().find(|entry| entry.name == "remote").unwrap();
        assert_eq!(remote.source, "project");
        assert_eq!(remote.transport, "sse");

        let raw: JsonValue = serde_json::from_str(
            &fs::read_to_string(user_mcp_path(&dirs).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(raw["mcpServers"]["dbx"]["env"]["TOKEN"], "x");
        assert_eq!(raw["mcpServers"]["dbx"]["env"]["EMPTY"], "");
        assert!(raw["mcpServers"]["dbx"]["env"].get("BAD").is_none());

        set_server_enabled(&dirs, Some(&cwd), "user", "dbx", false).unwrap();
        let entries = list_servers(&dirs, Some(&cwd)).unwrap();
        assert!(!entries.iter().find(|entry| entry.name == "dbx").unwrap().enabled);

        delete_server(&dirs, Some(&cwd), "project", "remote").unwrap();
        let entries = list_servers(&dirs, Some(&cwd)).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(delete_server(&dirs, Some(&cwd), "project", "remote").is_err());
    }

    #[test]
    fn project_server_shadows_user_and_validation_rejects_bad_drafts() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&project).unwrap();
        let dirs = dirs(&home);
        let cwd = project.to_string_lossy().to_string();
        for scope in ["user", "project"] {
            save_server(
                &dirs,
                Some(&cwd),
                &McpServerDraft {
                    name: "same".into(),
                    transport: "http".into(),
                    command: String::new(),
                    args: String::new(),
                    url: format!("https://{scope}.test"),
                    env: String::new(),
                    scope: scope.into(),
                },
            )
            .unwrap();
        }
        let entries = list_servers(&dirs, Some(&cwd)).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, "project");
        assert_eq!(entries[0].url, "https://project.test");

        let missing_name = McpServerDraft {
            name: "  ".into(),
            transport: "stdio".into(),
            command: "x".into(),
            args: String::new(),
            url: String::new(),
            env: String::new(),
            scope: "user".into(),
        };
        assert!(validate_draft(&missing_name, Some(&cwd)).is_err());
        let project_without_workspace = McpServerDraft {
            name: "p".into(),
            transport: "http".into(),
            command: String::new(),
            args: String::new(),
            url: "https://x".into(),
            env: String::new(),
            scope: "project".into(),
        };
        assert!(validate_draft(&project_without_workspace, None).is_err());
    }
}

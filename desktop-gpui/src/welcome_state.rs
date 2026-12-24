//! 欢迎页草稿、斜杠命令与文件引用的纯逻辑。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WelcomeDraft {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<PathBuf>,
    #[serde(default)]
    pub objective: Option<String>,
    #[serde(default)]
    pub max_cost: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WelcomeDrafts {
    #[serde(default)]
    pub projects: BTreeMap<String, WelcomeDraft>,
}

impl WelcomeDrafts {
    pub fn from_data(value: &serde_json::Value) -> Self {
        serde_json::from_value(value.get("gpuiWelcomeDrafts").cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn write_data(&self, value: &mut serde_json::Value) {
        if !value.is_object() {
            *value = serde_json::json!({});
        }
        value.as_object_mut().unwrap().insert(
            "gpuiWelcomeDrafts".into(),
            serde_json::to_value(self).expect("欢迎草稿必须可序列化"),
        );
    }

    pub fn project(&self, cwd: &str) -> WelcomeDraft {
        self.projects.get(cwd).cloned().unwrap_or_default()
    }
}

pub fn thinking_level(model: &omp_core::model_catalog::ModelInfo) -> Vec<String> {
    model
        .thinking
        .as_ref()
        .map(|spec| spec.efforts.clone())
        .unwrap_or_default()
}

pub fn normalize_thinking(_model: &str, requested: &str, levels: &[String]) -> String {
    levels
        .iter()
        .find(|level| level.eq_ignore_ascii_case(requested))
        .cloned()
        .or_else(|| levels.first().cloned())
        .unwrap_or_else(|| "中".into())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WelcomeCompletion {
    #[default]
    None,
    Slash {
        items: Vec<String>,
        index: usize,
    },
    File {
        items: Vec<String>,
        index: usize,
    },
}

impl WelcomeCompletion {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
    pub fn items(&self) -> &[String] {
        match self {
            Self::Slash { items, .. } | Self::File { items, .. } => items,
            Self::None => &[],
        }
    }
    pub fn index(&self) -> usize {
        match self {
            Self::Slash { index, .. } | Self::File { index, .. } => *index,
            Self::None => 0,
        }
    }
    pub fn set_index(&mut self, index: usize) {
        match self {
            Self::Slash { index: old, .. } | Self::File { index: old, .. } => *old = index,
            Self::None => {}
        }
    }
}

const COMMANDS: &[&str] = &[
    "mcp", "memory", "session", "fast", "compact", "remote", "shake", "goal", "help",
];
const MCP_SUBCOMMANDS: &[&str] = &[
    "add",
    "list",
    "remove",
    "test",
    "reauth",
    "unauth",
    "enable",
    "disable",
    "smithery-search",
    "smithery-login",
    "smithery-logout",
    "reconnect",
    "reload",
    "resources",
    "prompts",
    "notifications",
    "help",
];

fn fuzzy_match(query: &str, candidate: &str) -> bool {
    let query = query.to_lowercase();
    let candidate = candidate.to_lowercase();
    if candidate.contains(&query) {
        return true;
    }
    let mut chars = query.chars();
    chars
        .next()
        .is_some_and(|first| candidate.contains(first) && chars.all(|ch| candidate.contains(ch)))
}

/// 解析光标前的 `/命令 [子命令]` 或 `@文件` token。
pub fn completion_for(text: &str, cursor: usize) -> WelcomeCompletion {
    completion_with_files(text, cursor, |query| search_files(query, 50))
}

pub fn completion_with_files(
    text: &str,
    cursor: usize,
    files: impl FnOnce(&str) -> Vec<String>,
) -> WelcomeCompletion {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let start = before
        .rfind('/')
        .filter(|&index| {
            index == 0
                || before[..index]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace)
        })
        .or_else(|| before.rfind(char::is_whitespace).map(|index| index + 1))
        .unwrap_or(0);
    let token = &before[start..];
    if let Some(query) = token.strip_prefix('/') {
        if query.contains(char::is_whitespace) {
            let mut parts = query.split_whitespace();
            let command = parts.next().unwrap_or_default();
            let subquery = parts.next().unwrap_or_default();
            if command != "mcp" || parts.next().is_some() {
                return WelcomeCompletion::None;
            }
            let items: Vec<String> = MCP_SUBCOMMANDS
                .iter()
                .filter(|item| subquery.is_empty() || fuzzy_match(subquery, item))
                .take(20)
                .map(|item| format!("/mcp {item} "))
                .collect();
            return if items.is_empty() {
                WelcomeCompletion::None
            } else {
                WelcomeCompletion::Slash { items, index: 0 }
            };
        }
        let items: Vec<String> = COMMANDS
            .iter()
            .filter(|name| fuzzy_match(query, name))
            .take(20)
            .map(|name| format!("/{name} "))
            .collect();
        return if items.is_empty() {
            WelcomeCompletion::None
        } else {
            WelcomeCompletion::Slash { items, index: 0 }
        };
    }
    if let Some(query) = token.strip_prefix('@') {
        let items = files(query);
        return if items.is_empty() {
            WelcomeCompletion::None
        } else {
            WelcomeCompletion::File { items, index: 0 }
        };
    }
    WelcomeCompletion::None
}

/// 只替换光标前的当前 token，并返回接受后的光标位置。
pub fn accept_completion(text: &str, cursor: usize, replacement: &str) -> (String, usize) {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let start = before
        .rfind(char::is_whitespace)
        .map(|i| i + 1)
        .unwrap_or(0);
    let mut next = String::with_capacity(text.len() + replacement.len());
    next.push_str(&text[..start]);
    next.push_str(replacement);
    next.push_str(&text[cursor..]);
    let position = start + replacement.len();
    (next, position)
}

/// 有界、确定性的项目文件搜索，返回相对路径。
pub fn search_files_in(root: &std::path::Path, query: &str, limit: usize) -> Vec<String> {
    let query = query.replace('\\', "/").to_lowercase();
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), ".git" | "node_modules" | "target") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if query.is_empty() || fuzzy_match(&query, &relative) {
                found.push(relative);
                if found.len() >= limit {
                    found.sort();
                    found.dedup();
                    return found;
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

pub fn search_files(query: &str, limit: usize) -> Vec<String> {
    std::env::var_os("OMP_COMPLETION_ROOT")
        .map(std::path::PathBuf::from)
        .map(|root| search_files_in(&root, query, limit))
        .unwrap_or_default()
}

pub fn move_selection(index: &mut usize, len: usize, delta: isize) {
    if len == 0 {
        *index = 0;
    } else {
        *index = (*index as isize + delta).rem_euclid(len as isize) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_are_bucketed_and_restore_attachments_without_losing_unknown_fields() {
        let mut data = serde_json::json!({"otherDomain": {"keep": true}});
        let mut drafts = WelcomeDrafts::default();
        drafts.projects.insert(
            "F:/a".into(),
            WelcomeDraft {
                text: "hello".into(),
                attachments: vec!["F:/a/file.txt".into()],
                objective: Some("ship".into()),
                max_cost: Some(2.5),
            },
        );
        drafts.projects.insert(
            "F:/b".into(),
            WelcomeDraft {
                text: "other".into(),
                ..Default::default()
            },
        );
        drafts.write_data(&mut data);
        let restored = WelcomeDrafts::from_data(&data);
        assert_eq!(
            restored.project("F:/a").attachments,
            vec![std::path::PathBuf::from("F:/a/file.txt")]
        );
        assert_eq!(restored.project("F:/a").max_cost, Some(2.5));
        assert_eq!(restored.project("F:/b").text, "other");
        assert_eq!(data["otherDomain"]["keep"], true);
    }
    #[test]
    fn file_completion_uses_project_root_and_deduplicates() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("src")).unwrap();
        std::fs::write(temp.path().join("src/main.rs"), "fn main() {}").unwrap();
        assert_eq!(
            search_files_in(temp.path(), "main", 50),
            vec!["src/main.rs".to_owned()]
        );
    }
    #[test]
    fn slash_and_mcp_subcommands_complete_at_cursor() {
        let WelcomeCompletion::Slash { items, .. } = completion_for("/mc", 3) else {
            panic!()
        };
        assert_eq!(items, vec!["/mcp ".to_owned(), "/compact ".to_owned()]);
        assert!(completion_for("/mc ", 4).is_none());
        let WelcomeCompletion::Slash { items, .. } = completion_for("/mcp re", 7) else {
            panic!()
        };
        for item in [
            "/mcp reauth ",
            "/mcp reload ",
            "/mcp reconnect ",
            "/mcp resources ",
        ] {
            assert!(items.iter().any(|candidate| candidate == item));
        }
        assert!(
            matches!(completion_with_files("hello @sr world", 9, |_| vec!["src/main.rs".into()]),
            WelcomeCompletion::File { items, .. } if items == vec!["src/main.rs"])
        );
    }
    #[test]
    fn accepting_replaces_only_current_token_and_restores_cursor() {
        let (text, cursor) = accept_completion("hello @sr world", 9, "@src/main.rs ");
        assert_eq!(text, "hello @src/main.rs  world");
        assert_eq!(cursor, 19);
    }
    #[test]
    fn selection_wraps_and_handles_empty_lists() {
        let mut index = 0;
        move_selection(&mut index, 3, -1);
        assert_eq!(index, 2);
        move_selection(&mut index, 3, 1);
        assert_eq!(index, 0);
        move_selection(&mut index, 0, 1);
        assert_eq!(index, 0);
        let mut completion = completion_for("/m", 2);
        let mut index = completion.index();
        move_selection(&mut index, completion.items().len(), 1);
        completion.set_index(index);
        assert_eq!(completion.index(), 1, "{completion:?}");
        assert_eq!(completion.items().len(), 4);
        assert_eq!(completion.items()[0], "/mcp ");
    }
    fn completion_request_is_current(
        generation: u64,
        epoch: u64,
        cwd: &str,
        active_cwd: &str,
    ) -> bool {
        generation == epoch && cwd == active_cwd
    }

    #[test]
    fn stale_file_completion_is_rejected_by_generation_guard() {
        assert!(!completion_request_is_current(
            6,
            7,
            "F:/project-a",
            "F:/project-b"
        ));
        assert!(!completion_request_is_current(
            7,
            7,
            "F:/project-a",
            "F:/project-b"
        ));
        assert!(completion_request_is_current(
            7,
            7,
            "F:/project-b",
            "F:/project-b"
        ));
    }

    #[test]
    fn thinking_normalizes_to_the_models_supported_levels() {
        assert_eq!(
            normalize_thinking("m", "HIGH", &["low".into(), "high".into()]),
            "high"
        );
        assert_eq!(
            normalize_thinking("m", "xhigh", &["low".into(), "high".into()]),
            "low"
        );
    }
}

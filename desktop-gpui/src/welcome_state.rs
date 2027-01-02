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
    pub token_budget: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
        let Some(object) = value.as_object_mut() else {
            return;
        };
        let drafts = serde_json::to_value(self).unwrap_or_else(|error| {
            log::error!("序列化欢迎草稿失败：{error}");
            serde_json::Value::Null
        });
        object.insert("gpuiWelcomeDrafts".into(), drafts);
    }

    pub fn project(&self, cwd: &str) -> WelcomeDraft {
        self.projects.get(cwd).cloned().unwrap_or_default()
    }
}

/// omp 斜杠命令（对齐 Tauri `OmpSlashCommand`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub hint: String,
    pub subcommands: Vec<String>,
    pub source: String,
}

/// 斜杠补全候选项：`value` 写入草稿，其余字段供菜单展示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashItem {
    pub value: String,
    pub name: String,
    pub hint: String,
    pub description: String,
    pub alias: String,
    pub source: String,
    /// 名称里命中查询的字节区间（半开），用于高亮。
    pub ranges: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WelcomeCompletion {
    #[default]
    None,
    Slash {
        items: Vec<SlashItem>,
        index: usize,
        total: usize,
    },
    File {
        items: Vec<String>,
        index: usize,
        query: String,
    },
}

impl WelcomeCompletion {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
    /// 第 index 个候选项接受后写入草稿的文本（免去整表克隆）。
    pub fn value_at(&self, index: usize) -> Option<&str> {
        match self {
            Self::Slash { items, .. } => items.get(index).map(|item| item.value.as_str()),
            Self::File { items, .. } => items.get(index).map(String::as_str),
            Self::None => None,
        }
    }
    /// 候选项接受后写入草稿的文本。
    pub fn values(&self) -> Vec<String> {
        match self {
            Self::Slash { items, .. } => items.iter().map(|item| item.value.clone()).collect(),
            Self::File { items, .. } => items.clone(),
            Self::None => Vec::new(),
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Slash { items, .. } => items.len(),
            Self::File { items, .. } => items.len(),
            Self::None => 0,
        }
    }
    pub fn index(&self) -> usize {
        match self {
            Self::Slash { index, .. } | Self::File { index, .. } => *index,
            Self::None => 0,
        }
    }
    /// 未截断的命中总数（Tauri 菜单底部计数）。
    pub fn total(&self) -> usize {
        match self {
            Self::Slash { total, .. } => *total,
            Self::File { items, .. } => items.len(),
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

pub const SLASH_MAX_ITEMS: usize = 120;
pub const FILE_MENTION_MAX_ITEMS: usize = 50;
pub const FILE_MENTION_DEBOUNCE_MS: u64 = 150;
const COMMAND_SOURCE_ORDER: &[&str] = &[
    "builtin",
    "skill",
    "mcp_prompt",
    "extension",
    "custom",
    "file",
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

/// 兜底内置命令：(名称, 别名, 描述, 参数提示)。欢迎态还没会话时撑起 `/` 补全，
/// 会话建立后以 omp 上报的 `available_commands_update` 为准。
const BUILTIN_COMMANDS: &[(&str, &[&str], &str, &str)] = &[
    ("model", &["models"], "Show current model selection", ""),
    ("switch", &[], "Switch model for this session only", ""),
    (
        "fast",
        &[],
        "Toggle priority serving for the current model family",
        "<on|off|status>",
    ),
    (
        "session",
        &[],
        "Show or configure the current session",
        "<info|delete|pin>",
    ),
    ("usage", &[], "Show token usage statistics", ""),
    ("context", &[], "Show context window usage", ""),
    (
        "compact",
        &[],
        "Compact the conversation",
        "[remote|snapcompact|handoff|spotlight|shake|smolscan|soft] [focus]",
    ),
    (
        "shake",
        &[],
        "Shake heavy content out of the conversation context",
        "[elide|images|thinking]",
    ),
    (
        "handoff",
        &[],
        "Compact with a handoff summary, or export a model-free continuation brief with --local",
        "[--local | focus instructions]",
    ),
    (
        "fresh",
        &[],
        "Reset provider stream state without changing the local transcript",
        "",
    ),
    ("retry", &[], "Retry the last failed agent turn", ""),
    ("todo", &[], "Show phased todo list", ""),
    ("tools", &[], "List tools available to this session", ""),
    ("agents", &[], "List subagents", ""),
    ("memory", &[], "Inspect agent memory", "<view|stats|clear>"),
    ("mcp", &[], "Manage MCP servers", "<subcommand>"),
    ("plugins", &["plugin"], "Manage plugins", ""),
    ("marketplace", &[], "Manage plugins from marketplaces", ""),
    (
        "reload",
        &["refresh"],
        "Reload prompts, skills, task agents, commands and plugins",
        "<keep|tree>",
    ),
    ("wrapped", &[], "Review your year in omp", "[year]"),
    ("skillful", &[], "Toggle skill listing", ""),
    ("extended-context", &[], "Toggle extended context", ""),
    ("advisor", &[], "Toggle advisor", ""),
    ("prewalk", &[], "Arm or restart prewalk", ""),
    ("computer", &[], "Toggle computer use", ""),
    (
        "browser",
        &[],
        "Toggle browser eval-prelude headless vs visible mode",
        "",
    ),
    (
        "security",
        &[],
        "Plan, run, inspect, import, and compare OMP-native security scans",
        "",
    ),
    ("jobs", &[], "Show background jobs", ""),
    ("stats", &[], "Launch the local stats dashboard", ""),
    (
        "trace",
        &[],
        "Open this session's trace in the stats dashboard",
        "",
    ),
    ("changelog", &[], "Show changelog", ""),
    (
        "rename",
        &[],
        "Rename the current session (omit title to generate)",
        "[title]",
    ),
    (
        "pin",
        &[],
        "Pin or unpin a session at the top of the resume list",
        "",
    ),
    ("move", &[], "Move the current session to a different directory", "<dir>"),
    (
        "wt",
        &["worktree"],
        "Move this session into a new worktree, changes included",
        "",
    ),
    ("dirs", &[], "List this session's workspace directories", ""),
    ("add-dir", &[], "Add a workspace directory to this session", "<dir>"),
    (
        "remove-dir",
        &[],
        "Remove a workspace directory from this session",
        "<dir>",
    ),
    ("ssh", &[], "Manage SSH connections", ""),
    ("export", &[], "Export session to HTML file", ""),
    ("dump", &[], "Return full transcript as plain text", ""),
    ("share", &[], "Share session via an encrypted link", ""),
    ("force", &[], "Force the pending action (bypass confirmations)", ""),
    ("purge", &[], "Purge stored caches or history", ""),
    ("autoresearch", &[], "Run autoresearch mode", ""),
    (
        "review",
        &[],
        "Review code changes or a pull request",
        "[<repo>] [#N | !N] [focus]",
    ),
    ("annotate", &[], "Annotate a file with review comments", "<file>"),
    ("init", &[], "Generate an AGENTS.md for this project", ""),
    ("remote", &[], "Connect to a remote host", ""),
    ("goal", &[], "Show or manage the session goal", ""),
    ("help", &[], "Show available commands", ""),
];

pub fn command_source_rank(source: &str) -> usize {
    COMMAND_SOURCE_ORDER
        .iter()
        .position(|item| *item == source)
        .unwrap_or(COMMAND_SOURCE_ORDER.len())
}

pub fn builtin_slash_commands() -> Vec<SlashCommand> {
    BUILTIN_COMMANDS
        .iter()
        .map(|(name, aliases, description, hint)| SlashCommand {
            name: (*name).to_owned(),
            aliases: aliases.iter().map(|item| (*item).to_owned()).collect(),
            description: (*description).to_owned(),
            hint: (*hint).to_owned(),
            subcommands: if *name == "mcp" {
                MCP_SUBCOMMANDS.iter().map(|item| (*item).to_owned()).collect()
            } else {
                Vec::new()
            },
            source: "builtin".into(),
        })
        .collect()
}

/// 合并 omp 上报命令：同名覆盖兜底，按来源顺序稳定排序。
pub fn merged_slash_commands(
    reported: &[omp_core::session_transcript::AvailableCommand],
) -> Vec<SlashCommand> {
    let mut commands = builtin_slash_commands();
    for item in reported {
        let next = SlashCommand {
            name: item.name.clone(),
            aliases: item.aliases.clone(),
            description: item.description.clone(),
            hint: item.hint.clone(),
            subcommands: item.subcommands.clone(),
            source: if item.source.is_empty() {
                "builtin".into()
            } else {
                item.source.clone()
            },
        };
        if let Some(existing) = commands.iter_mut().find(|command| command.name == next.name) {
            *existing = next;
        } else {
            commands.push(next);
        }
    }
    commands.sort_by_key(|command| command_source_rank(&command.source));
    commands
}

const TIER_EXACT: f32 = 1000.0;
const TIER_PREFIX: f32 = 900.0;
const TIER_BOUNDARY: f32 = 850.0;
const TIER_SUBSTRING: f32 = 800.0;
const TIER_SUBSEQUENCE: f32 = 600.0;
const POSITION_PENALTY_MAX: f32 = 40.0;
const COMPACTNESS_BONUS_MAX: f32 = 60.0;
const ALIAS_WEIGHT: f32 = 0.95;
const DESCRIPTION_WEIGHT: f32 = 0.55;
const NAME_LENGTH_PENALTY: f32 = 0.5;

fn is_token_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '-' | '_' | ':' | '.' | '/' | ',' | '|' | '\\' | '@' | '+' | '#'
        )
}

fn tokenize_query(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(is_token_separator)
        .filter(|term| !term.is_empty())
        .map(str::to_owned)
        .collect()
}

fn is_boundary(text: &str, index: usize) -> bool {
    index == 0
        || text[..index]
            .chars()
            .next_back()
            .is_some_and(is_token_separator)
}

fn best_contiguous(term: &str, haystack: &str) -> Option<(f32, (usize, usize))> {
    let mut best: Option<(f32, (usize, usize))> = None;
    let mut from = 0;
    while from < haystack.len() {
        let Some(found) = haystack[from..].find(term) else {
            break;
        };
        let at = from + found;
        // 单字符只认边界，避免 "s" 命中路径中间的字母。
        if term.len() > 1 || at == 0 || is_boundary(haystack, at) {
            let tier = if at == 0 {
                TIER_PREFIX
            } else if is_boundary(haystack, at) {
                TIER_BOUNDARY
            } else {
                TIER_SUBSTRING
            };
            let score = tier - (at as f32 / haystack.len().max(1) as f32) * POSITION_PENALTY_MAX;
            if best.is_none_or(|(current, _)| score > current) {
                best = Some((score, (at, at + term.len())));
            }
        }
        from = at + term.len();
    }
    best
}

fn first_subsequence(term: &str, haystack: &str) -> Option<(usize, usize)> {
    let mut term_chars = term.chars();
    let mut wanted = term_chars.next()?;
    let mut start: Option<usize> = None;
    for (index, ch) in haystack.char_indices() {
        if ch != wanted {
            continue;
        }
        start.get_or_insert(index);
        match term_chars.next() {
            Some(next) => wanted = next,
            None => return Some((start.unwrap_or(index), index + ch.len_utf8())),
        }
    }
    None
}

fn match_term(term: &str, text: &str) -> Option<(f32, (usize, usize))> {
    let haystack = text.to_lowercase();
    match_term_lower(term, &haystack)
}

fn match_term_lower(term: &str, haystack: &str) -> Option<(f32, (usize, usize))> {
    if haystack == term {
        return Some((TIER_EXACT, (0, haystack.len())));
    }
    if let Some((score, range)) = best_contiguous(term, &haystack) {
        return Some((score, range));
    }
    if term.chars().count() <= 1 {
        return None;
    }
    let (start, end) = first_subsequence(term, &haystack)?;
    let span = (end - start).max(1) as f32;
    let compactness = (term.len() as f32 / span).min(1.0) * COMPACTNESS_BONUS_MAX;
    let penalty = (start as f32 / haystack.len().max(1) as f32) * POSITION_PENALTY_MAX;
    Some((TIER_SUBSEQUENCE + compactness - penalty, (start, end)))
}

fn merge_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

fn score_command(command: &SlashCommand, terms: &[String]) -> Option<(f32, Vec<(usize, usize)>)> {
    let mut total = 0.0;
    let mut ranges = Vec::new();
    for term in terms {
        let mut best: Option<(f32, bool, (usize, usize))> = None;
        if let Some((score, range)) = match_term(term, &command.name) {
            best = Some((score, true, range));
        }
        for alias in &command.aliases {
            if let Some((score, range)) = match_term(term, alias) {
                let weighted = score * ALIAS_WEIGHT;
                if best.is_none_or(|(current, _, _)| weighted > current) {
                    best = Some((weighted, false, range));
                }
            }
        }
        if let Some((score, range)) = match_term(term, &command.description) {
            let weighted = score * DESCRIPTION_WEIGHT;
            if best.is_none_or(|(current, _, _)| weighted > current) {
                best = Some((weighted, false, range));
            }
        }
        let (score, from_name, range) = best?;
        total += score;
        if from_name {
            ranges.push(range);
        }
    }
    total -= command.name.len() as f32 * NAME_LENGTH_PENALTY;
    Some((total, merge_ranges(ranges)))
}

fn slash_item(command: &SlashCommand, ranges: Vec<(usize, usize)>) -> SlashItem {
    SlashItem {
        value: format!("/{} ", command.name),
        name: command.name.clone(),
        hint: command.hint.clone(),
        description: command.description.clone(),
        alias: command.aliases.first().cloned().unwrap_or_default(),
        source: command.source.clone(),
        ranges,
    }
}

/// 按模糊匹配打分排序（对齐 Tauri `rankSlashCommands`）；空查询保持原顺序。
pub fn rank_slash_commands(commands: &[SlashCommand], query: &str) -> Vec<SlashItem> {
    let terms = tokenize_query(query);
    if terms.is_empty() {
        return commands
            .iter()
            .map(|command| slash_item(command, Vec::new()))
            .collect();
    }
    let mut scored: Vec<(f32, usize, SlashItem)> = commands
        .iter()
        .enumerate()
        .filter_map(|(index, command)| {
            let (score, ranges) = score_command(command, &terms)?;
            Some((score, index, slash_item(command, ranges)))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// 解析光标前的 `/命令 [子命令]` 或 `@文件` token（文件搜索回落到进程当前目录）。
pub fn completion_for(text: &str, cursor: usize) -> WelcomeCompletion {
    completion_for_project(text, cursor, None)
}

/// 指定项目/会话 cwd 的补全入口。
///
/// - `root` 为本机项目目录时，`@` 文件引用按该目录检索；
/// - `root` 为 `None` 时回落到进程当前目录；
/// - `root` 为远端会话路径（`remote:` 前缀）时无法访问远端文件系统，文件补全降级为空，
///   `/` 斜杠命令仍可用，不会误扫描本地目录。
pub fn completion_for_project(
    text: &str,
    cursor: usize,
    root: Option<&str>,
) -> WelcomeCompletion {
    completion_for_project_with_commands(text, cursor, root, &[])
}

/// 带 omp 上报命令清单的补全入口（会话建立后以 omp 上报为准）。
pub fn completion_for_project_with_commands(
    text: &str,
    cursor: usize,
    root: Option<&str>,
    reported: &[omp_core::session_transcript::AvailableCommand],
) -> WelcomeCompletion {
    let commands = merged_slash_commands(reported);
    if root.is_some_and(is_remote_project_root) {
        return completion_with_commands(text, cursor, &commands, |_| Vec::new());
    }
    let root = root.map(std::path::PathBuf::from);
    completion_with_commands(text, cursor, &commands, |query| match root.as_deref() {
        Some(root) => search_files_in(root, query, FILE_MENTION_MAX_ITEMS),
        None => search_files(query, FILE_MENTION_MAX_ITEMS),
    })
}

/// `@` 文件引用是否应降级为空（远端会话无法读取本地文件系统）。
pub fn is_remote_project_root(root: &str) -> bool {
    root.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX)
}

/// 补全项是否为目录：目录项以 `/` 结尾。
pub fn is_directory_completion(item: &str) -> bool {
    item.ends_with('/')
}

/// 光标前最后一个 `/` token：`(命令查询, 子命令查询)`；`Some((cmd, None))` 为一级，
/// `Some((cmd, Some(sub)))` 为二级（`sub` 可为空串，表示已敲空格等待选子命令）。
pub fn slash_context(before: &str) -> Option<(&str, Option<&str>)> {
    let start = before.rfind('/')?;
    let preceded_ok =
        start == 0 || before[..start].chars().next_back().is_some_and(char::is_whitespace);
    if !preceded_ok {
        return None;
    }
    let rest = &before[start + 1..];
    if rest.contains('/') {
        return None;
    }
    if !rest.chars().any(char::is_whitespace) {
        return Some((rest, None));
    }
    let mut parts = rest.splitn(2, char::is_whitespace);
    let command = parts.next().unwrap_or_default();
    let remainder = parts.next().unwrap_or_default();
    if command.is_empty() || remainder.chars().any(char::is_whitespace) {
        return None;
    }
    Some((command, Some(remainder)))
}

/// 光标前的 `@` 引用：`(token 起点, 查询词)`，允许 `@` 后跟一个空格再写查询。
pub fn file_context(before: &str) -> Option<(usize, &str)> {
    let start = before.rfind('@')?;
    let preceded_ok =
        start == 0 || before[..start].chars().next_back().is_some_and(char::is_whitespace);
    if !preceded_ok {
        return None;
    }
    let rest = &before[start + 1..];
    let rest = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
    if rest.contains(char::is_whitespace) || rest.contains('@') {
        return None;
    }
    Some((start, rest))
}

pub fn completion_with_files(
    text: &str,
    cursor: usize,
    files: impl FnOnce(&str) -> Vec<String>,
) -> WelcomeCompletion {
    completion_with_commands(text, cursor, &builtin_slash_commands(), files)
}

/// 带命令清单的补全：`/` 一级走模糊排序，二级用该命令的 subcommands，`@` 走文件搜索。
pub fn completion_with_commands(
    text: &str,
    cursor: usize,
    commands: &[SlashCommand],
    files: impl FnOnce(&str) -> Vec<String>,
) -> WelcomeCompletion {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    if let Some((command, sub)) = slash_context(before) {
        if let Some(subquery) = sub {
            let Some(entry) = commands.iter().find(|item| item.name == command) else {
                return WelcomeCompletion::None;
            };
            let subquery = subquery.to_lowercase();
            let matched: Vec<&String> = entry
                .subcommands
                .iter()
                .filter(|item| subquery.is_empty() || item.to_lowercase().starts_with(&subquery))
                .collect();
            let total = matched.len();
            let items: Vec<SlashItem> = matched
                .into_iter()
                .take(SLASH_MAX_ITEMS)
                .map(|item| SlashItem {
                    value: format!("/{} {item} ", entry.name),
                    name: item.clone(),
                    hint: String::new(),
                    description: String::new(),
                    alias: String::new(),
                    source: entry.source.clone(),
                    ranges: Vec::new(),
                })
                .collect();
            return if items.is_empty() {
                WelcomeCompletion::None
            } else {
                WelcomeCompletion::Slash {
                    items,
                    index: 0,
                    total,
                }
            };
        }
        let matched = rank_slash_commands(commands, command);
        let total = matched.len();
        let items: Vec<SlashItem> = matched.into_iter().take(SLASH_MAX_ITEMS).collect();
        return if items.is_empty() {
            WelcomeCompletion::None
        } else {
            WelcomeCompletion::Slash {
                items,
                index: 0,
                total,
            }
        };
    }
    if let Some((_, query)) = file_context(before) {
        let items: Vec<String> = files(query)
            .into_iter()
            .take(FILE_MENTION_MAX_ITEMS)
            .collect();
        return if items.is_empty() {
            WelcomeCompletion::None
        } else {
            WelcomeCompletion::File {
                items,
                index: 0,
                query: query.to_owned(),
            }
        };
    }
    WelcomeCompletion::None
}

/// 只替换光标前的当前 token，并返回接受后的光标位置。
pub fn accept_completion(text: &str, cursor: usize, replacement: &str) -> (String, usize) {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let start = if slash_context(before).is_some() || file_context(before).is_some() {
        // 斜杠/文件 token 的起点（含二级 `cmd sub` 两段）
        if let Some((start, _)) = file_context(before) {
            start
        } else {
            let slash = before.rfind('/').unwrap_or(0);
            let preceded_ok = slash == 0
                || before[..slash]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace);
            if preceded_ok {
                slash
            } else {
                before
                    .rfind(char::is_whitespace)
                    .map(|i| i + 1)
                    .unwrap_or(0)
            }
        }
    } else {
        before
            .rfind(char::is_whitespace)
            .map(|i| i + 1)
            .unwrap_or(0)
    };
    let mut next = String::with_capacity(text.len() + replacement.len());
    next.push_str(&text[..start]);
    next.push_str(replacement);
    next.push_str(&text[cursor..]);
    let position = start + replacement.len();
    (next, position)
}

/// 文本里命中查询的高亮区间（与排序同一套匹配规则，供 `@` 文件菜单高亮）。
pub fn highlight_ranges(query: &str, text: &str) -> Vec<(usize, usize)> {
    let terms = tokenize_query(query);
    let mut ranges = Vec::new();
    for term in &terms {
        if let Some((_, range)) = match_term(term, text) {
            ranges.push(range);
        }
    }
    merge_ranges(ranges)
}

/// 斜杠命令来源的中文标签（非内置来源显示小标签）。
pub fn command_source_label(source: &str) -> &'static str {
    match source {
        "skill" => "技能",
        "mcp_prompt" => "MCP",
        "extension" => "扩展",
        "custom" => "自定义",
        "file" => "文件",
        _ => "",
    }
}

fn score_path(terms: &[String], path: &str) -> Option<f32> {
    if terms.is_empty() {
        return Some(0.0);
    }
    // 多词查询对同一路径只小写化一次。
    let haystack = path.to_lowercase();
    let mut total = 0.0;
    for term in terms {
        let (score, _) = match_term_lower(term, &haystack)?;
        total += score;
    }
    // 同分时短路径优先（更接近项目根）。
    Some(total - path.len() as f32 * 0.05)
}

/// 有界、确定性的项目文件搜索，返回相对路径；目录项以 `/` 结尾。
/// 命中按模糊分数排序，最多扫到 `limit * 4` 个候选再截断。
pub fn search_files_in(root: &std::path::Path, query: &str, limit: usize) -> Vec<String> {
    let query = query.replace('\\', "/");
    let terms = tokenize_query(&query);
    let cap = limit.saturating_mul(4).max(limit);
    let mut found: Vec<(f32, String)> = Vec::new();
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
                if let Ok(relative) = path.strip_prefix(root) {
                    let relative = format!("{}/", relative.to_string_lossy().replace('\\', "/"));
                    if let Some(score) = score_path(&terms, &relative) {
                        found.push((score, relative));
                    }
                }
                stack.push(path);
                if found.len() >= cap {
                    break;
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if let Some(score) = score_path(&terms, &relative) {
                found.push((score, relative));
            }
            if found.len() >= cap {
                break;
            }
        }
        if found.len() >= cap {
            break;
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut seen = std::collections::BTreeSet::new();
    found
        .into_iter()
        .filter(|(_, path)| seen.insert(path.clone()))
        .take(limit)
        .map(|(_, path)| path)
        .collect()
}

/// 以进程当前目录为根的文件搜索（无项目上下文时的兜底）。
pub fn search_files(query: &str, limit: usize) -> Vec<String> {
    std::env::current_dir()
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryKeyAction {
    Prev,
    Next,
    Picker,
}

/// 输入框禁用态：无绑定会话/已退出/优化中（对齐 Tauri ComposerBar textarea `:disabled`）。
pub fn composer_input_disabled(has_target: bool, exited: bool, optimizing: bool) -> bool {
    !has_target || exited || optimizing
}

/// 发送键（禁用, 加载中）：发送中显示 loading 并挡住重复提交，优化中与空草稿禁用。
pub fn send_button_state(
    draft: &str,
    has_target: bool,
    optimizing: bool,
    sending: bool,
) -> (bool, bool) {
    (
        !has_target || optimizing || sending || draft.trim().is_empty(),
        sending,
    )
}

/// GoalChip 会话目标状态的中文标签（6 状态，对齐 Tauri `STATUS_KEY`）。
pub fn goal_status_label(status: &str) -> &'static str {
    match status {
        "active" => "进行中",
        "paused" => "已暂停",
        "budget-limited" => "预算用尽",
        "complete" => "已完成",
        "dropped" => "已放弃",
        _ => "未知",
    }
}

/// 目标已用时长（墙钟，含空闲）：不足 1 分钟按秒，否则按时分。
pub fn goal_elapsed_label(seconds: i64) -> String {
    let total = seconds.max(0);
    if total < 60 {
        format!("已用 {total} 秒")
    } else {
        let hours = total / 3600;
        let minutes = (total % 3600) / 60;
        if hours > 0 {
            format!("已用 {hours} 小时 {minutes} 分钟")
        } else {
            format!("已用 {minutes} 分钟")
        }
    }
}

/// 目标芯片摘要：超过 40 字符截断并加省略号。
pub fn goal_chip_summary(objective: &str) -> String {
    let trimmed = objective.trim();
    let count = trimmed.chars().count();
    if count > 40 {
        let mut short: String = trimmed.chars().take(40).collect();
        short.push('…');
        short
    } else {
        trimmed.to_string()
    }
}

/// 预算使用百分比；未设预算返回 None。
pub fn goal_budget_percent(used: i64, budget: Option<i64>) -> Option<i64> {
    let budget = budget.filter(|value| *value > 0)?;
    Some(((used.max(0) as f64 / budget as f64) * 100.0).round().min(100.0) as i64)
}

/// ↑/↓ 历史门控：无修饰键、无选区、↑ 在首行 / ↓ 在末行才接管；Ctrl/Meta+↑ 打开历史选择器。
pub fn history_key_action(
    text: &str,
    selection: (usize, usize),
    key: &str,
    control: bool,
    alt: bool,
    shift: bool,
    platform: bool,
) -> Option<HistoryKeyAction> {
    if key == "up" && (control || platform) && !alt && !shift {
        return Some(HistoryKeyAction::Picker);
    }
    if control || alt || shift || platform {
        return None;
    }
    if selection.0 != selection.1 {
        return None;
    }
    let cursor = selection.0.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let (before, after) = text.split_at(cursor);
    match key {
        "up" if !before.contains('\n') => Some(HistoryKeyAction::Prev),
        "down" if !after.contains('\n') => Some(HistoryKeyAction::Next),
        _ => None,
    }
}

/// 保存为流程 / 规则角标：与 Tauri 输入栏一致的中文文案。
pub const FLOW_SAVE_CURRENT_LABEL: &str = "存为流程";
pub const RULE_PANEL_TITLE: &str = "会话规则";

/// 极速/思考模式切换成功提示。
pub fn fast_mode_toast(enabled: bool) -> &'static str {
    if enabled {
        "已切换到极速模式"
    } else {
        "已切换到思考模式"
    }
}

/// 思考档位切换成功提示。
pub fn thinking_toast(level: &str) -> String {
    let label = match level {
        "off" => "关闭",
        "minimal" => "极简",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" => "超高",
        "max" => "最高",
        "persistent" => "持续",
        "auto" => "自动",
        other => other,
    };
    format!("已切换到思考模式：{label}")
}

/// 低优先级模式提示：账号级 / 会话级作用域文案。
pub fn slow_mode_tip(scope: &str) -> &'static str {
    if scope == "global" {
        "低优先级模式 · 账号级开关：本机所有 anthropic 会话都会受影响"
    } else {
        "低优先级模式 · 会话级开关：只影响当前会话"
    }
}

/// 低优先级模式切换失败提示。
pub const SLOW_MODE_UNSUPPORTED: &str = "当前模型不支持低优先级模式";

/// 极速模式切换失败提示。
pub const FAST_MODE_UNSUPPORTED: &str = "当前模型不支持极速模式";

/// 是否属于「按计划执行」类确认文案（对齐 Tauri `isPlanApprovalText`）。
pub fn is_plan_approval_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if ["先别", "暂时不", "先不要", "等等", "暂缓", "取消"]
        .iter()
        .any(|word| trimmed.contains(word))
    {
        return false;
    }
    let starts_with_plan_id = trimmed
        .strip_prefix("方案")
        .is_some_and(|rest| {
            rest.trim_start()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || ('一'..='六').contains(&c))
        });
    starts_with_plan_id
        || [
            "按计划执行",
            "按计划来",
            "按计划做",
            "按计划走",
            "按计划推进",
            "继续实施",
            "继续执行",
            "继续开发",
            "继续实现",
            "批准",
        ]
        .iter()
        .any(|word| trimmed.contains(word))
        || trimmed.starts_with("执行计划")
        || trimmed.starts_with("实施计划")
        || trimmed.starts_with("执行吧")
        || trimmed.starts_with("实施吧")
        || trimmed.starts_with("执行下去")
        || trimmed.starts_with("实施下去")
        || trimmed.contains("同意该方案")
        || trimmed.contains("同意此方案")
        || trimmed.contains("同意这个方案")
        || trimmed.contains("就按这个方案")
        || trimmed.contains("就按该方案")
        || trimmed.contains("就按此方案")
        || trimmed.contains("就按这个计划")
        || trimmed.contains("就按计划")
}

/// 自动进入规划模式时的前一个模式：当前已是规划则回到编辑，否则保留当前。
pub fn plan_auto_enter_previous(mode_code: &str) -> &'static str {
    match mode_code {
        "plan" => "edit",
        "confirm" => "confirm",
        "full" => "full",
        "edit" => "edit",
        _ => "edit",
    }
}

/// 模式代码转中文标签（用于恢复模式的 toast）。
pub fn mode_label_from_code(code: &str) -> &str {
    match code {
        "plan" => "规划",
        "confirm" => "确认",
        "edit" => "编辑",
        "full" => "完全",
        other => other,
    }
}

/// 计划确认后恢复原模式的 toast（对齐 `omp.planAutoExit`）。
pub fn plan_auto_exit_toast(mode_code: &str) -> String {
    format!("已恢复「{}」，按计划执行", mode_label_from_code(mode_code))
}

/// 进入自动规划模式时的 toast（对齐 `omp.planAutoEnter`）。
pub const PLAN_AUTO_ENTER_TOAST: &str =
    "任务较复杂：已切到计划模式（只读）等确认，点「按计划执行」后自动恢复原档位";

/// 直接键入确认文案时是否应静默恢复原模式（对齐 Tauri `approvePlanByTyping`）。
pub fn should_approve_plan_by_typing(
    has_pending_plan: bool,
    busy: bool,
    exited: bool,
    remote: bool,
    text: &str,
) -> bool {
    has_pending_plan
        && !busy
        && !exited
        && !remote
        && is_plan_approval_text(text)
}

/// 模型选择器：常用区前 3、二级面板一屏上限 12。
pub const MAX_FREQUENT_MODELS: usize = 3;
pub const MAX_VISIBLE_MODELS: usize = 12;

fn normalize_model_selector(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// 常用模型：按使用次数降序、最近使用降序，取前 3；当前模型兜底。
pub fn frequent_models(
    selectors: &[String],
    stats: &BTreeMap<String, (u64, i64)>,
    current: &str,
) -> Vec<String> {
    let available: Vec<(&String, String)> = selectors
        .iter()
        .map(|selector| (selector, normalize_model_selector(selector)))
        .collect();
    let find_model = |key: &str| -> Option<&String> {
        let key = normalize_model_selector(key);
        available
            .iter()
            .find(|(_, normalized)| *normalized == key)
            .or_else(|| {
                available
                    .iter()
                    .find(|(selector, _)| {
                        selector
                            .rsplit('/')
                            .next()
                            .map(normalize_model_selector)
                            .as_deref()
                            == Some(key.as_str())
                    })
            })
            .map(|(selector, _)| *selector)
    };
    let mut hits: Vec<(String, u64, i64)> = Vec::new();
    for (key, (count, last)) in stats {
        if let Some(selector) = find_model(key) {
            if !hits.iter().any(|(existing, _, _)| existing == selector) {
                hits.push((selector.clone(), *count, *last));
            }
        }
    }
    if let Some(selector) = find_model(current) {
        if !hits
            .iter()
            .any(|(existing, _, _)| normalize_model_selector(existing) == normalize_model_selector(selector))
        {
            hits.push((selector.clone(), 0, 0));
        }
    }
    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
    hits.into_iter()
        .take(MAX_FREQUENT_MODELS)
        .map(|(selector, _, _)| selector)
        .collect()
}

/// 模型模糊搜索：空白分词后逐个做大小写不敏感的子序列匹配。
pub fn fuzzy_match_text(query: &str, fields: &[&str]) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|token| token.to_ascii_lowercase())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    tokens.iter().all(|token| {
        fields.iter().any(|field| {
            let haystack = field.to_ascii_lowercase();
            if haystack.contains(token.as_str()) {
                return true;
            }
            let mut chars = haystack.chars();
            token.chars().all(|needle| chars.any(|ch| ch == needle))
        })
    })
}

/// 二级模型面板按展示上限截断。
pub fn cap_model_group<T>(items: Vec<T>) -> Vec<T> {
    items.into_iter().take(MAX_VISIBLE_MODELS).collect()
}

/// 供应商展示元数据：别名、声明顺序与模型声明顺序（来自 models.yml）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelProviderMeta {
    pub id: String,
    pub label: String,
    pub model_ids: Vec<String>,
}

/// 模型选择器分组结果：一组 = 一个供应商及其模型（均为声明序）。
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPickerGroup {
    pub provider_id: String,
    pub provider_label: String,
    pub models: Vec<(String, String)>,
}

fn model_provider_id(selector: &str) -> &str {
    selector
        .split_once('/')
        .map(|(provider, _)| provider)
        .filter(|provider| !provider.is_empty())
        .unwrap_or("常用")
}

fn order_provider_models(
    entries: &[(String, String)],
    model_ids: &[String],
) -> Vec<(String, String)> {
    let mut ordered = entries.to_vec();
    if model_ids.is_empty() {
        return ordered;
    }
    ordered.sort_by_key(|(_, selector)| {
        let bare = selector
            .split_once('/')
            .map(|(_, id)| id)
            .unwrap_or(selector.as_str());
        model_ids
            .iter()
            .position(|id| id == bare)
            .unwrap_or(usize::MAX)
    });
    ordered
}

/// 按供应商声明顺序（未登记追加字母序）与模型声明顺序分组；别名缺失回落 provider id。
pub fn model_picker_groups(
    models: &[(String, String)],
    providers: &[ModelProviderMeta],
) -> Vec<ModelPickerGroup> {
    let mut grouped: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (label, selector) in models {
        let provider = model_provider_id(selector);
        if let Some((_, entries)) = grouped.iter_mut().find(|(id, _)| id == provider) {
            entries.push((label.clone(), selector.clone()));
        } else {
            grouped.push((provider.to_string(), vec![(label.clone(), selector.clone())]));
        }
    }
    let label_for = |id: &str| -> String {
        providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.label.trim())
            .filter(|label| !label.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| id.to_string())
    };
    let mut ordered = Vec::new();
    for provider in providers {
        if let Some((_, entries)) = grouped.iter().find(|(id, _)| id == &provider.id) {
            ordered.push(ModelPickerGroup {
                provider_id: provider.id.clone(),
                provider_label: label_for(&provider.id),
                models: order_provider_models(entries, &provider.model_ids),
            });
        }
    }
    let mut rest: Vec<_> = grouped
        .iter()
        .filter(|(id, _)| !providers.iter().any(|provider| &provider.id == id))
        .collect();
    rest.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, entries) in rest {
        ordered.push(ModelPickerGroup {
            provider_id: id.clone(),
            provider_label: label_for(id),
            models: order_provider_models(entries, &[]),
        });
    }
    ordered
}

/// 搜索态：跨供应商平铺，按分组顺序返回 `(provider_id, provider_label, selector)`。
pub fn search_model_picker(
    groups: &[ModelPickerGroup],
    query: &str,
) -> Vec<(String, String, String)> {
    let mut hits = Vec::new();
    for group in groups {
        for (label, selector) in &group.models {
            if fuzzy_match_text(
                query,
                &[label, selector, &group.provider_id, &group.provider_label],
            ) {
                hits.push((
                    group.provider_id.clone(),
                    group.provider_label.clone(),
                    selector.clone(),
                ));
            }
        }
    }
    hits
}

/// 人格选项（用于搜索、来源角标与管理入口）。
#[derive(Clone, Debug, PartialEq)]
pub struct PersonaChoice {
    pub id: String,
    pub name: String,
    pub body: String,
    pub market: bool,
}

/// 人格搜索：空关键字返回全部；否则按名称或正文不区分大小写包含过滤。
pub fn filter_personas(items: &[PersonaChoice], query: &str) -> Vec<PersonaChoice> {
    let key = query.trim().to_ascii_lowercase();
    if key.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|item| {
            item.name.to_ascii_lowercase().contains(&key)
                || item.body.to_ascii_lowercase().contains(&key)
        })
        .cloned()
        .collect()
}

/// 草稿快照（随会话切换保存/恢复，含附件与图片）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposerSnapshot {
    pub draft: String,
    pub attachments: Vec<PathBuf>,
    pub images: Vec<(String, String)>,
    pub original_prompt: Option<String>,
}

pub const MAX_COMPOSER_SNAPSHOTS: usize = 20;

/// 草稿快照表：同键覆盖、超 20 份淘汰最旧。
#[derive(Clone, Debug, Default)]
pub struct ComposerSnapshotStore {
    entries: Vec<(String, ComposerSnapshot)>,
}

impl ComposerSnapshotStore {
    pub fn save(&mut self, key: &str, snapshot: ComposerSnapshot) {
        if key.is_empty() {
            return;
        }
        self.entries.retain(|(existing, _)| existing != key);
        self.entries.push((key.to_string(), snapshot));
        while self.entries.len() > MAX_COMPOSER_SNAPSHOTS {
            self.entries.remove(0);
        }
    }

    pub fn get(&self, key: &str) -> Option<&ComposerSnapshot> {
        self.entries
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, snapshot)| snapshot)
    }

    pub fn take(&mut self, key: &str) -> Option<ComposerSnapshot> {
        let index = self.entries.iter().position(|(existing, _)| existing == key)?;
        Some(self.entries.remove(index).1)
    }

    pub fn discard(&mut self, key: &str) {
        self.entries.retain(|(existing, _)| existing != key);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 提交成功后清理快照：草稿一致时清草稿与优化原稿；已提交的附件/图片剔除，保留新输入。
pub fn clear_submitted_snapshot(
    snapshot: &mut ComposerSnapshot,
    submitted_draft: &str,
    submitted_attachments: &[PathBuf],
    submitted_images: &[(String, String)],
) {
    if snapshot.draft == submitted_draft {
        snapshot.draft.clear();
        snapshot.original_prompt = None;
    }
    snapshot
        .attachments
        .retain(|path| !submitted_attachments.contains(path));
    snapshot.images.retain(|image| {
        !submitted_images
            .iter()
            .any(|submitted| submitted.0 == image.0 && submitted.1 == image.1)
    });
}

/// 选中文字/文件节点拖入输入框：位移阈值 6px。
pub const DRAG_THRESHOLD_PX: f32 = 6.0;

pub fn drag_exceeded(dx: f32, dy: f32) -> bool {
    (dx * dx + dy * dy).sqrt() >= DRAG_THRESHOLD_PX
}

/// 按光标位置插入草稿文本（光标越界或落在非字符边界时钳制到前一个有效边界）。
pub fn insert_draft_text(draft: &str, text: &str, cursor: Option<usize>) -> (String, usize) {
    let mut at = cursor.unwrap_or(draft.len()).min(draft.len());
    while at > 0 && !draft.is_char_boundary(at) {
        at -= 1;
    }
    let mut next = String::with_capacity(draft.len() + text.len());
    next.push_str(&draft[..at]);
    next.push_str(text);
    next.push_str(&draft[at..]);
    let caret = at + text.len();
    (next, caret)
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
                token_budget: Some(500_000),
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
        assert_eq!(restored.project("F:/a").token_budget, Some(500_000));
        assert_eq!(
            data["gpuiWelcomeDrafts"]["projects"]["F:/a"]["tokenBudget"],
            500_000
        );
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
    fn directory_completions_are_marked_and_searched_from_project_root() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("src/deep")).unwrap();
        std::fs::write(temp.path().join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(temp.path().join("README.md"), "hello").unwrap();

        let items = search_files_in(temp.path(), "s", 50);
        assert!(items.iter().any(|item| item == "src/"), "{items:?}");
        assert!(items.iter().any(|item| item == "src/deep/"), "{items:?}");
        assert!(items.iter().any(|item| item == "src/main.rs"), "{items:?}");
        assert!(items.iter().all(|item| !item.starts_with(".git")));
        assert!(is_directory_completion("src/"));
        assert!(!is_directory_completion("src/main.rs"));

        let WelcomeCompletion::File { items, .. } =
            completion_for_project("打开 @s", "打开 @s".len(), temp.path().to_str())
        else {
            panic!("应按项目根目录补全");
        };
        assert!(items.iter().any(|item| item == "src/"));
        assert!(items.iter().any(|item| is_directory_completion(item)));
    }

    #[test]
    fn remote_project_completion_degrades_to_no_file_items() {
        assert!(is_remote_project_root("remote:host:/repo"));
        assert!(!is_remote_project_root("F:/repo"));
        let remote = completion_for_project("看 @src", "看 @src".len(), Some("remote:host:/repo"));
        assert!(remote.is_none(), "{remote:?}");
        // 斜杠命令不依赖文件系统，远端会话仍可用。
        let remote_slash = completion_for_project("/mc", 3, Some("remote:host:/repo"));
        assert!(matches!(remote_slash, WelcomeCompletion::Slash { .. }));
        assert!(remote_slash
            .values()
            .starts_with(&["/mcp ".to_owned(), "/compact ".to_owned()]));
    }
    #[test]
    fn slash_and_mcp_subcommands_complete_at_cursor() {
        let completion = completion_for("/mc", 3);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        assert!(completion
            .values()
            .starts_with(&["/mcp ".to_owned(), "/compact ".to_owned()]));
        assert!(completion_for("/mc ", 4).is_none());
        let completion = completion_for("/mcp re", 7);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        let values = completion.values();
        for item in [
            "/mcp reauth ",
            "/mcp reload ",
            "/mcp reconnect ",
            "/mcp resources ",
        ] {
            assert!(values.iter().any(|candidate| candidate == item), "{values:?}");
        }
        assert!(
            matches!(completion_with_files("hello @sr world", 9, |_| vec!["src/main.rs".into()]),
            WelcomeCompletion::File { items, .. } if items == vec!["src/main.rs"])
        );
    }
    #[test]
    fn slash_ranking_prefers_prefix_then_subsequence_and_reports_highlight_ranges() {
        let commands = builtin_slash_commands();
        let ranked = rank_slash_commands(&commands, "mdl");
        assert_eq!(ranked.first().map(|item| item.name.as_str()), Some("model"));
        let model = &ranked[0];
        assert_eq!(model.ranges, vec![(0, 5)]);
        let compact = rank_slash_commands(&commands, "cpt")
            .into_iter()
            .find(|item| item.name == "compact")
            .expect("子序列应命中 compact");
        assert!(!compact.ranges.is_empty());
    }

    #[test]
    fn reported_commands_override_builtin_and_merge_sources() {
        let reported = vec![
            omp_core::session_transcript::AvailableCommand {
                name: "model".into(),
                description: "omp 上报的模型命令".into(),
                source: "builtin".into(),
                ..Default::default()
            },
            omp_core::session_transcript::AvailableCommand {
                name: "deploy".into(),
                description: "deploy the app".into(),
                subcommands: vec!["staging".into(), "prod".into()],
                source: "skill".into(),
                ..Default::default()
            },
        ];
        let merged = merged_slash_commands(&reported);
        let model = merged.iter().find(|item| item.name == "model").unwrap();
        assert_eq!(model.description, "omp 上报的模型命令");
        let deploy_index = merged.iter().position(|item| item.name == "deploy").unwrap();
        let init_index = merged.iter().position(|item| item.name == "init").unwrap();
        assert!(deploy_index > init_index, "skill 命令应排在 builtin 之后");
        let completion = completion_for_project_with_commands("/dep", 4, None, &reported);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        assert_eq!(
            completion.values().first().map(String::as_str),
            Some("/deploy ")
        );
        let completion = completion_for_project_with_commands("/deploy p", 9, None, &reported);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        assert_eq!(completion.values(), vec!["/deploy prod ".to_owned()]);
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
        move_selection(&mut index, completion.len(), 1);
        completion.set_index(index);
        assert_eq!(completion.index(), 1, "{completion:?}");
        assert_eq!(completion.len(), completion.total());
        assert!(completion.len() >= 5);
        assert_eq!(completion.values()[0], "/mcp ");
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
    fn 历史方向键只在首末行无选区和无修饰键时接管() {
        use HistoryKeyAction::*;
        let text = "第一行\n第二行";
        assert_eq!(
            history_key_action(text, (3, 3), "up", false, false, false, false),
            Some(Prev)
        );
        assert_eq!(
            history_key_action(text, (3, 3), "down", false, false, false, false),
            None
        );
        assert_eq!(
            history_key_action(text, (10, 10), "down", false, false, false, false),
            Some(Next)
        );
        assert_eq!(
            history_key_action(text, (10, 10), "up", false, false, false, false),
            None
        );
        // 选区存在时不抢占方向键
        assert_eq!(
            history_key_action(text, (3, 6), "up", false, false, false, false),
            None
        );
        // 修饰键（§Shift+↑ / Alt+↑）不接管；Ctrl+↑ 打开选择器
        assert_eq!(
            history_key_action(text, (3, 3), "up", false, false, true, false),
            None
        );
        assert_eq!(
            history_key_action(text, (3, 3), "up", true, false, false, false),
            Some(Picker)
        );
        assert_eq!(
            history_key_action(text, (3, 6), "up", true, false, false, false),
            Some(Picker)
        );
    }

    #[test]
    fn 补全菜单多_token_回填与文件截断计数() {
        let completion = completion_for("/mc", 3);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        assert_eq!(completion.total(), completion.len());
        assert!(completion.total() >= 3);
        assert!(completion
            .values()
            .starts_with(&["/mcp ".to_owned(), "/compact ".to_owned()]));
        // 多 token：/mcp re 整段替换为完整子命令
        let (text, cursor) = accept_completion("hi /mcp re there", 10, "/mcp reload ");
        assert_eq!(text, "hi /mcp reload  there");
        assert_eq!(cursor, 15);
        // 一级之后敲空格的二级菜单
        let completion = completion_for("/mcp ", 5);
        assert!(matches!(completion, WelcomeCompletion::Slash { .. }));
        assert_eq!(completion.total(), MCP_SUBCOMMANDS.len());
        assert!(completion.values().contains(&"/mcp reload ".to_owned()));
        // `@ ` 也允许出现，回填会覆盖 @ 与查询词
        let WelcomeCompletion::File { items, .. } =
            completion_with_files("look @ src", 10, |query| vec![format!("src/{query}.rs")])
        else {
            panic!()
        };
        assert_eq!(items, vec!["src/src.rs".to_owned()]);
        let (text, cursor) = accept_completion("see @ sr tail", 8, "@src/main.rs ");
        assert_eq!(text, "see @src/main.rs  tail");
        assert_eq!(cursor, 17);
        // 文件补全按 50 条截断
        let WelcomeCompletion::File { items, .. } = completion_with_files("look @a", 6, |_| {
            (0..80).map(|i| format!("file{i}.rs")).collect()
        }) else {
            panic!()
        };
        assert_eq!(items.len(), FILE_MENTION_MAX_ITEMS);
        assert_eq!(FILE_MENTION_DEBOUNCE_MS, 150);
    }

    #[test]
    fn 目标芯片覆盖六种状态与时长预算摘要() {
        assert_eq!(goal_status_label("active"), "进行中");
        assert_eq!(goal_status_label("paused"), "已暂停");
        assert_eq!(goal_status_label("budget-limited"), "预算用尽");
        assert_eq!(goal_status_label("complete"), "已完成");
        assert_eq!(goal_status_label("dropped"), "已放弃");
        assert_eq!(goal_status_label("something-new"), "未知");
        assert_eq!(goal_elapsed_label(42), "已用 42 秒");
        assert_eq!(goal_elapsed_label(125), "已用 2 分钟");
        assert_eq!(goal_elapsed_label(3725), "已用 1 小时 2 分钟");
        assert_eq!(goal_chip_summary(&"目".repeat(45)).chars().count(), 41);
        assert_eq!(goal_chip_summary("  目标  "), "目标");
        assert_eq!(goal_budget_percent(500, Some(1000)), Some(50));
        assert_eq!(goal_budget_percent(2000, Some(1000)), Some(100));
        assert_eq!(goal_budget_percent(10, None), None);
    }

    #[test]
    fn 模型模糊搜索支持分词与子序列() {
        assert!(fuzzy_match_text("", &["DeepSeek V4.1 Flash", "magpie/DeepSeek-V4.1-Flash"]));
        assert!(fuzzy_match_text("dsv4", &["DeepSeek V4.1 Flash", "magpie/DeepSeek-V4.1-Flash"]));
        assert!(fuzzy_match_text("magpie flash", &["DeepSeek V4.1 Flash", "magpie/DeepSeek-V4.1-Flash"]));
        assert!(fuzzy_match_text("深度求索", &["深度求索 V4"]));
        assert!(!fuzzy_match_text("claude", &["DeepSeek V4.1 Flash", "magpie/DeepSeek-V4.1-Flash"]));
    }

    #[test]
    fn 模型选择器按供应商与模型声明顺序分组并平铺搜索() {
        let providers = vec![
            ModelProviderMeta {
                id: "zhipu".into(),
                label: "智谱 GLM".into(),
                model_ids: vec!["glm-5".into(), "glm-4".into()],
            },
            ModelProviderMeta {
                id: "magpie".into(),
                label: " ".into(),
                model_ids: vec!["b".into()],
            },
        ];
        let models = vec![
            ("GLM 4".to_string(), "zhipu/glm-4".to_string()),
            ("GLM 5".to_string(), "zhipu/glm-5".to_string()),
            ("Alpha".to_string(), "aaa/alpha".to_string()),
            ("B".to_string(), "magpie/b".to_string()),
        ];
        let groups = model_picker_groups(&models, &providers);
        let ids: Vec<_> = groups.iter().map(|group| group.provider_id.as_str()).collect();
        assert_eq!(ids, ["zhipu", "magpie", "aaa"]);
        assert_eq!(groups[0].provider_label, "智谱 GLM");
        assert_eq!(groups[1].provider_label, "magpie");
        let ordered: Vec<_> = groups[0]
            .models
            .iter()
            .map(|(_, selector)| selector.as_str())
            .collect();
        assert_eq!(ordered, ["zhipu/glm-5", "zhipu/glm-4"]);
        let hits = search_model_picker(&groups, "智谱");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].2, "zhipu/glm-5");
        assert_eq!(hits[1].2, "zhipu/glm-4");
        assert!(search_model_picker(&groups, "no-such-model").is_empty());
    }

    #[test]
    fn 输入禁用态与发送键加载态随优化和发送门控() {
        assert!(composer_input_disabled(false, false, false));
        assert!(composer_input_disabled(true, true, false));
        assert!(composer_input_disabled(true, false, true));
        assert!(!composer_input_disabled(true, false, false));
        assert_eq!(send_button_state("  ", true, false, false), (true, false));
        assert_eq!(send_button_state("hi", true, false, false), (false, false));
        assert_eq!(send_button_state("hi", true, false, true), (true, true));
        assert_eq!(send_button_state("hi", true, true, false), (true, false));
    }
}

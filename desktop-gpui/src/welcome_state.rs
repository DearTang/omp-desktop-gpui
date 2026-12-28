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
        total: usize,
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
    /// 未截断的命中总数（Tauri 菜单底部计数）。
    pub fn total(&self) -> usize {
        match self {
            Self::Slash { items, total, .. } => *total,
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
    if root.is_some_and(is_remote_project_root) {
        return completion_with_files(text, cursor, |_| Vec::new());
    }
    let root = root.map(std::path::PathBuf::from);
    completion_with_files(text, cursor, |query| match root.as_deref() {
        Some(root) => search_files_in(root, query, 50),
        None => search_files(query, 50),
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
fn slash_context(before: &str) -> Option<(&str, Option<&str>)> {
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
fn file_context(before: &str) -> Option<(usize, &str)> {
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
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    if let Some((command, sub)) = slash_context(before) {
        if let Some(subquery) = sub {
            if command != "mcp" {
                return WelcomeCompletion::None;
            }
            let subquery = subquery.to_lowercase();
            let matched: Vec<&str> = MCP_SUBCOMMANDS
                .iter()
                .copied()
                .filter(|item| subquery.is_empty() || item.starts_with(&subquery))
                .collect();
            let total = matched.len();
            let items: Vec<String> = matched
                .into_iter()
                .take(SLASH_MAX_ITEMS)
                .map(|item| format!("/mcp {item} "))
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
        let matched: Vec<&str> = COMMANDS
            .iter()
            .copied()
            .filter(|name| fuzzy_match(command, name))
            .collect();
        let total = matched.len();
        let items: Vec<String> = matched
            .into_iter()
            .take(SLASH_MAX_ITEMS)
            .map(|name| format!("/{name} "))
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
    if let Some((_, query)) = file_context(before) {
        let items: Vec<String> = files(query)
            .into_iter()
            .take(FILE_MENTION_MAX_ITEMS)
            .collect();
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

/// 有界、确定性的项目文件搜索，返回相对路径；目录项以 `/` 结尾。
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
                if let Ok(relative) = path.strip_prefix(root) {
                    let relative = format!("{}/", relative.to_string_lossy().replace('\\', "/"));
                    if query.is_empty() || fuzzy_match(&query, &relative) {
                        found.push(relative);
                        if found.len() >= limit {
                            found.sort();
                            found.dedup();
                            return found;
                        }
                    }
                }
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
    format!("已切换到思考模式：{level}")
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

/// 二级模型面板按展示上限截断。
pub fn cap_model_group<T>(items: Vec<T>) -> Vec<T> {
    items.into_iter().take(MAX_VISIBLE_MODELS).collect()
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

/// 拖入草稿文本：raw 原样；带行区间生成 `@路径#L起-L止` + 代码块；仅路径生成 `@路径 `。
pub fn build_drop_text(
    path: &str,
    start_line: Option<u32>,
    end_line: Option<u32>,
    text: &str,
    raw: bool,
) -> String {
    if raw {
        return path.to_string();
    }
    match (start_line, end_line) {
        (Some(start), Some(end)) => {
            format!("@{path}#L{start}-L{end}\n```\n{text}\n```\n")
        }
        _ => format!("@{path} "),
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
        assert!(matches!(
            completion_for_project("/mc", 3, Some("remote:host:/repo")),
            WelcomeCompletion::Slash { items, .. } if items == vec!["/mcp ".to_owned(), "/compact ".to_owned()]
        ));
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
        let WelcomeCompletion::Slash { items, total, .. } = completion_for("/mc", 3) else {
            panic!()
        };
        assert_eq!(total, 2);
        assert_eq!(items, vec!["/mcp ".to_owned(), "/compact ".to_owned()]);
        // 多 token：/mcp re 整段替换为完整子命令
        let (text, cursor) = accept_completion("hi /mcp re there", 10, "/mcp reload ");
        assert_eq!(text, "hi /mcp reload  there");
        assert_eq!(cursor, 15);
        // 一级之后敲空格的二级菜单
        let WelcomeCompletion::Slash { items, total, .. } = completion_for("/mcp ", 5) else {
            panic!()
        };
        assert_eq!(total, MCP_SUBCOMMANDS.len());
        assert!(items.contains(&"/mcp reload ".to_owned()));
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

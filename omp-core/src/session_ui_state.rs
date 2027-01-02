//! 会话界面内存状态：按会话 id 隔离，LRU 上限 20，仅内存不持久化。

use std::collections::HashMap;

use serde_json::Value;

use crate::plan_annotations::PlanAnnotationDraft;

pub const MAX_SESSION_UI: usize = 20;
/// 标签条规范顺序：标签位置固定，不随打开先后跳动。
pub const SIDE_PANEL_ORDER: [&str; 6] = ["agents", "terminal", "files", "changes", "git", "preview"];

#[derive(Clone, Debug, PartialEq)]
pub struct SessionUiState {
    pub btw_open: bool,
    pub subagents_open: bool,
    pub memories_open: bool,
    pub history_open: bool,
    pub context_panel_open: bool,
    pub capability_panel_open: bool,
    pub hud_collapsed: bool,
    pub hud_proc_open: bool,
    pub hud_terminal_open: bool,
    pub hud_agents_open: bool,
    pub hud_my_terminal_open: bool,
    pub focused_agent_id: Option<String>,
    pub side_tabs: Vec<String>,
    pub side_tab: Option<String>,
    pub preview_url: String,
    pub preview_screenshot: Option<String>,
    pub focused_run_id: Option<String>,
    pub focused_file_path: Option<String>,
    pub focused_file_root: Option<String>,
    pub focused_file_line: Option<u32>,
    pub focused_file_end_line: Option<u32>,
    pub change_preselect: Vec<String>,
    pub change_request: Option<Value>,
    pub file_draft_dirty: bool,
    pub selected_subagent_id: Option<String>,
    /// 折叠三态：None 自动，Some(true) 展开全部，Some(false) 折叠全部。
    pub force_expanded: Option<bool>,
    pub info_bar_expanded: Option<bool>,
    pub info_open: bool,
    pub prose_only: bool,
    pub plan_notes: HashMap<String, PlanAnnotationDraft>,
}

// 与 Tauri `session-ui-state.ts` defaults() 一致：任务（进程）组与子智能体默认展开，
// 终端与「我的终端」默认收起。放在 Default 而不是首次渲染时补丁，否则条目被其它
// 界面操作先创建（默认全 false）时，任务列表就默认折叠了。
impl Default for SessionUiState {
    fn default() -> Self {
        Self {
            btw_open: false,
            subagents_open: false,
            memories_open: false,
            history_open: false,
            context_panel_open: false,
            capability_panel_open: false,
            hud_collapsed: false,
            hud_proc_open: true,
            hud_terminal_open: false,
            hud_agents_open: true,
            hud_my_terminal_open: false,
            focused_agent_id: None,
            side_tabs: Vec::new(),
            side_tab: None,
            preview_url: String::new(),
            preview_screenshot: None,
            focused_run_id: None,
            focused_file_path: None,
            focused_file_root: None,
            focused_file_line: None,
            focused_file_end_line: None,
            change_preselect: Vec::new(),
            change_request: None,
            file_draft_dirty: false,
            selected_subagent_id: None,
            force_expanded: None,
            info_bar_expanded: None,
            info_open: false,
            prose_only: false,
            plan_notes: HashMap::new(),
        }
    }
}

/// 打开（或激活）侧栏标签：已打开只切激活，否则按规范顺序插入。
pub fn open_side_panel(state: &mut SessionUiState, tab: &str) {
    if !SIDE_PANEL_ORDER.contains(&tab) {
        return;
    }
    if !state.side_tabs.iter().any(|item| item == tab) {
        state.side_tabs.push(tab.to_string());
        state.side_tabs.sort_by_key(|item| {
            SIDE_PANEL_ORDER
                .iter()
                .position(|known| known == item)
                .unwrap_or(usize::MAX)
        });
    }
    state.side_tab = Some(tab.to_string());
}

/// 关闭标签：关的是当前激活标签时优先交给右邻，没有则左邻。返回是否还有标签。
pub fn close_side_panel(state: &mut SessionUiState, tab: &str) -> bool {
    let Some(position) = state.side_tabs.iter().position(|item| item == tab) else {
        return !state.side_tabs.is_empty();
    };
    state.side_tabs.remove(position);
    if state.side_tab.as_deref() == Some(tab) {
        state.side_tab = state
            .side_tabs
            .get(position)
            .or_else(|| position.checked_sub(1).and_then(|left| state.side_tabs.get(left)))
            .cloned();
    }
    !state.side_tabs.is_empty()
}

pub struct SessionUiRegistry {
    max: usize,
    entries: HashMap<String, SessionUiState>,
    /// 最久未用在前，最近使用在后。
    order: Vec<String>,
}

impl Default for SessionUiRegistry {
    fn default() -> Self {
        Self::new(MAX_SESSION_UI)
    }
}

impl SessionUiRegistry {
    pub fn new(max: usize) -> Self {
        Self {
            max: max.max(1),
            entries: HashMap::new(),
            order: Vec::new(),
        }
    }

    pub fn max(&self) -> usize {
        self.max
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn touch_order(&mut self, key: &str) {
        if let Some(position) = self.order.iter().position(|item| item == key) {
            self.order.remove(position);
        }
        self.order.push(key.to_string());
    }

    fn evict_overflow(&mut self) {
        while self.entries.len() > self.max {
            if self.order.is_empty() {
                break;
            }
            let oldest = self.order.remove(0);
            self.entries.remove(&oldest);
        }
    }

    /// 取会话界面状态；不存在时创建默认值。每次访问都会刷新 LRU。
    pub fn get_or_insert(&mut self, key: &str) -> &mut SessionUiState {
        if !self.entries.contains_key(key) {
            self.entries.insert(key.to_string(), SessionUiState::default());
        }
        self.touch_order(key);
        self.evict_overflow();
        self.entries.entry(key.to_string()).or_default()
    }

    pub fn touch(&mut self, key: &str) {
        if self.entries.contains_key(key) {
            self.touch_order(key);
        }
    }

    pub fn peek(&self, key: &str) -> Option<&SessionUiState> {
        self.entries.get(key)
    }

    pub fn mutate<R>(&mut self, key: &str, f: impl FnOnce(&mut SessionUiState) -> R) -> R {
        let state = self.get_or_insert(key);
        f(state)
    }

    pub fn discard(&mut self, key: &str) {
        self.entries.remove(key);
        self.order.retain(|item| item != key);
    }

    /// 临时会话 id 落成真实 id 时迁移状态，不丢失 LRU 位置。
    pub fn migrate(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let state = self.entries.remove(old).unwrap_or_default();
        self.order.retain(|item| item != old && item != new);
        self.entries.insert(new.to_string(), state);
        self.order.push(new.to_string());
        self.evict_overflow();
    }

    pub fn keys_lru(&self) -> &[String] {
        &self.order
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_oldest_after_limit() {
        let mut registry = SessionUiRegistry::new(20);
        for index in 0..20 {
            registry.get_or_insert(&format!("s{index}")).btw_open = index == 0;
        }
        // 触碰 s0，使其变成最近使用，应淘汰 s1。
        assert!(registry.get_or_insert("s0").btw_open);
        registry.get_or_insert("s20");
        assert_eq!(registry.len(), 20);
        assert!(registry.peek("s0").is_some());
        assert!(registry.peek("s1").is_none());
        assert_eq!(registry.keys_lru().first().unwrap(), "s2");
    }

    #[test]
    fn discard_and_migrate_keep_state() {
        let mut registry = SessionUiRegistry::default();
        registry.get_or_insert("tmp").side_tab = Some("git".into());
        registry.migrate("tmp", "real");
        assert!(registry.peek("tmp").is_none());
        assert_eq!(registry.peek("real").unwrap().side_tab.as_deref(), Some("git"));
        registry.discard("real");
        assert!(registry.is_empty());
    }

    #[test]
    fn default_opens_hud_task_and_agent_sections() {
        let state = SessionUiState::default();
        assert!(state.hud_proc_open);
        assert!(state.hud_agents_open);
        assert!(!state.hud_collapsed);
        assert!(!state.hud_terminal_open);
        assert!(!state.hud_my_terminal_open);
    }

    #[test]
    fn side_tabs_follow_canonical_order_and_neighbor_activation() {
        let mut state = SessionUiState::default();
        open_side_panel(&mut state, "git");
        open_side_panel(&mut state, "agents");
        open_side_panel(&mut state, "files");
        assert_eq!(state.side_tabs, vec!["agents", "files", "git"]);
        assert_eq!(state.side_tab.as_deref(), Some("files"));
        assert!(close_side_panel(&mut state, "files"));
        assert_eq!(state.side_tab.as_deref(), Some("git"));
        assert!(close_side_panel(&mut state, "git"));
        assert_eq!(state.side_tab.as_deref(), Some("agents"));
        assert!(!close_side_panel(&mut state, "agents"));
        assert!(!close_side_panel(&mut state, "agents"));
        assert_eq!(state.side_tab, None);
        open_side_panel(&mut state, "unknown");
        assert!(state.side_tabs.is_empty());
    }
}

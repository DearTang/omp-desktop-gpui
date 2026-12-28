//! 输入框 prompt 历史：↑/↓ 逐条召回与 Ctrl+↑ 选择器的数据层。
//!
//! 移植自 Tauri 版 `prompt-history.ts`：按 tab 维护「新→旧」的去重历史、游标与草稿暂存。

use std::collections::HashMap;

/// 硬顶：设置里的上限被改坏时的兜底。
pub const HARD_MAX: usize = 200;

#[derive(Default)]
pub struct PromptHistory {
    /// 键 = tabId；值 = 倒序历史（新→旧）。
    histories: HashMap<String, Vec<String>>,
    /// 游标：-1 = 不在历史里（显示草稿），≥0 = 正在看第 n 条。
    cursors: HashMap<String, i32>,
    /// 首次进入历史时暂存的草稿。
    stash: HashMap<String, String>,
}

impl PromptHistory {
    /// 记录一条已发送的 prompt：全量去重后置顶，并退出历史态。
    pub fn push(&mut self, tab: &str, prompt: &str) {
        let text = prompt.trim();
        if tab.is_empty() || text.is_empty() {
            return;
        }
        let mut list = Vec::with_capacity(1);
        list.push(text.to_string());
        if let Some(previous) = self.histories.get(tab) {
            list.extend(previous.iter().filter(|item| item.as_str() != text).cloned());
        }
        list.truncate(HARD_MAX);
        self.histories.insert(tab.to_string(), list);
        self.cursors.insert(tab.to_string(), -1);
        self.stash.remove(tab);
    }

    /// 用一段会话历史（旧→新）回填：已有条目优先，合并后仍是新→旧。
    pub fn seed(&mut self, tab: &str, prompts: &[String]) {
        if tab.is_empty() || prompts.is_empty() {
            return;
        }
        let existing = self.histories.get(tab).cloned().unwrap_or_default();
        let mut seen: std::collections::HashSet<String> = existing.iter().cloned().collect();
        let mut merged = Vec::new();
        for raw in prompts.iter().rev() {
            let text = raw.trim();
            if text.is_empty() || !seen.insert(text.to_string()) {
                continue;
            }
            merged.push(text.to_string());
        }
        if merged.is_empty() {
            return;
        }
        let mut next = existing;
        next.extend(merged);
        next.truncate(HARD_MAX);
        self.histories.insert(tab.to_string(), next);
    }

    /// 上/下走一步：返回要写进输入框的文本；`None` 表示这一步不改输入框。
    /// `direction` 是按键方向：-1 = ↑（走向更旧），1 = ↓（退回草稿）。
    pub fn step(&mut self, tab: &str, direction: i32, draft: &str, limit: usize) -> Option<String> {
        if tab.is_empty() {
            return None;
        }
        let visible: Vec<String> = self.options(tab, limit);
        if visible.is_empty() {
            return None;
        }
        let current = self.cursors.get(tab).copied().unwrap_or(-1);
        let next = current - direction;
        if next < -1 || (next >= 0 && next as usize >= visible.len()) {
            return None;
        }
        if current == -1 {
            self.stash.insert(tab.to_string(), draft.to_string());
        }
        self.cursors.insert(tab.to_string(), next);
        if next == -1 {
            return Some(self.stash.remove(tab).unwrap_or_default());
        }
        Some(visible[next as usize].clone())
    }

    /// 临时 id 迁成真实会话 id 时把历史、游标与草稿一起搬过去。
    pub fn migrate(&mut self, from: &str, to: &str) {
        if from.is_empty() || to.is_empty() || from == to {
            return;
        }
        if let Some(list) = self.histories.remove(from) {
            let existing = self.histories.get(to).cloned().unwrap_or_default();
            let mut seen: std::collections::HashSet<String> = existing.iter().cloned().collect();
            let mut merged = existing;
            for item in list {
                if seen.insert(item.clone()) {
                    merged.push(item);
                }
            }
            merged.truncate(HARD_MAX);
            self.histories.insert(to.to_string(), merged);
        }
        if let Some(cursor) = self.cursors.remove(from) {
            self.cursors.insert(to.to_string(), cursor);
        }
        if let Some(stash) = self.stash.remove(from) {
            self.stash.insert(to.to_string(), stash);
        }
    }

    /// 会话关闭时清掉它的历史、游标与草稿。
    pub fn discard(&mut self, tab: &str) {
        self.histories.remove(tab);
        self.cursors.remove(tab);
        self.stash.remove(tab);
    }

    /// 输入框内容被手动改动时调用：退出历史态。
    pub fn exit(&mut self, tab: &str) {
        if self.cursors.get(tab).copied().unwrap_or(-1) >= 0 {
            self.cursors.insert(tab.to_string(), -1);
            self.stash.remove(tab);
        }
    }

    /// 上限内的倒序历史（上限为 0 → 空）。
    pub fn options(&self, tab: &str, limit: usize) -> Vec<String> {
        let Some(list) = self.histories.get(tab) else {
            return Vec::new();
        };
        let take = list.len().min(limit);
        list[..take].to_vec()
    }

    /// 选择器选中后退出历史态。
    pub fn reset_cursor(&mut self, tab: &str) {
        self.cursors.insert(tab.to_string(), -1);
        self.stash.remove(tab);
    }
}

/// 剥掉 GUI 自己拼进下发的模式指令与附件段，只留用户当初打的正文。
pub fn strip_injected_prompt(body: &str, directives: &[&str], attach_label: &str) -> String {
    let mut rest = body.trim();
    if rest.is_empty() {
        return String::new();
    }
    for _ in 0..4 {
        let Some(hit) = directives
            .iter()
            .find(|directive| !directive.is_empty() && rest.starts_with(**directive))
        else {
            break;
        };
        rest = rest[hit.len()..].trim_start_matches('\n');
        // 与 JS `replace(/^\n\n/, '')` 等价：只吃掉最多两个换行。
        if let Some(stripped) = rest.strip_prefix("\n\n") {
            rest = stripped;
        }
    }
    if !attach_label.is_empty() {
        if let Some(at) = rest.find(&format!("\n\n{attach_label}")) {
            rest = &rest[..at];
        }
    }
    rest.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_dedupes_globally_and_keeps_newest_first() {
        let mut history = PromptHistory::default();
        history.push("t", " 第一个问题 ");
        history.push("t", "第二个问题");
        history.push("t", "第一个问题");
        history.push("t", "   ");
        history.push("", "无 tab");
        assert_eq!(
            history.options("t", 50),
            vec!["第一个问题".to_string(), "第二个问题".to_string()]
        );
    }

    #[test]
    fn seed_merges_newest_first_with_existing_priority() {
        let mut history = PromptHistory::default();
        history.push("t", "运行中刚问的");
        history.seed("t", &["旧1".into(), "旧2".into(), "运行中刚问的".into()]);
        assert_eq!(
            history.options("t", 50),
            vec!["运行中刚问的".to_string(), "旧2".to_string(), "旧1".to_string()]
        );
    }

    #[test]
    fn step_walks_history_and_restores_draft() {
        let mut history = PromptHistory::default();
        history.push("t", "新");
        history.push("t", "旧");
        history.push("t", "最旧");
        // 历史顺序：最旧 → 旧 → 新
        assert_eq!(history.step("t", -1, "草稿", 50).as_deref(), Some("最旧"));
        assert_eq!(history.step("t", -1, "中途改字", 50).as_deref(), Some("旧"));
        assert_eq!(history.step("t", -1, "中途改字", 50).as_deref(), Some("新"));
        // 超出最旧一条不动
        assert_eq!(history.step("t", -1, "中途改字", 50), None);
        assert_eq!(history.step("t", 1, "", 50).as_deref(), Some("旧"));
        assert_eq!(history.step("t", 1, "", 50).as_deref(), Some("最旧"));
        assert_eq!(history.step("t", 1, "", 50).as_deref(), Some("草稿"));
        // 已在草稿再往下不动
        assert_eq!(history.step("t", 1, "", 50), None);
        // 上限 0 不召回
        assert_eq!(history.step("t", -1, "草稿", 0), None);
        // 空 tab 不召回
        assert_eq!(history.step("", -1, "草稿", 50), None);
    }

    #[test]
    fn exit_and_reset_restore_draft_behavior() {
        let mut history = PromptHistory::default();
        history.push("t", "历史");
        assert_eq!(history.step("t", -1, "草稿", 50).as_deref(), Some("历史"));
        history.exit("t");
        // 退出历史态后再按 ↑ 把当前输入当新草稿暂存
        assert_eq!(history.step("t", -1, "新草稿", 50).as_deref(), Some("历史"));
        assert_eq!(history.step("t", 1, "", 50).as_deref(), Some("新草稿"));
        history.step("t", -1, "草稿2", 50);
        history.reset_cursor("t");
        assert_eq!(history.step("t", 1, "", 50), None);
        history.discard("t");
        assert!(history.options("t", 50).is_empty());
    }

    #[test]
    fn migrate_moves_history_cursor_and_stash_without_duplicates() {
        let mut history = PromptHistory::default();
        history.push("temp", "一");
        history.push("temp", "二");
        history.seed("real", &["旧".into(), "一".into()]);
        assert_eq!(history.step("temp", -1, "草稿", 50).as_deref(), Some("二"));
        history.migrate("temp", "real");
        assert!(history.options("temp", 50).is_empty());
        assert_eq!(
            history.options("real", 50),
            vec!["一".to_string(), "旧".to_string(), "二".to_string()]
        );
        assert_eq!(history.step("real", 1, "", 50).as_deref(), Some("草稿"));
    }

    #[test]
    fn strip_injected_prompt_removes_directives_and_attachments() {
        let directives = ["【模式：计划】\n\n", "【智能附录】"];
        let body = "【模式：计划】\n\n【智能附录】\n\n真实问题\n\n附件：\n- a.rs";
        assert_eq!(
            strip_injected_prompt(body, &directives, "附件："),
            "真实问题"
        );
        assert_eq!(
            strip_injected_prompt("没有注入", &directives, "附件："),
            "没有注入"
        );
        assert_eq!(strip_injected_prompt("  ", &directives, "附件："), "");
    }
}

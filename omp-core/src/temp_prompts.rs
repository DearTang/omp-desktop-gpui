//! 临时提示词：仅在当前会话内有效的一次性快捷指令，按会话 id 隔离。
//!
//! 参考实现写 `sessionStorage`；GPUI 用内存 Map 表达同样语义，关会话时清理。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const MAX_TEMP_PROMPTS: usize = 20;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TempPrompt {
    pub id: String,
    pub label: String,
    pub prompt: String,
}

#[derive(Default)]
pub struct TempPromptStore {
    by_tab: HashMap<String, Vec<TempPrompt>>,
    next_id: u64,
}

fn key_of(tab: Option<&str>) -> String {
    tab.unwrap_or("").to_string()
}

impl TempPromptStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 新增一条；名称或正文去空白后为空则不新增。超过上限淘汰最早一条。
    pub fn add(&mut self, tab: Option<&str>, label: &str, prompt: &str) -> Option<TempPrompt> {
        let label = label.trim();
        let prompt = prompt.trim();
        if label.is_empty() || prompt.is_empty() {
            return None;
        }
        self.next_id += 1;
        let item = TempPrompt {
            id: format!("tp-{}", self.next_id),
            label: label.to_string(),
            prompt: prompt.to_string(),
        };
        let items = self.by_tab.entry(key_of(tab)).or_default();
        if items.len() >= MAX_TEMP_PROMPTS {
            items.remove(0);
        }
        items.push(item.clone());
        Some(item)
    }

    pub fn list(&self, tab: Option<&str>) -> &[TempPrompt] {
        self.by_tab
            .get(&key_of(tab))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 删除一条并返回它，供撤销回填。
    pub fn remove(&mut self, tab: Option<&str>, id: &str) -> Option<TempPrompt> {
        let items = self.by_tab.get_mut(&key_of(tab))?;
        let position = items.iter().position(|item| item.id == id)?;
        let removed = items.remove(position);
        Some(removed)
    }

    /// 撤销删除：id 已存在则不重复插入；追加到末尾。
    pub fn restore(&mut self, tab: Option<&str>, item: TempPrompt) -> bool {
        let items = self.by_tab.entry(key_of(tab)).or_default();
        if items.iter().any(|existing| existing.id == item.id) {
            return false;
        }
        if items.len() >= MAX_TEMP_PROMPTS {
            items.remove(0);
        }
        items.push(item);
        true
    }

    /// 会话关闭/重开时清理；`None` 的欢迎态占位不清理。
    pub fn discard(&mut self, tab: &str) {
        if !tab.is_empty() {
            self.by_tab.remove(tab);
        }
    }

    pub fn clear_all(&mut self) {
        self.by_tab.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_trims_and_drops_empty() {
        let mut store = TempPromptStore::new();
        assert!(store.add(Some("a"), "  ", "x").is_none());
        assert!(store.add(Some("a"), "x", "  ").is_none());
        let item = store.add(Some("a"), " 标题 ", " 正文 ").unwrap();
        assert_eq!(item.label, "标题");
        assert_eq!(item.prompt, "正文");
        assert_eq!(store.list(Some("a")).len(), 1);
        assert!(store.list(Some("b")).is_empty());
    }

    #[test]
    fn caps_at_twenty_evicting_oldest() {
        let mut store = TempPromptStore::new();
        for index in 0..25 {
            store.add(Some("a"), &format!("l{index}"), &format!("p{index}")).unwrap();
        }
        let items = store.list(Some("a"));
        assert_eq!(items.len(), MAX_TEMP_PROMPTS);
        assert_eq!(items.first().unwrap().label, "l5");
        assert_eq!(items.last().unwrap().label, "l24");
    }

    #[test]
    fn remove_restore_and_discard() {
        let mut store = TempPromptStore::new();
        let item = store.add(Some("t"), "a", "b").unwrap();
        let removed = store.remove(Some("t"), &item.id).unwrap();
        assert_eq!(store.remove(Some("t"), &item.id), None);
        assert!(store.restore(Some("t"), removed));
        let duplicate = store.list(Some("t"))[0].clone();
        assert!(!store.restore(Some("t"), duplicate));
        store.discard("t");
        assert!(store.list(Some("t")).is_empty());
    }
}

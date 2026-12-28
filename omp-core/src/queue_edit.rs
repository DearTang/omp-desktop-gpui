//! 队列编辑与合并校验：纯本地逻辑，对应 QueueEditDialog / QueueConsolidationDialog。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueGroup {
    pub id: String,
    pub title: String,
    pub items: Vec<QueueItem>,
    pub after: Vec<String>,
}

/// 保存队列编辑：原文 trim 后非空。
pub fn queue_edit_value(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("队列内容不能为空".into());
    }
    Ok(text.to_string())
}

/// 单条原样，多条按 `1. 标题\n内容` 拼接。
pub fn merge_preview(group: &QueueGroup) -> String {
    if group.items.len() == 1 {
        return group.items[0].text.clone();
    }
    group
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let title = group.title.trim();
            if title.is_empty() {
                format!("{}. {}", index + 1, item.text)
            } else {
                format!("{}. {}\n{}", index + 1, title, item.text)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 依赖组：自身 after 非空，或被其他组的 after 引用，禁止上移/下移。
pub fn group_is_dependent(groups: &[QueueGroup], group_id: &str) -> bool {
    groups.iter().any(|group| {
        (group.id == group_id && !group.after.is_empty())
            || (group.id != group_id && group.after.iter().any(|id| id == group_id))
    })
}

pub fn move_group(groups: &mut Vec<QueueGroup>, index: usize, delta: isize) -> Result<(), String> {
    let target = index as isize + delta;
    if index >= groups.len() {
        return Err("队列分组不存在".into());
    }
    if target < 0 || target >= groups.len() as isize {
        return Ok(());
    }
    if group_is_dependent(groups, &groups[index].id) {
        return Err("依赖分组不能移动".into());
    }
    let target = target as usize;
    groups.swap(index, target);
    Ok(())
}

/// 拆分：每项生成 `${id}-${position}` 的单项组（after 为空），追加到末尾。
pub fn split_group(groups: &mut Vec<QueueGroup>, index: usize) -> Result<(), String> {
    let group = groups
        .get(index)
        .cloned()
        .ok_or_else(|| "队列分组不存在".to_string())?;
    if group.items.len() < 2 {
        return Err("单项分组无需拆分".into());
    }
    groups.remove(index);
    for (position, item) in group.items.into_iter().enumerate() {
        let id = format!("{}-{}", group.id, position);
        groups.push(QueueGroup {
            id: id.clone(),
            title: item.text.clone(),
            items: vec![item],
            after: Vec::new(),
        });
    }
    Ok(())
}

/// 应用合并：先校验 revision，过期返回 stale 错误。
pub fn apply_merge(
    groups: &[QueueGroup],
    queue_revision: u64,
    expected_revision: u64,
) -> Result<Vec<(u64, String)>, String> {
    if queue_revision != expected_revision {
        return Err("队列已变化，请刷新后重试".into());
    }
    if groups.is_empty() {
        return Err("没有可合并的队列分组".into());
    }
    Ok(groups
        .iter()
        .filter(|group| !group.items.is_empty())
        .map(|group| (group.items[0].id, merge_preview(group)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, item: u64, after: &[&str]) -> QueueGroup {
        QueueGroup {
            id: id.to_string(),
            title: format!("标题{id}"),
            items: vec![QueueItem {
                id: item,
                text: format!("内容{item}"),
            }],
            after: after.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn edit_rejects_blank_and_trims() {
        assert!(queue_edit_value("  \n ").is_err());
        assert_eq!(queue_edit_value("  改一下  ").unwrap(), "改一下");
    }

    #[test]
    fn preview_single_and_merged() {
        let single = group("g1", 1, &[]);
        assert_eq!(merge_preview(&single), "内容1");
        let mut multi = single.clone();
        multi.items.push(QueueItem {
            id: 2,
            text: "内容2".into(),
        });
        let text = merge_preview(&multi);
        assert!(text.starts_with("1. 标题g1\n内容1"));
        assert!(text.contains("2. 标题g1\n内容2"));
    }

    #[test]
    fn dependent_group_cannot_move() {
        let mut groups = vec![group("a", 1, &[]), group("b", 2, &["a"])];
        assert_eq!(move_group(&mut groups, 1, -1).unwrap_err(), "依赖分组不能移动");
        // a 被 b 依赖，同样禁止移动
        assert!(move_group(&mut groups, 0, 1).is_err());
        let mut free = vec![group("x", 3, &[]), group("y", 4, &[])];
        move_group(&mut free, 0, 1).unwrap();
        assert_eq!(free[0].id, "y");
    }

    #[test]
    fn split_creates_single_groups_with_position_suffix() {
        let mut multi = group("g", 1, &[]);
        multi.items.push(QueueItem {
            id: 2,
            text: "第二个".into(),
        });
        let mut groups = vec![multi];
        split_group(&mut groups, 0).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].id, "g-0");
        assert_eq!(groups[1].id, "g-1");
        assert!(groups[0].after.is_empty());
        assert_eq!(groups[1].items[0].id, 2);
    }

    #[test]
    fn apply_merge_checks_revision_and_order() {
        let groups = vec![group("a", 1, &[]), group("b", 2, &[])];
        let err = apply_merge(&groups, 3, 2).unwrap_err();
        assert!(err.contains("队列已变化"));
        let applied = apply_merge(&groups, 2, 2).unwrap();
        assert_eq!(applied, vec![(1, "内容1".to_string()), (2, "内容2".to_string())]);
    }
}

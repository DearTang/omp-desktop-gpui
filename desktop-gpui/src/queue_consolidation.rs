//! 待提交队列的 AI 整合：指令构造、回答解析、侧问（btw）状态判定与提示文案。
//! 对齐 reference/tauri-4f710ca/src/utils/queue-consolidation.ts 与 services/omp/queue-consolidator.ts；
//! 进程编排（btw 轮询 / 一次性只读会话回退）在 workbench.rs 的队列区域。

use std::collections::{HashMap, HashSet};

use omp_core::queue_edit::{QueueGroup, QueueItem};

use crate::btw_dialog::BtwRecord;

/// 任务正文序列化上限（UTF-16 计数，对齐 Tauri）。
pub const QUEUE_CONSOLIDATION_MAX_CHARS: usize = 60_000;
pub const QUEUE_CONSOLIDATION_TIMEOUT_MS: i64 = 120_000;
pub const BTW_POLL_MS: u64 = 200;
/// 合并分析各 RPC 的 tag，与侧问对话框的 tag 区分。
pub const TAG_BTW: &str = "queue-merge-btw";
pub const TAG_HISTORY: &str = "queue-merge-history";
pub const TAG_CANCEL: &str = "queue-merge-cancel";
/// 一次性只读会话：不落盘、不加载上下文，只读工具。
pub const ONESHOT_CLI_FLAGS: [&str; 7] = [
    "--no-context-files",
    "--no-rules",
    "--no-skills",
    "--no-extensions",
    "--no-lsp",
    "--no-session",
    "--no-title",
];
pub const ONESHOT_ALLOWED_TOOLS: [&str; 3] = ["read", "grep", "glob"];

/// 指令构造 / 回答解析失败原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    TooLarge,
    InvalidResponse,
}

impl Failure {
    pub fn toast(self) -> &'static str {
        match self {
            Failure::TooLarge => "待提交内容过长，请先拆分为较少任务",
            Failure::InvalidResponse => "整合分析失败，原队列已保留",
        }
    }
}

/// 一次整合分析的输入任务。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsolidationTask {
    pub id: String,
    pub text: String,
    pub attachments: Vec<String>,
}

/// 解析后的分组（已按 after 拓扑排序）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsolidationGroup {
    pub id: String,
    pub title: String,
    pub reason: String,
    pub item_ids: Vec<String>,
    pub after: Vec<String>,
}

/// 整合分析结束时给用户的提示；`Cancelled` 为用户主动取消，不出提示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Done(usize),
    Timeout,
    Failed,
    TooLarge,
    Stale,
    Cancelled,
}

impl Notice {
    pub fn text(self) -> Option<String> {
        match self {
            Notice::Done(count) => Some(format!("已整合为 {count} 条待提交任务")),
            Notice::Timeout => Some("整合分析超时，原队列已保留".into()),
            Notice::Failed => Some(Failure::InvalidResponse.toast().into()),
            Notice::TooLarge => Some(Failure::TooLarge.toast().into()),
            Notice::Stale => Some("待提交列表已变化，请重新生成整合方案".into()),
            Notice::Cancelled => None,
        }
    }
}

/// 停止并恢复队列后的提示：只有真的回填了消息才提示。
pub fn stop_restored_notice(steering: &[String], follow_up: &[String]) -> Option<String> {
    let count = steering.len() + follow_up.len();
    (count > 0).then(|| format!("已撤回 {count} 条待发送消息，回填到队列"))
}

/// 侧问记录标记：只用于把自动分析与用户侧问区分开。
pub fn marker(now_ms: i64, salt: &str) -> String {
    format!("【待提交整合分析 {now_ms}-{salt}】")
}

fn serialize(tasks: &[ConsolidationTask]) -> String {
    let rows: Vec<serde_json::Value> = tasks
        .iter()
        .map(|task| {
            serde_json::json!({
                "id": task.id,
                "text": task.text,
                "attachments": task.attachments,
            })
        })
        .collect();
    serde_json::to_string(&rows).unwrap_or_default()
}

/// 分析指令：正文超限直接拒绝，不交给模型。
pub fn instruction(tasks: &[ConsolidationTask]) -> Result<String, Failure> {
    let serialized = serialize(tasks);
    if serialized.encode_utf16().count() > QUEUE_CONSOLIDATION_MAX_CHARS {
        return Err(Failure::TooLarge);
    }
    Ok([
        "分析以下待提交任务，给出合并成少数执行回合的分组方案。不要执行或修改任务；当前通道若允许读取项目文件，可以读取。",
        "规则：每条任务必须且只能出现一次；信息不足或任务互不相干时单独成组；不要拆分任务，不要改写或补充任务要求。",
        "同一模块、同一接口或同一组文件上的独立小修改可以合并。后一项依赖前一项执行结果时必须分组，并用 after 指定先后顺序。",
        "groups 的排列顺序就是建议执行顺序；无依赖时保持原任务顺序。title 写简短执行主题，reason 写合并或保持独立的理由。",
        "只输出一个 JSON 对象，不要 Markdown 围栏或解释。格式：",
        "{\"groups\":[{\"id\":\"g1\",\"title\":\"主题\",\"reason\":\"理由\",\"itemIds\":[\"任务id\"],\"after\":[\"必须先完成的组id\"]}]}",
        "待提交任务：",
        serialized.as_str(),
    ]
    .join("\n\n"))
}

fn strings_of(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn field(row: &serde_json::Value, key: &str) -> String {
    row.get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn chars_take(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

/// 模型偶尔包代码围栏；只接受一个完整 JSON 对象，不截取数组或解释性文字。
/// 未知 id、重复 id、漏项、未知 after、自依赖与环一律拒绝，不静默丢边。
pub fn parse(answer: &str, source_ids: &[String]) -> Result<Vec<ConsolidationGroup>, Failure> {
    let invalid = || Err(Failure::InvalidResponse);
    let ids: HashSet<&str> = source_ids.iter().map(String::as_str).collect();
    if source_ids.len() < 2 || ids.len() != source_ids.len() {
        return invalid();
    }
    let trimmed = answer.trim();
    let body = if let Some(fenced) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
    {
        let fenced = fenced.trim_start();
        fenced
            .strip_suffix("```")
            .map(str::trim)
            .unwrap_or(fenced)
    } else if trimmed.starts_with('{') && trimmed.ends_with('}') {
        trimmed
    } else {
        return invalid();
    };
    let raw: serde_json::Value = serde_json::from_str(body).map_err(|_| Failure::InvalidResponse)?;
    let rows = raw
        .get("groups")
        .and_then(serde_json::Value::as_array)
        .filter(|rows| !rows.is_empty() && rows.len() <= source_ids.len())
        .ok_or(Failure::InvalidResponse)?;
    let mut seen_items: HashSet<String> = HashSet::new();
    let mut group_ids: HashSet<String> = HashSet::new();
    let mut groups: Vec<ConsolidationGroup> = Vec::new();
    for row in rows {
        let id = field(row, "id");
        let title = field(row, "title");
        if id.is_empty() || title.is_empty() || group_ids.contains(&id) {
            return invalid();
        }
        let item_ids = strings_of(row.get("itemIds"));
        if item_ids.is_empty() {
            return invalid();
        }
        for item_id in &item_ids {
            if !ids.contains(item_id.as_str()) || !seen_items.insert(item_id.clone()) {
                return invalid();
            }
        }
        let after: Vec<String> = {
            let mut unique = Vec::new();
            for dependency in strings_of(row.get("after")) {
                if !unique.contains(&dependency) {
                    unique.push(dependency);
                }
            }
            unique
        };
        group_ids.insert(id.clone());
        groups.push(ConsolidationGroup {
            id,
            title: chars_take(&title, 120),
            reason: chars_take(&field(row, "reason"), 300),
            item_ids,
            after,
        });
    }
    if seen_items.len() != ids.len() {
        return invalid();
    }
    if groups
        .iter()
        .any(|group| group.after.iter().any(|id| !group_ids.contains(id) || *id == group.id))
    {
        return invalid();
    }
    // Kahn 拓扑排序：每次取第一个依赖已清空的组，保持原建议顺序。
    let mut pending: Vec<(ConsolidationGroup, HashSet<String>)> = groups
        .drain(..)
        .map(|group| {
            let after = group.after.iter().cloned().collect();
            (group, after)
        })
        .collect();
    let mut ordered = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .position(|(_, after)| after.is_empty())
            .ok_or(Failure::InvalidResponse)?;
        let (group, _) = pending.remove(ready);
        for (_, after) in &mut pending {
            after.remove(&group.id);
        }
        ordered.push(group);
    }
    Ok(ordered)
}

/// 把解析结果映射回队列分组；正文取原始任务，模型只决定分组。
pub fn to_queue_groups(
    groups: &[ConsolidationGroup],
    snapshot: &HashMap<u64, String>,
) -> Vec<QueueGroup> {
    groups
        .iter()
        .map(|group| QueueGroup {
            id: group.id.clone(),
            title: group.title.clone(),
            items: group
                .item_ids
                .iter()
                .filter_map(|id| id.parse::<u64>().ok())
                .filter_map(|id| {
                    snapshot.get(&id).map(|text| QueueItem {
                        id,
                        text: text.clone(),
                    })
                })
                .collect(),
            after: group.after.clone(),
        })
        .collect()
}

/// 侧问阶段根据记录集合得到的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BtwOutcome {
    Pending,
    Complete,
    Cancelled,
    Failed,
}

/// 找到带标记的记录并判定阶段状态；返回该记录 id 供取消使用。
pub fn btw_outcome(records: &[BtwRecord], marker: &str) -> (BtwOutcome, Option<String>) {
    let Some(record) = records.iter().find(|record| record.question.contains(marker)) else {
        return (BtwOutcome::Pending, None);
    };
    let outcome = match record.status.as_str() {
        "complete" => BtwOutcome::Complete,
        "cancelled" => BtwOutcome::Cancelled,
        "error" | "interrupted" | "unknown" => BtwOutcome::Failed,
        _ => BtwOutcome::Pending,
    };
    (outcome, Some(record.id.clone()))
}

/// 已有侧问在跑：omp 拒绝新侧问，回退一次性只读会话。
pub fn btw_busy_error(error: &str) -> bool {
    error.contains("/btw question is still running")
}

/// 一次性只读会话的错误分类（oneshot.rs 的固定文案）。
pub fn classify_oneshot_error(error: &str) -> Notice {
    if error == crate::oneshot::TIMEOUT_ERROR {
        Notice::Timeout
    } else if error == crate::oneshot::CANCELLED_ERROR {
        Notice::Cancelled
    } else {
        Notice::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    fn task(id: &str, text: &str) -> ConsolidationTask {
        ConsolidationTask {
            id: id.into(),
            text: text.into(),
            attachments: Vec::new(),
        }
    }

    fn ids() -> Vec<String> {
        vec!["1".into(), "2".into(), "3".into()]
    }

    fn record(id: &str, question: &str, status: &str) -> BtwRecord {
        BtwRecord {
            id: id.into(),
            question: question.into(),
            answer: String::new(),
            status: status.into(),
            inject: None,
            turns: Vec::new(),
            error: None,
        }
    }

    #[test]
    fn instruction_lists_every_task_and_rejects_over_limit() {
        let text = instruction(&[task("1", "改登录页"), task("2", "改注册页")]).unwrap();
        assert!(text.contains("\"id\":\"1\""));
        assert!(text.contains("改注册页"));
        assert!(text.contains("待提交任务："));
        assert!(text.ends_with("[{\"id\":\"1\",\"text\":\"改登录页\",\"attachments\":[]},{\"id\":\"2\",\"text\":\"改注册页\",\"attachments\":[]}]"));
        let huge = "字".repeat(QUEUE_CONSOLIDATION_MAX_CHARS);
        assert_eq!(
            instruction(&[task("1", &huge), task("2", "x")]),
            Err(Failure::TooLarge)
        );
    }

    #[test]
    fn parse_accepts_fence_and_orders_groups_by_after() {
        let answer = "```json\n{\"groups\":[\
            {\"id\":\"b\",\"title\":\"注册\",\"reason\":\"r\",\"itemIds\":[\"2\"],\"after\":[\"a\"]},\
            {\"id\":\"a\",\"title\":\"登录\",\"reason\":\"r\",\"itemIds\":[\"1\",\"3\"]}]}\n```";
        let groups = parse(answer, &ids()).unwrap();
        assert_eq!(
            groups.iter().map(|group| group.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(groups[0].item_ids, ["1", "3"]);
        assert_eq!(groups[1].after, ["a"]);
    }

    #[test]
    fn parse_rejects_missing_duplicate_unknown_and_cycles() {
        // 漏项
        assert_eq!(
            parse("{\"groups\":[{\"id\":\"g\",\"title\":\"t\",\"itemIds\":[\"1\",\"2\"]}]}", &ids()),
            Err(Failure::InvalidResponse)
        );
        // 重复项
        assert_eq!(
            parse("{\"groups\":[{\"id\":\"a\",\"title\":\"t\",\"itemIds\":[\"1\",\"2\"]},{\"id\":\"b\",\"title\":\"t\",\"itemIds\":[\"2\",\"3\"]}]}", &ids()),
            Err(Failure::InvalidResponse)
        );
        // 未知 id
        assert_eq!(
            parse("{\"groups\":[{\"id\":\"a\",\"title\":\"t\",\"itemIds\":[\"1\",\"2\",\"9\"]}]}", &ids()),
            Err(Failure::InvalidResponse)
        );
        // 环
        let cycle = "{\"groups\":[\
            {\"id\":\"a\",\"title\":\"t\",\"itemIds\":[\"1\"],\"after\":[\"b\"]},\
            {\"id\":\"b\",\"title\":\"t\",\"itemIds\":[\"2\",\"3\"],\"after\":[\"a\"]}]}";
        assert_eq!(parse(cycle, &ids()), Err(Failure::InvalidResponse));
        // 数组与解释文字
        assert_eq!(parse("[1,2]", &ids()), Err(Failure::InvalidResponse));
        assert_eq!(parse("结果如下 {}", &ids()), Err(Failure::InvalidResponse));
    }

    #[test]
    fn queue_groups_carry_original_text() {
        let groups = parse(
            "{\"groups\":[{\"id\":\"a\",\"title\":\"t\",\"itemIds\":[\"1\",\"2\"]}]}",
            &["1".to_string(), "2".to_string()],
        )
        .unwrap();
        let snapshot = HashMap::from([(1, "原文一".to_string()), (2, "原文二".to_string())]);
        let queue_groups = to_queue_groups(&groups, &snapshot);
        assert_eq!(queue_groups[0].items[1].text, "原文二");
    }

    #[test]
    fn btw_outcome_follows_marked_record_only() {
        let marker = "【待提交整合分析 1-ab】";
        let records = vec![
            record("r0", "用户侧问", "complete"),
            record("r1", &format!("指令 {marker}"), "streaming"),
        ];
        assert_eq!(
            btw_outcome(&records, marker),
            (BtwOutcome::Pending, Some("r1".into()))
        );
        assert_eq!(btw_outcome(&records, "无此标记"), (BtwOutcome::Pending, None));
        for (status, expected) in [
            ("complete", BtwOutcome::Complete),
            ("cancelled", BtwOutcome::Cancelled),
            ("error", BtwOutcome::Failed),
            ("interrupted", BtwOutcome::Failed),
        ] {
            let mut records = records.clone();
            records[1].status = status.into();
            assert_eq!(btw_outcome(&records, marker).0, expected);
        }
        assert!(btw_busy_error("rpc failed: /btw question is still running"));
        assert!(!btw_busy_error("rpc failed: 会话已关闭"));
    }

    #[test]
    fn notices_match_tauri_wording() {
        assert_eq!(Notice::Done(2).text().as_deref(), Some("已整合为 2 条待提交任务"));
        assert_eq!(Notice::Timeout.text().as_deref(), Some("整合分析超时，原队列已保留"));
        assert_eq!(Notice::TooLarge.text().as_deref(), Some("待提交内容过长，请先拆分为较少任务"));
        assert_eq!(Notice::Failed.text().as_deref(), Some("整合分析失败，原队列已保留"));
        assert_eq!(Notice::Stale.text().as_deref(), Some("待提交列表已变化，请重新生成整合方案"));
        assert_eq!(Notice::Cancelled.text(), None);
        assert_eq!(
            stop_restored_notice(&["插话".to_string()], &[]).as_deref(),
            Some("已撤回 1 条待发送消息，回填到队列")
        );
        assert_eq!(stop_restored_notice(&[], &[]), None);
        assert_eq!(classify_oneshot_error(crate::oneshot::TIMEOUT_ERROR), Notice::Timeout);
        assert_eq!(classify_oneshot_error(crate::oneshot::CANCELLED_ERROR), Notice::Cancelled);
        assert_eq!(classify_oneshot_error("omp 退出"), Notice::Failed);
    }
}

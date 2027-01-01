//! 计划批注：块级摘录、反馈正文拼装与草稿存储。
//!
//! 对齐 Tauri `services/omp/plan-annotations.ts`：点计划正文某一块写意见，
//! 攒成草稿后「按批注修订」拼成反馈文本发回模型，让它重出一版计划再等确认。

use std::collections::{BTreeMap, HashMap};

/// 每个会话最多保留几份计划的批注草稿（新的顶掉旧的）。
pub const MAX_PLAN_NOTE_SETS: usize = 5;
/// 摘录长度：太长会让反馈正文反客为主，太短又定位不到。
const EXCERPT_MAX_CHARS: usize = 60;

/// 一条块级批注。excerpt 随草稿一起存：发送时不必回头再渲染一遍计划正文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanBlockNote {
    /// 块序号，1 起。
    pub block: usize,
    pub excerpt: String,
    pub note: String,
}

/// 一份计划的批注草稿：块序号 → 批注 + 全局意见。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanAnnotationDraft {
    pub blocks: BTreeMap<usize, PlanBlockNote>,
    pub global: String,
}

/// 摘录：空白归一化成单行，过长按码点截断（不切坏代理对）。
pub fn excerpt_of(text: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let head: String = chars.by_ref().take(EXCERPT_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// 拼出回发给模型的反馈正文。空批注条目跳过；全部为空时返回空串（调用方据此不发）。
///
/// 语气是「修订计划」而不是「执行」：这份反馈发出后会话仍停在计划档，模型必须重新
/// 输出完整计划再等确认——否则批注会被当成新一轮指令直接开工。
pub fn build_plan_feedback(notes: &[PlanBlockNote], global: &str) -> String {
    let mut ordered: Vec<&PlanBlockNote> = notes
        .iter()
        .filter(|note| !note.note.trim().is_empty())
        .collect();
    ordered.sort_by_key(|note| note.block);
    let global = global.trim();
    if ordered.is_empty() && global.is_empty() {
        return String::new();
    }
    let mut parts = vec![
        "请按下面的批注修订计划，重新输出完整计划后停下等我确认；现在不要开始执行。".to_string(),
    ];
    for (index, note) in ordered.iter().enumerate() {
        parts.push(format!(
            "{}. 关于「{}」：{}",
            index + 1,
            note.excerpt,
            note.note.trim()
        ));
    }
    if !global.is_empty() {
        parts.push(format!("整份计划的补充意见：{global}"));
    }
    parts.push("未提到的部分保持不变。".to_string());
    parts.join("\n")
}

/// 写入 / 清除一份计划的批注草稿。
///
/// 空草稿直接删键：留着一条空记录会让「有没有批注」的判定与界面上的发送按钮
/// 各信一套数据。超限淘汰其他计划里最旧的一份。
pub fn write_plan_notes(
    target: &mut HashMap<String, PlanAnnotationDraft>,
    plan_id: &str,
    draft: Option<PlanAnnotationDraft>,
) {
    target.remove(plan_id);
    let Some(draft) = draft else { return };
    if draft.blocks.is_empty() && draft.global.trim().is_empty() {
        return;
    }
    target.insert(plan_id.to_string(), draft);
    while target.len() > MAX_PLAN_NOTE_SETS {
        let Some(oldest) = target
            .keys()
            .find(|key| key.as_str() != plan_id)
            .cloned()
        else {
            break;
        };
        target.remove(&oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(block: usize, excerpt: &str, note: &str) -> PlanBlockNote {
        PlanBlockNote {
            block,
            excerpt: excerpt.into(),
            note: note.into(),
        }
    }

    #[test]
    fn excerpt_normalizes_whitespace_and_truncates_by_chars() {
        assert_eq!(excerpt_of("a  b\n c"), "a b c");
        let sixty = "x".repeat(60);
        assert_eq!(excerpt_of(&sixty), sixty);
        let sixty_one = "x".repeat(61);
        assert_eq!(excerpt_of(&sixty_one), format!("{}…", "x".repeat(60)));
        let mixed = "中".repeat(61);
        assert_eq!(excerpt_of(&mixed), format!("{}…", "中".repeat(60)));
    }

    #[test]
    fn feedback_skips_empty_notes_sorts_and_keeps_global() {
        assert_eq!(build_plan_feedback(&[], ""), "");
        assert_eq!(build_plan_feedback(&[], "   "), "");
        let notes = vec![
            note(2, "第二段", "改成 A"),
            note(1, "第一段", " "),
            note(3, "第三段", "删掉"),
        ];
        let feedback = build_plan_feedback(&notes, " 整体再简练 ");
        assert_eq!(
            feedback,
            "请按下面的批注修订计划，重新输出完整计划后停下等我确认；现在不要开始执行。\n\
             1. 关于「第二段」：改成 A\n\
             2. 关于「第三段」：删掉\n\
             整份计划的补充意见：整体再简练\n\
             未提到的部分保持不变。"
        );
        assert_eq!(
            build_plan_feedback(&[note(1, "第一段", "  ")],
            "只改全局"),
            "请按下面的批注修订计划，重新输出完整计划后停下等我确认；现在不要开始执行。\n\
             整份计划的补充意见：只改全局\n\
             未提到的部分保持不变。"
        );
    }

    #[test]
    fn write_plan_notes_clears_empty_and_evicts_oldest() {
        let mut target: HashMap<String, PlanAnnotationDraft> = HashMap::new();
        let draft = PlanAnnotationDraft {
            blocks: BTreeMap::from([(1, note(1, "第一段", "改"))]),
            global: String::new(),
        };
        write_plan_notes(&mut target, "p1", Some(draft));
        assert!(target.contains_key("p1"));
        write_plan_notes(&mut target, "p1", None);
        assert!(!target.contains_key("p1"));
        write_plan_notes(
            &mut target,
            "p1",
            Some(PlanAnnotationDraft::default()),
        );
        assert!(!target.contains_key("p1"));
        for index in 0..6 {
            let id = format!("p{index}");
            write_plan_notes(
                &mut target,
                &id,
                Some(PlanAnnotationDraft {
                    blocks: BTreeMap::new(),
                    global: "补充".into(),
                }),
            );
        }
        assert_eq!(target.len(), MAX_PLAN_NOTE_SETS);
        assert!(target.contains_key("p5"), "最后一次写入的 plan 必须保留");
    }
}

//! 运行中状态行的随机状态语：只在等待空白期显示，完成即消失。
//!
//! 轮换是确定性的（不用随机数）：按回合起始时刻分桶，每 5 秒换一条，
//! 相邻两条不重复，同一回合内循环覆盖整张语料表。

pub const QUIPS: &[&str] = &[
    "别催，已经在写了",
    "不是卡住，是在组织语言",
    "风扇在转，脑子也在转",
    "思路正在排队入场",
    "正在把零散线索拼成图",
    "让答案再泡一会儿",
    "正在给灵感称重",
    "大脑马戏团正在开演",
    "别急，办法正在挑选中",
    "正在把想法打磨成文字",
    "思考需要一点时间发酵",
    "正在翻找知识库的抽屉",
    "慢工出细活，正在细活",
    "灵感正在路上，马上到",
    "正在把问题拆成小块",
    "先想清楚，再动手",
    "正在校对每一个推理",
    "这一步值得多想两秒",
    "答案正在收尾",
    "正在把复杂的事情说简单",
    "正在核对细节，别眨眼",
    "脑内草稿纸快写满了",
    "正在给结论找证据",
    "再等等，好东西值得等",
    "正在把线索串成线",
    "认真想事情的时候话会少一点",
    "正在推演下一步",
    "把话说明白需要一点时间",
    "正在整理思路，马上开口",
    "思路正在成形",
    "正在掂量哪种说法更清楚",
    "答案正在从脑子里搬到屏幕上",
];

const ROTATE_MS: i64 = 5_000;

/// 取当前应显示的状态语。`turn_start_ms` 为回合起始时刻，`now_ms` 为当前时刻。
pub fn quip_at(turn_start_ms: i64, now_ms: i64) -> &'static str {
    let tick = ((now_ms - turn_start_ms).max(0) / ROTATE_MS) as usize;
    let seed = turn_start_ms.rem_euclid(1_000) as usize;
    QUIPS[(seed + tick * 7) % QUIPS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 状态语每五秒轮换且不重复相邻项() {
        let start = 1_700_000_000_000i64;
        let first = quip_at(start, start);
        let second = quip_at(start, start + ROTATE_MS);
        assert_ne!(first, second);
        assert_eq!(first, quip_at(start, start + ROTATE_MS - 1));
        let mut seen = std::collections::HashSet::new();
        for tick in 0..QUIPS.len() as i64 {
            seen.insert(quip_at(start, start + tick * ROTATE_MS));
        }
        assert_eq!(seen.len(), QUIPS.len());
        assert!(QUIPS.iter().all(|quip| !quip.trim().is_empty()));
    }
}

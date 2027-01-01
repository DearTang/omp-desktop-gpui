//! 自动压缩 / 空闲退出 / 存活会话上限的纯判定层（对应 Tauri `useAutoCompact.ts` 与 `session-registry.ts`）。

use std::collections::{HashMap, HashSet};

pub const CHECK_INTERVAL_MS: i64 = 30_000;
pub const COMPACT_COOLDOWN_MS: i64 = 10 * 60_000;
pub const MIN_IDLE_EXIT_MINUTES: i64 = 1;
/// 存活会话数上限的内存闸门阈值（GB）：整树工作集超过该值才按上限回收。
pub const LIVE_SESSION_MEMORY_THRESHOLD_MIN_GB: u64 = 1;
pub const LIVE_SESSION_MEMORY_THRESHOLD_MAX_GB: u64 = 32;
pub const LIVE_SESSION_MEMORY_THRESHOLD_DEFAULT_GB: u64 = 5;

/// 内存闸门：整树工作集超过阈值（GB）才启用存活会话数上限回收。
/// 无读数（尚未采样/采样失败）按已超阈值处理，豁免需要证据。
pub fn live_limit_armed(working_set_bytes: Option<u64>, threshold_gb: u64) -> bool {
    match working_set_bytes {
        Some(bytes) => bytes > threshold_gb.saturating_mul(1024 * 1024 * 1024),
        None => true,
    }
}

/// 空闲退出分钟数下限 1（`effectiveSessionIdleExitMinutes`）。
pub fn effective_session_idle_exit_minutes(minutes: i64) -> i64 {
    minutes.max(MIN_IDLE_EXIT_MINUTES)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoCompactSettings {
    pub idle_exit_enabled: bool,
    pub idle_exit_minutes: i64,
    pub max_live_sessions: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoCompactSession {
    pub tab_id: String,
    pub title: String,
    pub busy: bool,
    pub keep_alive: bool,
    pub mirrored: bool,
    pub remote: bool,
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    /// 最近一次帧时间（毫秒时间戳）；0 表示未知，不参与空闲退出。
    pub last_frame_at_ms: i64,
    pub has_queued: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoCompactAction {
    CompactOverflow { tab_id: String },
    IdleExit {
        tab_id: String,
        title: String,
        idle_minutes: i64,
    },
}

#[derive(Clone, Debug, Default)]
pub struct AutoCompactState {
    last_fired: HashMap<String, i64>,
    previous_busy: HashMap<String, bool>,
}

impl AutoCompactState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 评估一轮：越界压缩优先于空闲退出；运行中/有队列/未知帧时间的会话不驱逐。
    pub fn evaluate(
        &mut self,
        now_ms: i64,
        settings: &AutoCompactSettings,
        sessions: &[AutoCompactSession],
    ) -> Vec<AutoCompactAction> {
        let known: HashSet<&str> = sessions.iter().map(|s| s.tab_id.as_str()).collect();
        self.last_fired
            .retain(|id, _| known.contains(id.as_str()));
        self.previous_busy
            .retain(|id, _| known.contains(id.as_str()));
        let idle_minutes = effective_session_idle_exit_minutes(settings.idle_exit_minutes);
        let idle_ms = idle_minutes.saturating_mul(60_000);
        let mut actions = Vec::new();
        for session in sessions {
            if session.mirrored {
                continue;
            }
            if session.busy {
                self.previous_busy.insert(session.tab_id.clone(), true);
                continue;
            }
            self.previous_busy.insert(session.tab_id.clone(), false);
            if !session.remote
                && crate::context_guard::session_context_overflow(
                    session.context_tokens,
                    session.context_window,
                )
            {
                let last = self
                    .last_fired
                    .get(&session.tab_id)
                    .copied()
                    .unwrap_or(i64::MIN / 2);
                if now_ms.saturating_sub(last) >= COMPACT_COOLDOWN_MS {
                    self.last_fired.insert(session.tab_id.clone(), now_ms);
                    actions.push(AutoCompactAction::CompactOverflow {
                        tab_id: session.tab_id.clone(),
                    });
                }
                continue;
            }
            if session.has_queued || session.last_frame_at_ms <= 0 {
                continue;
            }
            if settings.idle_exit_enabled
                && !session.keep_alive
                && now_ms.saturating_sub(session.last_frame_at_ms) >= idle_ms
            {
                actions.push(AutoCompactAction::IdleExit {
                    tab_id: session.tab_id.clone(),
                    title: session.title.clone(),
                    idle_minutes,
                });
            }
        }
        actions
    }

    /// 压缩发起失败时清掉冷却记录，下一轮可重试。
    pub fn mark_compact_failed(&mut self, tab_id: &str) {
        self.last_fired.remove(tab_id);
    }

    pub fn last_fired_at(&self, tab_id: &str) -> Option<i64> {
        self.last_fired.get(tab_id).copied()
    }

    pub fn was_busy(&self, tab_id: &str) -> bool {
        self.previous_busy.get(tab_id).copied().unwrap_or(false)
    }
}

/// 存活会话驱逐候选（`enforceLiveLimit`）：跳过运行中、保活、当前会话；其余最久未活动先驱逐。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCandidate {
    pub tab_id: String,
    pub busy: bool,
    pub keep_alive: bool,
    pub last_frame_at_ms: i64,
}

pub fn select_live_evictions(
    candidates: &[LiveCandidate],
    limit: usize,
    active_tab: Option<&str>,
) -> Vec<String> {
    let mut remaining = candidates.len();
    let mut chosen: Vec<String> = Vec::new();
    let mut taken: HashSet<&str> = HashSet::new();
    while remaining > limit {
        let next = candidates
            .iter()
            .filter(|item| !item.busy && !item.keep_alive)
            .filter(|item| Some(item.tab_id.as_str()) != active_tab)
            .filter(|item| !taken.contains(item.tab_id.as_str()))
            .min_by_key(|item| (item.last_frame_at_ms, item.tab_id.clone()));
        match next {
            Some(item) => {
                taken.insert(item.tab_id.as_str());
                chosen.push(item.tab_id.clone());
                remaining -= 1;
            }
            None => break,
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(tab: &str) -> AutoCompactSession {
        AutoCompactSession {
            tab_id: tab.into(),
            title: format!("会话 {tab}"),
            busy: false,
            keep_alive: false,
            mirrored: false,
            remote: false,
            context_tokens: Some(10),
            context_window: Some(100),
            last_frame_at_ms: 1_000,
            has_queued: false,
        }
    }

    fn settings() -> AutoCompactSettings {
        AutoCompactSettings {
            idle_exit_enabled: true,
            idle_exit_minutes: 30,
            max_live_sessions: 4,
        }
    }

    #[test]
    fn overflow_compacts_once_per_cooldown() {
        let mut state = AutoCompactState::new();
        let mut overflow = session("a");
        overflow.context_tokens = Some(200);
        overflow.context_window = Some(100);
        let actions = state.evaluate(1_000_000, &settings(), &[overflow.clone()]);
        assert_eq!(
            actions,
            vec![AutoCompactAction::CompactOverflow {
                tab_id: "a".into()
            }]
        );
        let again = state.evaluate(1_000_000 + 1_000, &settings(), &[overflow.clone()]);
        assert!(again.is_empty());
        state.mark_compact_failed("a");
        let retry = state.evaluate(1_000_000 + 2_000, &settings(), &[overflow]);
        assert_eq!(retry.len(), 1);
    }

    #[test]
    fn busy_and_mirrored_and_queued_are_skipped() {
        let mut state = AutoCompactState::new();
        let now = 10_000_000;
        let mut busy = session("busy");
        busy.busy = true;
        busy.context_tokens = Some(500);
        let mut mirrored = session("mirror");
        mirrored.mirrored = true;
        let mut queued = session("queued");
        queued.has_queued = true;
        queued.last_frame_at_ms = 0;
        let actions = state.evaluate(now, &settings(), &[busy.clone(), mirrored, queued]);
        assert!(actions.is_empty());
        assert!(state.was_busy("busy"));
        let mut idle = session("idle");
        idle.last_frame_at_ms = now - 31 * 60_000;
        let actions = state.evaluate(now, &settings(), &[idle]);
        assert_eq!(
            actions,
            vec![AutoCompactAction::IdleExit {
                tab_id: "idle".into(),
                title: "会话 idle".into(),
                idle_minutes: 30
            }]
        );
    }

    #[test]
    fn keep_alive_and_disabled_idle_exit_do_not_exit() {
        let mut state = AutoCompactState::new();
        let now = 10_000_000;
        let mut kept = session("kept");
        kept.keep_alive = true;
        kept.last_frame_at_ms = now - 31 * 60_000;
        assert!(state.evaluate(now, &settings(), &[kept.clone()]).is_empty());
        let mut off = settings();
        off.idle_exit_enabled = false;
        assert!(state.evaluate(now, &off, &[kept]).is_empty());
    }

    #[test]
    fn idle_minutes_floor_is_one() {
        assert_eq!(effective_session_idle_exit_minutes(0), 1);
        assert_eq!(effective_session_idle_exit_minutes(-5), 1);
        assert_eq!(effective_session_idle_exit_minutes(30), 30);
    }

    #[test]
    fn eviction_prefers_oldest_idle_and_skips_protected() {
        let candidates = vec![
            LiveCandidate {
                tab_id: "active".into(),
                busy: false,
                keep_alive: false,
                last_frame_at_ms: 1,
            },
            LiveCandidate {
                tab_id: "busy".into(),
                busy: true,
                keep_alive: false,
                last_frame_at_ms: 2,
            },
            LiveCandidate {
                tab_id: "kept".into(),
                busy: false,
                keep_alive: true,
                last_frame_at_ms: 3,
            },
            LiveCandidate {
                tab_id: "old".into(),
                busy: false,
                keep_alive: false,
                last_frame_at_ms: 4,
            },
            LiveCandidate {
                tab_id: "new".into(),
                busy: false,
                keep_alive: false,
                last_frame_at_ms: 5,
            },
        ];
        assert_eq!(
            select_live_evictions(&candidates, 4, Some("active")),
            vec!["old".to_string()]
        );
        assert_eq!(
            select_live_evictions(&candidates, 2, Some("active")),
            vec!["old".to_string(), "new".to_string()]
        );
        assert_eq!(select_live_evictions(&candidates, 0, Some("active")).len(), 2);
    }

    #[test]
    fn live_limit_armed_only_when_working_set_exceeds_threshold() {
        let five_gb = 5 * 1024 * 1024 * 1024;
        assert!(!live_limit_armed(Some(five_gb - 1), 5));
        assert!(live_limit_armed(Some(five_gb + 1), 5));
        assert!(live_limit_armed(None, 5), "无读数按已超阈值处理");
    }
}

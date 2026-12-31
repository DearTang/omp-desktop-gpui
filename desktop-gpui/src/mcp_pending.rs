//! 会话级 MCP 开关的待应用表（对齐 Tauri `mcp-pending.ts` 与 use-workbench-sessions 的 drain）。
use std::collections::BTreeSet;

/// 待应用表轮询间隔（与 Tauri MCP_PENDING_POLL_MS 一致）。
pub const MCP_PENDING_POLL_MS: u64 = 1_000;
/// overlay 写入后等待 omp 配置轮询落盘的时长。
pub const MCP_OVERLAY_SETTLE_MS: u64 = 900;
/// 能力门槛等待上限。
pub const LIVE_MCP_GATE_WAIT_MS: u64 = 1_500;

/// 本机 omp 是否支持会话级 MCP 热重载：门槛来自 omp-recommended.json 的 liveMcpReloadMinVersion，
/// 键缺席 = 不支持（旧版 RPC `/mcp reload` 是空操作）。
pub fn live_mcp_reload_supported(current: Option<&str>, min: Option<&str>) -> bool {
    let (Some(current), Some(min)) = (current, min) else {
        return false;
    };
    let (Some(current), Some(min)) = (
        omp_core::omp_env::version_tuple(current),
        omp_core::omp_env::version_tuple(min),
    ) else {
        return false;
    };
    current >= min
}

/// 按内嵌门槛（`omp-recommended.json` 的 `liveMcpReloadMinVersion`）判定本机 omp 是否支持热重载。
pub fn hot_reload_supported(omp_version: &str) -> bool {
    let min = omp_core::omp_env::live_mcp_reload_min_version();
    live_mcp_reload_supported(Some(omp_version), min.as_deref())
}

/// 待应用表：taskId 集合（只需知道「这个会话有未应用改动」，最终状态以覆盖表为准）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingMcpApply {
    pending: BTreeSet<String>,
}

impl PendingMcpApply {
    pub fn mark(&mut self, task_id: &str) {
        let key = task_id.trim();
        if !key.is_empty() {
            self.pending.insert(key.to_string());
        }
    }

    pub fn clear(&mut self, task_id: &str) {
        self.pending.remove(task_id.trim());
    }

    pub fn is_pending(&self, task_id: &str) -> bool {
        self.pending.contains(task_id.trim())
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.pending.iter().cloned().collect()
    }

    /// 一拍 drain：会话已关闭/已退出 → 丢弃；仍忙 → 留到下一拍；空闲 → 先清表再返回。
    /// `lookup` 返回 None = 任务不存在或已释放，Some(true) = 忙，Some(false) = 空闲。
    pub fn drain(&mut self, mut lookup: impl FnMut(&str) -> Option<bool>) -> Vec<String> {
        let task_ids = self.snapshot();
        let mut ready = Vec::new();
        for task_id in task_ids {
            if !self.pending.contains(&task_id) {
                continue;
            }
            match lookup(&task_id) {
                None => {
                    self.pending.remove(&task_id);
                }
                Some(true) => {}
                Some(false) => {
                    // 先清表再执行：执行期间下一拍不会对同一会话重复下发。
                    self.pending.remove(&task_id);
                    ready.push(task_id);
                }
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 内嵌门槛下_19_9_0_及以上才支持热重载() {
        assert!(hot_reload_supported("omp/19.9.0"));
        assert!(hot_reload_supported("omp/19.9.0-beta.1"));
        assert!(hot_reload_supported("19.10.0"));
        assert!(!hot_reload_supported("omp/19.8.16"));
        assert!(!hot_reload_supported("test"));
    }

    #[test]
    fn 热重载门槛在键缺席或版本不足时为假() {
        assert!(!live_mcp_reload_supported(Some("19.8.0"), None));
        assert!(!live_mcp_reload_supported(None, Some("19.0.0")));
        assert!(!live_mcp_reload_supported(Some("19.8.0"), None));
        assert!(!live_mcp_reload_supported(Some("19.8.0"), Some("19.9.0")));
        assert!(live_mcp_reload_supported(Some("19.9.0"), Some("19.9.0")));
        assert!(live_mcp_reload_supported(Some("20.0.1"), Some("19.9.0")));
        assert!(live_mcp_reload_supported(Some("v19.10.0"), Some("19.9.5")));
    }

    #[test]
    fn 忙时保留到下一拍空时先清表再返回() {
        let mut table = PendingMcpApply::default();
        table.mark("t-busy");
        table.mark("t-idle");
        table.mark("t-closed");
        let ready = table.drain(|task_id| match task_id {
            "t-busy" => Some(true),
            "t-idle" => Some(false),
            "t-closed" => None,
            _ => None,
        });
        assert_eq!(ready, vec!["t-idle".to_string()]);
        assert!(table.is_pending("t-busy"), "忙则留到下一拍");
        assert!(!table.is_pending("t-idle"), "空闲先清表再执行");
        assert!(!table.is_pending("t-closed"), "关闭/退出丢弃");
        let next = table.drain(|task_id| (task_id == "t-busy").then_some(false));
        assert_eq!(next, vec!["t-busy".to_string()]);
        assert!(table.is_empty());
    }

    #[test]
    fn 重复登记同会话只保留一项且空键忽略() {
        let mut table = PendingMcpApply::default();
        table.mark("t1");
        table.mark(" t1 ");
        table.mark("");
        assert_eq!(table.snapshot(), vec!["t1".to_string()]);
        assert!(table.is_pending("t1"));
        table.clear("t1");
        assert!(table.is_empty());
    }
}

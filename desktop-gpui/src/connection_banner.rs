//! 连接告警条（对齐 Tauri `index.vue` 的 connection-alert 与 use-workbench-sessions 的远程退出处理）。

pub const DISCONNECTED_TEXT: &str = "远端连接已断开，当前任务已中断。历史已保留，可手动重连。";
pub const RECONNECT_LABEL: &str = "重新连接";
pub const END_SESSION_LABEL: &str = "结束会话";
pub const RECONNECTED_TEXT: &str = "远端会话已恢复";
pub const REMOTE_CONTROLLED_TEXT: &str = "当前桌面正在被手机或浏览器远程控制。";
pub const INTERRUPT_REMOTE_LABEL: &str = "中断远程控制";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionBanner {
    /// 远程会话进程退出：保留会话条目与历史，提供重连 / 结束按钮。
    Disconnected,
    /// 当前桌面正被远程控制：只提示，附中断按钮。
    RemoteControlled,
}

/// 计算当前应显示的告警条。connection_lost 优先于 remote_controlled。
pub fn banner_for(connection_lost: bool, remote_controlled: bool) -> Option<ConnectionBanner> {
    if connection_lost {
        Some(ConnectionBanner::Disconnected)
    } else if remote_controlled {
        Some(ConnectionBanner::RemoteControlled)
    } else {
        None
    }
}

pub fn banner_text(banner: &ConnectionBanner) -> &'static str {
    match banner {
        ConnectionBanner::Disconnected => DISCONNECTED_TEXT,
        ConnectionBanner::RemoteControlled => REMOTE_CONTROLLED_TEXT,
    }
}

/// 远程会话在 GPUI 侧的状态：保持会话条目与历史，仅标记连接丢失。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteSessionState {
    pub connection_lost: bool,
    pub ready: bool,
}

impl RemoteSessionState {
    pub fn on_exit(&mut self) {
        self.connection_lost = true;
        self.ready = false;
    }

    pub fn on_reconnected(&mut self) {
        self.connection_lost = false;
        self.ready = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 远程会话退出显示已断开且保留重连与结束入口() {
        let banner = banner_for(true, false).expect("退出后应显示告警条");
        assert_eq!(banner, ConnectionBanner::Disconnected);
        assert_eq!(banner_text(&banner), "远端连接已断开，当前任务已中断。历史已保留，可手动重连。");
        assert_eq!(RECONNECT_LABEL, "重新连接");
        assert_eq!(END_SESSION_LABEL, "结束会话");
        let mut state = RemoteSessionState { connection_lost: false, ready: true };
        state.on_exit();
        assert!(state.connection_lost);
        assert!(!state.ready, "退出后保留会话与历史但不再就绪");
        state.on_reconnected();
        assert!(!state.connection_lost);
        assert!(state.ready);
    }

    #[test]
    fn 受控提示在未断开时显示且断开优先() {
        assert_eq!(banner_for(false, true), Some(ConnectionBanner::RemoteControlled));
        assert_eq!(banner_text(&ConnectionBanner::RemoteControlled), "当前桌面正在被手机或浏览器远程控制。");
        assert_eq!(banner_for(true, true), Some(ConnectionBanner::Disconnected));
        assert_eq!(banner_for(false, false), None);
    }
}

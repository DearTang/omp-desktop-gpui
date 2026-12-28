//! 转录区浮动工具条的显示阈值与判定（按钮渲染在 `workbench.rs` 的 `.float-tools` 图标栏）：
//! 渲染模式开关、历史问题、侧问 btw、回到底部。对齐 Tauri `TranscriptPane.vue` `.float-tools`；
//! 底部贴底判定由 `ListState::FollowMode` 的 `is_following_tail` 驱动，
//! 回到底部调用 `scroll_to_end` 并重新进入 Tail。

pub const VIRTUALIZE_AFTER: usize = 120;

/// 渲染模式开关只在行数超过 `VIRTUALIZE_AFTER` 时出现。
pub fn show_render_mode_toggle(row_count: usize) -> bool {
    row_count > VIRTUALIZE_AFTER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 渲染模式开关只在一百二十行以上出现() {
        assert!(!show_render_mode_toggle(VIRTUALIZE_AFTER));
        assert!(show_render_mode_toggle(VIRTUALIZE_AFTER + 1));
    }
}

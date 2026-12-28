//! 字号快捷键（Ctrl + +/- / Ctrl + 0）的作用域分流与步进。
//!
//! 三块互不干扰：**应用**（界面整体缩放）、**终端**（终端坞）、**会话**（消息流正文）。
//! 作用域按鼠标最后落点区分（对齐 Tauri 版 `useFontSizeShortcuts` + `isTerminalTarget`）。
//!
//! 口径沿用既有边界，不另写一套：
//! - 应用：正文 12–18px ↔ 缩放倍率 0.5–2.0（`settings.font_size_scale`），步进 1px。
//! - 终端：10–20px（`settings.terminal_font_size`），步进 1px。
//! - 会话：10–32px（`settings.session_font_size`），步进 1px。

/// 字号作用域：应用整体 / 终端 / 会话正文。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontSizeTarget {
    /// 界面整体（侧栏、面板、按钮……）。
    App,
    /// 终端坞。
    Terminal,
    /// 会话消息流正文。
    Session,
}

impl FontSizeTarget {
    /// 作用域的中文名（toast 与日志用）。
    pub fn label(self) -> &'static str {
        match self {
            Self::App => "界面",
            Self::Terminal => "终端",
            Self::Session => "会话",
        }
    }
}

/// 界面正文的基准 px（缩放倍率 1.0 对应的字号）。
pub const APP_FONT_BASE_PX: f32 = 14.0;
/// 界面正文下限（再小中文字形开始糊）。
pub const APP_FONT_MIN_PX: f32 = 12.0;
/// 界面正文上限。
pub const APP_FONT_MAX_PX: f32 = 18.0;
/// 终端字号下限。
pub const TERMINAL_FONT_MIN_PX: f32 = 10.0;
/// 终端字号上限。
pub const TERMINAL_FONT_MAX_PX: f32 = 20.0;
/// 会话字号下限。
pub const SESSION_FONT_MIN_PX: f32 = 10.0;
/// 会话字号上限。
pub const SESSION_FONT_MAX_PX: f32 = 32.0;
/// 每次调整的步进。
pub const FONT_SIZE_STEP_PX: f32 = 1.0;

/// 缩放倍率 → 正文 px（12–18，整数）。
pub fn app_scale_to_px(scale: f32) -> f32 {
    if !scale.is_finite() {
        return APP_FONT_BASE_PX;
    }
    let bounded = scale.clamp(0.5, 2.0);
    (bounded * APP_FONT_BASE_PX).round().clamp(APP_FONT_MIN_PX, APP_FONT_MAX_PX)
}

/// 正文 px → 缩放倍率（对齐步进格）。
pub fn app_px_to_scale(px: f32) -> f32 {
    if !px.is_finite() {
        return 1.0;
    }
    let bounded = px.clamp(APP_FONT_MIN_PX, APP_FONT_MAX_PX);
    (bounded / APP_FONT_BASE_PX * 10.0).round() / 10.0
}

/// 通用夹取：把目标 px 限制在区间内，并对齐 1px 步进。
pub fn clamp_px(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() {
        return min;
    }
    value.round().clamp(min, max)
}

/// 应用字号的步进结果：返回新的缩放倍率。
pub fn step_app_scale(scale: f32, delta_px: f32) -> f32 {
    let current = app_scale_to_px(scale);
    let next = clamp_px(current + delta_px, APP_FONT_MIN_PX, APP_FONT_MAX_PX);
    app_px_to_scale(next)
}

/// 应用字号的复位值（回到设计基线）。
pub fn reset_app_scale() -> f32 {
    app_px_to_scale(APP_FONT_BASE_PX)
}

/// 终端字号的步进结果。
pub fn step_terminal_size(size: f32, delta_px: f32) -> f32 {
    clamp_px(size + delta_px, TERMINAL_FONT_MIN_PX, TERMINAL_FONT_MAX_PX)
}

/// 终端字号的复位值（与设置默认一致）。
pub fn reset_terminal_size() -> f32 {
    13.0
}

/// 会话字号的步进结果。
pub fn step_session_size(size: f32, delta_px: f32) -> f32 {
    clamp_px(size + delta_px, SESSION_FONT_MIN_PX, SESSION_FONT_MAX_PX)
}

/// 会话字号的复位值（与设置默认一致）。
pub fn reset_session_size() -> f32 {
    14.0
}

/// 会话正文行高（px）：与正文字号同比，行距保持 1.6 倍。
pub fn session_line_height(size: f32) -> f32 {
    size * 1.6
}

/// 字号快捷键的按键 → 像素步进。
///
/// 键盘布局上 `-` 与 `=` 常在同一键位，`_` / `+` 是它们的上档位；
/// 两种写法都收（`-` 缩小、`=` / `+` 放大）。
pub fn font_size_shortcut_delta(key: &str) -> Option<f32> {
    match key {
        "-" | "_" | "minus" => Some(-FONT_SIZE_STEP_PX),
        "=" | "+" | "plus" | "equal" => Some(FONT_SIZE_STEP_PX),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_scale_round_trips_between_px_and_scale() {
        assert_eq!(app_scale_to_px(1.0), 14.0);
        assert_eq!(app_scale_to_px(0.5), 12.0);
        assert_eq!(app_px_to_scale(18.0), 1.3);
        assert_eq!(app_px_to_scale(12.0), 0.9);
    }

    #[test]
    fn app_step_clamps_to_bounds() {
        assert_eq!(step_app_scale(1.0, -1.0), app_px_to_scale(13.0));
        assert_eq!(step_app_scale(app_px_to_scale(18.0), 1.0), app_px_to_scale(18.0));
        assert_eq!(step_app_scale(app_px_to_scale(12.0), -1.0), app_px_to_scale(12.0));
        assert_eq!(reset_app_scale(), 1.0);
    }

    #[test]
    fn terminal_and_session_steps_clamp() {
        assert_eq!(step_terminal_size(13.0, -1.0), 12.0);
        assert_eq!(step_terminal_size(10.0, -1.0), 10.0);
        assert_eq!(step_terminal_size(20.0, 1.0), 20.0);
        assert_eq!(step_session_size(14.0, 1.0), 15.0);
        assert_eq!(step_session_size(32.0, 1.0), 32.0);
        assert_eq!(reset_session_size(), 14.0);
        assert_eq!(reset_terminal_size(), 13.0);
    }

    #[test]
    fn session_line_height_follows_font_size() {
        assert_eq!(session_line_height(14.0), 22.4);
        assert_eq!(session_line_height(20.0), 32.0);
    }

    #[test]
    fn shortcut_delta_covers_minus_equals_and_shifted_variants() {
        assert_eq!(font_size_shortcut_delta("-"), Some(-1.0));
        assert_eq!(font_size_shortcut_delta("_"), Some(-1.0));
        assert_eq!(font_size_shortcut_delta("minus"), Some(-1.0));
        assert_eq!(font_size_shortcut_delta("="), Some(1.0));
        assert_eq!(font_size_shortcut_delta("+"), Some(1.0));
        assert_eq!(font_size_shortcut_delta("plus"), Some(1.0));
        assert_eq!(font_size_shortcut_delta("a"), None);
    }
}

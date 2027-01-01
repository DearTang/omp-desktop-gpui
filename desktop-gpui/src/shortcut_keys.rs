//! 可配置全局快捷键：解析设置里的 "Ctrl+K" 形式文本并映射到动作。

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    NewSession,
    OpenCommandPalette,
    FontIncrease,
    FontDecrease,
    FontReset,
}

impl ShortcutAction {
    pub const ALL: [Self; 5] = [
        Self::NewSession,
        Self::OpenCommandPalette,
        Self::FontIncrease,
        Self::FontDecrease,
        Self::FontReset,
    ];

    pub fn setting_key(self) -> &'static str {
        match self {
            Self::NewSession => "newSession",
            Self::OpenCommandPalette => "search",
            Self::FontIncrease => "fontIncrease",
            Self::FontDecrease => "fontDecrease",
            Self::FontReset => "fontReset",
        }
    }

    pub fn default_text(self) -> &'static str {
        match self {
            Self::NewSession => "Ctrl+N",
            Self::OpenCommandPalette => "Ctrl+K",
            Self::FontIncrease => "Ctrl+=",
            Self::FontDecrease => "Ctrl+-",
            Self::FontReset => "Ctrl+0",
        }
    }
}

/// 规范化按键名：GPUI keystroke 的别名与录制文本对齐。
pub fn normalize_key(key: &str) -> String {
    match key.trim().to_ascii_lowercase().as_str() {
        "+" | "plus" | "equal" => "=".to_string(),
        "minus" | "_" => "-".to_string(),
        other => other.to_string(),
    }
}

/// 解析 "Ctrl+Shift+K" / "Ctrl+=" / "F5"；必须恰好一个非修饰键。
pub fn parse_shortcut(text: &str) -> Option<ShortcutChord> {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key: Option<String> = None;
    for raw in text.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return None;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "cmd" | "meta" | "win" | "super" => return None,
            other => {
                if key.is_some() {
                    return None;
                }
                let normalized = normalize_key(other);
                if normalized.is_empty() {
                    return None;
                }
                key = Some(normalized);
            }
        }
    }
    let key = key?;
    if !ctrl && !alt && !shift {
        // 必须至少带一个修饰键，避免把普通按键误绑成全局快捷键。
        return None;
    }
    Some(ShortcutChord {
        ctrl,
        alt,
        shift,
        key,
    })
}

/// 某动作当前生效的快捷键文本：覆盖值合法且非空则用覆盖值，否则回落默认。
pub fn effective_binding(overrides: &BTreeMap<String, String>, action: ShortcutAction) -> String {
    overrides
        .get(action.setting_key())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty() && parse_shortcut(value).is_some())
        .map(str::to_owned)
        .unwrap_or_else(|| action.default_text().to_string())
}

fn chord_matches(chord: &ShortcutChord, ctrl: bool, alt: bool, shift: bool, key: &str) -> bool {
    chord.ctrl == ctrl
        && chord.alt == alt
        && chord.shift == shift
        && chord.key == normalize_key(key)
}

/// 按当前设置匹配按键事件；IME 组合输入期间不触发新建会话 / 命令面板。
pub fn shortcut_action(
    overrides: &BTreeMap<String, String>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: &str,
    composing: bool,
) -> Option<ShortcutAction> {
    for action in ShortcutAction::ALL {
        let Some(chord) = parse_shortcut(&effective_binding(overrides, action)) else {
            continue;
        };
        if !chord_matches(&chord, ctrl, alt, shift, key) {
            continue;
        }
        match action {
            ShortcutAction::NewSession | ShortcutAction::OpenCommandPalette if composing => {
                continue
            }
            _ => return Some(action),
        }
    }
    None
}

/// 把一次按键事件格式化为可保存的绑定文本（录制用）；修饰键本身返回 None。
pub fn format_chord(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<String> {
    let key = normalize_key(key);
    if !ctrl && !alt && !shift {
        return None;
    }
    if key.is_empty() || matches!(key.as_str(), "ctrl" | "control" | "alt" | "shift") {
        return None;
    }
    let display_key = if key.chars().count() == 1
        && key.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic())
    {
        key.to_ascii_uppercase()
    } else {
        key
    };
    let mut parts = Vec::with_capacity(4);
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    parts.push(display_key);
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_and_match() {
        let empty = BTreeMap::new();
        assert_eq!(
            shortcut_action(&empty, true, false, false, "k", false),
            Some(ShortcutAction::OpenCommandPalette)
        );
        assert_eq!(
            shortcut_action(&empty, true, false, false, "n", false),
            Some(ShortcutAction::NewSession)
        );
        assert_eq!(
            shortcut_action(&empty, true, false, false, "=", false),
            Some(ShortcutAction::FontIncrease)
        );
        assert_eq!(
            shortcut_action(&empty, true, false, false, "-", false),
            Some(ShortcutAction::FontDecrease)
        );
        assert_eq!(
            shortcut_action(&empty, true, false, false, "0", false),
            Some(ShortcutAction::FontReset)
        );
        assert_eq!(shortcut_action(&empty, false, false, false, "k", false), None);
        assert_eq!(shortcut_action(&empty, true, true, false, "k", false), None);
    }

    #[test]
    fn overrides_replace_defaults_and_invalid_values_fall_back() {
        let mut overrides = BTreeMap::new();
        overrides.insert("search".to_string(), "Ctrl+P".to_string());
        assert_eq!(
            shortcut_action(&overrides, true, false, false, "p", false),
            Some(ShortcutAction::OpenCommandPalette)
        );
        assert_eq!(shortcut_action(&overrides, true, false, false, "k", false), None);

        overrides.insert("search".to_string(), "不是快捷键".to_string());
        assert_eq!(effective_binding(&overrides, ShortcutAction::OpenCommandPalette), "Ctrl+K");
        assert_eq!(
            shortcut_action(&overrides, true, false, false, "k", false),
            Some(ShortcutAction::OpenCommandPalette)
        );
    }

    #[test]
    fn composing_blocks_session_and_palette_but_not_font_size() {
        let empty = BTreeMap::new();
        assert_eq!(shortcut_action(&empty, true, false, false, "k", true), None);
        assert_eq!(shortcut_action(&empty, true, false, false, "n", true), None);
        assert_eq!(
            shortcut_action(&empty, true, false, false, "=", true),
            Some(ShortcutAction::FontIncrease)
        );
    }

    #[test]
    fn format_chord_builds_saveable_binding_text() {
        assert_eq!(format_chord(true, false, false, "k").as_deref(), Some("Ctrl+K"));
        assert_eq!(
            format_chord(true, true, true, "p").as_deref(),
            Some("Ctrl+Alt+Shift+P")
        );
        assert_eq!(format_chord(true, false, false, "plus").as_deref(), Some("Ctrl+="));
        assert_eq!(format_chord(false, false, false, "shift"), None);
        assert_eq!(format_chord(false, false, false, "k"), None);
        assert_eq!(format_chord(true, false, false, ""), None);
    }

    #[test]
    fn parse_rejects_modifier_only_and_multi_key() {
        assert!(parse_shortcut("Ctrl").is_none());
        assert!(parse_shortcut("Ctrl+Alt").is_none());
        assert!(parse_shortcut("Ctrl+A+B").is_none());
        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("Win+K").is_none());
        assert!(parse_shortcut("k").is_none(), "裸键不允许作为全局快捷键");
        assert_eq!(
            parse_shortcut("ctrl+shift+k"),
            Some(ShortcutChord {
                ctrl: true,
                alt: false,
                shift: true,
                key: "k".into()
            })
        );
    }
}

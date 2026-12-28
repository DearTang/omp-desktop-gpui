//! 主窗动作白名单与参数校验（对应 Tauri `app-ui-actions.ts`）。

use serde_json::Value;

pub const CHAT_MODES: [&str; 4] = ["plan", "confirm", "edit", "full"];

pub const SHORTCUT_IDS: [&str; 5] = [
    "search",
    "newSession",
    "fontIncrease",
    "fontDecrease",
    "fontReset",
];

/// 48 个已知动作（顺序与 `app-ui-actions.ts` 的 `APP_UI_ACTIONS` 一致）。
pub const APP_UI_ACTIONS: [&str; 48] = [
    "sessions.active.list",
    "sessions.active.send",
    "sessions.active.stop",
    "sessions.active.set_model",
    "sessions.active.set_thinking",
    "sessions.active.set_mode",
    "sessions.active.rename",
    "prompts.list",
    "prompts.save",
    "prompts.delete",
    "personas.list",
    "personas.save",
    "personas.delete",
    "personas.set_enabled",
    "personas.set_active",
    "memories.list",
    "memories.save",
    "memories.delete",
    "guardrails.save",
    "guardrails.delete",
    "sessions.memories.bind",
    "autoswitch.list",
    "autoswitch.save",
    "autoswitch.delete",
    "autoswitch.set_enabled",
    "autoswitch.clear_logs",
    "settings.get",
    "settings.patch",
    "sessions.active.branch",
    "sessions.active.fork",
    "sessions.active.export_html",
    "sessions.active.continue",
    "sessions.queue.list",
    "sessions.queue.enqueue",
    "sessions.queue.update",
    "sessions.queue.remove",
    "sessions.queue.clear",
    "sessions.sync.state",
    "sessions.sync.configure",
    "sessions.sync.remote_list",
    "sessions.sync.push_project",
    "sessions.sync.pull",
    "memories.clear_project",
    "appearance.get",
    "appearance.patch",
    "shortcuts.get",
    "shortcuts.set",
    "flows.run_entry",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKind {
    String,
    Boolean,
    Number,
    StringArray,
    NumberArray,
    FallbackChain,
    CompactTiers,
}

impl SettingKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SettingKind::String => "string",
            SettingKind::Boolean => "boolean",
            SettingKind::Number => "number",
            SettingKind::StringArray => "string[]",
            SettingKind::NumberArray => "number[]",
            SettingKind::FallbackChain => "fallbackChain",
            SettingKind::CompactTiers => "compactTiers",
        }
    }
}

/// 主窗设置动作开放的简单字段（复杂对象继续走界面）。
pub const SETTINGS_FIELDS: [(&str, SettingKind); 37] = [
    ("chatMode", SettingKind::String),
    ("defaultModel", SettingKind::String),
    ("defaultThinking", SettingKind::String),
    ("outputLanguage", SettingKind::String),
    ("smartPlanEnabled", SettingKind::Boolean),
    ("sessionInfoBarExpanded", SettingKind::Boolean),
    ("fastModeFeatureEnabled", SettingKind::Boolean),
    ("startupSessionPickerEnabled", SettingKind::Boolean),
    ("fastMode", SettingKind::Boolean),
    ("expertLibraryEnabled", SettingKind::Boolean),
    ("subagentModelPolicy", SettingKind::String),
    ("subagentFixedModel", SettingKind::String),
    ("subagentFollowMainNames", SettingKind::StringArray),
    ("memoryToolsDisabled", SettingKind::Boolean),
    ("mcpExcludedFromDefault", SettingKind::StringArray),
    ("sessionIdleExitEnabled", SettingKind::Boolean),
    ("sessionIdleExitMinutes", SettingKind::Number),
    ("askTimeoutEnabled", SettingKind::Boolean),
    ("askTimeoutMinutes", SettingKind::Number),
    ("crossSessionEnabled", SettingKind::Boolean),
    ("crossSessionDefaultMode", SettingKind::String),
    ("maxLiveSessions", SettingKind::Number),
    ("liveSessionMemoryThresholdGb", SettingKind::Number),
    ("promptHistoryLimit", SettingKind::Number),
    ("autoRetryEnabled", SettingKind::Boolean),
    ("emptyTurnResumeEnabled", SettingKind::Boolean),
    ("autoRetryModelFallback", SettingKind::Boolean),
    ("modelFallbackMode", SettingKind::String),
    ("autoRetryRecoverOriginal", SettingKind::Boolean),
    ("retryErrorCodes", SettingKind::NumberArray),
    ("retryMaxAttempts", SettingKind::Number),
    ("retryIntervalSeconds", SettingKind::Number),
    ("retryBlockRules", SettingKind::StringArray),
    ("terminalShell", SettingKind::String),
    ("terminalFontFamily", SettingKind::String),
    ("customFallbackChain", SettingKind::FallbackChain),
    ("compactTiers", SettingKind::CompactTiers),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceKind {
    Boolean,
    String,
    Opacity,
    Hue,
    Scale,
}

impl AppearanceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AppearanceKind::Boolean => "boolean",
            AppearanceKind::String => "string",
            AppearanceKind::Opacity => "opacity",
            AppearanceKind::Hue => "hue",
            AppearanceKind::Scale => "scale",
        }
    }
}

pub const APPEARANCE_FIELDS: [(&str, AppearanceKind); 14] = [
    ("isDark", AppearanceKind::Boolean),
    ("followSystemTheme", AppearanceKind::Boolean),
    ("backgroundMode", AppearanceKind::String),
    ("backgroundImage", AppearanceKind::String),
    ("backgroundOpacity", AppearanceKind::Opacity),
    ("accentHue", AppearanceKind::Hue),
    ("uiSolidity", AppearanceKind::Opacity),
    ("popupSolidity", AppearanceKind::Opacity),
    ("windowMaterial", AppearanceKind::String),
    ("windowFrost", AppearanceKind::Opacity),
    ("uiFontScale", AppearanceKind::Scale),
    ("motionEnabled", AppearanceKind::Boolean),
    ("proseThemeDark", AppearanceKind::String),
    ("proseThemeLight", AppearanceKind::String),
];

fn setting_kind(key: &str) -> Option<SettingKind> {
    SETTINGS_FIELDS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, kind)| *kind)
}

fn setting_enum(key: &str) -> Option<&'static [&'static str]> {
    match key {
        "chatMode" => Some(&CHAT_MODES),
        "modelFallbackMode" => Some(&["preference", "custom"]),
        "crossSessionDefaultMode" => Some(&["default", "full"]),
        _ => None,
    }
}

fn appearance_kind(key: &str) -> Option<AppearanceKind> {
    APPEARANCE_FIELDS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, kind)| *kind)
}

fn is_fallback_chain(value: &Value) -> bool {
    let Some(entries) = value.as_array() else {
        return false;
    };
    entries.iter().all(|entry| {
        let Some(entry) = entry.as_object() else {
            return false;
        };
        if !entry.get("selector").map(Value::is_string).unwrap_or(false) {
            return false;
        }
        let Some(windows) = entry.get("windows").and_then(Value::as_array) else {
            return false;
        };
        windows.iter().all(|window| {
            let Some(window) = window.as_object() else {
                return false;
            };
            if !window.get("start").map(Value::is_string).unwrap_or(false)
                || !window.get("end").map(Value::is_string).unwrap_or(false)
            {
                return false;
            }
            match window.get("days") {
                None => true,
                Some(Value::Array(days)) => days.iter().all(|day| {
                    day.as_i64()
                        .map(|value| (0..=6).contains(&value))
                        .unwrap_or(false)
                }),
                Some(_) => false,
            }
        })
    })
}

fn is_compact_tiers(value: &Value) -> bool {
    let Some(entries) = value.as_array() else {
        return false;
    };
    entries.iter().all(|entry| {
        let Some(tier) = entry.as_object() else {
            return false;
        };
        tier.get("minWindow").and_then(Value::as_f64).is_some()
            && tier.get("percent").and_then(Value::as_f64).is_some()
    })
}

fn setting_matches_kind(value: &Value, kind: SettingKind) -> bool {
    match kind {
        SettingKind::String => value.is_string(),
        SettingKind::Boolean => value.is_boolean(),
        SettingKind::Number => value.as_f64().map(f64::is_finite).unwrap_or(false),
        SettingKind::StringArray => value
            .as_array()
            .map(|items| items.iter().all(Value::is_string))
            .unwrap_or(false),
        SettingKind::NumberArray => value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .all(|item| item.as_f64().map(f64::is_finite).unwrap_or(false))
            })
            .unwrap_or(false),
        SettingKind::FallbackChain => is_fallback_chain(value),
        SettingKind::CompactTiers => is_compact_tiers(value),
    }
}

fn appearance_value_valid(kind: AppearanceKind, value: &Value) -> bool {
    match kind {
        AppearanceKind::Boolean => value.is_boolean(),
        AppearanceKind::String => value.is_string(),
        _ => {
            let Some(number) = value.as_f64().filter(|number| number.is_finite()) else {
                return false;
            };
            match kind {
                AppearanceKind::Opacity => (0.0..=1.0).contains(&number),
                AppearanceKind::Hue => (0.0..=360.0).contains(&number),
                AppearanceKind::Scale => (0.5..=2.0).contains(&number),
                _ => false,
            }
        }
    }
}

pub fn is_known_action(action: &str) -> bool {
    APP_UI_ACTIONS.contains(&action)
}

pub fn unknown_action_error(action: &str) -> String {
    format!("未知的主窗动作：{action}")
}

/// 必填非空字符串参数（保留原值，不裁剪）。
pub fn require_string(args: &Value, key: &str) -> Result<String, String> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_string()),
        _ => Err(format!("缺少必填参数 {key}")),
    }
}

pub fn optional_trimmed_string(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub fn validate_chat_mode(mode: &str) -> Result<&'static str, String> {
    CHAT_MODES
        .iter()
        .find(|item| **item == mode)
        .copied()
        .ok_or_else(|| format!("模式非法：{mode}（允许 plan / confirm / edit / full）"))
}

pub fn validate_autoswitch_kind(kind: &str) -> Result<&'static str, String> {
    match kind {
        "quotaDrain" => Ok("quotaDrain"),
        "schedule" => Ok("schedule"),
        "appStart" => Ok("appStart"),
        _ => Err("kind 只能是 quotaDrain / schedule / appStart".to_string()),
    }
}

/// `settings.patch` 校验：返回 (键, 值) 列表；错误文案与 Tauri 一致。
pub fn validate_settings_patch(patch: &Value) -> Result<Vec<(String, Value)>, String> {
    let Some(object) = patch.as_object() else {
        return Err("values 必须是设置对象".to_string());
    };
    if object.is_empty() {
        return Err("values 不能为空".to_string());
    }
    let mut validated = Vec::with_capacity(object.len());
    for (key, value) in object {
        let Some(kind) = setting_kind(key) else {
            return Err(format!("设置项 {key} 不开放给主窗动作"));
        };
        if !setting_matches_kind(value, kind) {
            return Err(format!("设置项 {key} 类型应为 {}", kind.as_str()));
        }
        if let Some(allowed) = setting_enum(key) {
            if let Some(text) = value.as_str() {
                if !allowed.contains(&text) {
                    return Err(format!("设置项 {key} 只能是 {}", allowed.join(" / ")));
                }
            }
        }
        validated.push((key.clone(), value.clone()));
    }
    Ok(validated)
}

/// `appearance.patch` 校验：返回 (键, 值) 列表。
pub fn validate_appearance_patch(patch: &Value) -> Result<Vec<(String, Value)>, String> {
    let Some(object) = patch.as_object() else {
        return Err("values 必须是外观对象".to_string());
    };
    if object.is_empty() {
        return Err("values 不能为空".to_string());
    }
    let mut validated = Vec::with_capacity(object.len());
    for (key, value) in object {
        let Some(kind) = appearance_kind(key) else {
            return Err(format!("外观项 {key} 不开放给主窗动作"));
        };
        if !appearance_value_valid(kind, value) {
            return Err(format!("外观项 {key} 类型应为 {}", kind.as_str()));
        }
        validated.push((key.clone(), value.clone()));
    }
    Ok(validated)
}

/// `shortcuts.set` 校验：返回 (id, keys)；keys 为空表示恢复默认绑定。
pub fn validate_shortcut_set(args: &Value) -> Result<(String, Option<String>), String> {
    let id = require_string(args, "id")?;
    if !SHORTCUT_IDS.contains(&id.as_str()) {
        return Err(format!(
            "快捷键 id 非法：{id}（允许 {}）",
            SHORTCUT_IDS.join(" / ")
        ));
    }
    let keys = args
        .get("keys")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok((id, keys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whitelist_has_48_unique_actions() {
        let mut seen = std::collections::HashSet::new();
        for action in APP_UI_ACTIONS {
            assert!(seen.insert(action), "重复动作 {action}");
            assert!(is_known_action(action));
        }
        assert_eq!(seen.len(), 48);
        assert_eq!(unknown_action_error("x.y"), "未知的主窗动作：x.y");
        assert!(!is_known_action("x.y"));
    }

    #[test]
    fn settings_patch_rejects_unknown_type_and_enum() {
        assert_eq!(
            validate_settings_patch(&json!([1])).unwrap_err(),
            "values 必须是设置对象"
        );
        assert_eq!(
            validate_settings_patch(&json!({})).unwrap_err(),
            "values 不能为空"
        );
        assert_eq!(
            validate_settings_patch(&json!({"nope": 1})).unwrap_err(),
            "设置项 nope 不开放给主窗动作"
        );
        assert_eq!(
            validate_settings_patch(&json!({"fastMode": "yes"})).unwrap_err(),
            "设置项 fastMode 类型应为 boolean"
        );
        assert_eq!(
            validate_settings_patch(&json!({"chatMode": "yolo"})).unwrap_err(),
            "设置项 chatMode 只能是 plan / confirm / edit / full"
        );
        let ok = validate_settings_patch(&json!({
            "chatMode": "plan",
            "retryErrorCodes": [429, 500],
            "compactTiers": [{"minWindow": 1000, "percent": 50}],
            "customFallbackChain": [{"selector": "a", "windows": [{"start": "00:00", "end": "06:00", "days": [0, 6]}]}],
        }))
        .unwrap();
        assert_eq!(ok.len(), 4);
        assert_eq!(
            validate_settings_patch(&json!({"customFallbackChain": [{"selector": 1, "windows": []}]}))
                .unwrap_err(),
            "设置项 customFallbackChain 类型应为 fallbackChain"
        );
    }

    #[test]
    fn appearance_patch_checks_ranges() {
        assert_eq!(
            validate_appearance_patch(&json!({"accentHue": 361})).unwrap_err(),
            "外观项 accentHue 类型应为 hue"
        );
        assert_eq!(
            validate_appearance_patch(&json!({"uiFontScale": 0.4})).unwrap_err(),
            "外观项 uiFontScale 类型应为 scale"
        );
        assert_eq!(
            validate_appearance_patch(&json!({"unknown": true})).unwrap_err(),
            "外观项 unknown 不开放给主窗动作"
        );
        let ok = validate_appearance_patch(&json!({"accentHue": 360, "uiFontScale": 2, "isDark": true})).unwrap();
        assert_eq!(ok.len(), 3);
    }

    #[test]
    fn shortcut_and_mode_validation() {
        assert_eq!(
            validate_shortcut_set(&json!({"id": "nope"})).unwrap_err(),
            "快捷键 id 非法：nope（允许 search / newSession / fontIncrease / fontDecrease / fontReset）"
        );
        assert_eq!(
            validate_shortcut_set(&json!({})).unwrap_err(),
            "缺少必填参数 id"
        );
        assert_eq!(
            validate_shortcut_set(&json!({"id": "search", "keys": "  "})).unwrap(),
            ("search".to_string(), None)
        );
        assert_eq!(
            validate_shortcut_set(&json!({"id": "search", "keys": "mod+p"})).unwrap(),
            ("search".to_string(), Some("mod+p".to_string()))
        );
        assert_eq!(validate_chat_mode("edit").unwrap(), "edit");
        assert_eq!(
            validate_chat_mode("yolo").unwrap_err(),
            "模式非法：yolo（允许 plan / confirm / edit / full）"
        );
        assert_eq!(validate_autoswitch_kind("schedule").unwrap(), "schedule");
        assert_eq!(
            validate_autoswitch_kind("x").unwrap_err(),
            "kind 只能是 quotaDrain / schedule / appStart"
        );
    }
}

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use tokio::runtime::Runtime;

use omp_core::{app_state, host::AppDirs, proxy, sidebar_state::ProjectsState};

use super::reliability::{AutoSwitchData, ReliabilitySettings};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsValues {
    pub theme: String,
    pub accent_hue: f32,
    pub font_size_scale: f32,
    /// 会话正文（消息流）字号，单位 px；与界面缩放、终端字号互不干扰。
    pub session_font_size: f32,
    pub motion: bool,
    pub usage_visible: bool,
    pub usage_theme: String,
    /// 主副窗口占比：右侧详情窗口占会话区的百分比（20–60，默认 30）。
    pub side_window_split: f32,
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    pub terminal_dock_height: f32,
    pub done_notice_enabled: bool,
    pub ask_timeout_enabled: bool,
    pub ask_timeout_minutes: i64,
    pub chat_mode: String,
    pub smart_plan_enabled: bool,
    /// 点击预置提示词后自动发送（默认开启）；关闭时只写入输入框。
    pub auto_send_prompt: bool,
    pub fast_mode_feature_enabled: bool,
    pub default_thinking: String,
    pub fast_mode: bool,
    pub expert_library_enabled: bool,
    pub subagent_model_policy: String,
    pub subagent_fixed_model: String,
    pub subagent_follow_main_names: Vec<String>,
    pub mcp_excluded_from_default: Vec<String>,
    pub compact_tiers: Vec<Value>,
    #[serde(alias = "defaultModel")]
    pub default_model: String,
    pub reliability: ReliabilitySettings,
    pub memory_tools_disabled: bool,
    pub terminal_font_auto: bool,
    pub terminal_font_family: String,
    pub terminal_font_size: f32,
    pub terminal_cursor_style: String,
    pub terminal_cursor_blink: bool,
    pub terminal_line_height: f32,
    pub terminal_letter_spacing: f32,
    pub terminal_bg_opacity: f32,
    pub terminal_scrollback: u32,
    pub terminal_shell: String,
    pub recycle_prompt_history_limit: u32,
    // ---- S4 通用 / 外观（扩展面板状态由 omp-core 本地文件承载，不落在 settings.json） ----
    pub language: String,
    pub output_language: String,
    pub autostart: bool,
    pub startup_picker: bool,
    pub idle_exit: bool,
    pub idle_exit_minutes: i64,
    pub cross_session: bool,
    pub cross_session_mode: String,
    pub max_sessions: i64,
    pub memory_threshold: i64,
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    pub telemetry_enabled: bool,
    pub log_retention: String,
    pub gc_scope: String,
    pub accent: String,
    pub prose_theme: String,
    pub opacity: f32,
    pub popup_opacity: f32,
    pub info_bar: bool,
    pub window_material: String,
    pub frost: f32,
    pub background_mode: String,
    pub background_url: String,
    pub background_intensity: f32,
    pub floating_ball: bool,
    pub floating_quota_display: String,
}

impl Default for SettingsValues {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            accent_hue: 180.0,
            font_size_scale: 1.0,
            session_font_size: 14.0,
            motion: true,
            usage_visible: true,
            usage_theme: "compact".into(),
            side_window_split: 30.0,
            sidebar_width: 260.0,
            sidebar_collapsed: false,
            terminal_dock_height: 240.0,
            done_notice_enabled: false,
            ask_timeout_enabled: false,
            ask_timeout_minutes: 5,
            chat_mode: "edit".into(),
            smart_plan_enabled: true,
            auto_send_prompt: true,
            fast_mode_feature_enabled: false,
            default_thinking: "medium".into(),
            fast_mode: false,
            expert_library_enabled: false,
            subagent_model_policy: "custom".into(),
            subagent_fixed_model: String::new(),
            subagent_follow_main_names: Vec::new(),
            mcp_excluded_from_default: Vec::new(),
            compact_tiers: Vec::new(),
            default_model: String::new(),
            reliability: ReliabilitySettings::default(),
            memory_tools_disabled: false,
            terminal_font_auto: true,
            terminal_font_family: String::new(),
            terminal_font_size: 13.0,
            terminal_cursor_style: "block".into(),
            terminal_cursor_blink: true,
            terminal_line_height: 1.2,
            terminal_letter_spacing: 0.0,
            terminal_bg_opacity: 1.0,
            terminal_scrollback: 5000,
            terminal_shell: String::new(),
            recycle_prompt_history_limit: 50,
            language: "zh".into(),
            output_language: "auto".into(),
            autostart: false,
            startup_picker: true,
            idle_exit: false,
            idle_exit_minutes: 30,
            cross_session: true,
            cross_session_mode: "default".into(),
            max_sessions: 8,
            memory_threshold: 80,
            shortcuts: std::collections::BTreeMap::new(),
            telemetry_enabled: true,
            log_retention: "7d".into(),
            gc_scope: "all".into(),
            accent: "teal".into(),
            prose_theme: "default".into(),
            opacity: 1.0,
            popup_opacity: 1.0,
            info_bar: true,
            window_material: "none".into(),
            frost: 40.0,
            background_mode: "none".into(),
            background_url: String::new(),
            background_intensity: 50.0,
            floating_ball: false,
            floating_quota_display: "percent".into(),
        }
    }
}

impl SettingsValues {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "dark" | "light" | "system") {
            return Err("主题模式必须是 dark、light 或 system".into());
        }
        if !self.accent_hue.is_finite() || !(0.0..=360.0).contains(&self.accent_hue) {
            return Err("主题色相必须在 0 到 360 之间".into());
        }
        if !self.font_size_scale.is_finite() || !(0.5..=2.0).contains(&self.font_size_scale) {
            return Err("界面字号缩放必须在 0.5 到 2.0 之间".into());
        }
        if !self.session_font_size.is_finite()
            || !(10.0..=32.0).contains(&self.session_font_size)
        {
            return Err("会话字号必须在 10 到 32 之间".into());
        }
        if !matches!(self.usage_theme.as_str(), "classic" | "compact") {
            return Err("用量主题必须是 classic 或 compact".into());
        }
        if !self.side_window_split.is_finite() || !(20.0..=60.0).contains(&self.side_window_split) {
            return Err("主副窗口占比必须在 20 到 60 之间".into());
        }
        if !self.sidebar_width.is_finite() || !(220.0..=420.0).contains(&self.sidebar_width) {
            return Err("侧栏宽度必须在 220 到 420 之间".into());
        }
        if !self.terminal_dock_height.is_finite()
            || !(160.0..=640.0).contains(&self.terminal_dock_height)
        {
            return Err("终端坞高度必须在 160 到 640 之间".into());
        }
        if !(1..=30).contains(&self.ask_timeout_minutes) {
            return Err("提问超时时长必须在 1 到 30 分钟之间".into());
        }
        if !matches!(
            self.chat_mode.as_str(),
            "plan" | "confirm" | "edit" | "full"
        ) {
            return Err("对话模式必须是 plan、confirm、edit 或 full".into());
        }
        if !self.terminal_font_size.is_finite()
            || !(10.0..=20.0).contains(&self.terminal_font_size)
        {
            return Err("终端字号必须在 10 到 20 之间".into());
        }
        if !matches!(
            self.terminal_cursor_style.as_str(),
            "block" | "bar" | "underline"
        ) {
            return Err("终端光标样式必须是 block、bar 或 underline".into());
        }
        if !self.terminal_line_height.is_finite()
            || !(1.0..=2.0).contains(&self.terminal_line_height)
        {
            return Err("终端行高必须在 1.0 到 2.0 之间".into());
        }
        if !self.terminal_bg_opacity.is_finite()
            || !(0.3..=1.0).contains(&self.terminal_bg_opacity)
        {
            return Err("终端背景不透明度必须在 0.3 到 1.0 之间".into());
        }
        if !(100..=100_000).contains(&self.terminal_scrollback) {
            return Err("终端回滚行数必须在 100 到 100000 之间".into());
        }
        if self.recycle_prompt_history_limit > 200 {
            return Err("提示历史保留条数必须在 0 到 200 之间".into());
        }
        if !matches!(self.language.as_str(), "zh" | "en") {
            return Err("界面语言必须是 zh 或 en".into());
        }
        if !matches!(self.output_language.as_str(), "auto" | "zh" | "en") {
            return Err("AI 回复语言必须是 auto、zh 或 en".into());
        }
        if !(1..=1440).contains(&self.idle_exit_minutes) {
            return Err("会话空闲退出时长必须在 1 到 1440 分钟之间".into());
        }
        if !matches!(self.cross_session_mode.as_str(), "default" | "full") {
            return Err("跨会话协作权限必须是 default 或 full".into());
        }
        if !(1..=64).contains(&self.max_sessions) {
            return Err("最大并发会话数必须在 1 到 64 之间".into());
        }
        if !(10..=100).contains(&self.memory_threshold) {
            return Err("内存阈值必须在 10 到 100 之间".into());
        }
        if !matches!(self.log_retention.as_str(), "3d" | "7d" | "14d" | "30d") {
            return Err("日志保留时长必须是 3d、7d、14d 或 30d".into());
        }
        if !matches!(self.gc_scope.as_str(), "all" | "sessions" | "logs") {
            return Err("清理范围必须是 all、sessions 或 logs".into());
        }
        if !matches!(self.prose_theme.as_str(), "default" | "serif" | "sans" | "mono") {
            return Err("正文字体风格必须是 default、serif、sans 或 mono".into());
        }
        if !self.opacity.is_finite() || !(0.3..=1.0).contains(&self.opacity) {
            return Err("窗口不透明度必须在 0.3 到 1.0 之间".into());
        }
        if !self.popup_opacity.is_finite() || !(0.3..=1.0).contains(&self.popup_opacity) {
            return Err("弹窗不透明度必须在 0.3 到 1.0 之间".into());
        }
        if !matches!(
            self.window_material.as_str(),
            "none" | "mica" | "acrylic" | "vibrancy"
        ) {
            return Err("窗口材质必须是 none、mica、acrylic 或 vibrancy".into());
        }
        if !self.frost.is_finite() || !(0.0..=100.0).contains(&self.frost) {
            return Err("磨砂强度必须在 0 到 100 之间".into());
        }
        if !matches!(
            self.background_mode.as_str(),
            "none" | "color" | "image" | "url"
        ) {
            return Err("背景模式必须是 none、color、image 或 url".into());
        }
        if !self.background_intensity.is_finite()
            || !(0.0..=100.0).contains(&self.background_intensity)
        {
            return Err("背景强度必须在 0 到 100 之间".into());
        }
        if !matches!(self.floating_quota_display.as_str(), "used" | "remaining" | "percent") {
            return Err("配额展示口径必须是 used、remaining 或 percent".into());
        }
        self.reliability.validate()
    }
}

pub fn load(dirs: &AppDirs) -> Result<SettingsValues, String> {
    let data = app_state::read_data_or_default(dirs, "settings")?;
    match data.get("gpui") {
        None => Ok(SettingsValues::default()),
        Some(value) => {
            let mut value = value.clone();
            merge_reliability_defaults(&mut value)?;
            let mut values: SettingsValues = serde_json::from_value(value)
                .map_err(|error| format!("GPUI 设置格式错误：{error}"))?;
            if values.chat_mode == "agent" {
                values.chat_mode = "edit".into();
            }
            values.validate()?;
            Ok(values)
        }
    }
}

/// 桌面会话过滤的真值在 projects.json；只改这一项，保留未知字段与文件包装形态。
pub fn set_only_desktop_sessions(dirs: &AppDirs, enabled: bool) -> Result<ProjectsState, String> {
    ProjectsState::load(dirs)?;
    let path = ProjectsState::projects_path(dirs)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            serde_json::json!({"schemaVersion": 1, "data": {}}).to_string()
        }
        Err(error) => return Err(format!("读取项目状态失败：{}：{error}", path.display())),
    };
    let mut file: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析项目状态失败：{}：{error}", path.display()))?;
    let target = if let Some(data) = file.get_mut("data") {
        data
    } else {
        &mut file
    };
    let object = target
        .as_object_mut()
        .ok_or("projects.json 的 data 必须是对象")?;
    object.insert("onlyDesktopSessions".into(), serde_json::json!(enabled));
    let text = serde_json::to_string_pretty(&file)
        .map_err(|error| format!("序列化项目状态失败：{error}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建项目状态目录失败：{error}"))?;
    }
    omp_core::file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("写入项目状态失败：{error}"))?;
    ProjectsState::load(dirs)
}

fn merge_reliability_defaults(value: &mut Value) -> Result<(), String> {
    const LEGACY_KEYS: &[(&str, &str)] = &[
        ("autoRetryEnabled", "retryEnabled"),
        ("emptyTurnResumeEnabled", "emptyTurnResumeEnabled"),
        ("retryErrorCodes", "retryErrorCodes"),
        ("retryBlockRules", "retryBlockRules"),
        ("retryMaxAttempts", "retryMaxAttempts"),
        ("retryIntervalSeconds", "retryIntervalSeconds"),
        ("autoRetryModelFallback", "modelFallbackEnabled"),
        ("modelFallbackMode", "modelFallbackMode"),
        ("autoRetryRecoverOriginal", "autoRetryRecoverOriginal"),
        ("customFallbackChain", "customFallbackChain"),
    ];
    let gpui = value.as_object_mut().ok_or("GPUI 设置必须是对象")?;
    let defaults =
        serde_json::to_value(ReliabilitySettings::default()).map_err(|error| error.to_string())?;
    let mut nested = Map::new();
    if let Some(value) = gpui.get("reliability") {
        nested = value
            .as_object()
            .cloned()
            .ok_or("settings.json 的 gpui.reliability 必须是对象")?;
    }
    // Nested canonical values win over nested aliases, which win over flat legacy values.
    for (alias, canonical) in LEGACY_KEYS {
        let selected = nested
            .get(*canonical)
            .or_else(|| nested.get(*alias))
            .or_else(|| gpui.get(*canonical))
            .or_else(|| gpui.get(*alias))
            .cloned();
        if let Some(value) = selected {
            nested.insert((*canonical).into(), value);
        }
        if *alias != *canonical {
            nested.remove(*alias);
        }
    }
    for (key, value) in defaults.as_object().into_iter().flatten() {
        nested.entry(key.clone()).or_insert_with(|| value.clone());
    }
    gpui.insert("reliability".into(), Value::Object(nested));
    Ok(())
}

pub fn autoswitch_path(dirs: &AppDirs) -> Result<std::path::PathBuf, String> {
    Ok(dirs.data_dir().join("ompdesktop").join("autoswitch.json"))
}

/// autoswitch.json is owned by the Vue legacy key format; settings.json never stores it.
pub fn load_autoswitch(dirs: &AppDirs) -> Result<AutoSwitchData, String> {
    let path = autoswitch_path(dirs)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AutoSwitchData::default());
        }
        Err(error) => return Err(format!("读取自动切换设置失败：{}：{error}", path.display())),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析自动切换设置失败：{}：{error}", path.display()))?;
    let object = value.as_object().ok_or("autoswitch.json 顶层必须是对象")?;
    let mut merged = serde_json::json!({});
    for (key, value) in object {
        merged[key] = value.clone();
    }
    if let Some(rules) = merged.get_mut("rules").and_then(Value::as_array_mut) {
        for rule in rules {
            if let Some(rule) = rule.as_object_mut() {
                // Older persisted rules predate this optional switch flag.
                if rule.get("switchPrimary").is_none_or(Value::is_null) {
                    rule.insert("switchPrimary".into(), serde_json::json!(false));
                }
            }
        }
    }
    let data: AutoSwitchData =
        serde_json::from_value(merged).map_err(|error| format!("自动切换设置格式错误：{error}"))?;
    data.validate()?;
    Ok(data)
}

pub fn save_autoswitch(dirs: &AppDirs, data: &AutoSwitchData) -> Result<(), String> {
    data.validate()?;
    let path = autoswitch_path(dirs)?;
    let mut file = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .map_err(|error| format!("解析自动切换设置失败：{}：{error}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(format!("读取自动切换设置失败：{}：{error}", path.display())),
    };
    let object = file
        .as_object_mut()
        .ok_or("autoswitch.json 顶层必须是对象")?;
    let existing_rules = object.get("rules").cloned();
    let mut known = serde_json::to_value(data).map_err(|error| error.to_string())?;
    if let Some(saved_rules) = known.get_mut("rules").and_then(Value::as_array_mut) {
        for rule in saved_rules {
            let id = rule.get("id").and_then(Value::as_str).unwrap_or_default();
            let previous = existing_rules
                .as_ref()
                .and_then(Value::as_array)
                .and_then(|rules| rules.iter().find(|old| old["id"].as_str() == Some(id)));
            if let (Some(previous), Some(current)) =
                (previous.and_then(Value::as_object), rule.as_object())
            {
                let mut merged = previous.clone();
                merged.extend(current.clone());
                *rule = Value::Object(merged);
            }
        }
    }
    let known = known.as_object().expect("自动切换设置必须序列化为对象");
    for key in ["rules", "logs", "lastFired", "pendingModels"] {
        if let Some(value) = known.get(key) {
            object.insert(key.to_string(), value.clone());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建自动切换设置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&file)
        .map_err(|error| format!("序列化自动切换设置失败：{error}"))?;
    omp_core::file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("写入自动切换设置失败：{error}"))
}

pub fn save(dirs: &AppDirs, values: &SettingsValues) -> Result<(), String> {
    values.validate()?;
    let mut data = app_state::read_data_or_default(dirs, "settings")?;
    let object = data
        .as_object_mut()
        .ok_or("settings.json 的 data 必须是对象")?;
    let gpui = object
        .entry("gpui")
        .or_insert_with(|| serde_json::json!({}));
    let gpui = gpui
        .as_object_mut()
        .ok_or("settings.json 的 gpui 必须是对象")?;
    let known = serde_json::to_value(values).map_err(|error| error.to_string())?;
    let mut known = known.as_object().expect("设置值必须序列化为对象").clone();
    let reliability = known.remove("reliability").expect("可靠性设置必须存在");
    gpui.extend(known);
    // Vue persists these at gpui's top level; the canonical object is nested.
    for key in [
        "autoRetryEnabled",
        "autoRetryModelFallback",
        "retryEnabled",
        "emptyTurnResumeEnabled",
        "retryErrorCodes",
        "retryBlockRules",
        "retryMaxAttempts",
        "retryIntervalSeconds",
        "modelFallbackEnabled",
        "modelFallbackMode",
        "autoRetryRecoverOriginal",
        "customFallbackChain",
        "modelChoiceStats",
    ] {
        gpui.remove(key);
    }
    // autoswitch.json is the sole source of truth for this feature.
    gpui.remove("autoswitch");
    let target = gpui
        .entry("reliability")
        .or_insert_with(|| serde_json::json!({}));
    let target = target
        .as_object_mut()
        .ok_or("settings.json 的 gpui.reliability 必须是对象")?;
    target.extend(
        reliability
            .as_object()
            .expect("可靠性设置必须序列化为对象")
            .clone(),
    );
    app_state::write_data(dirs, "settings", data)
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("GPUI 设置运行时必须可创建")
    })
}

pub fn install_proxy(dirs: &AppDirs) {
    let _ = runtime();
    proxy::install_config_dir(dirs.config_dir().to_path_buf());
    proxy::install();
}

pub fn save_proxy(settings: proxy::ProxySettings) -> Result<proxy::ProxySettings, String> {
    runtime().block_on(proxy::proxy_settings_set(settings))
}

pub fn test_proxy(settings: proxy::ProxySettings) -> Result<proxy::ProxyTestResult, String> {
    runtime().block_on(proxy::proxy_test_connection(settings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::reliability::{
        AutoSwitchKind, AutoSwitchLog, FallbackChainEntry, FallbackMode, FallbackWindow,
    };

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "settings-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        (temp, dirs)
    }

    #[test]
    fn desktop_session_setting_defaults_to_true_and_survives_reopening() {
        let (_temp, dirs) = dirs();
        let projects = ProjectsState::load(&dirs).unwrap();
        assert!(projects.only_desktop_sessions);
        let saved = set_only_desktop_sessions(&dirs, false).unwrap();
        assert!(!saved.only_desktop_sessions);
        assert!(!ProjectsState::load(&dirs).unwrap().only_desktop_sessions);
        assert!(
            set_only_desktop_sessions(&dirs, true)
                .unwrap()
                .only_desktop_sessions
        );
    }

    #[test]
    fn desktop_session_setting_preserves_other_and_unknown_project_fields() {
        let (_temp, dirs) = dirs();
        let path = ProjectsState::projects_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "schemaVersion": 1,
                "future": {"keep": 1},
                "data": {
                    "onlyDesktopSessions": true,
                    "futureProjectField": "keep",
                    "projectOrder": ["F:/demo"],
                    "projects": {
                        "F:/demo": {"path": "F:/demo", "name": "演示"}
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        set_only_desktop_sessions(&dirs, false).unwrap();
        let data: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(data["data"]["onlyDesktopSessions"], false);
        assert_eq!(data["data"]["futureProjectField"], "keep");
        assert_eq!(data["future"]["keep"], 1);
        assert_eq!(data["data"]["projectOrder"][0], "F:/demo");
        assert_eq!(data["data"]["projects"]["F:/demo"]["name"], "演示");
    }

    #[test]
    fn desktop_session_setting_does_not_overwrite_corrupted_projects() {
        let (_temp, dirs) = dirs();
        let path = ProjectsState::projects_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{broken").unwrap();
        assert!(set_only_desktop_sessions(&dirs, false).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
    }

    #[test]
    fn completion_notice_defaults_to_off_and_survives_reopening() {
        let (_temp, dirs) = dirs();
        let values = SettingsValues::default();
        assert_eq!(
            serde_json::to_value(&values).unwrap()["doneNoticeEnabled"],
            false
        );
        let mut values = values;
        values.done_notice_enabled = true;
        save(&dirs, &values).unwrap();
        assert!(load(&dirs).unwrap().done_notice_enabled);
        let data = app_state::read_data(&dirs, "settings").unwrap();
        assert_eq!(data["gpui"]["doneNoticeEnabled"], true);
    }

    #[test]
    fn defaults_match_legacy_and_survive_reopening() {
        let (_temp, dirs) = dirs();
        let values = SettingsValues::default();
        assert_eq!(values.sidebar_width, 260.0);
        assert_eq!(values.usage_theme, "compact");
        assert_eq!(values.chat_mode, "edit");
        assert!(values.smart_plan_enabled);
        assert!(!values.fast_mode_feature_enabled);
        assert!(values.default_model.is_empty());
        let values = SettingsValues {
            chat_mode: "full".into(),
            smart_plan_enabled: false,
            fast_mode_feature_enabled: true,
            ..SettingsValues::default()
        };
        save(&dirs, &values).unwrap();
        assert_eq!(load(&dirs).unwrap(), values);
        let mut invalid = values;
        invalid.sidebar_width = 180.0;
        assert!(save(&dirs, &invalid).is_err());
    }

    #[test]
    fn side_window_split_defaults_to_thirty_and_enforces_twenty_to_sixty() {
        let (_temp, dirs) = dirs();
        let values = SettingsValues::default();
        assert_eq!(values.side_window_split, 30.0);
        for split in [20.0, 30.0, 60.0] {
            let values = SettingsValues {
                side_window_split: split,
                ..SettingsValues::default()
            };
            save(&dirs, &values).unwrap();
            assert_eq!(load(&dirs).unwrap().side_window_split, split);
        }
        for split in [19.0, 61.0, f32::NAN] {
            let values = SettingsValues {
                side_window_split: split,
                ..SettingsValues::default()
            };
            assert!(save(&dirs, &values).is_err());
        }
    }

    #[test]
    fn legacy_agent_mode_migrates_to_edit() {
        let (_temp, dirs) = dirs();
        app_state::write_data(
            &dirs,
            "settings",
            serde_json::json!({"gpui": {"chatMode": "agent", "defaultModel": "legacy/model"}}),
        )
        .unwrap();
        let loaded = load(&dirs).unwrap();
        assert_eq!(loaded.chat_mode, "edit");
        assert_eq!(loaded.default_model, "legacy/model");
    }

    #[test]
    fn invalid_default_mode_does_not_overwrite_settings() {
        let (_temp, dirs) = dirs();
        save(&dirs, &SettingsValues::default()).unwrap();
        let path = app_state::domain_path(&dirs, "settings").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let values = SettingsValues {
            chat_mode: "agent".into(),
            ..SettingsValues::default()
        };
        assert!(save(&dirs, &values).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), before);
    }

    #[test]
    fn ask_timeout_defaults_to_off_and_five_minutes_and_survives_reopening() {
        let (_temp, dirs) = dirs();
        let values = SettingsValues::default();
        assert!(!values.ask_timeout_enabled);
        assert_eq!(values.ask_timeout_minutes, 5);
        let mut values = values;
        values.ask_timeout_enabled = true;
        values.ask_timeout_minutes = 12;
        save(&dirs, &values).unwrap();
        let loaded = load(&dirs).unwrap();
        assert!(loaded.ask_timeout_enabled);
        assert_eq!(loaded.ask_timeout_minutes, 12);
    }

    #[test]
    fn ask_timeout_minutes_enforces_one_to_thirty() {
        let (_temp, dirs) = dirs();
        for minutes in [1, 30] {
            let values = SettingsValues {
                ask_timeout_minutes: minutes,
                ..SettingsValues::default()
            };
            save(&dirs, &values).unwrap();
            assert_eq!(load(&dirs).unwrap().ask_timeout_minutes, minutes);
        }
        for minutes in [0, 31, -1] {
            let values = SettingsValues {
                ask_timeout_minutes: minutes,
                ..SettingsValues::default()
            };
            assert!(save(&dirs, &values).is_err());
        }
    }

    #[test]
    fn saving_preserves_unknown_and_legacy_settings() {
        let (_temp, dirs) = dirs();
        app_state::write_data(
            &dirs,
            "settings",
            serde_json::json!({
                "enabled": true,
                "future": {"keep": 1},
                "gpui": {"theme": "light", "unknown": "keep"}
            }),
        )
        .unwrap();
        let values = SettingsValues {
            font_size_scale: 1.25,
            default_model: "a/model".into(),
            ..SettingsValues::default()
        };
        save(&dirs, &values).unwrap();
        let data = app_state::read_data(&dirs, "settings").unwrap();
        assert_eq!(data["enabled"], true);
        assert_eq!(data["future"]["keep"], 1);
        assert_eq!(data["gpui"]["unknown"], "keep");
        assert_eq!(data["gpui"]["fontSizeScale"], 1.25);
        assert_eq!(data["gpui"]["defaultModel"], "a/model");
    }

    #[test]
    fn reliability_round_trips_with_unknown_fields_and_without_autoswitch() {
        let (_temp, dirs) = dirs();
        app_state::write_data(
            &dirs,
            "settings",
            serde_json::json!({
                "future": {"keep": true},
                "gpui": {
                    "unknown": "keep",
                    "reliability": {"unknownNested": 7},
                    "autoswitch": {"rules": ["must not survive"]}
                }
            }),
        )
        .unwrap();
        let mut values = SettingsValues::default();
        values.default_model = "a/model".into();
        values.reliability.retry_enabled = true;
        values.reliability.retry_error_codes = vec![429, 503];
        values
            .reliability
            .model_choice_stats
            .insert("a/model".into(), (3, 123));
        values.reliability.custom_fallback_chain = vec![FallbackChainEntry {
            selector: "a/model".into(),
            windows: vec![FallbackWindow {
                start: "22:00".into(),
                end: "06:00".into(),
                days: vec![0],
            }],
        }];
        save(&dirs, &values).unwrap();
        assert_eq!(load(&dirs).unwrap(), values);
        let data = app_state::read_data(&dirs, "settings").unwrap();
        assert_eq!(data["future"]["keep"], true);
        assert_eq!(data["gpui"]["unknown"], "keep");
        assert_eq!(data["gpui"]["reliability"]["unknownNested"], 7);
        assert_eq!(
            data["gpui"]["reliability"]["modelChoiceStats"]["a/model"],
            serde_json::json!([3, 123])
        );
        assert!(data["gpui"].get("autoswitch").is_none());
    }

    #[test]
    fn legacy_localstorage_reliability_keys_are_imported() {
        let (_temp, dirs) = dirs();
        app_state::write_data(
            &dirs,
            "settings",
            serde_json::json!({"gpui": {"reliability": {
                "autoRetryEnabled": true,
                "emptyTurnResumeEnabled": false,
                "autoRetryModelFallback": true,
                "modelFallbackMode": "custom",
                "autoRetryRecoverOriginal": false,
                "retryErrorCodes": [503],
                "retryMaxAttempts": 4,
                "retryIntervalSeconds": 5,
                "retryBlockRules": ["quota"],
                "customFallbackChain": [{"selector": "a/model", "windows": []}]
            }}}),
        )
        .unwrap();
        let loaded = load(&dirs).unwrap().reliability;
        assert!(loaded.model_choice_stats.is_empty());
        assert!(loaded.retry_enabled);
        assert!(!loaded.empty_turn_resume_enabled);
        assert!(loaded.model_fallback_enabled);
        assert_eq!(loaded.model_fallback_mode, FallbackMode::Custom);
        assert!(!loaded.auto_retry_recover_original);
        assert_eq!(loaded.retry_error_codes, [503]);
        assert_eq!(loaded.retry_max_attempts, 4);
        assert_eq!(loaded.retry_interval_seconds, 5);
        assert_eq!(loaded.retry_block_rules, ["quota"]);
        assert_eq!(loaded.custom_fallback_chain[0].selector, "a/model");
        let values = SettingsValues {
            reliability: loaded,
            ..SettingsValues::default()
        };
        save(&dirs, &values).unwrap();
        let data = app_state::read_data(&dirs, "settings").unwrap();
        assert!(data["gpui"].get("autoRetryEnabled").is_none());
        assert!(data["gpui"].get("retryErrorCodes").is_none());
        assert_eq!(data["gpui"]["reliability"]["retryEnabled"], true);
        assert_eq!(
            data["gpui"]["reliability"]["retryErrorCodes"],
            serde_json::json!([503])
        );
    }

    #[test]
    fn legacy_flat_reliability_keys_are_migrated_with_nested_priority() {
        let (_temp, dirs) = dirs();
        app_state::write_data(
            &dirs,
            "settings",
            serde_json::json!({"gpui": {
                "autoRetryEnabled": true,
                "retryErrorCodes": [503],
                "reliability": {"retryErrorCodes": [429]}
            }}),
        )
        .unwrap();
        let loaded = load(&dirs).unwrap().reliability;
        assert!(loaded.retry_enabled);
        assert_eq!(loaded.retry_error_codes, [429]);
        assert!(loaded.model_choice_stats.is_empty());
    }

    #[test]
    fn legacy_null_autoswitch_switch_primary_defaults_to_false() {
        let (_temp, dirs) = dirs();
        let path = autoswitch_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({"rules": [{
                "id": "one", "name": "备用", "kind": "appStart", "enabled": true,
                "time": "", "weekdays": [], "fromSelector": "",
                "toSelector": "b/model", "switchPrimary": null
            }]})
            .to_string(),
        )
        .unwrap();
        assert!(!load_autoswitch(&dirs).unwrap().rules[0].switch_primary);
    }

    #[test]
    fn autoswitch_round_trip_preserves_unknown_fields_and_rejects_corruption() {
        let (_temp, dirs) = dirs();
        let path = autoswitch_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "future": {"keep": 1},
                "rules": [{
                    "id": "one", "name": "备用", "kind": "schedule", "enabled": true,
                    "time": "09:30", "weekdays": [1, 7], "fromSelector": "",
                    "toSelector": "b/model", "switchPrimary": null, "futureRule": true
                }],
                "logs": [], "lastFired": {"one": "2026-12-20"},
                "pendingModels": {"session": "b/model"}
            })
            .to_string(),
        )
        .unwrap();
        let mut data = load_autoswitch(&dirs).unwrap();
        assert_eq!(data.rules[0].kind, AutoSwitchKind::Schedule);
        assert!(!data.rules[0].switch_primary);
        assert_eq!(data.last_fired["one"], "2026-12-20");
        data.logs.push(AutoSwitchLog {
            at: 1,
            rule: "备用".into(),
            trigger: "manual".into(),
            from: "a/model".into(),
            to: "b/model".into(),
            sessions: 2,
        });
        save_autoswitch(&dirs, &data).unwrap();
        assert_eq!(load_autoswitch(&dirs).unwrap(), data);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["future"]["keep"], 1);
        assert_eq!(saved["rules"][0]["futureRule"], true);
        assert_eq!(saved["rules"][0]["fromSelector"], "");
        assert_eq!(saved["rules"][0]["switchPrimary"], false);
        assert_eq!(saved["logs"][0]["sessions"], 2);
        assert!(app_state::read_data(&dirs, "settings").unwrap().is_null());
        std::fs::write(&path, "{broken").unwrap();
        assert!(load_autoswitch(&dirs).is_err());
        assert!(save_autoswitch(&dirs, &AutoSwitchData::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
    }

    #[test]
    fn corrupted_settings_are_reported_not_overwritten() {
        let (_temp, dirs) = dirs();
        let path = app_state::domain_path(&dirs, "settings").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "{broken").unwrap();
        assert!(load(&dirs).is_err());
        assert!(save(&dirs, &SettingsValues::default()).is_err());
    }

    #[test]
    fn proxy_test_reports_a_refused_local_port() {
        let (_temp, dirs) = dirs();
        install_proxy(&dirs);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let result = test_proxy(proxy::ProxySettings {
            enabled: true,
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port,
            ..Default::default()
        })
        .unwrap();
        assert!(!result.ok);
        assert!(result.message.contains("经代理请求失败"));
    }

    #[test]
    fn invalid_values_cannot_be_saved() {
        let (_temp, dirs) = dirs();
        let values = SettingsValues {
            font_size_scale: 3.0,
            ..SettingsValues::default()
        };
        assert!(save(&dirs, &values).is_err());
        assert!(app_state::read_data(&dirs, "settings").unwrap().is_null());
    }
}

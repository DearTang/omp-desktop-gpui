use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FallbackMode {
    #[default]
    Preference,
    Custom,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FallbackWindow {
    pub start: String,
    pub end: String,
    pub days: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FallbackChainEntry {
    pub selector: String,
    pub windows: Vec<FallbackWindow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReliabilitySettings {
    #[serde(alias = "autoRetryEnabled")]
    pub retry_enabled: bool,
    #[serde(alias = "emptyTurnResumeEnabled")]
    pub empty_turn_resume_enabled: bool,
    #[serde(alias = "retryErrorCodes")]
    pub retry_error_codes: Vec<u16>,
    #[serde(alias = "retryBlockRules")]
    pub retry_block_rules: Vec<String>,
    #[serde(alias = "retryMaxAttempts")]
    pub retry_max_attempts: u32,
    #[serde(alias = "retryIntervalSeconds")]
    pub retry_interval_seconds: u64,
    #[serde(alias = "autoRetryModelFallback")]
    pub model_fallback_enabled: bool,
    #[serde(alias = "modelFallbackMode")]
    pub model_fallback_mode: FallbackMode,
    #[serde(alias = "autoRetryRecoverOriginal")]
    pub auto_retry_recover_original: bool,
    #[serde(alias = "customFallbackChain")]
    pub custom_fallback_chain: Vec<FallbackChainEntry>,
    pub model_choice_stats: BTreeMap<String, (u64, i64)>,
}

impl Default for ReliabilitySettings {
    fn default() -> Self {
        Self {
            retry_enabled: false,
            empty_turn_resume_enabled: true,
            retry_error_codes: vec![429],
            retry_block_rules: Vec::new(),
            retry_max_attempts: 3,
            retry_interval_seconds: 2,
            model_fallback_enabled: false,
            model_fallback_mode: FallbackMode::Preference,
            auto_retry_recover_original: true,
            custom_fallback_chain: Vec::new(),
            model_choice_stats: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutoSwitchKind {
    #[default]
    QuotaDrain,
    Schedule,
    AppStart,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchRule {
    pub id: String,
    pub name: String,
    pub kind: AutoSwitchKind,
    pub enabled: bool,
    pub time: String,
    pub weekdays: Vec<u8>,
    pub from_selector: String,
    pub to_selector: String,
    pub switch_primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchLog {
    pub at: i64,
    pub rule: String,
    pub trigger: String,
    pub from: String,
    pub to: String,
    pub sessions: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutoSwitchData {
    pub rules: Vec<AutoSwitchRule>,
    pub logs: Vec<AutoSwitchLog>,
    pub last_fired: BTreeMap<String, String>,
    pub pending_models: BTreeMap<String, String>,
}

pub fn valid_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 5
        && bytes[2] == b':'
        && bytes[..2].iter().all(u8::is_ascii_digit)
        && bytes[3..].iter().all(u8::is_ascii_digit)
        && value[..2].parse::<u8>().is_ok_and(|hour| hour < 24)
        && value[3..].parse::<u8>().is_ok_and(|minute| minute < 60)
}

fn validate_days(days: &[u8], sunday: u8, label: &str) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for day in days {
        let valid = if sunday == 0 {
            (0..=6).contains(day)
        } else {
            (1..=7).contains(day)
        };
        if !valid {
            return Err(format!("{label}必须在 1 到 7 之间"));
        }
        if !seen.insert(*day) {
            return Err(format!("{label}不能重复"));
        }
    }
    Ok(())
}

impl ReliabilitySettings {
    pub fn validate(&self) -> Result<(), String> {
        let mut codes = std::collections::BTreeSet::new();
        for code in &self.retry_error_codes {
            if !(100..=599).contains(code) {
                return Err("重试错误码必须在 100 到 599 之间".into());
            }
            if !codes.insert(code) {
                return Err("重试错误码不能重复".into());
            }
        }
        let mut rules = std::collections::BTreeSet::new();
        for rule in &self.retry_block_rules {
            let rule = rule.trim();
            if rule.is_empty() {
                return Err("拦截规则不能为空".into());
            }
            if !rules.insert(rule) {
                return Err("拦截规则不能重复".into());
            }
        }
        if !(1..=5).contains(&self.retry_max_attempts) {
            return Err("最多重试次数必须在 1 到 5 之间".into());
        }
        if !(1..=10).contains(&self.retry_interval_seconds) {
            return Err("重试间隔必须在 1 到 10 秒之间".into());
        }
        let mut selectors = std::collections::BTreeSet::new();
        for entry in &self.custom_fallback_chain {
            let selector = entry.selector.trim();
            if selector.is_empty() {
                return Err("降级链模型选择器不能为空".into());
            }
            if !selectors.insert(selector) {
                return Err(format!("降级链模型不能重复：{selector}"));
            }
            for window in &entry.windows {
                if !valid_time(&window.start) || !valid_time(&window.end) {
                    return Err("不可用时间段必须使用 HH:mm 格式".into());
                }
                validate_days(&window.days, 0, "不可用时间段的星期")?;
            }
        }
        Ok(())
    }
}

impl AutoSwitchData {
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        let mut names = std::collections::BTreeSet::new();
        for rule in &self.rules {
            if rule.id.trim().is_empty() {
                return Err("自动切换规则 ID 不能为空".into());
            }
            if !ids.insert(&rule.id) {
                return Err(format!("自动切换规则 ID 重复：{}", rule.id));
            }
            if rule.name.trim().is_empty() {
                return Err("自动切换规则名称不能为空".into());
            }
            if !names.insert(rule.name.trim()) {
                return Err(format!("自动切换规则名称重复：{}", rule.name));
            }
            if rule.to_selector.trim().is_empty() {
                return Err(format!("自动切换规则「{}」必须选择目标模型", rule.name));
            }
            if rule.kind == AutoSwitchKind::Schedule {
                if !valid_time(&rule.time) {
                    return Err(format!(
                        "自动切换规则「{}」时间必须使用 HH:mm 格式",
                        rule.name
                    ));
                }
                if rule.weekdays.is_empty() {
                    return Err(format!("自动切换规则「{}」必须选择生效日", rule.name));
                }
            }
            validate_days(&rule.weekdays, 7, "自动切换规则生效日")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_vue_and_round_trip_with_legacy_keys() {
        let mut settings = ReliabilitySettings::default();
        assert!(!settings.retry_enabled);
        assert!(settings.empty_turn_resume_enabled);
        assert_eq!(settings.retry_error_codes, [429]);
        assert!(settings.retry_block_rules.is_empty());
        assert_eq!(settings.retry_max_attempts, 3);
        assert_eq!(settings.retry_interval_seconds, 2);
        assert!(!settings.model_fallback_enabled);
        assert_eq!(settings.model_fallback_mode, FallbackMode::Preference);
        assert!(settings.auto_retry_recover_original);
        assert!(settings.custom_fallback_chain.is_empty());
        assert!(settings.model_choice_stats.is_empty());
        settings
            .model_choice_stats
            .insert("a/model".into(), (3, 123));
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            value["modelChoiceStats"]["a/model"],
            serde_json::json!([3, 123])
        );
        assert_eq!(value["retryErrorCodes"], serde_json::json!([429]));
        assert_eq!(value["modelFallbackMode"], "preference");
        assert_eq!(
            serde_json::from_value::<ReliabilitySettings>(value).unwrap(),
            settings
        );
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            serde_json::from_value::<ReliabilitySettings>(value).unwrap(),
            settings
        );
        let data = AutoSwitchData::default();
        let value = serde_json::to_value(&data).unwrap();
        assert_eq!(value["lastFired"], serde_json::json!({}));
        assert_eq!(value["pendingModels"], serde_json::json!({}));
        assert_eq!(
            serde_json::from_value::<AutoSwitchData>(value).unwrap(),
            data
        );
    }

    #[test]
    fn validates_codes_rules_attempts_and_interval() {
        let mut settings = ReliabilitySettings::default();
        settings.retry_error_codes = vec![100, 429, 599, 429];
        assert!(settings.validate().is_err());
        settings.retry_error_codes = vec![429, 599, 100];
        assert!(settings.validate().is_ok());
        for code in [0, 99, 600] {
            settings.retry_error_codes = vec![code];
            assert!(settings.validate().is_err());
        }
        settings.retry_error_codes = vec![429];
        settings.retry_block_rules = vec![" quota ".into(), "quota".into()];
        assert!(settings.validate().is_err());
        settings.retry_block_rules = vec!["quota".into(), " /rate limit/i ".into()];
        assert!(settings.validate().is_ok());
        settings.retry_block_rules = vec![" ".into()];
        assert!(settings.validate().is_err());
        settings.retry_block_rules.clear();
        for attempts in [1, 5] {
            settings.retry_max_attempts = attempts;
            assert!(settings.validate().is_ok());
        }
        for attempts in [0, 6] {
            settings.retry_max_attempts = attempts;
            assert!(settings.validate().is_err());
        }
        settings.retry_max_attempts = 3;
        for interval in [1, 10] {
            settings.retry_interval_seconds = interval;
            assert!(settings.validate().is_ok());
        }
        for interval in [0, 11] {
            settings.retry_interval_seconds = interval;
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn validates_time_and_weekday_encodings() {
        for time in ["00:00", "09:05", "23:59"] {
            assert!(valid_time(time));
        }
        for time in ["9:00", "24:00", "12:60", "", "12:00:00"] {
            assert!(!valid_time(time));
        }
        assert!(validate_days(&[0, 1, 6], 0, "窗口").is_ok());
        assert!(validate_days(&[1, 7], 7, "规则").is_ok());
        assert!(validate_days(&[0], 7, "规则").is_err());
        assert!(validate_days(&[7], 0, "窗口").is_err());
        assert!(validate_days(&[1, 1], 7, "规则").is_err());
    }

    #[test]
    fn custom_chain_rejects_duplicates_and_invalid_windows() {
        let mut settings = ReliabilitySettings::default();
        settings.custom_fallback_chain = vec![
            FallbackChainEntry {
                selector: "a/model".into(),
                windows: vec![FallbackWindow {
                    start: "22:00".into(),
                    end: "06:00".into(),
                    days: vec![0, 6],
                }],
            },
            FallbackChainEntry {
                selector: "a/model".into(),
                windows: Vec::new(),
            },
        ];
        assert!(settings.validate().is_err());
        settings.custom_fallback_chain.pop();
        assert!(settings.validate().is_ok());
        settings.custom_fallback_chain[0].windows[0].start = "25:00".into();
        assert!(settings.validate().is_err());
        settings.custom_fallback_chain[0].windows[0].start = "22:00".into();
        settings.custom_fallback_chain[0].windows[0].days = vec![7];
        assert!(settings.validate().is_err());
    }

    #[test]
    fn autoswitch_requires_identity_target_and_schedule_fields() {
        let rule = AutoSwitchRule {
            id: "one".into(),
            name: "备用".into(),
            kind: AutoSwitchKind::Schedule,
            enabled: true,
            time: "09:30".into(),
            weekdays: vec![1, 7],
            from_selector: String::new(),
            to_selector: "b/model".into(),
            switch_primary: true,
        };
        let mut data = AutoSwitchData {
            rules: vec![rule.clone()],
            ..Default::default()
        };
        assert!(data.validate().is_ok());
        data.rules[0].weekdays.clear();
        assert!(data.validate().is_err());
        data.rules = vec![rule.clone(), rule.clone()];
        assert!(data.validate().is_err());
        data.rules.pop();
        data.rules[0].name.clear();
        assert!(data.validate().is_err());
        data.rules[0] = rule;
        data.rules[0].to_selector.clear();
        assert!(data.validate().is_err());
    }
}

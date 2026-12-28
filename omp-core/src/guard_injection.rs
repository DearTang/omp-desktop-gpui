//! 规则与护栏装配：把会话挂载的自定义护栏与附加工作区目录转成提示词与 spawn 参数。
//!
//! 提示词与进程参数共用同一份允许列表，避免「提示词说能改、扩展实际拦」的不一致。

pub struct GuardInjection {
    pub prompt: String,
    pub spawn_arg: Option<String>,
}

/// `label` 是界面标签；`custom_allowlist` 为空时启用默认围栏 `["**"]` 并追加额外目录。
pub fn guard_injection_for(
    label: &str,
    custom_allowlist: &[String],
    extra_dirs: &[String],
) -> GuardInjection {
    let custom = !custom_allowlist.is_empty();
    let mut allow: Vec<String> = if custom {
        Vec::new()
    } else {
        vec!["**".to_string()]
    };
    for item in if custom { custom_allowlist } else { &[] } {
        let item = item.trim();
        if !item.is_empty() && !allow.iter().any(|existing| existing == item) {
            allow.push(item.to_string());
        }
    }
    for dir in extra_dirs {
        let dir = dir.trim();
        if !dir.is_empty() && !allow.iter().any(|existing| existing == dir) {
            allow.push(dir.to_string());
        }
    }
    if allow.is_empty() {
        return GuardInjection {
            prompt: String::new(),
            spawn_arg: None,
        };
    }
    let joined = allow.join("、");
    let prompt = if custom {
        format!("{label}：{joined}")
    } else {
        let extra = if extra_dirs.iter().any(|dir| !dir.trim().is_empty()) {
            "与附加工作区目录"
        } else {
            ""
        };
        format!("{label}（默认：仅本项目目录{extra}）：{joined}")
    };
    let spawn_arg = serde_json::to_string(&allow).ok();
    GuardInjection { prompt, spawn_arg }
}

/// 规则角标：记忆条数 + 护栏条数。
pub fn rule_count_for(memory_ids: &[String], guardrail_ids: &[String]) -> usize {
    memory_ids.len() + guardrail_ids.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_fence_appends_extra_dirs() {
        let injection = guard_injection_for("规则", &[], &["/extra".into(), "/extra".into()]);
        assert!(injection.prompt.contains("默认：仅本项目目录与附加工作区目录"));
        assert!(injection.prompt.ends_with("**、/extra"));
        assert_eq!(injection.spawn_arg.unwrap(), r#"["**","/extra"]"#);
    }

    #[test]
    fn custom_allowlist_overrides_default_and_dedupes() {
        let injection = guard_injection_for("护栏", &["src/**".into(), "src/**".into()], &["/extra".into()]);
        assert_eq!(injection.prompt, "护栏：src/**、/extra");
        assert_eq!(injection.spawn_arg.unwrap(), r#"["src/**","/extra"]"#);
    }

    #[test]
    fn rule_count_sums_both_sets() {
        assert_eq!(rule_count_for(&["a".into(), "b".into()], &["c".into()]), 3);
    }
}

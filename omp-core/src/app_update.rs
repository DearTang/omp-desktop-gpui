//! 应用更新检查：抓 Gitee release 列表页，取最新 tag 与当前版本比较。
//!
//! 为什么不走 `api/v5/.../releases/latest`：Gitee 匿名调用一律 403（限流），
//! HTML 列表页匿名可读，与 Tauri 壳的取法一致。

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::host::AppDirs;

const RELEASES_PAGE: &str = "https://gitee.com/argustang/omp-desktop/releases";
const PAGE_TIMEOUT: Duration = Duration::from_secs(20);
/// 命中缓存的时间窗：24 小时内不重复出网。
const CACHE_TTL_SECS: i64 = 24 * 60 * 60;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CheckCache {
    #[serde(default)]
    checked_at: i64,
    #[serde(default)]
    latest: Option<String>,
}

fn cache_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/app-update-check.json"))
}

/// 返回比 `current` 更新的最新发布版本号；没有更新或拿不到时 `Ok(None)`。
pub fn latest_version(dirs: &AppDirs, current: &str) -> Result<Option<String>, String> {
    let path = cache_path(dirs)?;
    let cache: Option<CheckCache> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let now = now_secs();
    if let Some(cache) = &cache {
        if now - cache.checked_at < CACHE_TTL_SECS {
            return Ok(cache
                .latest
                .as_ref()
                .filter(|latest| is_newer(latest, current))
                .cloned());
        }
    }
    let latest = fetch_latest_tag()?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let record = CheckCache {
        checked_at: now,
        latest: latest.clone(),
    };
    if let Ok(text) = serde_json::to_string(&record) {
        let _ = std::fs::write(&path, text);
    }
    Ok(latest.filter(|latest| is_newer(latest, current)))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or_default()
}

fn fetch_latest_tag() -> Result<Option<String>, String> {
    // 复用 reqwest 异步客户端 + 临时运行时：omp-core 没有 blocking 特性，与 model_health 一致。
    let client = reqwest::Client::builder()
        .timeout(PAGE_TIMEOUT)
        .build()
        .map_err(|error| format!("初始化 HTTP 客户端失败：{error}"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("创建异步运行时失败：{error}"))?;
    let response = runtime
        .block_on(async {
            client
                .get(RELEASES_PAGE)
                .header(reqwest::header::ACCEPT, "text/html")
                .send()
                .await
        })
        .map_err(|error| format!("获取发布页失败：{error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "获取发布页失败：HTTP {}",
            response.status().as_u16()
        ));
    }
    let html = runtime
        .block_on(response.text())
        .map_err(|error| format!("读取发布页失败：{error}"))?;
    Ok(parse_latest_tag(&html))
}

/// 从 release 列表页里取第一个 `/releases/tag/<tag>` 的 tag。
pub fn parse_latest_tag(html: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let start = html.find(marker)? + marker.len();
    let rest = &html[start..];
    let end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+')))
        .unwrap_or(rest.len());
    let tag = rest[..end].trim();
    if tag.is_empty() {
        return None;
    }
    Some(tag.trim_start_matches(['v', 'V']).to_string())
}

/// 语义版本比较：忽略 `-test` 与预发布后缀，逐段比数字。
pub fn is_newer(latest: &str, current: &str) -> bool {
    let left = parse_version(latest);
    let right = parse_version(current);
    let Some(left) = left else { return false };
    let Some(right) = right else { return false };
    let len = left.len().max(right.len());
    for index in 0..len {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

fn parse_version(text: &str) -> Option<Vec<u64>> {
    let core = text.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next().unwrap_or_default();
    if core.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for segment in core.split('.') {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse().ok()?);
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_ignoring_test_suffix() {
        assert!(is_newer("0.16.0", "0.15.9"));
        assert!(is_newer("0.16", "0.15.9"));
        assert!(!is_newer("0.15.9", "0.16.0"));
        assert!(!is_newer("0.16.0-test", "0.16.0"));
        assert!(!is_newer("0.16.0", "0.16.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
    }

    #[test]
    fn rejects_malformed_versions() {
        assert!(!is_newer("", "1.0.0"));
        assert!(!is_newer("abc", "1.0.0"));
        assert!(!is_newer("1.0.0", "not-a-version"));
    }

    #[test]
    fn parses_first_release_tag() {
        let html = r#"<a href="/argustang/omp-desktop/releases/tag/v0.16.2">v0.16.2</a>
            <a href="/argustang/omp-desktop/releases/tag/v0.16.1">v0.16.1</a>"#;
        assert_eq!(parse_latest_tag(html).as_deref(), Some("0.16.2"));
        assert_eq!(parse_latest_tag("<html></html>"), None);
    }
}

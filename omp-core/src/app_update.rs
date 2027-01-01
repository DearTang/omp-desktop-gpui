//! 应用更新链路：抓 Gitee release 列表页解析最新发布，下载 / 校验 / 应用安装包，
//! 以及关于对话框用到的 CHANGELOG、构建时间与「忽略此版本」持久化。
//!
//! 为什么不走 `api/v5/.../releases/latest`：Gitee 匿名调用一律 403（限流），
//! HTML 列表页匿名可读，与 Tauri 壳的取法一致。
//!
//! 更新包校验：`SHA256SUMS` + ed25519 签名（`SHA256SUMS.sig`）+ 安装包 SHA-256 摘要。
//! 信任锚是编进二进制的公钥（`omp-core/update_pubkey.txt`，与 Tauri 版同一把）；
//! 校验顺序固定为先验签名再比哈希，任何一步失败都不留下安装包（fail-closed）。

use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use futures_util::StreamExt as _;
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::host::AppDirs;

/// 发布页地址：关于对话框「打开发布页」与版本检查共用。
pub const RELEASES_URL: &str = "https://gitee.com/argustang/omp-desktop-gpui/releases";
const RELEASES_PAGE: &str = RELEASES_URL;
const RELEASES_ORIGIN: &str = "https://gitee.com";
const PAGE_TIMEOUT: Duration = Duration::from_secs(20);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// 进度回调的最小步长：避免每个 8KB 分块都跨线程发一次。
const PROGRESS_STEP: u64 = 32 * 1024;
/// 命中缓存的时间窗：24 小时内不重复出网。
const CACHE_TTL_SECS: i64 = 24 * 60 * 60;
const ALLOWED_DOWNLOAD_ROOTS: &[&str] = &["gitee.com", "giteeusercontent.com"];
/// 发布公钥（base64，32 字节 raw ed25519），与 Tauri 版 `src-tauri/update_pubkey.txt` 同一把。
/// 换密钥必须同时发新版客户端。
const UPDATE_PUBLIC_KEY_B64: &str = include_str!("../update_pubkey.txt");

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CheckCache {
    /// 写缓存时的发布页地址（`RELEASES_URL`）；旧缓存没有该字段，视为来源不匹配。
    #[serde(default)]
    source: String,
    #[serde(default)]
    checked_at: i64,
    #[serde(default)]
    latest: Option<String>,
    /// 完整发布信息（changelog / 安装包）。旧缓存没有该字段，`#[serde(default)]` 兼容。
    #[serde(default)]
    release: Option<AppRelease>,
    /// 用户忽略的版本（存去 v 前缀的版本号）。
    #[serde(default)]
    ignored_version: Option<String>,
}

/// 一次发布的信息（关于对话框 CHANGELOG 与更新提示共用）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRelease {
    /// 去 `v` 前缀的版本号，如 `2.18.0`。
    pub version: String,
    /// 原始 tag，如 `v2.18.0`。
    pub tag: String,
    /// 发布页详情地址。
    pub url: String,
    /// 本平台可安装的资产地址；发布没提供本平台安装包时为空。
    pub asset_url: Option<String>,
    /// 本平台安装包文件名（percent-decode 后）。
    pub asset_name: Option<String>,
    /// 发布说明（已解码 HTML 实体的 markdown 文本）。
    pub changelog: String,
}

/// 下载进度事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// 下载并校验成功的更新包。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadOutcome {
    pub path: PathBuf,
    pub bytes: u64,
}

fn cache_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/app-update-check.json"))
}

fn read_cache(path: &Path) -> CheckCache {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_cache(path: &Path, cache: &CheckCache) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建更新缓存目录失败：{error}"))?;
    }
    let text =
        serde_json::to_string(cache).map_err(|error| format!("序列化更新缓存失败：{error}"))?;
    std::fs::write(path, text).map_err(|error| format!("写入更新缓存失败：{error}"))
}

fn normalize_version(text: &str) -> String {
    text.trim().trim_start_matches(['v', 'V']).to_string()
}

fn cache_matches_current(cache: &CheckCache, current: &str) -> Option<AppRelease> {
    let release = cache.release.clone()?;
    let latest = if release.version.is_empty() {
        cache.latest.clone()?
    } else {
        release.version.clone()
    };
    is_newer(&latest, current).then_some(AppRelease {
        version: latest,
        ..release
    })
}

/// 一次版本检查的结果：完整发布（有 release 块时）与最新版本号（可来自 tag）。
struct ReleaseCheck {
    release: Option<AppRelease>,
    latest: Option<String>,
}

/// 版本检查核心：缓存命中判定（force / TTL / 来源仓库一致）与解析，出网通过 `fetch` 注入。
fn check_release(
    dirs: &AppDirs,
    current: &str,
    force: bool,
    fetch: impl FnOnce() -> Result<String, String>,
) -> Result<ReleaseCheck, String> {
    let path = cache_path(dirs)?;
    let cache = read_cache(&path);
    let now = now_secs();
    if !force && now - cache.checked_at < CACHE_TTL_SECS && cache.source == RELEASES_URL {
        if let Some(release) = cache_matches_current(&cache, current) {
            return Ok(ReleaseCheck {
                release: Some(release),
                latest: cache.latest.clone(),
            });
        }
        if cache.release.is_some() {
            return Ok(ReleaseCheck {
                release: None,
                latest: cache.latest.clone(),
            });
        }
        if let Some(latest) = &cache.latest {
            return Ok(ReleaseCheck {
                release: None,
                latest: Some(latest.clone()),
            });
        }
    }
    let html = fetch()?;
    let release = parse_release_page(&html, std::env::consts::OS);
    let latest = release
        .as_ref()
        .map(|release| release.version.clone())
        .or_else(|| parse_latest_tag(&html));
    if release.is_none() && latest.is_none() {
        return Err("解析发布页失败：未找到发布信息".to_string());
    }
    let record = CheckCache {
        source: RELEASES_URL.to_string(),
        checked_at: now,
        latest: latest.clone(),
        release: release.clone(),
        ignored_version: cache.ignored_version,
    };
    write_cache(&path, &record)?;
    Ok(ReleaseCheck { release, latest })
}

/// 返回比 `current` 更新的最新发布版本号；没有更新或拿不到时 `Ok(None)`。
/// `force` 为 true 时跳过缓存重新出网。
pub fn latest_version(
    dirs: &AppDirs,
    current: &str,
    force: bool,
) -> Result<Option<String>, String> {
    let check = check_release(dirs, current, force, fetch_release_html)?;
    Ok(check.latest.filter(|latest| is_newer(latest, current)))
}

/// 返回比 `current` 更新的最新发布（含 changelog 与安装包地址）；无更新返回 `Ok(None)`。
/// `force` 为 true 时跳过缓存重新出网。
pub fn latest_release(
    dirs: &AppDirs,
    current: &str,
    force: bool,
) -> Result<Option<AppRelease>, String> {
    let check = check_release(dirs, current, force, fetch_release_html)?;
    Ok(check
        .release
        .filter(|release| is_newer(&release.version, current)))
}

/// 用户忽略的版本号（去 `v` 前缀）；没有忽略记录或读盘失败返回 `None`。
pub fn ignored_version(dirs: &AppDirs) -> Option<String> {
    let path = cache_path(dirs).ok()?;
    read_cache(&path)
        .ignored_version
        .map(|value| normalize_version(&value))
        .filter(|value| !value.is_empty())
}

/// 忽略某个版本（持久化写入版本检查缓存文件，重启/升级后不重复提示）。
pub fn ignore_version(dirs: &AppDirs, version: &str) -> Result<(), String> {
    let normalized = normalize_version(version);
    if normalized.is_empty() {
        return Err("忽略版本失败：版本号为空".to_string());
    }
    let path = cache_path(dirs)?;
    let mut cache = read_cache(&path);
    cache.ignored_version = Some(normalized);
    write_cache(&path, &cache)
}

/// 清除「忽略版本」记录（用户点「查看此版本」或重新检查更新时用）。
pub fn clear_ignored_version(dirs: &AppDirs) -> Result<(), String> {
    let path = cache_path(dirs)?;
    let mut cache = read_cache(&path);
    if cache.ignored_version.is_none() {
        return Ok(());
    }
    cache.ignored_version = None;
    write_cache(&path, &cache)
}

/// 该 tag/版本是否已被用户忽略。
pub fn is_version_ignored(dirs: &AppDirs, version: &str) -> bool {
    let target = normalize_version(version);
    ignored_version(dirs).is_some_and(|ignored| ignored == target)
}

/// 可执行文件构建时间（真实元数据：可执行文件修改时间；构建脚本未注入时间时
/// 的唯一可靠来源）。读不到时返回 `None`。
pub fn executable_build_time() -> Option<String> {
    if let Some(injected) = option_env!("OMP_BUILD_TIME").map(str::trim) {
        if !injected.is_empty() {
            return Some(injected.to_string());
        }
    }
    let exe = std::env::current_exe().ok()?;
    let modified = std::fs::metadata(exe).ok()?.modified().ok()?;
    let time: chrono::DateTime<chrono::Local> = modified.into();
    Some(time.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// 关于对话框展示的构建时间文案；拿不到时明确说明不可用，不伪造时间。
pub fn build_time_text() -> String {
    match executable_build_time() {
        Some(time) => format!("{time}（可执行文件修改时间）"),
        None => "不可用（无法读取可执行文件时间）".to_string(),
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or_default()
}

fn build_http_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("创建异步运行时失败：{error}"))
}

fn fetch_release_html() -> Result<String, String> {
    // 复用 reqwest 异步客户端 + 临时运行时：omp-core 没有 blocking 特性，与 model_health 一致。
    let client = reqwest::Client::builder()
        .timeout(PAGE_TIMEOUT)
        .build()
        .map_err(|error| format!("初始化 HTTP 客户端失败：{error}"))?;
    let runtime = build_http_runtime()?;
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
    runtime
        .block_on(response.text())
        .map_err(|error| format!("读取发布页失败：{error}"))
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

/// 平台可自动安装的资产后缀（按优先级排序；Windows 只支持 NSIS `.exe`）。
pub fn platform_asset_suffixes(platform: &str) -> &'static [&'static str] {
    match platform {
        "windows" => &["-setup.exe", ".exe"],
        "linux" => &[".deb"],
        _ => &[],
    }
}

/// 平台安装包的固定文件名（下载与安装校验共用）。
pub fn platform_asset_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "omp-update-setup.exe"
    } else if cfg!(target_os = "linux") {
        "omp-update.deb"
    } else {
        ""
    }
}

/// 解析 release 列表页首个发布块。只看首个块，防止命中旧版本附件。
pub fn parse_release_page(html: &str, platform: &str) -> Option<AppRelease> {
    const BLOCK_MARKER: &str = "class='release-tag-item'";
    let start = html.find(BLOCK_MARKER)?;
    let rest = &html[start..];
    let end = rest[BLOCK_MARKER.len()..]
        .find(BLOCK_MARKER)
        .map(|offset| offset + BLOCK_MARKER.len())
        .unwrap_or(rest.len());
    let block = &rest[..end];

    let tag = first_attribute(block, "data-tag")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            block
                .find("/releases/tag/")
                .map(|index| {
                    let tail = &block[index + "/releases/tag/".len()..];
                    let end = tail
                        .find(|ch: char| {
                            !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+'))
                        })
                        .unwrap_or(tail.len());
                    tail[..end].to_string()
                })
                .filter(|value| !value.is_empty())
        })?;
    let version = normalize_version(&tag);
    if version.is_empty() {
        return None;
    }
    let url = format!("{RELEASES_ORIGIN}/argustang/omp-desktop-gpui/releases/tag/{tag}");
    let changelog = extract_changelog(block);
    let (asset_url, asset_name) = pick_platform_asset(block, platform);

    Some(AppRelease {
        version,
        tag,
        url,
        asset_url,
        asset_name,
        changelog,
    })
}

fn first_attribute(block: &str, name: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let needle = format!("{name}={quote}");
        if let Some(index) = block.find(&needle) {
            let tail = &block[index + needle.len()..];
            let end = tail.find(quote).unwrap_or(tail.len());
            return Some(tail[..end].to_string());
        }
    }
    None
}

fn extract_changelog(block: &str) -> String {
    let marker = "<textarea";
    let Some(start) = block.find(marker) else {
        return String::new();
    };
    let Some(open_end) = block[start..].find('>').map(|offset| start + offset + 1) else {
        return String::new();
    };
    let Some(close) = block[open_end..].find("</textarea>") else {
        return String::new();
    };
    decode_html_entities(&block[open_end..open_end + close]).trim().to_string()
}

fn pick_platform_asset(block: &str, platform: &str) -> (Option<String>, Option<String>) {
    let suffixes = platform_asset_suffixes(platform);
    let mut candidates: Vec<(String, String)> = Vec::new();
    let mut cursor = 0;
    while let Some(index) = block[cursor..].find("/releases/download/") {
        let abs = cursor + index;
        let href_start = block[..abs].rfind("href=\"").map(|idx| idx + 6);
        let Some(href_start) = href_start else {
            cursor = abs + 1;
            continue;
        };
        let Some(href_end) = block[href_start..].find('"').map(|idx| href_start + idx) else {
            break;
        };
        let href = &block[href_start..href_end];
        let path = href.split(['?', '#']).next().unwrap_or(href);
        let file_name = path.rsplit('/').next().unwrap_or_default();
        let decoded = percent_decode(file_name);
        if decoded == "SHA256SUMS" || decoded == "SHA256SUMS.sig" {
            cursor = href_end;
            continue;
        }
        if suffixes.iter().any(|suffix| decoded.to_lowercase().ends_with(suffix)) {
            let url = if href.starts_with("https://") || href.starts_with("http://") {
                href.to_string()
            } else {
                format!("{RELEASES_ORIGIN}{path}")
            };
            candidates.push((url, decoded));
        }
        cursor = href_end;
    }
    for suffix in suffixes {
        if let Some((url, name)) = candidates
            .iter()
            .find(|(_, name)| name.to_lowercase().ends_with(suffix))
        {
            return (Some(url.clone()), Some(name.clone()));
        }
    }
    (None, None)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        let mut limit = after.len().min(16);
        while !after.is_char_boundary(limit) {
            limit -= 1;
        }
        let end = after[..limit].find(';');
        let Some(end) = end else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..end];
        let decoded = match entity {
            "amp" => Some("&".to_string()),
            "lt" => Some("<".to_string()),
            "gt" => Some(">".to_string()),
            "quot" => Some("\"".to_string()),
            "apos" => Some("'".to_string()),
            "nbsp" => Some(" ".to_string()),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|ch| ch.to_string())
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|ch| ch.to_string()),
            _ => None,
        };
        match decoded {
            Some(value) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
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

/// 更新包下载地址校验：仅 HTTPS + Gitee 主机白名单。
pub fn validate_download_url(url: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url).map_err(|error| format!("更新包地址无效：{error}"))?;
    if parsed.scheme() != "https" {
        return Err("更新包地址必须是 HTTPS 链接".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("更新包地址缺少主机名".to_string());
    };
    let host = host.to_ascii_lowercase();
    let allowed = ALLOWED_DOWNLOAD_ROOTS
        .iter()
        .any(|root| host == *root || host.ends_with(&format!(".{root}")));
    if !allowed {
        return Err(format!("更新包地址不在允许的主机白名单内：{host}"));
    }
    Ok(parsed)
}

/// 安装包文件名合法性：必须带平台后缀，防止拿到不可执行的资产。
fn validate_platform_asset(url: &reqwest::Url, platform: &str) -> Result<String, String> {
    let suffixes = platform_asset_suffixes(platform);
    if suffixes.is_empty() {
        return Err("当前平台暂不支持应用内自动安装，请前往下载页手动下载".to_string());
    }
    let file_name = url
        .path_segments()
        .and_then(|segments| segments.last())
        .map(percent_decode)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "更新包地址缺少文件名".to_string())?;
    if !suffixes
        .iter()
        .any(|suffix| file_name.to_lowercase().ends_with(suffix))
    {
        return Err(format!("更新包文件名不符合当前平台要求：{file_name}"));
    }
    Ok(file_name)
}

fn fetch_text(url: &str, timeout: Duration) -> Result<String, String> {
    validate_download_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .build()
        .map_err(|error| format!("初始化 HTTP 客户端失败：{error}"))?;
    let runtime = build_http_runtime()?;
    let response = runtime
        .block_on(async { client.get(url).send().await })
        .map_err(|error| format!("请求 {url} 失败：{error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "请求 {url} 失败：HTTP {}",
            response.status().as_u16()
        ));
    }
    runtime
        .block_on(response.text())
        .map_err(|error| format!("读取 {url} 响应失败：{error}"))
}

fn sibling_asset_url(asset_url: &str, name: &str) -> Result<String, String> {
    let parsed = validate_download_url(asset_url)?;
    let base = asset_url
        .split(['?', '#'])
        .next()
        .unwrap_or(asset_url)
        .rsplit_once('/')
        .map(|(prefix, _)| prefix)
        .ok_or_else(|| "更新包地址格式无效".to_string())?;
    let host = parsed
        .host_str()
        .map(|host| host.to_ascii_lowercase())
        .unwrap_or_default();
    if host != "gitee.com" {
        // 仅 Gitee 仓库页的同目录附件提供 SHA256SUMS；CDN 直链不允许猜兄弟路径。
        return Err(format!("更新包地址无法定位 SHA256SUMS：{host}"));
    }
    Ok(format!("{base}/{name}"))
}

/// 校验清单签名：`signature_b64` 是对 `SHA256SUMS` 原文（UTF-8 字节）的 ed25519 签名。
pub fn verify_manifest_signature(manifest: &str, signature_b64: &str) -> Result<(), String> {
    verify_signature_with_key(UPDATE_PUBLIC_KEY_B64.trim(), manifest, signature_b64)
}

/// 独立的签名校验（测试与组合校验共用）。
pub fn verify_signature_with_key(
    public_key_b64: &str,
    manifest: &str,
    signature_b64: &str,
) -> Result<(), String> {
    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(public_key_b64.trim())
        .map_err(|_| "更新公钥格式无效".to_string())?;
    if key_bytes.len() != 32 {
        return Err("更新公钥长度无效".to_string());
    }
    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|_| "更新签名格式无效".to_string())?;
    if signature_bytes.len() != 64 {
        return Err("更新签名长度无效".to_string());
    }
    UnparsedPublicKey::new(&ED25519, &key_bytes)
        .verify(manifest.as_bytes(), &signature_bytes)
        .map_err(|_| "更新清单签名无效（签名不匹配或清单被篡改）".to_string())
}

/// 先验签、再取资产摘要：签名无效时清单本身不可信，不拿它比对哈希。
fn verified_manifest_hash(
    manifest: &str,
    signature: &str,
    asset_name: &str,
) -> Result<String, String> {
    verified_manifest_hash_with_key(UPDATE_PUBLIC_KEY_B64.trim(), manifest, signature, asset_name)
}

fn verified_manifest_hash_with_key(
    public_key_b64: &str,
    manifest: &str,
    signature: &str,
    asset_name: &str,
) -> Result<String, String> {
    verify_signature_with_key(public_key_b64, manifest, signature)?;
    manifest_hash_for(manifest, asset_name)
        .ok_or_else(|| format!("校验清单中缺少 {asset_name} 的 SHA256 摘要"))
}

/// 从 SHA256SUMS 文本中取指定文件名的摘要（64 位十六进制小写）。
pub fn manifest_hash_for(manifest: &str, asset_name: &str) -> Option<String> {
    for line in manifest.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let name = name.trim_start_matches('*');
        let name = percent_decode(name);
        if name == asset_name
            && hash.len() == 64
            && hash.chars().all(|ch| ch.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 下载前清理上一次残留的分片文件；下载失败 / 校验失败时删除 `.part`。
struct PartialDownload {
    path: PathBuf,
    armed: bool,
}

impl PartialDownload {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartialDownload {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 下载并校验更新包到应用配置目录的固定路径（`omp-update-setup.exe` / `omp-update.deb`）。
///
/// 流程：校验地址白名单与平台后缀 → 取同目录 `SHA256SUMS` 并校对该资产摘要 →
/// 流式下载到 `.part`（逐块计算 SHA-256 并回调进度）→ 摘要一致后原子替换正式文件。
/// 任何失败都返回中文错误且不留下半成品，调用方可直接重试。
pub fn download_update(
    dirs: &AppDirs,
    release: &AppRelease,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<DownloadOutcome, String> {
    let asset_url = release
        .asset_url
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| "当前发布未提供本平台安装包，请前往下载页手动下载".to_string())?;
    let parsed = validate_download_url(asset_url)?;
    let asset_name = validate_platform_asset(&parsed, std::env::consts::OS)?;
    let file_name = platform_asset_file_name();
    if file_name.is_empty() {
        return Err("当前平台暂不支持应用内自动安装，请前往下载页手动下载".to_string());
    }

    let manifest_url = sibling_asset_url(asset_url, "SHA256SUMS")?;
    let manifest = fetch_text(&manifest_url, MANIFEST_TIMEOUT)
        .map_err(|error| format!("获取校验清单失败：{error}"))?;
    let signature_url = sibling_asset_url(asset_url, "SHA256SUMS.sig")?;
    let signature = fetch_text(&signature_url, MANIFEST_TIMEOUT)
        .map_err(|error| format!("获取校验清单签名失败：{error}"))?;
    let expected_hash = verified_manifest_hash(&manifest, &signature, &asset_name)?;

    let config_dir = dirs.config_dir();
    std::fs::create_dir_all(&config_dir)
        .map_err(|error| format!("创建更新目录失败：{error}"))?;
    let dest = config_dir.join(file_name);
    let part_path = PathBuf::from(format!("{}.part", dest.display()));
    let _ = std::fs::remove_file(&part_path);
    let mut partial = PartialDownload::new(part_path.clone());

    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .build()
        .map_err(|error| format!("初始化下载客户端失败：{error}"))?;
    let runtime = build_http_runtime()?;

    let mut file =
        File::create(&part_path).map_err(|error| format!("创建更新包临时文件失败：{error}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_reported: u64 = 0;

    let result: Result<(u64, String), String> = runtime.block_on(async {
        let response = client
            .get(asset_url)
            .send()
            .await
            .map_err(|error| format!("下载更新包失败：{error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "下载更新包失败：HTTP {}",
                response.status().as_u16()
            ));
        }
        // 重定向后的最终地址必须仍在白名单内，防止被引到任意主机。
        validate_download_url(response.url().as_str())
            .map_err(|error| format!("下载被重定向到不可信地址：{error}"))?;
        let total = response.content_length();
        on_progress(DownloadProgress {
            downloaded: 0,
            total,
        });
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| format!("下载更新包中断：{error}"))?;
            file.write_all(&chunk)
                .map_err(|error| format!("写入更新包失败：{error}"))?;
            hasher.update(&chunk);
            downloaded += chunk.len() as u64;
            if downloaded - last_reported >= PROGRESS_STEP {
                last_reported = downloaded;
                on_progress(DownloadProgress { downloaded, total });
            }
        }
        if let Some(total) = total {
            if downloaded != total {
                return Err(format!(
                    "下载更新包不完整：预期 {total} 字节，实际 {downloaded} 字节"
                ));
            }
        }
        on_progress(DownloadProgress { downloaded, total });
        file.flush()
            .map_err(|error| format!("写入更新包失败：{error}"))?;
        let digest = bytes_to_hex(&hasher.finalize());
        Ok((downloaded, digest))
    });
    drop(file);
    let (bytes, digest) = result?;
    if digest != expected_hash {
        return Err("安装包校验失败：SHA256 摘要不匹配（下载可能被截断或篡改），请重试".to_string());
    }
    if dest.exists() {
        std::fs::remove_file(&dest).map_err(|error| format!("替换旧更新包失败：{error}"))?;
    }
    std::fs::rename(&part_path, &dest).map_err(|error| format!("保存更新包失败：{error}"))?;
    partial.disarm();
    Ok(DownloadOutcome { path: dest, bytes })
}

/// Windows 静默应用更新脚本（纯 ASCII，路径由命令行参数传入）。
///
/// 等待主进程退出 → NSIS `/S` 最多重试 3 次（间隔 2 秒，不用 `timeout /t`：
/// 重定向输入下它立刻报错不等待）→ 安装失败且旧 exe 被移成 `.old` 时还原 →
/// 记录 `update-apply.log` → 拉起新版本 → 自删脚本。
#[cfg(windows)]
const APPLY_SCRIPT: &str = "@echo off\r\n\
setlocal\r\n\
set \"TARGET_PID=%~1\"\r\n\
set \"INSTALLER=%~2\"\r\n\
set \"APP=%~3\"\r\n\
set \"LOG=%~dp0update-apply.log\"\r\n\
echo === update apply %DATE% %TIME% === > \"%LOG%\"\r\n\
echo pid=%TARGET_PID% installer=\"%INSTALLER%\" app=\"%APP%\" >> \"%LOG%\"\r\n\
rem Wait for main process to exit before NSIS replaces the exe\r\n\
powershell -NoProfile -Command \"Wait-Process -Id %TARGET_PID% -Timeout 30 -ErrorAction SilentlyContinue\" >nul 2>&1\r\n\
set \"ATTEMPT=0\"\r\n\
set \"INSTALL_RC=1\"\r\n\
:install_loop\r\n\
set /a ATTEMPT+=1\r\n\
echo attempt %ATTEMPT% running installer >> \"%LOG%\"\r\n\
\"%INSTALLER%\" /S >> \"%LOG%\" 2>&1\r\n\
set \"INSTALL_RC=%ERRORLEVEL%\"\r\n\
echo attempt %ATTEMPT% exit=%INSTALL_RC% >> \"%LOG%\"\r\n\
if \"%INSTALL_RC%\"==\"0\" goto :install_done\r\n\
if %ATTEMPT% GEQ 3 goto :install_done\r\n\
ping -n 3 127.0.0.1 >nul 2>&1\r\n\
goto :install_loop\r\n\
:install_done\r\n\
if not exist \"%APP%\" if exist \"%APP%.old\" move /y \"%APP%.old\" \"%APP%\" >> \"%LOG%\" 2>&1\r\n\
if exist \"%APP%.old\" del /f /q \"%APP%.old\" >nul 2>&1\r\n\
echo launching app exit=%INSTALL_RC% >> \"%LOG%\"\r\n\
start \"\" \"%APP%\"\r\n\
(goto) 2>nul & del /f /q \"%~f0\" >nul 2>&1\r\n";

#[cfg(windows)]
fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    text.into_owned()
}

/// 静默安装已下载的更新包并启动重启脚本。
///
/// 只接受应用配置目录下固定文件名的安装器（canonicalize 后比对），防止任意路径
/// 可执行文件被静默执行。调用方拿到 `Ok` 后应尽快退出应用，文件锁释放后脚本才会
/// 继续安装并拉起新版本。
pub fn install_update(dirs: &AppDirs, installer: &Path, app_exe: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let config_dir = dirs.config_dir();
        let expected = config_dir.join(platform_asset_file_name());
        let installer = std::fs::canonicalize(installer)
            .map_err(|_| "安装包不存在（请重新下载）".to_string())?;
        let expected = std::fs::canonicalize(&expected)
            .map_err(|_| "安装包不存在（请重新下载）".to_string())?;
        if installer != expected {
            return Err("安装包路径无效（仅支持应用下载的更新包）".to_string());
        }
        std::fs::create_dir_all(&config_dir)
            .map_err(|error| format!("创建更新目录失败：{error}"))?;
        let script = config_dir.join("update-apply.cmd");
        std::fs::write(&script, APPLY_SCRIPT)
            .map_err(|error| format!("写入重启脚本失败：{error}"))?;
        let installer_cmd = display_path(&expected);
        let app_cmd = if app_exe.is_file() {
            display_path(app_exe)
        } else {
            display_path(
                &std::env::current_exe().map_err(|error| format!("获取应用路径失败：{error}"))?,
            )
        };
        std::process::Command::new("cmd")
            .arg("/c")
            .raw_arg(format!(
                "\"\"{}\" {} \"{}\" \"{}\"\"",
                display_path(&script),
                std::process::id(),
                installer_cmd,
                app_cmd
            ))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            // 不能用 DETACHED_PROCESS：无控制台时 powershell 立即退出，Wait-Process 不等待，
            // 安装器在旧进程仍占用 exe 时运行，NSIS 静默安装自动忽略覆盖失败并返回 0。
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("启动更新脚本失败：{error}"))?;
        Ok(script)
    }
    #[cfg(not(windows))]
    {
        let _ = (dirs, installer, app_exe);
        Err("当前平台暂不支持应用内自动安装，请前往下载页手动下载".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair as _;

    fn release_dirs(root: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(root.join("home")),
        )
    }

    const RELEASE_PAGE_2_21: &str = r#"<div class='release-tag-item' data-tag='v2.21.0' id='release-v2.21.0'>
<div class='release-body'><a class="title" href="/argustang/omp-desktop-gpui/releases/tag/v2.21.0">v2.21.0</a>
<div class='markdown-body'><textarea class='content' style='display:none;'>## 2.21.0 - 2026-12-31&#x000A;&#x000A;### Added&#x000A;&#x000A;- 测试</textarea></div>
<a href="/argustang/omp-desktop-gpui/releases/download/v2.21.0/OMP-Desktop-GPUI-2.21.0-windows-x64-setup.exe">setup</a>
<a href="/argustang/omp-desktop-gpui/releases/download/v2.21.0/SHA256SUMS">sums</a>
</div></div>"#;

    fn write_cache_json(dirs: &AppDirs, text: &str) {
        let path = cache_path(dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }

    const SAMPLE_PAGE: &str = r#"<div class='release-tag-item' data-tag='v2.18.0' id='release-v2.18.0'>
<div class='release-body'><a class="title" href="/argustang/omp-desktop/releases/tag/v2.18.0">v2.18.0</a>
<div class='markdown-body'><textarea class='content' style='display:none;'>## 2.18.0 - 2026-12-25&#x000A;&#x000A;### Added&#x000A;&#x000A;- &#x65B0;&#x589E;&#xFF1A;A &amp; B</textarea></div>
<a href="/argustang/omp-desktop/releases/download/v2.18.0/OMP%20Desktop_2.18.0_x64-setup.exe">setup</a>
<a href="/argustang/omp-desktop/releases/download/v2.18.0/SHA256SUMS">sums</a>
<a href="/argustang/omp-desktop/releases/download/v2.18.0/remote-web-2.18.0.tar.gz">web</a>
</div></div>
<div class='release-tag-item' data-tag='v2.17.0' id='release-v2.17.0'>
<a href="/argustang/omp-desktop/releases/download/v2.17.0/OMP%20Desktop_2.17.0_x64-setup.exe">old</a>
</div>"#;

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

    #[test]
    fn parses_release_block_changelog_and_platform_asset() {
        let release = parse_release_page(SAMPLE_PAGE, "windows").expect("应解析出发布");
        assert_eq!(release.version, "2.18.0");
        assert_eq!(release.tag, "v2.18.0");
        assert_eq!(
            release.url,
            "https://gitee.com/argustang/omp-desktop-gpui/releases/tag/v2.18.0"
        );
        assert!(release.changelog.starts_with("## 2.18.0 - 2026-12-25"));
        assert!(release.changelog.contains("新增：A & B"), "{}", release.changelog);
        assert_eq!(
            release.asset_url.as_deref(),
            Some("https://gitee.com/argustang/omp-desktop/releases/download/v2.18.0/OMP%20Desktop_2.18.0_x64-setup.exe")
        );
        assert_eq!(
            release.asset_name.as_deref(),
            Some("OMP Desktop_2.18.0_x64-setup.exe"),
            "只取首个发布块的附件，且 percent-decode 文件名"
        );

        let linux = parse_release_page(SAMPLE_PAGE, "linux").expect("应解析出发布");
        assert_eq!(linux.asset_url, None, "本平台无资产时留空走降级提示");
        assert!(!linux.changelog.contains("v2.17.0"));
        assert_eq!(parse_release_page("<html></html>", "windows"), None);
    }

    #[test]
    fn stale_source_cache_forces_refetch() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let now = now_secs();
        write_cache_json(
            &dirs,
            &format!(
                r#"{{"source":"https://gitee.com/argustang/omp-desktop/releases","checked_at":{now},"latest":"2.19.2","release":{{"version":"2.19.2","tag":"v2.19.2","url":"https://gitee.com/argustang/omp-desktop/releases/tag/v2.19.2","changelog":""}}}}"#
            ),
        );
        let check = check_release(&dirs, "2.20.0", false, || Ok(RELEASE_PAGE_2_21.to_string()))
            .expect("旧来源缓存应重新出网并解析");
        assert_eq!(
            check.release.as_ref().map(|release| release.version.as_str()),
            Some("2.21.0")
        );
        assert_eq!(check.latest.as_deref(), Some("2.21.0"));
        let cache = read_cache(&cache_path(&dirs).unwrap());
        assert_eq!(cache.source, RELEASES_URL);
        assert_eq!(cache.latest.as_deref(), Some("2.21.0"));
    }

    #[test]
    fn fresh_same_source_cache_skips_network() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let now = now_secs();
        write_cache_json(
            &dirs,
            &format!(
                r#"{{"source":"{RELEASES_URL}","checked_at":{now},"latest":"2.19.2","release":{{"version":"2.19.2","tag":"v2.19.2","url":"https://gitee.com/argustang/omp-desktop-gpui/releases/tag/v2.19.2","changelog":""}}}}"#
            ),
        );
        let check = check_release(&dirs, "2.20.0", false, || panic!("缓存有效时不应出网"))
            .expect("应命中缓存");
        assert!(check.release.is_none());
        assert_eq!(check.latest.as_deref(), Some("2.19.2"));
    }

    #[test]
    fn force_refresh_bypasses_fresh_cache() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let now = now_secs();
        write_cache_json(
            &dirs,
            &format!(
                r#"{{"source":"{RELEASES_URL}","checked_at":{now},"latest":"2.19.2","release":{{"version":"2.19.2","tag":"v2.19.2","url":"https://gitee.com/argustang/omp-desktop-gpui/releases/tag/v2.19.2","changelog":""}}}}"#
            ),
        );
        let check = check_release(&dirs, "2.20.0", true, || Ok(RELEASE_PAGE_2_21.to_string()))
            .expect("force 应跳过缓存重新出网");
        assert_eq!(
            check.release.as_ref().map(|release| release.version.as_str()),
            Some("2.21.0")
        );
    }

    #[test]
    fn empty_release_page_returns_error() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let error = check_release(&dirs, "2.20.0", false, || Ok("<html></html>".to_string()))
            .err()
            .expect("空页应报错");
        assert_eq!(error, "解析发布页失败：未找到发布信息");
    }

    #[test]
    fn decodes_entities_and_percent_encoding() {
        assert_eq!(
            decode_html_entities("a&amp;b&#x000A;&#65;&quot;x&quot;"),
            "a&b\nA\"x\""
        );
        assert_eq!(decode_html_entities("plain"), "plain");
        assert_eq!(decode_html_entities("a &unknown; b"), "a &unknown; b");
        assert_eq!(
            percent_decode("OMP%20Desktop_2.18.0_x64-setup.exe"),
            "OMP Desktop_2.18.0_x64-setup.exe"
        );
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn manifest_signature_verifies_and_rejects_tampering() {
        let seed = [7u8; 32];
        let keypair = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let public_b64 =
            base64::engine::general_purpose::STANDARD.encode(keypair.public_key().as_ref());
        let manifest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  OMP.exe\n";
        let signature = base64::engine::general_purpose::STANDARD
            .encode(keypair.sign(manifest.as_bytes()).as_ref());
        assert!(verify_signature_with_key(&public_b64, manifest, &signature).is_ok());

        let tampered = format!("{manifest}tampered\n");
        assert!(verify_signature_with_key(&public_b64, &tampered, &signature).is_err());
        assert!(verify_signature_with_key(&public_b64, manifest, "not base64!").is_err());
        assert!(verify_signature_with_key("AAAA", manifest, &signature).is_err());

        let other = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
        let other_signature = base64::engine::general_purpose::STANDARD
            .encode(other.sign(manifest.as_bytes()).as_ref());
        assert!(verify_signature_with_key(&public_b64, manifest, &other_signature).is_err());
    }

    #[test]
    fn verified_manifest_hash_checks_signature_before_hash() {
        let keypair =
            ring::signature::Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
        let public_b64 =
            base64::engine::general_purpose::STANDARD.encode(keypair.public_key().as_ref());
        let asset = "OMP-Desktop-GPUI-9.9.9-windows-x64-setup.exe";
        let manifest = format!("{}  {asset}\n", "a".repeat(64));
        let signature = base64::engine::general_purpose::STANDARD
            .encode(keypair.sign(manifest.as_bytes()).as_ref());
        assert_eq!(
            verified_manifest_hash_with_key(&public_b64, &manifest, &signature, asset).unwrap(),
            "a".repeat(64)
        );
        // 攻击者把清单换成自己的哈希：签名还是原来那份，必须先被签名校验拒绝。
        let forged = format!("{}  {asset}\n", "b".repeat(64));
        let error =
            verified_manifest_hash_with_key(&public_b64, &forged, &signature, asset).unwrap_err();
        assert!(error.contains("签名"), "{error}");
        // 公钥不对也拒绝。
        let other = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
        let other_public =
            base64::engine::general_purpose::STANDARD.encode(other.public_key().as_ref());
        assert!(
            verified_manifest_hash_with_key(&other_public, &manifest, &signature, asset).is_err()
        );
    }

    #[test]
    fn embedded_update_public_key_is_valid_ed25519() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(UPDATE_PUBLIC_KEY_B64.trim())
            .expect("更新公钥必须是合法 base64");
        assert_eq!(bytes.len(), 32, "ed25519 公钥必须是 32 字节");
    }

    #[test]
    fn manifest_lookup_matches_asset_name_and_rejects_garbage() {
        let sums = "abc  other.exe\n\
            0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  OMP%20Desktop_2.18.0_x64-setup.exe\n\
            zzz  OMP%20Desktop_2.18.0_x64-setup.exe";
        assert_eq!(
            manifest_hash_for(sums, "OMP Desktop_2.18.0_x64-setup.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(manifest_hash_for(sums, "missing.exe"), None);
    }

    #[test]
    fn download_url_validation_enforces_https_and_whitelist() {
        assert!(validate_download_url(
            "https://gitee.com/argustang/omp-desktop/releases/download/v2/OMP.exe"
        )
        .is_ok());
        assert!(validate_download_url("https://cdn.giteeusercontent.com/a/b.exe").is_ok());
        assert!(validate_download_url("http://gitee.com/a/b.exe").is_err());
        assert!(validate_download_url("https://evil.example.com/a/b.exe").is_err());
        assert!(validate_download_url("https://gitee.com.evil.example/a.exe").is_err());
        assert!(validate_download_url("not a url").is_err());

        let parsed =
            validate_download_url("https://gitee.com/a/b/OMP.exe").expect("应合法");
        assert_eq!(validate_platform_asset(&parsed, "windows").unwrap(), "OMP.exe");
        assert!(validate_platform_asset(&parsed, "linux").is_err(), "Windows exe 不能当 Linux 包");
        assert!(validate_platform_asset(&parsed, "macos").is_err());
        let zip = validate_download_url("https://gitee.com/a/b/portable.zip").unwrap();
        assert!(validate_platform_asset(&zip, "windows").is_err());
    }

    #[test]
    fn download_rejects_missing_asset_and_foreign_host_before_io() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let mut release = AppRelease {
            version: "9.9.9".into(),
            tag: "v9.9.9".into(),
            url: String::new(),
            asset_url: None,
            asset_name: None,
            changelog: String::new(),
        };
        let error = download_update(&dirs, &release, |_| panic!("不应回调进度")).unwrap_err();
        assert!(error.contains("未提供本平台安装包"), "{error}");

        release.asset_url = Some("https://evil.example.com/OMP.exe".into());
        let error = download_update(&dirs, &release, |_| panic!("不应回调进度")).unwrap_err();
        assert!(error.contains("白名单"), "{error}");
        assert!(
            !dirs.config_dir().join("omp-update-setup.exe").exists(),
            "校验失败不得留下文件"
        );
    }

    #[test]
    fn ignored_version_persists_and_old_cache_stays_compatible() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let path = cache_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // 旧版缓存：只有 checked_at 与 latest 两个字段。
        std::fs::write(&path, r#"{"checked_at":123,"latest":"2.18.0"}"#).unwrap();
        assert_eq!(ignored_version(&dirs), None);
        assert!(!is_version_ignored(&dirs, "v2.18.0"));

        ignore_version(&dirs, "v2.18.0").unwrap();
        assert_eq!(ignored_version(&dirs).as_deref(), Some("2.18.0"));
        assert!(is_version_ignored(&dirs, "2.18.0"));
        assert!(!is_version_ignored(&dirs, "2.19.0"));
        // 写忽略版本不能丢掉旧缓存里的检查结果。
        let cache = read_cache(&path);
        assert_eq!(cache.checked_at, 123);
        assert_eq!(cache.latest.as_deref(), Some("2.18.0"));

        clear_ignored_version(&dirs).unwrap();
        assert_eq!(ignored_version(&dirs), None);
        assert!(ignore_version(&dirs, "  ").is_err());
    }

    #[test]
    fn build_time_text_uses_real_metadata_or_explicit_fallback() {
        let text = build_time_text();
        assert!(!text.is_empty());
        if let Some(time) = executable_build_time() {
            assert!(text.starts_with(&time), "{text}");
            assert!(text.contains("可执行文件修改时间"), "{text}");
        } else {
            assert!(text.contains("不可用"), "{text}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn apply_script_is_ascii_and_guards_old_exe() {
        assert!(APPLY_SCRIPT.is_ascii());
        assert!(APPLY_SCRIPT.contains("update-apply.log"));
        assert!(APPLY_SCRIPT.contains("%APP%.old"));
        assert!(!APPLY_SCRIPT.contains("timeout /t"));
    }

    #[cfg(windows)]
    #[test]
    fn install_rejects_path_outside_config_dir() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = release_dirs(temp.path());
        let config_dir = dirs.config_dir();
        std::fs::create_dir_all(&config_dir).unwrap();
        let rogue = temp.path().join("rogue.exe");
        std::fs::write(&rogue, b"x").unwrap();
        let error = install_update(&dirs, &rogue, &rogue).unwrap_err();
        assert!(error.contains("安装包不存在") || error.contains("路径无效"), "{error}");

        // 固定文件名就位后，非法路径仍然被拒绝。
        std::fs::write(config_dir.join(platform_asset_file_name()), b"x").unwrap();
        let error = install_update(&dirs, &rogue, &rogue).unwrap_err();
        assert!(error.contains("路径无效"), "{error}");
    }
}

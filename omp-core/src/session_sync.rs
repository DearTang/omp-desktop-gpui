//! Single-session relay sync. Archive semantics belong to `omp session pack|unpack`;
//! this module owns credentials, WebSocket transport, encryption and timeouts.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message},
    Connector, WebSocketStream,
};

use crate::file_storage::atomic_write_credential;
use crate::lock_util::lock;
use crate::host::AppDirs;
use crate::omp_bin;
use crate::proxy;

const PROTOCOL_VERSION: u32 = 3;
const SESSION_CHUNK_BYTES: usize = 1024 * 1024;
pub const SESSION_PACK_LIMIT: usize = 64 * 1024 * 1024;
const MAX_CIPHER_CHARS: usize = SESSION_PACK_LIMIT * 2;
const MAX_FRAME_BYTES: usize = 12 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const PACK_TIMEOUT: Duration = Duration::from_secs(180);
const UNPACK_TIMEOUT: Duration = Duration::from_secs(300);
const LEASE_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SessionSyncConfig {
    relay_url: String,
    device_id: String,
    device_secret: String,
    device_key: String,
    enroll_id: String,
    session_sync_enabled: bool,
    session_sync_key: String,
}

impl Default for SessionSyncConfig {
    fn default() -> Self {
        Self {
            relay_url: String::new(),
            device_id: new_device_id(),
            device_secret: String::new(),
            device_key: String::new(),
            enroll_id: String::new(),
            session_sync_enabled: false,
            session_sync_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub enabled: bool,
    pub configured: bool,
    pub key_set: bool,
    pub relay_host: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPackMeta {
    pub session_id: String,
    pub project_key: String,
    pub project_name: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub bytes: usize,
    pub sha256: String,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub updated_by: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UnpackMode {
    Created,
    Replaced,
    Forked,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpackedSession {
    pub session_file: String,
    pub mode: UnpackMode,
}

#[derive(Debug, Clone)]
struct EncryptedPack {
    payload: String,
    sha256: String,
    bytes: usize,
}

#[derive(Debug, Clone)]
struct DownloadedPack {
    meta: SessionPackMeta,
    payload: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum RelayFrame {
    HelloOk {
        device_id: String,
        #[serde(default)]
        device_key: Option<String>,
        #[serde(default)]
        enrolled: bool,
        #[serde(default)]
        key_expires_at: i64,
    },
    SessionIndex {
        items: Vec<SessionPackMeta>,
    },
    SessionChunk {
        session_id: String,
        index: usize,
        total: usize,
        chunk: String,
    },
    SessionDone {
        session_id: String,
        sha256: String,
        bytes: usize,
    },
    SessionPushed {
        session_id: String,
        revision: i64,
        at: i64,
        bytes: usize,
    },
    Error {
        code: String,
        message: String,
    },
    #[serde(other)]
    Unknown,
}

fn config(dirs: &AppDirs) -> Result<Value, String> {
    let path = dirs.data_file("remote.json");
    match fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|error| format!("解析远程配置失败：{error}"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(error) => Err(format!("读取远程配置失败：{error}")),
    }
}

fn host_of(url: &str) -> String {
    url.split_once("://")
        .map(|(_, rest)| {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let authority = authority.rsplit('@').next().unwrap_or(authority);
            if let Some(inner) = authority.strip_prefix('[') {
                inner.split(']').next().unwrap_or_default().to_string()
            } else {
                authority
                    .rsplit_once(':')
                    .map(|(host, _)| host.to_string())
                    .unwrap_or_else(|| authority.to_string())
            }
        })
        .unwrap_or_default()
}

/// Only non-sensitive status ever crosses the UI boundary.
pub fn status(dirs: &AppDirs) -> Result<SyncStatus, String> {
    let value = config(dirs)?;
    let Some(object) = value.as_object() else {
        return Ok(SyncStatus {
            enabled: false,
            configured: false,
            key_set: false,
            relay_host: String::new(),
        });
    };
    let url = string_field(object, "relayUrl").unwrap_or_default();
    Ok(SyncStatus {
        enabled: bool_field(object, "sessionSyncEnabled"),
        configured: !url.is_empty()
            && string_field(object, "deviceKey").is_some_and(|key| !key.trim().is_empty()),
        key_set: string_field(object, "sessionSyncKey").is_some_and(|key| !key.trim().is_empty()),
        relay_host: host_of(&url),
    })
}

fn string_field<'a>(object: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

fn bool_field(object: &serde_json::Map<String, Value>, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn load_config(dirs: &AppDirs) -> Result<SessionSyncConfig, String> {
    let value = config(dirs)?;
    let Some(object) = value.as_object() else {
        return Ok(SessionSyncConfig::default());
    };
    // Preserve fields owned by other sync features when an issued device key is saved.
    let mut parsed = SessionSyncConfig::default();
    for (wire, field) in [
        ("relayUrl", &mut parsed.relay_url),
        ("deviceId", &mut parsed.device_id),
        ("deviceSecret", &mut parsed.device_secret),
        ("deviceKey", &mut parsed.device_key),
        ("enrollId", &mut parsed.enroll_id),
        ("sessionSyncKey", &mut parsed.session_sync_key),
    ] {
        if let Some(raw) = object.get(wire) {
            *field = raw.as_str().unwrap_or_default().to_string();
        }
    }
    parsed.session_sync_enabled = bool_field(object, "sessionSyncEnabled");
    if parsed.device_id.trim().is_empty() {
        parsed.device_id = new_device_id();
    }
    parsed.device_key = parsed.device_key.trim().to_string();
    parsed.device_secret = parsed.device_secret.trim().to_string();
    parsed.relay_url = parsed.relay_url.trim().to_string();
    parsed.session_sync_key = parsed.session_sync_key.trim().to_string();
    parsed.enroll_id = parsed.enroll_id.trim().to_string();
    Ok(parsed)
}

/// 设置页「远程访问」的可编辑配置（凭据字段只返回本地面板，不外发）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RemoteAccessConfig {
    pub relay_url: String,
    pub secret: String,
    pub enroll_id: String,
    pub code_mode: String,
    pub room_options: Value,
    pub models_sync_enabled: bool,
    pub models_sync_key: String,
    pub models_sync_last: String,
    pub session_sync_enabled: bool,
    pub session_sync_key: String,
    pub session_sync_auto: bool,
}

static REMOTE_ACCESS_LOCK: Mutex<()> = Mutex::new(());

pub fn load_remote_access(dirs: &AppDirs) -> Result<RemoteAccessConfig, String> {
    let value = config(dirs)?;
    let Some(object) = value.as_object() else {
        return Ok(RemoteAccessConfig {
            room_options: Value::Array(Vec::new()),
            ..RemoteAccessConfig::default()
        });
    };
    let mut out = RemoteAccessConfig {
        room_options: Value::Array(Vec::new()),
        ..RemoteAccessConfig::default()
    };
    let text = |key: &str| object.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    out.relay_url = text("relayUrl");
    out.secret = text("secret");
    out.enroll_id = text("enrollId");
    out.code_mode = text("codeMode");
    if let Some(options) = object.get("roomOptions") {
        out.room_options = options.clone();
    }
    let flag = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(false);
    out.models_sync_enabled = flag("modelsSyncEnabled");
    out.models_sync_key = text("modelsSyncKey");
    out.models_sync_last = text("modelsSyncLast");
    out.session_sync_enabled = flag("sessionSyncEnabled");
    out.session_sync_key = text("sessionSyncKey");
    out.session_sync_auto = flag("sessionSyncAuto");
    Ok(out)
}

/// 合并写入远程访问配置；保留 `remote.json` 中其它功能拥有的未知键。
pub fn save_remote_access(
    dirs: &AppDirs,
    config: &RemoteAccessConfig,
) -> Result<RemoteAccessConfig, String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&REMOTE_ACCESS_LOCK);
    let path = dirs.data_file("remote.json");
    let mut object = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|error| format!("解析远程配置失败：{error}"))?
            .as_object()
            .cloned()
            .unwrap_or_default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(error) => return Err(format!("读取远程配置失败：{error}")),
    };
    let mut normalized = config.clone();
    normalized.relay_url = normalized.relay_url.trim().to_string();
    normalized.secret = normalized.secret.trim().to_string();
    normalized.enroll_id = normalized.enroll_id.trim().to_string();
    normalized.code_mode = normalized.code_mode.trim().to_string();
    normalized.models_sync_key = normalized.models_sync_key.trim().to_string();
    normalized.models_sync_last = normalized.models_sync_last.trim().to_string();
    normalized.session_sync_key = normalized.session_sync_key.trim().to_string();
    if normalized.room_options.is_null() {
        normalized.room_options = Value::Array(Vec::new());
    }
    object.insert("relayUrl".into(), Value::String(normalized.relay_url.clone()));
    object.insert("secret".into(), Value::String(normalized.secret.clone()));
    object.insert("enrollId".into(), Value::String(normalized.enroll_id.clone()));
    object.insert("codeMode".into(), Value::String(normalized.code_mode.clone()));
    object.insert("roomOptions".into(), normalized.room_options.clone());
    object.insert(
        "modelsSyncEnabled".into(),
        Value::Bool(normalized.models_sync_enabled),
    );
    object.insert("modelsSyncKey".into(), Value::String(normalized.models_sync_key.clone()));
    object.insert("modelsSyncLast".into(), Value::String(normalized.models_sync_last.clone()));
    object.insert(
        "sessionSyncEnabled".into(),
        Value::Bool(normalized.session_sync_enabled),
    );
    object.insert("sessionSyncKey".into(), Value::String(normalized.session_sync_key.clone()));
    object.insert(
        "sessionSyncAuto".into(),
        Value::Bool(normalized.session_sync_auto),
    );
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建数据目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&Value::Object(object))
        .map_err(|error| format!("序列化远程配置失败：{error}"))?;
    crate::file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|error| format!("保存远程配置失败：{error}"))?;
    Ok(normalized)
}

fn prerequisites(config: &SessionSyncConfig) -> Result<(), String> {
    if !config.session_sync_enabled {
        return Err("会话同步未开启".into());
    }
    if config.session_sync_key.is_empty() {
        return Err("未设置会话同步密钥".into());
    }
    if config.relay_url.is_empty() || config.device_id.is_empty() {
        return Err("远程服务配置不完整".into());
    }
    Ok(())
}

fn new_device_id() -> String {
    let mut bytes = [0u8; 16];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    format!("ompdesktop-{}", hex_bytes(&bytes))
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_bytes(&Sha256::digest(bytes))
}

fn uuid_like() -> String {
    let mut bytes = [0u8; 16];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    hex_bytes(&bytes)
}

fn inside_sessions_dir(root: &Path, source: &Path) -> bool {
    matches!(source.strip_prefix(root), Ok(relative) if !relative.as_os_str().is_empty())
}

fn staging_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    let path = dirs.local_data_dir().join("session-sync");
    fs::create_dir_all(&path).map_err(|error| format!("创建会话同步暂存目录失败：{error}"))?;
    Ok(path)
}

fn capture_command(
    mut command: Command,
    timeout: Duration,
    action: &str,
) -> Result<Vec<u8>, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("启动 {action} 失败：{error}"))?;
    let stdout = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = stdout
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                let err = stderr
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                if !status.success() {
                    let out = omp_bin::decode_child_output(&out);
                    let err = omp_bin::decode_child_output(&err);
                    let detail = if err.trim().is_empty() {
                        out.trim()
                    } else {
                        err.trim()
                    };
                    return Err(if detail.is_empty() {
                        format!("{action} 退出码 {:?}", status.code())
                    } else {
                        format!("{action} 失败：{detail}")
                    });
                }
                return Ok(out);
            }
            Ok(None) => {}
            Err(error) => {
                omp_bin::kill_process_tree(&mut child);
                return Err(format!("等待 {action} 结束失败：{error}"));
            }
        }
        if Instant::now() >= deadline {
            omp_bin::kill_process_tree(&mut child);
            return Err(format!("{action} 超时"));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn run_omp(args: &[&str], cwd: Option<&str>, timeout: Duration) -> Result<Vec<u8>, String> {
    capture_command(omp_bin::spawn_omp(args, cwd), timeout, "omp 会话操作")
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let params =
        scrypt::Params::new(15, 8, 1, 32).map_err(|error| format!("同步密钥参数无效：{error}"))?;
    let mut key = [0u8; 32];
    scrypt::scrypt(passphrase.as_bytes(), salt, &params, &mut key)
        .map_err(|error| format!("派生同步密钥失败：{error}"))?;
    Ok(key)
}

fn encrypt_bytes(plain: &[u8], passphrase: &str) -> Result<String, String> {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};
    let mut salt = [0u8; 16];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut salt);
    let mut nonce = [0u8; 12];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce);
    let cipher = Aes256Gcm::new_from_slice(&derive_key(passphrase, &salt)?)
        .map_err(|_| "同步密钥导入失败".to_string())?;
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), plain)
        .map_err(|_| "加密会话包失败".to_string())?;
    let mut raw = Vec::with_capacity(28 + sealed.len());
    raw.extend_from_slice(&salt);
    raw.extend_from_slice(&nonce);
    raw.extend_from_slice(&sealed);
    Ok(base64::engine::general_purpose::STANDARD.encode(raw))
}

fn decrypt_bytes(payload: &str, passphrase: &str) -> Result<Vec<u8>, String> {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};
    let raw = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|_| "会话密文不是合法 base64".to_string())?;
    if raw.len() <= 28 {
        return Err("同步密钥不匹配或数据已损坏".into());
    }
    let cipher = Aes256Gcm::new_from_slice(&derive_key(passphrase, &raw[..16])?)
        .map_err(|_| "同步密钥导入失败".to_string())?;
    cipher
        .decrypt(Nonce::from_slice(&raw[16..28]), &raw[28..])
        .map_err(|_| "同步密钥不匹配或数据已损坏".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TarEntryKind {
    Regular,
    Directory,
}

/// Minimal tar reader: session packs contain regular files/directories only. All member
/// names and sizes are checked before anything reaches disk.
fn read_tar(bytes: &[u8]) -> Result<Vec<(String, TarEntryKind, &[u8])>, String> {
    let mut offset = 0usize;
    let mut entries = Vec::new();
    let mut names = HashSet::new();
    while offset + 512 <= bytes.len() {
        let header = &bytes[offset..offset + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let number = |start: usize, len: usize| -> Result<u64, String> {
            let field = &header[start..start + len];
            let value = field
                .iter()
                .skip_while(|byte| **byte == 0 || **byte == b' ')
                .take_while(|byte| **byte != 0 && **byte != b' ')
                .copied()
                .collect::<Vec<_>>();
            if value.is_empty() {
                return Ok(0);
            }
            let text =
                std::str::from_utf8(&value).map_err(|_| "包内文件名或长度编码无效".to_string())?;
            u64::from_str_radix(text.trim(), 8).map_err(|_| "包内长度编码无效".to_string())
        };
        let size = number(124, 12)? as usize;
        let kind = match header[156] {
            0 | b'0' => TarEntryKind::Regular,
            b'5' => TarEntryKind::Directory,
            _ => return Err("会话包含不支持的归档成员类型".into()),
        };
        let name = std::str::from_utf8(
            &header[..100]
                .split(|byte| *byte == 0)
                .next()
                .unwrap_or_default(),
        )
        .map_err(|_| "会话包含非 UTF-8 成员名".to_string())?
        .to_string();
        let prefix = std::str::from_utf8(
            &header[345..500]
                .split(|byte| *byte == 0)
                .next()
                .unwrap_or_default(),
        )
        .map_err(|_| "会话包含非 UTF-8 成员名".to_string())?;
        let name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if name.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.contains(':')
            || name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err("会话包含不安全的归档成员路径".into());
        }
        if !names.insert(name.clone()) {
            return Err("会话包包含重复成员".into());
        }
        let start = offset + 512;
        let end = start.checked_add(size).ok_or("会话包成员长度溢出")?;
        if end > bytes.len() {
            return Err("会话包被截断".into());
        }
        let data = match kind {
            TarEntryKind::Regular => &bytes[start..end],
            TarEntryKind::Directory => &bytes[..0],
        };
        entries.push((name, kind, data));
        offset = end + ((512 - size % 512) % 512);
    }
    if entries.is_empty() {
        return Err("会话包为空或不是 tar 归档".into());
    }
    Ok(entries)
}

fn validate_archive(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > SESSION_PACK_LIMIT {
        return Err("会话包超过 64 MiB 上限".into());
    }
    let entries = read_tar(bytes)?;
    let mut manifest = None;
    let mut journal = None;
    let mut artifact_count = 0usize;
    for (name, kind, data) in &entries {
        if name == "manifest.json" {
            if *kind != TarEntryKind::Regular {
                return Err("会话包 manifest.json 不是文件".into());
            }
            let value: Value = serde_json::from_slice(data)
                .map_err(|_| "会话包 manifest.json 不是合法 JSON".to_string())?;
            if value.get("version").and_then(Value::as_u64) != Some(1)
                || value
                    .get("id")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                || value.get("cwd").and_then(Value::as_str).is_none()
                || value.get("omp").and_then(Value::as_str).is_none()
            {
                return Err("会话包 manifest.json 格式或版本不受支持".into());
            }
            manifest = Some(value);
        } else if name == "session.jsonl" {
            if *kind != TarEntryKind::Regular {
                return Err("会话包 session.jsonl 不是文件".into());
            }
            journal = Some(*data);
        } else if let Some(relative) = name.strip_prefix("artifacts/") {
            if *kind != TarEntryKind::Regular {
                return Err("会话包含不安全的 artifacts 成员".into());
            }
            if relative.is_empty() {
                return Err("会话包含空的 artifacts 成员名".into());
            }
            artifact_count += 1;
        } else if let Some(hash) = name.strip_prefix("blobs/") {
            if *kind != TarEntryKind::Regular
                || hash.len() != 64
                || !hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err("会话包含不安全的 blobs 成员".into());
            }
            if sha256_hex(data) != hash {
                return Err("会话包内 blob 摘要不符".into());
            }
        } else {
            return Err("会话包含未知归档成员".into());
        }
    }
    let manifest = manifest.ok_or("会话包缺少 manifest.json")?;
    let journal = journal.ok_or("会话包缺少 session.jsonl")?;
    let id = manifest
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !valid_session_id(id) {
        return Err("会话包 id 不合法".into());
    }
    let text = std::str::from_utf8(journal).map_err(|_| "session.jsonl 不是 UTF-8".to_string())?;
    let header: Value = text
        .lines()
        .next()
        .and_then(|line| serde_json::from_str(line).ok())
        .ok_or("session.jsonl 缺少会话头")?;
    if header.get("type").and_then(Value::as_str) != Some("session")
        || header.get("id").and_then(Value::as_str) != Some(id)
    {
        return Err("session.jsonl 会话头与 manifest 不一致".into());
    }
    let _ = artifact_count;
    Ok(id.to_string())
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn session_id_of(file: &Path) -> String {
    file.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once('_').map(|(_, id)| id.to_string()))
        .filter(|id| valid_session_id(id))
        .unwrap_or_default()
}

fn project_dir_name(cwd: &str) -> String {
    let trimmed = cwd.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_string()
}

fn normalize_remote_url(raw: &str) -> String {
    let mut text = raw.trim().trim_end_matches('/').to_string();
    if let Some(stripped) = text.strip_suffix(".git") {
        text = stripped.to_string();
    }
    if let Some((user_host, path)) = text.split_once(':') {
        if !text.contains("://") && path.contains('/') {
            let host = user_host.rsplit('@').next().unwrap_or(user_host);
            return format!("{}/{}", host.trim(), path.trim_matches('/'));
        }
    }
    if let Some((_, rest)) = text.split_once("://") {
        let rest = rest.split_once('@').map(|(_, tail)| tail).unwrap_or(rest);
        return rest.trim_end_matches('/').to_string();
    }
    text
}

fn project_identity(cwd: &Path) -> (String, String) {
    let name = project_dir_name(&cwd.to_string_lossy());
    let mut command = Command::new("git");
    command
        .args(["config", "--get", "remote.origin.url"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command
            .creation_flags(0x0800_0000)
            .env("NoDefaultCurrentDirectoryInExePath", "1");
    }
    let remote = capture_command(command, GIT_TIMEOUT, "git 项目身份查询")
        .ok()
        .map(|bytes| normalize_remote_url(&omp_bin::decode_child_output(&bytes)))
        .filter(|remote| !remote.is_empty())
        .unwrap_or_else(|| format!("dir:{name}"));
    (remote, name)
}

fn read_session_metadata(file: &Path) -> (String, String) {
    let _ = fs::metadata(file);
    let file = match fs::File::open(file) {
        Ok(file) => file,
        Err(_) => return (String::new(), String::new()),
    };
    let mut bytes = Vec::new();
    let _ = file.take(64 * 1024).read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let mut title = String::new();
    let mut cwd = String::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("title") if title.is_empty() => {
                title = value
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
            Some("session") if cwd.is_empty() => {
                cwd = value
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
            _ => {}
        }
    }
    (title, cwd)
}

fn pack_session_file(
    dirs: &AppDirs,
    file: &Path,
    cwd: &Path,
) -> Result<(EncryptedPack, SessionPackMeta), String> {
    let source = fs::canonicalize(file).map_err(|error| format!("定位会话文件失败：{error}"))?;
    let root = dirs.omp_dir()?.join("sessions");
    let root = fs::canonicalize(&root).map_err(|error| format!("定位会话目录失败：{error}"))?;
    if !inside_sessions_dir(&root, &source)
        || source.extension().and_then(|ext| ext.to_str()) != Some("jsonl")
    {
        return Err("会话文件不在本机会话目录内".into());
    }
    let session_id = session_id_of(&source);
    if session_id.is_empty() {
        return Err("无法从会话文件名解析出会话 id".into());
    }
    let config = load_config(dirs)?;
    prerequisites(&config)?;
    if crate::session_files::leased_sessions(&[session_id.clone()])?.contains(&session_id) {
        return Err("会话正在运行或存在租约，拒绝打包".into());
    }
    let staging = staging_dir(dirs)?;
    let archive = staging.join(format!("{}.tar", uuid_like()));
    let source_text = source.to_string_lossy().to_string();
    let archive_text = archive.to_string_lossy().to_string();
    let parent = source
        .parent()
        .and_then(|path| path.to_str())
        .unwrap_or_default();
    let pack_result = run_omp(
        &["session", "pack", &source_text, &archive_text],
        Some(parent),
        PACK_TIMEOUT,
    );
    let bytes = match pack_result {
        Ok(_) => match fs::read(&archive) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = fs::remove_file(&archive);
                return Err(format!("读取会话包失败：{error}"));
            }
        },
        Err(error) => {
            let _ = fs::remove_file(&archive);
            return Err(error);
        }
    };
    let _ = fs::remove_file(&archive);
    if bytes.len() > SESSION_PACK_LIMIT {
        return Err("会话包超过 64 MiB 上限".into());
    }
    validate_archive(&bytes)?;
    let encrypted = EncryptedPack {
        payload: encrypt_bytes(&bytes, &config.session_sync_key)?,
        sha256: sha256_hex(&bytes),
        bytes: bytes.len(),
    };
    let (project_key, project_name) = project_identity(cwd);
    let (title, header_cwd) = read_session_metadata(&source);
    let meta = SessionPackMeta {
        session_id,
        project_key,
        project_name,
        cwd: if header_cwd.is_empty() {
            cwd.to_string_lossy().into_owned()
        } else {
            header_cwd
        },
        title,
        bytes: encrypted.bytes,
        sha256: encrypted.sha256.clone(),
        revision: 0,
        updated_at: 0,
        updated_by: String::new(),
    };
    Ok((encrypted, meta))
}

fn endpoint(url: &str) -> Result<(String, String, String, u16), String> {
    let (scheme, rest) = url.split_once("://").ok_or("远程服务地址无效")?;
    if scheme != "ws" && scheme != "wss" {
        return Err("远程服务地址必须是 ws 或 wss".into());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (host, tail) = inner.split_once(']').ok_or("远程服务地址无效")?;
        (host, tail.strip_prefix(':').map(str::to_string))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port.to_string())),
            None => (authority, None),
        }
    };
    if host.is_empty() {
        return Err("远程服务地址无效".into());
    }
    let port = match port {
        Some(raw) if !raw.is_empty() => raw.parse::<u16>().map_err(|_| "远程服务端口无效")?,
        _ => {
            if scheme == "wss" {
                443
            } else {
                80
            }
        }
    };
    let path = rest
        .get(authority.len()..)
        .filter(|path| !path.is_empty())
        .unwrap_or("/");
    Ok((
        scheme.to_string(),
        format!("{scheme}://{authority}{path}"),
        host.to_string(),
        port,
    ))
}

fn safe_url(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme == "ws" || scheme == "wss") && !rest.contains(['@', '?', '#'])
    })
}

fn relay_config_for_url(dirs: &AppDirs, config: &SessionSyncConfig) -> Result<String, String> {
    let (scheme, url, host, _port) = endpoint(&config.relay_url)?;
    if scheme == "ws" && !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Err("远程服务必须使用 wss（本机回环除外）".into());
    }
    if !safe_url(&url) {
        return Err("远程服务地址不安全".into());
    }
    let _ = dirs;
    Ok(url)
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig {
        max_message_size: Some(MAX_FRAME_BYTES),
        max_frame_size: Some(MAX_FRAME_BYTES),
        ..Default::default()
    }
}

fn websocket_url(url: &str) -> Result<String, String> {
    let (scheme, normalized, host, port) = endpoint(url)?;
    if url.contains(['@', '?', '#']) {
        return Err("远程 WebSocket 地址不安全".into());
    }
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    let rest = normalized
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    let path = rest.find('/').map(|index| &rest[index..]).unwrap_or("/");
    Ok(format!("{scheme}://{host}:{port}{path}"))
}

async fn connect_relay(
    url: &str,
) -> Result<WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>, String> {
    let (_, _, host, port) = endpoint(url)?;
    let request = websocket_url(url)?
        .into_client_request()
        .map_err(|_| "远程 WebSocket 地址无效".to_string())?;
    let _tcp = tokio::time::timeout(CONNECT_TIMEOUT, proxy::connect_tunnel(&host, port))
        .await
        .map_err(|_| "连接中转服务超时".to_string())?
        .map_err(|_| "连接中转服务失败".to_string())?;
    let _ = _tcp;
    let connector = if url.starts_with("wss://") {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .roots
            .extend(webpki_roots::TLS_SERVER_ROOTS.iter().map(|anchor| {
                rustls::pki_types::TrustAnchor {
                    subject: anchor.subject.clone(),
                    name_constraints: anchor.name_constraints.clone(),
                    subject_public_key_info: anchor.subject_public_key_info.clone(),
                }
            }));
        let rustls_config = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| "构建 TLS 配置失败".to_string())?
        .with_root_certificates(std::sync::Arc::new(roots))
        .with_no_client_auth();
        Connector::Rustls(std::sync::Arc::new(rustls_config))
    } else {
        Connector::Plain
    };
    let (socket, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async_tls_with_config(request, Some(ws_config()), false, Some(connector)),
    )
    .await
    .map_err(|_| "WebSocket 握手超时".to_string())?
    .map_err(|_| "WebSocket 握手失败".to_string())?;
    Ok(socket)
}

fn hello_frame(config: &SessionSyncConfig, key: Option<&str>, enroll: Option<&str>) -> String {
    serde_json::json!({
        "t": "hello",
        "device_id": config.device_id,
        "key": key,
        "enroll": enroll,
        "enroll_id": if config.enroll_id.is_empty() { Value::Null } else { Value::String(config.enroll_id.clone()) },
        "protocol": PROTOCOL_VERSION,
        "meta": format!("omp-gpui {}", env!("CARGO_PKG_VERSION")),
    }).to_string()
}

fn save_issued_key(dirs: &AppDirs, issued: &str) -> Result<(), String> {
    if issued.trim().is_empty() {
        return Ok(());
    }
    let _guard = lock(&REMOTE_ACCESS_LOCK);
    let path = dirs.data_file("remote.json");
    let mut value = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|_| "远程配置损坏，无法保存设备密钥".to_string())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(format!("读取远程配置失败：{error}")),
    };
    let object = value.as_object_mut().ok_or("远程配置不是 JSON 对象")?;
    object.insert("deviceKey".into(), Value::String(issued.to_string()));
    let bytes =
        serde_json::to_vec(&value).map_err(|error| format!("序列化远程配置失败：{error}"))?;
    atomic_write_credential(&path, &bytes).map_err(|error| format!("保存设备密钥失败：{error}"))
}

fn relay_error(frame: RelayFrame) -> Option<String> {
    match frame {
        RelayFrame::Error { message, .. } => Some(message),
        _ => None,
    }
}

async fn send_text(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    frame: String,
) -> Result<(), String> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err("发送帧超过协议上限".into());
    }
    socket
        .send(Message::Text(frame))
        .await
        .map_err(|_| "发送远程请求失败".to_string())
}

async fn read_relay_frame(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    deadline: Instant,
) -> Result<RelayFrame, String> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let message = tokio::time::timeout(remaining, socket.next())
            .await
            .map_err(|_| "等待中转服务响应超时".to_string())?
            .ok_or("中转服务关闭了连接".to_string())?
            .map_err(|_| "读取中转服务响应失败".to_string())?;
        match message {
            Message::Text(text) => {
                let frame = serde_json::from_str::<RelayFrame>(&text)
                    .map_err(|_| "中转服务响应格式无效".to_string())?;
                if let Some(error) = relay_error(frame.clone()) {
                    return Err(error);
                }
                return Ok(frame);
            }
            Message::Ping(data) => {
                let _ = socket.send(Message::Pong(data)).await;
            }
            Message::Close(_) => return Err("中转服务断开了连接".into()),
            _ => {}
        }
    }
}

async fn authenticate(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    dirs: &AppDirs,
    config: &SessionSyncConfig,
) -> Result<(), String> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let has_key = !config.device_key.is_empty();
    let frame = hello_frame(
        config,
        has_key.then_some(config.device_key.as_str()),
        (!has_key).then_some(config.device_secret.as_str()),
    );
    send_text(socket, frame).await?;
    let response = read_relay_frame(socket, deadline).await?;
    match response {
        RelayFrame::HelloOk {
            device_key: Some(issued),
            ..
        } => {
            save_issued_key(dirs, &issued)?;
            Ok(())
        }
        RelayFrame::HelloOk { .. } => Ok(()),
        _ => Err("中转服务鉴权响应无效".into()),
    }
}

fn block_on<T>(future: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "创建会话同步网络运行时失败".to_string())?;
    runtime.block_on(future)
}

/// List real relay state; never substitutes an empty panel for a failed connection.
pub fn list_sessions(dirs: &AppDirs) -> Result<Vec<SessionPackMeta>, String> {
    let config = load_config(dirs)?;
    prerequisites(&config)?;
    let url = relay_config_for_url(dirs, &config)?;
    block_on(async move {
        let mut socket = connect_relay(&url).await?;
        authenticate(&mut socket, dirs, &config).await?;
        send_text(
            &mut socket,
            serde_json::json!({"t":"session_list"}).to_string(),
        )
        .await?;
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        match read_relay_frame(&mut socket, deadline).await? {
            RelayFrame::SessionIndex { items } => Ok(items),
            _ => Err("中转服务会话列表响应无效".into()),
        }
    })
}

fn chunk_bounds(total: usize, index: usize, len: usize) -> Result<(usize, usize), String> {
    if total == 0 || index >= total {
        return Err("会话分片下标或总数无效".into());
    }
    let chars_per_chunk = SESSION_CHUNK_BYTES;
    let start = index
        .checked_mul(chars_per_chunk)
        .ok_or("会话分片偏移溢出")?;
    let end = start.saturating_add(chars_per_chunk).min(len);
    if start >= len && !(total == 1 && len == 0) {
        return Err("会话分片超出密文范围".into());
    }
    Ok((start, end))
}

fn split_payload(payload: &str) -> Result<Vec<&str>, String> {
    if payload.len() > MAX_CIPHER_CHARS {
        return Err("会话密文超过协议上限".into());
    }
    let total = payload.len().div_ceil(SESSION_CHUNK_BYTES).max(1);
    let mut chunks = Vec::with_capacity(total);
    for index in 0..total {
        let (start, end) = chunk_bounds(total, index, payload.len())?;
        chunks.push(payload.get(start..end).ok_or("会话密文不是完整字符边界")?);
    }
    Ok(chunks)
}

fn push_frame(
    meta: &SessionPackMeta,
    payload_bytes: usize,
    index: usize,
    total: usize,
    chunk: &str,
) -> String {
    serde_json::json!({
        "t": "session_push",
        "session_id": meta.session_id,
        "project_key": meta.project_key,
        "project_name": meta.project_name,
        "cwd": meta.cwd,
        "title": meta.title,
        "bytes": meta.bytes,
        "sha256": meta.sha256,
        "payload_bytes": payload_bytes,
        "index": index,
        "total": total,
        "chunk": chunk,
    })
    .to_string()
}

/// Pack, encrypt, upload in order, and return only after relay confirms the revision.
pub fn push_session(dirs: &AppDirs, file: &str, cwd: &str) -> Result<SessionPackMeta, String> {
    let target = PathBuf::from(cwd.trim());
    if !target.is_dir() {
        return Err(format!("目标项目目录不存在：{}", target.display()));
    }
    let file = PathBuf::from(file.trim());
    if !file.is_file() {
        return Err(format!("会话文件不存在：{}", file.display()));
    }
    let (packed, meta) = pack_session_file(dirs, &file, &target)?;
    let config = load_config(dirs)?;
    prerequisites(&config)?;
    let url = relay_config_for_url(dirs, &config)?;
    let device_id = config.device_id.clone();
    let chunks = split_payload(&packed.payload)?;
    let total = chunks.len();
    let payload_bytes = packed.payload.len();
    let pushed_meta = block_on(async move {
        let mut pushed_meta = meta.clone();
        let mut socket = connect_relay(&url).await?;
        authenticate(&mut socket, dirs, &config).await?;
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        for (index, chunk) in chunks.into_iter().enumerate() {
            send_text(
                &mut socket,
                push_frame(&pushed_meta, payload_bytes, index, total, chunk),
            )
            .await?;
        }
        match read_relay_frame(&mut socket, deadline).await? {
            RelayFrame::SessionPushed {
                session_id,
                revision,
                at,
                bytes,
            } => {
                if session_id != pushed_meta.session_id {
                    return Err("推送确认的会话 id 不匹配".into());
                }
                pushed_meta.revision = revision;
                pushed_meta.updated_at = at;
                pushed_meta.updated_by = device_id.clone();
                if bytes != pushed_meta.bytes {
                    return Err("推送确认的字节数不匹配".into());
                }
                Ok(pushed_meta)
            }
            _ => Err("中转服务推送确认无效".into()),
        }
    })?;
    Ok(pushed_meta)
}

struct ChunkAssembler {
    session_id: String,
    chunks: BTreeMap<usize, String>,
    total: Option<usize>,
    chars: usize,
}

impl ChunkAssembler {
    fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            chunks: BTreeMap::new(),
            total: None,
            chars: 0,
        }
    }

    fn insert(
        &mut self,
        session_id: &str,
        index: usize,
        total: usize,
        chunk: String,
    ) -> Result<(), String> {
        if session_id != self.session_id
            || total == 0
            || index >= total
            || chunk.len() > SESSION_CHUNK_BYTES
        {
            return Err("会话分片元数据无效".into());
        }
        if self.total.is_some_and(|known| known != total) {
            return Err("会话分片总数发生变化".into());
        }
        self.total = Some(total);
        if self.chunks.insert(index, chunk.clone()).is_none() {
            self.chars = self
                .chars
                .checked_add(chunk.len())
                .ok_or("会话分片总长溢出")?;
        }
        if self.chars > MAX_CIPHER_CHARS {
            return Err("会话密文超过协议上限".into());
        }
        Ok(())
    }

    fn finish(self) -> Result<String, String> {
        let total = self.total.ok_or("会话下载没有分片")?;
        if self.chunks.len() != total {
            return Err("会话分片不完整".into());
        }
        Ok(self.chunks.into_values().collect())
    }
}

fn validate_meta(meta: &SessionPackMeta) -> Result<(), String> {
    if !valid_session_id(&meta.session_id) {
        return Err("会话元数据 id 不合法".into());
    }
    if meta.bytes > SESSION_PACK_LIMIT {
        return Err("会话包超过 64 MiB 上限".into());
    }
    let digest = meta.sha256.trim();
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("会话元数据 sha256 不合法".into());
    }
    Ok(())
}

/// Fetch real ciphertext, verify, decrypt and let the engine replace or fork conflicts.
pub fn pull_session(
    dirs: &AppDirs,
    meta: SessionPackMeta,
    cwd: &str,
) -> Result<UnpackedSession, String> {
    validate_meta(&meta)?;
    let target = PathBuf::from(cwd.trim());
    if !target.is_dir() {
        return Err(format!("目标项目目录不存在：{}", target.display()));
    }
    let config = load_config(dirs)?;
    prerequisites(&config)?;
    let url = relay_config_for_url(dirs, &config)?;
    let downloaded = block_on(async move {
        let mut socket = connect_relay(&url).await?;
        authenticate(&mut socket, dirs, &config).await?;
        send_text(
            &mut socket,
            serde_json::json!({"t":"session_fetch","session_id":meta.session_id}).to_string(),
        )
        .await?;
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut assembled = ChunkAssembler::new(&meta.session_id);
        loop {
            let frame = read_relay_frame(&mut socket, deadline).await?;
            match frame {
                RelayFrame::SessionChunk {
                    session_id,
                    index,
                    total,
                    chunk,
                } => {
                    assembled.insert(&session_id, index, total, chunk)?;
                }
                RelayFrame::SessionDone {
                    session_id,
                    sha256,
                    bytes,
                } => {
                    if session_id != meta.session_id || sha256 != meta.sha256 || bytes != meta.bytes
                    {
                        return Err("下载完成元数据与请求不一致".into());
                    }
                    let payload = assembled.finish()?;
                    return Ok(DownloadedPack {
                        meta: meta.clone(),
                        payload,
                    });
                }
                _ => return Err("中转服务下载响应无效".into()),
            }
        }
    })?;
    unpack_downloaded(dirs, downloaded, &target)
}

fn unpack_downloaded(
    dirs: &AppDirs,
    downloaded: DownloadedPack,
    cwd: &Path,
) -> Result<UnpackedSession, String> {
    let config = load_config(dirs)?;
    prerequisites(&config)?;
    let meta = downloaded.meta;
    validate_meta(&meta)?;
    let plain = decrypt_bytes(&downloaded.payload, &config.session_sync_key)?;
    if plain.len() != meta.bytes || sha256_hex(&plain) != meta.sha256 {
        return Err("会话包长度或 sha256 校验失败".into());
    }
    let id = validate_archive(&plain)?;
    if id != meta.session_id {
        return Err("会话包 id 与元数据不一致".into());
    }
    let staging = staging_dir(dirs)?;
    let archive = staging.join(format!("{}.tar", uuid_like()));
    atomic_write_credential(&archive, &plain)
        .map_err(|error| format!("写入临时会话包失败：{error}"))?;
    let result = run_omp_capture_unpack(&archive, cwd);
    let _ = fs::remove_file(&archive);
    let (stdout, stderr) = result?;
    let session_file = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .next_back()
        .unwrap_or_default()
        .to_string();
    if session_file.is_empty() {
        return Err("omp session unpack 没有返回落地路径".into());
    }
    let landed_id = session_id_of(Path::new(&session_file));
    let mode = if landed_id == meta.session_id {
        if stderr.contains("replaced") {
            UnpackMode::Replaced
        } else {
            UnpackMode::Created
        }
    } else if !landed_id.is_empty() {
        UnpackMode::Forked
    } else {
        return Err("omp session unpack 返回了无效路径".into());
    };
    Ok(UnpackedSession { session_file, mode })
}

fn run_omp_capture_unpack(archive: &Path, cwd: &Path) -> Result<(String, String), String> {
    let mut command = omp_bin::spawn_omp(
        &[
            "session",
            "unpack",
            &archive.to_string_lossy(),
            "--cwd",
            &cwd.to_string_lossy(),
        ],
        cwd.to_str(),
    );
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("启动 omp session unpack 失败：{error}"))?;
    let stdout = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let deadline = Instant::now() + UNPACK_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = stdout
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                let err = stderr
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                let out = omp_bin::decode_child_output(&out);
                let err = omp_bin::decode_child_output(&err);
                if !status.success() {
                    return Err(if err.trim().is_empty() {
                        format!("omp session unpack 失败：{out}")
                    } else {
                        err
                    });
                }
                return Ok((out, err));
            }
            Ok(None) => {}
            Err(error) => {
                omp_bin::kill_process_tree(&mut child);
                return Err(format!("等待 unpack 结束失败：{error}"));
            }
        }
        if Instant::now() >= deadline {
            omp_bin::kill_process_tree(&mut child);
            return Err("omp session unpack 超时".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "sync-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().join("home")),
        );
        fs::create_dir_all(dirs.data_dir()).unwrap();
        assert!(crate::app_state::initialize(&dirs));
        (temp, dirs)
    }

    fn tar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (name, data) in members {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[100..108].copy_from_slice(b"0000644\0");
            header[108..116].copy_from_slice(b"0000000\0");
            header[116..124].copy_from_slice(b"0000000\0");
            header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
            header[136..148].copy_from_slice(b"00000000000\0");
            header[148..156].copy_from_slice(b"        ");
            header[156] = b'0';
            header[257..263].copy_from_slice(b"ustar\0");
            header[263..265].copy_from_slice(b"00");
            let checksum = header.iter().map(|byte| *byte as u32).sum::<u32>();
            header[148..156].copy_from_slice(format!("{:06o}\0 ", checksum).as_bytes());
            bytes.extend_from_slice(&header);
            bytes.extend_from_slice(data);
            bytes.resize(bytes.len() + ((512 - data.len() % 512) % 512), 0);
        }
        bytes.resize(bytes.len() + 1024, 0);
        bytes
    }

    fn archive(id: &str) -> Vec<u8> {
        let manifest =
            serde_json::json!({"version":1,"id":id,"cwd":"F:/old","omp":"test"}).to_string();
        let journal = format!("{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"cwd\":\"F:/old\"}}\n{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":\"hi\"}}}}\n");
        tar(&[
            ("manifest.json", manifest.as_bytes()),
            ("session.jsonl", journal.as_bytes()),
        ])
    }

    #[test]
    fn remote_access_roundtrip_preserves_unknown_fields() {
        let (_temp, dirs) = fixture();
        let config = load_remote_access(&dirs).unwrap();
        assert!(config.relay_url.is_empty());
        assert_eq!(config.room_options, Value::Array(Vec::new()));
        let mut next = config;
        next.relay_url = "wss://relay.example/ws".into();
        next.secret = "secret".into();
        next.room_options = serde_json::json!([{"id":"room-1"}]);
        next.session_sync_enabled = true;
        next.session_sync_key = "key".into();
        let saved = save_remote_access(&dirs, &next).unwrap();
        assert_eq!(saved.relay_url, "wss://relay.example/ws");
        let path = dirs.data_file("remote.json");
        let mut object: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        object["unknown"] = serde_json::json!({"keep": true});
        fs::write(&path, serde_json::to_string(&object).unwrap()).unwrap();
        let loaded = load_remote_access(&dirs).unwrap();
        assert_eq!(loaded, saved);
        save_remote_access(&dirs, &loaded).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"unknown\""));
    }

    #[test]
    fn status_never_exposes_credentials_and_missing_is_off() {
        let (_temp, dirs) = fixture();
        let missing = status(&dirs).unwrap();
        assert!(
            !missing.enabled
                && !missing.configured
                && !missing.key_set
                && missing.relay_host.is_empty()
        );
        fs::write(dirs.data_file("remote.json"), r#"{"relayUrl":"wss://relay.example/ws","deviceKey":"secret-device","sessionSyncKey":"secret-sync","sessionSyncEnabled":true,"unknown":{"keep":true}}"#).unwrap();
        let status = status(&dirs).unwrap();
        assert!(status.configured && status.key_set && status.enabled);
        assert_eq!(status.relay_host, "relay.example");
        let text = serde_json::to_string(&status).unwrap();
        assert!(!text.contains("secret-device") && !text.contains("secret-sync"));
        let config = load_config(&dirs).unwrap();
        assert_eq!(config.device_key, "secret-device");
    }

    #[test]
    fn relay_url_normalization_matches_tauri() {
        assert_eq!(
            normalize_remote_url("git@github.com:x/y.git"),
            "github.com/x/y"
        );
        assert_eq!(
            normalize_remote_url("https://github.com/x/y.git/"),
            "github.com/x/y"
        );
        assert_eq!(
            normalize_remote_url("ssh://git@github.com/x/y.git"),
            "github.com/x/y"
        );
        assert_eq!(project_dir_name("F:/demo/"), "demo");
        assert_eq!(project_dir_name(r"C:\demo"), "demo");
        assert_eq!(host_of("wss://relay.example/ws"), "relay.example");
        assert_eq!(host_of("ws://127.0.0.1:8787/ws"), "127.0.0.1");
        assert_eq!(host_of("wss://[::1]:8787/ws"), "::1");
        assert_eq!(
            endpoint("wss://relay.example/ws").unwrap(),
            (
                "wss".into(),
                "wss://relay.example/ws".into(),
                "relay.example".into(),
                443
            )
        );
        assert_eq!(
            endpoint("ws://127.0.0.1:8787/ws").unwrap(),
            (
                "ws".into(),
                "ws://127.0.0.1:8787/ws".into(),
                "127.0.0.1".into(),
                8787
            )
        );
        assert_eq!(
            websocket_url("wss://relay.example/ws").unwrap(),
            "wss://relay.example:443/ws"
        );
        assert_eq!(
            websocket_url("ws://127.0.0.1:8787/ws").unwrap(),
            "ws://127.0.0.1:8787/ws"
        );
        assert!(websocket_url("wss://user:pass@relay.example/ws").is_err());
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn crypto_roundtrip_rejects_wrong_key_and_corruption() {
        let sealed = encrypt_bytes(b"private session", "passphrase").unwrap();
        assert_ne!(
            sealed,
            encrypt_bytes(b"private session", "passphrase").unwrap()
        );
        assert_eq!(
            decrypt_bytes(&sealed, "passphrase").unwrap(),
            b"private session"
        );
        assert!(decrypt_bytes(&sealed, "wrong").is_err());
        let mut raw = base64::engine::general_purpose::STANDARD
            .decode(&sealed)
            .unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        let changed = base64::engine::general_purpose::STANDARD.encode(raw);
        assert!(decrypt_bytes(&changed, "passphrase").is_err());
        assert!(decrypt_bytes("not base64", "passphrase").is_err());
    }

    #[test]
    fn archive_validation_rejects_bad_shape_paths_and_blobs() {
        let valid = archive("01a11111-1111-7000-8000-111111111111");
        assert_eq!(
            validate_archive(&valid).unwrap(),
            "01a11111-1111-7000-8000-111111111111"
        );
        assert!(validate_archive(b"").is_err());
        assert!(validate_archive(&tar(&[("manifest.json", b"{}")])).is_err());
        assert!(validate_archive(&tar(&[("../evil", b"x")])).is_err());
        let blob = b"abc";
        let bad_blob = tar(&[
            (
                "manifest.json",
                br#"{"version":1,"id":"s","cwd":"x","omp":"x"}"#,
            ),
            (
                "session.jsonl",
                br#"{"type":"session","id":"s"}"#.as_slice(),
            ),
            (
                "blobs/0000000000000000000000000000000000000000000000000000000000000000",
                blob,
            ),
        ]);
        assert!(validate_archive(&bad_blob).is_err());
        let mismatch = archive("id");
        let mut changed = mismatch.clone();
        let pos = changed
            .windows(b"\"id\"".len())
            .position(|window| window == b"\"id\"")
            .unwrap();
        changed[pos + 4] = b'x';
        assert!(validate_archive(&changed).is_err());
    }

    #[test]
    fn chunk_reassembly_orders_and_rejects_bad_input() {
        let mut assembly = ChunkAssembler::new("s");
        assembly.insert("s", 1, 2, "world".into()).unwrap();
        assembly.insert("s", 0, 2, "hello ".into()).unwrap();
        assert_eq!(assembly.finish().unwrap(), "hello world");
        let mut bad = ChunkAssembler::new("s");
        assert!(bad.insert("other", 0, 1, "x".into()).is_err());
        assert!(bad.insert("s", 1, 1, "x".into()).is_err());
        let mut incomplete = ChunkAssembler::new("s");
        incomplete.insert("s", 0, 2, "x".into()).unwrap();
        assert!(incomplete.finish().is_err());
        let payload = "a".repeat(SESSION_CHUNK_BYTES + 3);
        let pieces = split_payload(&payload).unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces.concat().len(), SESSION_CHUNK_BYTES + 3);
    }

    #[test]
    fn pull_rejects_missing_directory_and_disabled_config_without_network() {
        let (_temp, dirs) = fixture();
        let meta = SessionPackMeta {
            session_id: "s".into(),
            project_key: "p".into(),
            project_name: "p".into(),
            cwd: String::new(),
            title: String::new(),
            bytes: 0,
            sha256: "0".repeat(64),
            revision: 0,
            updated_at: 0,
            updated_by: String::new(),
        };
        assert!(pull_session(&dirs, meta, "C:/definitely/missing-project")
            .unwrap_err()
            .contains("不存在"));
        assert!(push_session(
            &dirs,
            "C:/definitely/missing.jsonl",
            "C:/definitely/missing-project"
        )
        .unwrap_err()
        .contains("不存在"));
    }
}

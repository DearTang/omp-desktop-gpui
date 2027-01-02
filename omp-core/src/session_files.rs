//! Local session file operations shared by desktop hosts.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::catalog::SessionMeta;
use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::omp_bin;

const LEASE_TIMEOUT: Duration = Duration::from_secs(30);
const HEAD_BYTES: u64 = 64 * 1024;
static STORE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn store_lock() -> MutexGuard<'static, ()> {
    STORE_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

fn agent_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    dirs.omp_dir()
}

fn canonical_root(dirs: &AppDirs) -> Result<PathBuf, String> {
    let root = agent_dir(dirs)?.join("sessions");
    let canonical = fs::canonicalize(&root)
        .map_err(|error| format!("定位会话目录失败 {}：{error}", root.display()))?;
    if !canonical.is_dir() {
        return Err("会话目录不是目录".into());
    }
    Ok(canonical)
}

/// Canonicalize a possibly missing file without allowing a missing path to bypass the boundary.
fn checked_file(root: &Path, file: &Path) -> Result<PathBuf, String> {
    if file.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
        return Err("只能处理 .jsonl 会话文件".into());
    }
    let Some(name) = file.file_name() else {
        return Err("会话路径缺少文件名".into());
    };
    let Some(parent) = file.parent() else {
        return Err("会话路径缺少父目录".into());
    };
    let parent = fs::canonicalize(parent)
        .map_err(|error| format!("定位会话目录失败 {}：{error}", parent.display()))?;
    let candidate = parent.join(name);
    if !candidate.starts_with(root) {
        return Err("会话文件不在会话目录内".into());
    }
    match fs::canonicalize(&candidate) {
        Ok(path) if path.starts_with(root) && path.is_file() => Ok(path),
        Ok(_) => Err("会话文件不在会话目录内或不是普通文件".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(candidate),
        Err(error) => Err(format!("定位会话文件失败 {}：{error}", candidate.display())),
    }
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| format!("解析 JSON 失败 {}：{error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取 JSON 失败 {}：{error}", path.display())),
    }
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let parent = path.parent().ok_or("JSON 路径缺少父目录")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建 JSON 目录失败 {}：{error}", parent.display()))?;
    let text = serde_json::to_vec(value)
        .map_err(|error| format!("序列化 JSON 失败 {}：{error}", path.display()))?;
    atomic_write(path, &text)
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replacen("//?/", "", 1)
}

fn same_file(left: &str, right: &str) -> bool {
    let left = normalize(Path::new(left));
    let right = normalize(Path::new(right));
    #[cfg(windows)]
    {
        left.eq_ignore_ascii_case(&right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn index_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(agent_dir(dirs)?.join(".ompdesktop/sessions-index.json"))
}

fn lean_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(agent_dir(dirs)?.join(".ompdesktop/session-lean.json"))
}

fn lean_ids_from(value: &Value) -> Result<Vec<String>, String> {
    let Some(ids) = value.get("ids") else {
        return Ok(Vec::new());
    };
    ids.as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect()
        })
        .ok_or_else(|| "精简会话标记的 ids 不是数组".into())
}

fn indexed_id(index: &Option<Value>, file: &Path) -> Option<String> {
    let wanted = normalize(file);
    index
        .as_ref()?
        .get("sessions")?
        .as_array()?
        .iter()
        .find_map(|entry| {
            let path = entry.get("file")?.as_str()?;
            same_file(path, &wanted)
                .then(|| entry.get("id")?.as_str().map(str::to_string))
                .flatten()
        })
}

/// UUIDv7 layout: 48-bit Unix milliseconds and random 74 bits.
fn new_session_id() -> String {
    use rand::Rng as _;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes[..6].copy_from_slice(&millis.to_be_bytes()[2..]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn header_id(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(HEAD_BYTES as usize)];
    let text = String::from_utf8_lossy(head);
    text.lines().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        (value.get("type")?.as_str()? == "session")
            .then(|| value.get("id")?.as_str().map(str::to_string))
            .flatten()
    })
}

/// Copy a session into the same directory as an independent UUIDv7 session.
/// The source, its title slot and its complete history are left untouched.
pub fn copy_session(dirs: &AppDirs, source_file: &Path) -> Result<SessionMeta, String> {
    let _guard = store_lock();
    let root = canonical_root(dirs)?;
    crate::app_state::ensure_writable(dirs)?;
    let source = checked_file(&root, source_file)?;
    let bytes = fs::read(&source)
        .map_err(|error| format!("读取会话文件失败 {}：{error}", source.display()))?;
    let end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map(|index| index + 1)
        .ok_or("会话文件没有完整行")?;
    let text =
        std::str::from_utf8(&bytes[..end]).map_err(|_| "会话文件不是 UTF-8 文本".to_string())?;
    let mut offset = 0usize;
    let mut header = None;
    let mut title = String::new();
    let mut model = String::new();
    let mut source_id = None;
    for line in text.split_inclusive('\n') {
        if let Ok(value) = serde_json::from_str::<Value>(line.trim_end_matches(['\r', '\n'])) {
            match value.get("type").and_then(|kind| kind.as_str()) {
                Some("title") if title.is_empty() => {
                    title = value
                        .get("title")
                        .and_then(|title| title.as_str())
                        .unwrap_or_default()
                        .to_string();
                }
                Some("session") if header.is_none() => {
                    source_id = value
                        .get("id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string);
                    header = Some((offset, value));
                }
                Some("model_change") => {
                    if let Some(value) = value.get("model").and_then(|model| model.as_str()) {
                        model = value.to_string();
                    }
                }
                _ => {}
            }
        }
        offset += line.len();
    }
    let (header_offset, mut header) = header.ok_or("会话文件缺少会话头")?;
    if !header.is_object() {
        return Err("会话头不是 JSON 对象".into());
    }
    let id = new_session_id();
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let object = header.as_object_mut().ok_or("会话头不是 JSON 对象")?;
    object.insert("id".into(), json!(id));
    object.insert("timestamp".into(), json!(timestamp));
    for key in [
        "parentId",
        "parentSession",
        "previousSessionFiles",
        "providerPromptCacheKey",
        "taskPromptCacheKey",
        "cacheKey",
    ] {
        object.remove(key);
    }
    if title.is_empty() {
        title = object
            .get("title")
            .and_then(|title| title.as_str())
            .unwrap_or_default()
            .to_string();
    }
    let cwd = object
        .get("cwd")
        .and_then(|cwd| cwd.as_str())
        .unwrap_or_default()
        .to_string();
    let header_line =
        serde_json::to_string(&header).map_err(|error| format!("会话头序列化失败：{error}"))?;
    let header_end = text[header_offset..]
        .find('\n')
        .map(|index| header_offset + index + 1)
        .ok_or("会话头不完整")?;
    let mut body = Vec::with_capacity(end - header_end + header_offset + header_line.len() + 1);
    body.extend_from_slice(&bytes[..header_offset]);
    body.extend_from_slice(header_line.as_bytes());
    body.push(b'\n');
    body.extend_from_slice(&bytes[header_end..end]);

    let dir = source.parent().ok_or("会话文件缺少上级目录")?;
    let target = dir.join(format!(
        "{}_{}.jsonl",
        timestamp.replace([':', '.'], "-"),
        id
    ));
    if target.exists() {
        return Err("目标会话文件已存在".into());
    }
    atomic_write(&target, &body).map_err(|error| format!("写入会话副本失败：{error}"))?;

    let from_artifacts = source.with_extension("");
    let to_artifacts = target.with_extension("");
    let result = (|| -> Result<bool, String> {
        if from_artifacts.is_dir() {
            let canonical_artifacts = fs::canonicalize(&from_artifacts)
                .map_err(|error| format!("定位会话产物目录失败：{error}"))?;
            if !canonical_artifacts.starts_with(&root) {
                return Err("会话产物目录不在会话目录内".into());
            }
            copy_artifacts(&canonical_artifacts, &to_artifacts)?;
        }
        copy_lean(dirs, source_id.as_deref().unwrap_or_default(), &id)
    })();
    let lean = match result {
        Ok(lean) => lean,
        Err(error) => {
            let _ = fs::remove_file(&target);
            let _ = fs::remove_dir_all(&to_artifacts);
            return Err(error);
        }
    };
    let metadata = fs::metadata(&target).map_err(|error| format!("读取副本元信息失败：{error}"))?;
    Ok(SessionMeta {
        id,
        title,
        cwd,
        file: target.to_string_lossy().into_owned(),
        timestamp,
        modified: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs_f64())
            .unwrap_or(0.0),
        size: metadata.len(),
        model,
        owned: false,
        lean,
    })
}

fn copy_artifacts(from: &Path, to: &Path) -> Result<(), String> {
    let nonce = new_session_id();
    let staging = to.with_file_name(format!(
        ".{}.{}.tmp",
        to.file_name().unwrap_or_default().to_string_lossy(),
        nonce
    ));
    fs::create_dir_all(&staging).map_err(|error| format!("创建产物暂存目录失败：{error}"))?;
    if let Err(error) = copy_dir_all(from, &staging) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("复制会话产物失败：{error}"));
    }
    if let Err(error) = fs::rename(&staging, to) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("发布会话产物失败：{error}"));
    }
    Ok(())
}

fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
            copy_dir_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Read the Tauri-compatible `{version, ids}` lean store.
pub fn lean_ids(dirs: &AppDirs) -> Result<HashSet<String>, String> {
    Ok(read_json(&lean_path(dirs)?)?
        .map(|value| lean_ids_from(&value))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .collect())
}

/// Set lean marks without replacing unknown fields in the shared store.
pub fn set_lean(dirs: &AppDirs, ids: &[String], lean: bool) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let _guard = store_lock();
    crate::app_state::ensure_writable(dirs)?;
    let path = lean_path(dirs)?;
    let mut value = read_json(&path)?.unwrap_or_else(|| json!({"version": 1, "ids": []}));
    if !value.is_object() {
        return Err("精简会话标记不是 JSON 对象".into());
    }
    let mut current = lean_ids_from(&value)?;
    if lean {
        for id in ids.iter().filter(|id| !id.is_empty()) {
            if !current.contains(id) {
                current.push(id.clone());
            }
        }
    } else {
        current.retain(|id| !ids.contains(id));
    }
    value["ids"] = json!(current);
    if value.get("version").is_none() {
        value["version"] = json!(1);
    }
    write_json(&path, &value)
}

fn copy_lean(dirs: &AppDirs, source_id: &str, target_id: &str) -> Result<bool, String> {
    if source_id.is_empty() {
        return Ok(false);
    }
    let path = lean_path(dirs)?;
    let Some(mut value) = read_json(&path)? else {
        return Ok(false);
    };
    if !value.is_object() {
        return Err("精简会话标记不是 JSON 对象".into());
    }
    let mut ids = lean_ids_from(&value)?;
    if !ids.iter().any(|id| id == source_id) {
        return Ok(false);
    }
    if !ids.iter().any(|id| id == target_id) {
        ids.push(target_id.to_string());
        value["ids"] = json!(ids);
        write_json(&path, &value)?;
    }
    Ok(true)
}

/// Probe engine leases. An unavailable engine or malformed response is an error, never "idle".
pub fn leased_sessions(ids: &[String]) -> Result<HashSet<String>, String> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let mut args: Vec<&str> = vec!["session", "lease", "--json", "--"];
    args.extend(ids.iter().map(String::as_str));
    let text = run_lease_query(&args)?;
    parse_lease_output(&text)
}

fn parse_lease_output(text: &str) -> Result<HashSet<String>, String> {
    let value: Value = serde_json::from_str(text.trim())
        .map_err(|error| format!("解析 omp session lease 输出失败：{error}"))?;
    value
        .get("held")
        .and_then(Value::as_array)
        .map(|held| {
            held.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .ok_or_else(|| "omp session lease 输出缺少 held 数组".into())
}

fn run_lease_query(args: &[&str]) -> Result<String, String> {
    let mut command: Command = omp_bin::spawn_omp(args, None);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法探测 omp 会话租约（启动失败）：{error}"))?;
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
    let deadline = Instant::now() + LEASE_TIMEOUT;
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
                    let detail = if err.trim().is_empty() {
                        out.trim()
                    } else {
                        err.trim()
                    };
                    return Err(if detail.is_empty() {
                        format!("omp session lease 退出码 {:?}", status.code())
                    } else {
                        format!("无法探测 omp 会话租约：{detail}")
                    });
                }
                return Ok(out);
            }
            Ok(None) => {}
            Err(error) => {
                omp_bin::kill_process_tree(&mut child);
                return Err(format!("无法探测 omp 会话租约：{error}"));
            }
        }
        if Instant::now() >= deadline {
            omp_bin::kill_process_tree(&mut child);
            return Err("omp session lease 超时（30 秒），无法确认会话未运行".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn remove_index_entries(index: &mut Option<Value>, removed: &[String]) -> Result<(), String> {
    let Some(value) = index.as_mut() else {
        return Ok(());
    };
    if !value.is_object() {
        return Err("会话索引不是 JSON 对象".into());
    }
    let Some(sessions) = value.get_mut("sessions") else {
        return Ok(());
    };
    let sessions = sessions
        .as_array_mut()
        .ok_or("会话索引的 sessions 不是数组")?;
    sessions.retain(|entry| {
        entry
            .get("file")
            .and_then(Value::as_str)
            .map(|file| !removed.iter().any(|removed| same_file(file, removed)))
            .unwrap_or(true)
    });
    Ok(())
}

fn remove_lean_ids(lean: &mut Option<Value>, ids: &[String]) -> Result<(), String> {
    let Some(value) = lean.as_mut() else {
        return Ok(());
    };
    if !value.is_object() {
        return Err("精简会话标记不是 JSON 对象".into());
    }
    if value.get("ids").is_none() {
        return Ok(());
    }
    let mut kept = lean_ids_from(value)?;
    kept.retain(|id| !ids.iter().any(|removed| removed == id));
    value["ids"] = json!(kept);
    Ok(())
}

/// Delete sessions after checking both UI/actor busy ids and engine leases.
/// Missing files count as done; invalid paths, busy sessions and any IO failure return an error.
pub fn delete_sessions(
    dirs: &AppDirs,
    files: &[String],
    busy_ids: &HashSet<String>,
) -> Result<usize, String> {
    if files.is_empty() {
        return Ok(0);
    }
    let _guard = store_lock();
    let root = canonical_root(dirs)?;
    crate::app_state::ensure_writable(dirs)?;
    let candidates: Vec<PathBuf> = files
        .iter()
        .map(|file| checked_file(&root, Path::new(file)))
        .collect::<Result<_, _>>()?;
    let index_path = index_path(dirs)?;
    let lean_path = lean_path(dirs)?;
    let mut index = read_json(&index_path)?;
    let mut lean = read_json(&lean_path)?;
    if let Some(value) = index.as_ref() {
        if !value.is_object() {
            return Err("会话索引不是 JSON 对象".into());
        }
        if value
            .get("sessions")
            .is_some_and(|sessions| !sessions.is_array())
        {
            return Err("会话索引的 sessions 不是数组".into());
        }
    }
    if let Some(value) = lean.as_ref() {
        if !value.is_object() {
            return Err("精简会话标记不是 JSON 对象".into());
        }
        lean_ids_from(value)?;
    }
    let mut ids = Vec::new();
    let mut path_ids = Vec::new();
    for path in &candidates {
        let id = indexed_id(&index, path).or_else(|| {
            if path.exists() {
                fs::read(path).ok().and_then(|bytes| header_id(&bytes))
            } else {
                None
            }
        });
        let id = id.filter(|id| !id.is_empty());
        if let Some(id) = &id {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        path_ids.push(id);
    }
    let held = leased_sessions(&ids)?;
    let busy: Vec<&String> = ids.iter().filter(|id| busy_ids.contains(*id)).collect();
    if !busy.is_empty() {
        return Err(format!("会话正在运行，拒绝删除（busy={busy:?}）"));
    }
    let held: Vec<&String> = ids.iter().filter(|id| held.contains(*id)).collect();
    if !held.is_empty() {
        return Err(format!("会话正在运行，拒绝删除（leased={held:?}）"));
    }

    let mut deleted = 0usize;
    let mut removed_files = Vec::new();
    let mut removed_ids = Vec::new();
    let mut errors = Vec::new();
    for (path, requested_id) in candidates.iter().zip(path_ids.iter()) {
        match fs::remove_file(path) {
            Ok(()) => deleted += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => deleted += 1,
            Err(error) => {
                errors.push(format!("删除会话失败 {}：{error}", path.display()));
                continue;
            }
        }
        removed_files.push(normalize(path));
        if let Some(id) = requested_id {
            if !removed_ids.contains(id) {
                removed_ids.push(id.clone());
            }
        }
    }
    remove_index_entries(&mut index, &removed_files)?;
    if let Some(value) = index {
        if !removed_files.is_empty() {
            write_json(&index_path, &value)?;
        }
    }
    remove_lean_ids(&mut lean, &removed_ids)?;
    if let Some(value) = lean {
        if !removed_ids.is_empty() {
            write_json(&lean_path, &value)?;
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("；"));
    }
    Ok(deleted)
}

/// 构造 `omp session import-claude <jsonl> [--cwd <dir>]` 参数。
pub fn import_claude_args(jsonl_path: &str, cwd: Option<&str>) -> Result<Vec<String>, String> {
    let path = jsonl_path.trim();
    if path.is_empty() {
        return Err("会话文件路径不能为空".into());
    }
    let mut args = vec![
        "session".to_string(),
        "import-claude".to_string(),
        path.to_string(),
    ];
    if let Some(cwd) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        args.push("--cwd".to_string());
        args.push(cwd.to_string());
    }
    Ok(args)
}

/// 导入 Claude Code 会话 JSONL（`omp session import-claude`）；返回 CLI 输出（含导入后的会话路径）。
pub fn import_claude_session_sync(
    jsonl_path: &str,
    cwd: Option<&str>,
) -> Result<crate::omp_env::OmpCliResult, String> {
    let args = import_claude_args(jsonl_path, cwd)?;
    crate::omp_env::omp_cli_run_sync(&args, Duration::from_secs(60), None, "导入 Claude 会话")
}

/// 从 `omp share` 输出中提取第一个 http/https 链接（去掉引号、括号与中文标点）。
pub fn extract_share_link(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        let trimmed = token.trim_matches(|ch| {
            matches!(
                ch,
                '"' | '\'' | '(' | ')' | '[' | ']' | ',' | '。' | '，' | '：' | ':'
            )
        });
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            return Some(trimmed.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, AppDirs, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let root = home.join(".omp/agent/sessions");
        fs::create_dir_all(&root).unwrap();
        let dirs = AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        (temp, dirs, root)
    }

    fn source(root: &Path, suffix: &str) -> PathBuf {
        let path = root.join(format!("2026-01-01T00-00-00-000Z_{suffix}.jsonl"));
        fs::write(&path, format!("{{\"type\":\"title\",\"v\":1,\"title\":\"原会话\",\"source\":\"user\",\"updatedAt\":\"2026-01-01T00:00:00.000Z\",\"pad\":\"{}\"}}\n{{\"type\":\"session\",\"version\":3,\"id\":\"{suffix}\",\"timestamp\":\"2026-01-01T00:00:00.000Z\",\"cwd\":\"F:/demo\",\"parentSession\":\"parent\",\"providerPromptCacheKey\":\"cache\",\"taskPromptCacheKey\":\"task\",\"cacheKey\":\"old\",\"unknown\":{{\"keep\":true}}}}\n{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n", " ".repeat(20))).unwrap();
        path
    }

    #[test]
    fn copy_is_independent_complete_and_inherits_lean() {
        let (_temp, dirs, root) = fixture();
        let original = source(&root, "01a11111-1111-7000-8000-111111111111");
        let artifacts = original.with_extension("");
        fs::create_dir_all(artifacts.join("out")).unwrap();
        fs::write(artifacts.join("out/a.txt"), "payload").unwrap();
        let before = fs::read(&original).unwrap();
        let metadata = dirs.omp_dir().unwrap().join(".ompdesktop");
        fs::create_dir_all(&metadata).unwrap();
        let lean_path = metadata.join("session-lean.json");
        fs::write(&lean_path, r#"{"version":1,"ids":["01a11111-1111-7000-8000-111111111111"],"future":{"keep":true}}"#).unwrap();

        let meta = copy_session(&dirs, &original).unwrap();
        let copy = PathBuf::from(&meta.file);
        assert_ne!(meta.id, "01a11111-1111-7000-8000-111111111111");
        assert_eq!(&meta.id[14..15], "7");
        assert!(meta.lean);
        assert_eq!(meta.title, "原会话");
        assert_eq!(fs::read(&original).unwrap(), before);
        assert_eq!(
            fs::read_to_string(copy.with_extension("").join("out/a.txt")).unwrap(),
            "payload"
        );
        let text = fs::read_to_string(&copy).unwrap();
        assert!(text.ends_with('\n'));
        let header: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
        assert_eq!(header["id"], meta.id);
        assert_eq!(header["unknown"]["keep"], true);
        for key in [
            "parentId",
            "parentSession",
            "providerPromptCacheKey",
            "taskPromptCacheKey",
            "cacheKey",
        ] {
            assert!(header.get(key).is_none());
        }
        let lean: Value = serde_json::from_str(&fs::read_to_string(&lean_path).unwrap()).unwrap();
        assert!(lean["ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == &meta.id));
        assert_eq!(lean["future"]["keep"], true);
    }

    #[test]
    fn copy_drops_torn_tail_and_rejects_outside() {
        let (_temp, dirs, root) = fixture();
        let original = source(&root, "01a22222-2222-7000-8000-222222222222");
        let mut file = File::options().append(true).open(&original).unwrap();
        use std::io::Write as _;
        file.write_all(b"{\"type\":\"message\",\"message\":{\"role\":\"use")
            .unwrap();
        let meta = copy_session(&dirs, &original).unwrap();
        let copied = fs::read_to_string(&meta.file).unwrap();
        assert_eq!(copied.lines().count(), 3);
        assert!(copied.ends_with('\n'));
        let outside = root.parent().unwrap().join("outside.jsonl");
        fs::write(&outside, "{}\n").unwrap();
        assert!(copy_session(&dirs, &outside).is_err());
    }

    #[test]
    fn delete_cleans_index_and_lean_without_losing_unknown_fields() {
        let (_temp, dirs, root) = fixture();
        let original = source(&root, "01a33333-3333-7000-8000-333333333333");
        let metadata = dirs.omp_dir().unwrap().join(".ompdesktop");
        fs::create_dir_all(&metadata).unwrap();
        fs::write(metadata.join("sessions-index.json"), format!(r#"{{"version":7,"future":{{"keep":true}},"sessions":[{{"id":"01a33333-3333-7000-8000-333333333333","file":{}}}]}}"#, json!(normalize(&original)))).unwrap();
        fs::write(
            metadata.join("session-lean.json"),
            r#"{"version":1,"future":9,"ids":["01a33333-3333-7000-8000-333333333333","other"]}"#,
        )
        .unwrap();
        let missing = root.join("missing.jsonl");
        assert_eq!(
            delete_sessions(
                &dirs,
                &[
                    original.to_string_lossy().into_owned(),
                    missing.to_string_lossy().into_owned()
                ],
                &HashSet::new()
            )
            .unwrap(),
            2
        );
        let index: Value = serde_json::from_str(
            &fs::read_to_string(metadata.join("sessions-index.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(index["sessions"], json!([]));
        assert_eq!(index["future"]["keep"], true);
        let lean: Value =
            serde_json::from_str(&fs::read_to_string(metadata.join("session-lean.json")).unwrap())
                .unwrap();
        assert_eq!(lean["ids"], json!(["other"]));
        assert_eq!(lean["future"], 9);
    }

    #[test]
    fn delete_rejects_boundary_busy_and_io_failures() {
        let (_temp, dirs, root) = fixture();
        let original = source(&root, "01a44444-4444-7000-8000-444444444444");
        let outside = root.parent().unwrap().join("outside.jsonl");
        fs::write(&outside, "{}\n").unwrap();
        assert!(delete_sessions(
            &dirs,
            &[outside.to_string_lossy().into_owned()],
            &HashSet::new()
        )
        .is_err());
        assert!(outside.exists());
        let mut busy = HashSet::new();
        busy.insert("01a44444-4444-7000-8000-444444444444".into());
        assert!(delete_sessions(&dirs, &[original.to_string_lossy().into_owned()], &busy).is_err());
        assert!(original.exists());
        fs::remove_file(&original).unwrap();
        let directory = root.join("bad.jsonl");
        fs::create_dir(&directory).unwrap();
        assert!(delete_sessions(
            &dirs,
            &[directory.to_string_lossy().into_owned()],
            &HashSet::new()
        )
        .is_err());
    }

    #[test]
    fn leased_sessions_empty_does_not_probe() {
        assert!(leased_sessions(&[]).unwrap().is_empty());
    }

    #[test]
    fn lean_api_preserves_unknown_fields_and_is_idempotent() {
        let (_temp, dirs, _root) = fixture();
        let path = lean_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"version":1,"ids":["a"],"future":{"keep":true}}"#).unwrap();
        set_lean(&dirs, &["b".into()], true).unwrap();
        set_lean(&dirs, &["b".into()], true).unwrap();
        assert_eq!(
            lean_ids(&dirs).unwrap(),
            HashSet::from(["a".into(), "b".into()])
        );
        set_lean(&dirs, &["a".into()], false).unwrap();
        assert_eq!(lean_ids(&dirs).unwrap(), HashSet::from(["b".into()]));
        let value: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(value["future"]["keep"], true);
    }

    #[test]
    fn lease_output_requires_held_array() {
        assert_eq!(
            parse_lease_output(r#"{"held":["a","b"],"unknown":["c"]}"#).unwrap(),
            HashSet::from(["a".to_string(), "b".to_string()])
        );
        assert!(parse_lease_output("not json").is_err());
        assert!(parse_lease_output(r#"{"unknown":["a"]}"#).is_err());
    }

    #[test]
    fn import_claude_args_validates_path_and_optional_cwd() {
        assert_eq!(
            import_claude_args(" C:/sessions/a.jsonl ", None).unwrap(),
            vec!["session", "import-claude", "C:/sessions/a.jsonl"]
        );
        assert_eq!(
            import_claude_args("a.jsonl", Some(" F:/demo ")).unwrap(),
            vec!["session", "import-claude", "a.jsonl", "--cwd", "F:/demo"]
        );
        assert!(import_claude_args("  ", Some("F:/demo")).is_err());
        assert_eq!(
            import_claude_args("a.jsonl", Some(" ")).unwrap(),
            vec!["session", "import-claude", "a.jsonl"]
        );
    }

    #[test]
    fn extract_share_link_reads_first_http_url() {
        assert_eq!(
            extract_share_link("Shared! https://share.omp.sh/s/abc123\n"),
            Some("https://share.omp.sh/s/abc123".into())
        );
        assert_eq!(
            extract_share_link("link: \"http://localhost:8080/x\" done"),
            Some("http://localhost:8080/x".into())
        );
        assert!(extract_share_link("Session not found.").is_none());
    }
}

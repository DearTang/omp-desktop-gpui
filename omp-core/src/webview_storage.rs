//! WebView2 localStorage（Chromium LevelDB）只读解析。
//!
//! Tauri 版把提示词、人格、记忆、设置等保存在 WebView2 的 localStorage 中；
//! GPUI 版直接读取 LevelDB 目录（`.ldb` SSTable 与 `.log` WAL），不依赖 Tauri 导出。
//! 解析失败只返回错误，调用方跳过同步，不影响启动。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::host::AppDirs;

const ORIGIN: &str = "http://tauri.localhost";
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_BLOCK_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 5000;
const LOG_BLOCK: usize = 32768;

struct Record {
    key: Vec<u8>,
    value: Vec<u8>,
    seq: u64,
    deleted: bool,
}

#[derive(Clone, Copy)]
struct BlockHandle {
    offset: usize,
    size: usize,
}

fn read_varint(data: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while pos < data.len() && shift <= 63 {
        let byte = data[pos];
        pos += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some((result, pos));
        }
        shift += 7;
    }
    None
}

fn read_handle(data: &[u8], pos: usize) -> Option<(BlockHandle, usize)> {
    let (offset, pos) = read_varint(data, pos)?;
    let (size, pos) = read_varint(data, pos)?;
    Some((
        BlockHandle {
            offset: usize::try_from(offset).ok()?,
            size: usize::try_from(size).ok()?,
        },
        pos,
    ))
}

fn copy_from_history(out: &mut Vec<u8>, offset: usize, len: usize, target: usize) -> Option<()> {
    if offset == 0 || offset > out.len() || out.len() + len > target {
        return None;
    }
    let mut index = out.len() - offset;
    for _ in 0..len {
        let byte = out[index];
        out.push(byte);
        index += 1;
    }
    Some(())
}

fn snappy_decompress(buf: &[u8]) -> Option<Vec<u8>> {
    let (uncompressed_len, mut pos) = read_varint(buf, 0)?;
    let target = usize::try_from(uncompressed_len).ok()?;
    if target > MAX_BLOCK_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(target);
    while pos < buf.len() {
        let tag = buf[pos];
        pos += 1;
        match tag & 0x03 {
            0 => {
                let mut len = (tag >> 2) as usize;
                if len >= 60 {
                    let extra = len - 59;
                    if extra > 4 || pos + extra > buf.len() {
                        return None;
                    }
                    len = 0;
                    for index in 0..extra {
                        len |= (buf[pos + index] as usize) << (8 * index);
                    }
                    pos += extra;
                }
                len += 1;
                if pos + len > buf.len() || out.len() + len > target {
                    return None;
                }
                out.extend_from_slice(&buf[pos..pos + len]);
                pos += len;
            }
            1 => {
                let len = ((tag >> 2) & 0x07) as usize + 4;
                if pos >= buf.len() {
                    return None;
                }
                let offset = (((tag & 0xe0) as usize) << 3) | buf[pos] as usize;
                pos += 1;
                copy_from_history(&mut out, offset, len, target)?;
            }
            2 => {
                let len = (tag >> 2) as usize + 1;
                if pos + 2 > buf.len() {
                    return None;
                }
                let offset = u16::from_le_bytes([buf[pos], buf[pos + 1]]) as usize;
                pos += 2;
                copy_from_history(&mut out, offset, len, target)?;
            }
            _ => {
                let len = (tag >> 2) as usize + 1;
                if pos + 4 > buf.len() {
                    return None;
                }
                let offset =
                    u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]])
                        as usize;
                pos += 4;
                copy_from_history(&mut out, offset, len, target)?;
            }
        }
    }
    (out.len() == target).then_some(out)
}

fn read_block(buf: &[u8], handle: BlockHandle) -> Option<Vec<u8>> {
    if handle.size > MAX_BLOCK_BYTES {
        return None;
    }
    let end = handle.offset.checked_add(handle.size)?;
    if end + 5 > buf.len() {
        return None;
    }
    let raw = &buf[handle.offset..end];
    match buf[end] {
        0 => Some(raw.to_vec()),
        1 => snappy_decompress(raw),
        _ => None,
    }
}

fn parse_block(data: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    if data.len() < 4 {
        return None;
    }
    let restart_count =
        u32::from_le_bytes(data[data.len() - 4..].try_into().ok()?) as usize;
    let tail = restart_count.checked_mul(4)?;
    let limit = data.len().checked_sub(4 + tail)?;
    let mut pos = 0usize;
    let mut last_key: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    while pos < limit {
        let (shared, next) = read_varint(data, pos)?;
        pos = next;
        let (non_shared, next) = read_varint(data, pos)?;
        pos = next;
        let (value_len, next) = read_varint(data, pos)?;
        pos = next;
        let shared = usize::try_from(shared).ok()?;
        let non_shared = usize::try_from(non_shared).ok()?;
        let value_len = usize::try_from(value_len).ok()?;
        if shared > last_key.len() || pos + non_shared + value_len > limit {
            return None;
        }
        let mut key = last_key[..shared].to_vec();
        key.extend_from_slice(&data[pos..pos + non_shared]);
        pos += non_shared;
        let value = data[pos..pos + value_len].to_vec();
        pos += value_len;
        last_key = key.clone();
        out.push((key, value));
    }
    Some(out)
}

fn parse_sstable(buf: &[u8], out: &mut Vec<Record>) {
    if buf.len() < 48 {
        return;
    }
    let magic = &buf[buf.len() - 8..];
    if magic != [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb] {
        return;
    }
    let footer = &buf[buf.len() - 48..buf.len() - 8];
    let Some((_meta, pos)) = read_handle(footer, 0) else {
        return;
    };
    let Some((index_handle, _)) = read_handle(footer, pos) else {
        return;
    };
    let Some(index_block) = read_block(buf, index_handle) else {
        return;
    };
    let Some(index_entries) = parse_block(&index_block) else {
        return;
    };
    for (_key, value) in index_entries {
        let Some((data_handle, _)) = read_handle(&value, 0) else {
            continue;
        };
        let Some(block) = read_block(buf, data_handle) else {
            continue;
        };
        let Some(entries) = parse_block(&block) else {
            continue;
        };
        for (key, value) in entries {
            if key.len() < 8 {
                continue;
            }
            let Ok(tag_bytes) = key[key.len() - 8..].try_into() else {
                continue;
            };
            let tag = u64::from_le_bytes(tag_bytes);
            out.push(Record {
                key: key[..key.len() - 8].to_vec(),
                value,
                seq: tag >> 8,
                deleted: (tag & 0xff) == 0,
            });
        }
    }
}

fn parse_write_batch(buf: &[u8], out: &mut Vec<Record>) {
    if buf.len() < 12 {
        return;
    }
    let Ok(seq_bytes) = buf[0..8].try_into() else {
        return;
    };
    let Ok(count_bytes) = buf[8..12].try_into() else {
        return;
    };
    let seq = u64::from_le_bytes(seq_bytes);
    let count = u32::from_le_bytes(count_bytes);
    let mut pos = 12usize;
    for index in 0..count {
        if pos >= buf.len() {
            break;
        }
        let kind = buf[pos];
        pos += 1;
        let Some((key_len, next)) = read_varint(buf, pos) else {
            break;
        };
        pos = next;
        let Ok(key_len) = usize::try_from(key_len) else {
            break;
        };
        if pos + key_len > buf.len() {
            break;
        }
        let key = buf[pos..pos + key_len].to_vec();
        pos += key_len;
        match kind {
            1 => {
                let Some((value_len, next)) = read_varint(buf, pos) else {
                    break;
                };
                pos = next;
                let Ok(value_len) = usize::try_from(value_len) else {
                    break;
                };
                if pos + value_len > buf.len() {
                    break;
                }
                let value = buf[pos..pos + value_len].to_vec();
                pos += value_len;
                out.push(Record {
                    key,
                    value,
                    seq: seq + index as u64,
                    deleted: false,
                });
            }
            0 => out.push(Record {
                key,
                value: Vec::new(),
                seq: seq + index as u64,
                deleted: true,
            }),
            _ => break,
        }
    }
}

fn parse_log(buf: &[u8], out: &mut Vec<Record>) {
    let mut offset = 0usize;
    let mut pending: Vec<u8> = Vec::new();
    while offset < buf.len() {
        let block_remaining = LOG_BLOCK - (offset % LOG_BLOCK);
        if block_remaining < 7 {
            offset += block_remaining;
            continue;
        }
        if offset + 7 > buf.len() {
            break;
        }
        let len = u16::from_le_bytes([buf[offset + 4], buf[offset + 5]]) as usize;
        let kind = buf[offset + 6];
        let start = offset + 7;
        let end = start.saturating_add(len);
        if end > buf.len() || len > block_remaining - 7 {
            break;
        }
        let payload = &buf[start..end];
        offset = end;
        match kind {
            1 => {
                parse_write_batch(payload, out);
                pending.clear();
            }
            2 => {
                pending.clear();
                pending.extend_from_slice(payload);
            }
            3 => pending.extend_from_slice(payload),
            4 => {
                pending.extend_from_slice(payload);
                parse_write_batch(&pending, out);
                pending.clear();
            }
            _ => pending.clear(),
        }
    }
}

fn decode_utf16le(data: &[u8]) -> Option<String> {
    if data.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

fn split_key(raw: &[u8]) -> Option<(String, String)> {
    let rest = raw.strip_prefix(b"_")?;
    let sep = rest.iter().position(|byte| *byte == 0)?;
    let origin = String::from_utf8_lossy(&rest[..sep]).to_string();
    let after = &rest[sep + 1..];
    let (encoding, data) = after.split_first()?;
    let key = match encoding {
        0 => decode_utf16le(data)?,
        1 => data.iter().map(|byte| *byte as char).collect(),
        _ => return None,
    };
    Some((origin, key))
}

fn decode_value(raw: &[u8]) -> Option<String> {
    if raw.is_empty() {
        return Some(String::new());
    }
    let (encoding, data) = raw.split_first()?;
    match encoding {
        0 => decode_utf16le(data),
        1 => Some(data.iter().map(|byte| *byte as char).collect()),
        _ => None,
    }
}

/// 解析一个 LevelDB 目录，返回 `http://tauri.localhost` origin 下的全部 localStorage 键值。
pub fn read_local_storage(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    if !dir.is_dir() {
        return Err(format!("本地存储目录不存在：{}", dir.display()));
    }
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("读取本地存储目录失败：{}：{error}", dir.display()))?;
    let mut records = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("");
        if !matches!(extension, "ldb" | "sst" | "log") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        match extension {
            "ldb" | "sst" => parse_sstable(&bytes, &mut records),
            "log" => parse_log(&bytes, &mut records),
            _ => {}
        }
    }
    records.sort_by_key(|record| record.seq);
    let mut latest: BTreeMap<Vec<u8>, Record> = BTreeMap::new();
    for record in records {
        latest.insert(record.key.clone(), record);
    }
    let mut out = BTreeMap::new();
    for record in latest.into_values() {
        if record.deleted {
            continue;
        }
        let Some((origin, key)) = split_key(&record.key) else {
            continue;
        };
        if origin != ORIGIN {
            continue;
        }
        let Some(value) = decode_value(&record.value) else {
            continue;
        };
        out.insert(key, value);
        if out.len() >= MAX_ENTRIES {
            break;
        }
    }
    Ok(out)
}

fn tauri_leveldb_candidates(dirs: &AppDirs) -> Vec<PathBuf> {
    let relative = Path::new("EBWebView")
        .join("Default")
        .join("Local Storage")
        .join("leveldb");
    let mut candidates = vec![dirs.local_data_dir().join(&relative)];
    if let Some(parent) = dirs.local_data_dir().parent() {
        let fallback = parent.join("com.argustang.ompdesktop").join(&relative);
        if !candidates.contains(&fallback) {
            candidates.push(fallback);
        }
    }
    candidates
}

/// 读取 Tauri 版 omp desktop 的 localStorage；优先当前应用目录，回退正式版目录。
pub fn read_tauri_local_storage(dirs: &AppDirs) -> Result<BTreeMap<String, String>, String> {
    let mut last_error = None;
    for dir in tauri_leveldb_candidates(dirs) {
        if !dir.is_dir() {
            continue;
        }
        match read_local_storage(&dir) {
            Ok(map) => {
                if map.keys().any(|key| {
                    key.starts_with("ompdesktop-")
                        || key.starts_with("omp.welcome-draft:")
                        || key == "omp-worktree-owners"
                }) {
                    return Ok(map);
                }
                last_error = Some(format!(
                    "本地存储目录缺少 omp desktop 数据：{}",
                    dir.display()
                ));
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| "未找到 omp desktop 的本地存储目录".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_key(origin: &str, key: &str) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.push(b'_');
        raw.extend_from_slice(origin.as_bytes());
        raw.push(0);
        raw.push(1);
        raw.extend_from_slice(key.as_bytes());
        raw
    }

    fn utf16_value(text: &str) -> Vec<u8> {
        let mut raw = vec![0u8];
        for unit in text.encode_utf16() {
            raw.extend_from_slice(&unit.to_le_bytes());
        }
        raw
    }

    fn latin_value(text: &str) -> Vec<u8> {
        let mut raw = vec![1u8];
        raw.extend_from_slice(text.as_bytes());
        raw
    }

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
        out
    }

    fn write_batch(seq: u64, entries: &[(bool, Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (put, key, value) in entries {
            out.push(if *put { 1 } else { 0 });
            out.extend_from_slice(&varint(key.len() as u64));
            out.extend_from_slice(key);
            if *put {
                out.extend_from_slice(&varint(value.len() as u64));
                out.extend_from_slice(value);
            }
        }
        out
    }

    fn log_record(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 4];
        out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        out.push(kind);
        out.extend_from_slice(payload);
        out
    }

    fn block_bytes(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut last_key: Vec<u8> = Vec::new();
        for (key, value) in entries {
            let shared = key
                .iter()
                .zip(last_key.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let non_shared = key.len() - shared;
            out.extend_from_slice(&varint(shared as u64));
            out.extend_from_slice(&varint(non_shared as u64));
            out.extend_from_slice(&varint(value.len() as u64));
            out.extend_from_slice(&key[shared..]);
            out.extend_from_slice(value);
            last_key = key.clone();
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out
    }

    fn snappy_literal_compress(data: &[u8]) -> Vec<u8> {
        let mut out = varint(data.len() as u64);
        let len = data.len();
        if len <= 60 {
            out.push(((len - 1) << 2) as u8);
        } else {
            let extra = ((usize::BITS - (len - 1).leading_zeros()) as usize + 7) / 8;
            out.push((((59 + extra) as u8) << 2));
            out.extend_from_slice(&(len - 1).to_le_bytes()[..extra]);
        }
        out.extend_from_slice(data);
        out
    }

    fn internal_key(key: &[u8], seq: u64, kind: u8) -> Vec<u8> {
        let mut out = key.to_vec();
        out.extend_from_slice(&((seq << 8) | kind as u64).to_le_bytes());
        out
    }

    fn sstable_bytes(data_entries: &[(Vec<u8>, Vec<u8>)], compress: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let block = block_bytes(data_entries);
        let (stored, compression) = if compress {
            (snappy_literal_compress(&block), 1u8)
        } else {
            (block, 0u8)
        };
        let data_handle = BlockHandle {
            offset: 0,
            size: stored.len(),
        };
        out.extend_from_slice(&stored);
        out.push(compression);
        out.extend_from_slice(&0u32.to_le_bytes());

        let last_key = data_entries
            .last()
            .map(|(key, _)| key.clone())
            .unwrap_or_default();
        let mut handle = varint(data_handle.offset as u64);
        handle.extend_from_slice(&varint(data_handle.size as u64));
        let index_block = block_bytes(&[(last_key, handle)]);
        let index_handle = BlockHandle {
            offset: out.len(),
            size: index_block.len(),
        };
        out.extend_from_slice(&index_block);
        out.push(0);
        out.extend_from_slice(&0u32.to_le_bytes());

        let mut footer = Vec::new();
        footer.extend_from_slice(&varint(0));
        footer.extend_from_slice(&varint(0));
        footer.extend_from_slice(&varint(index_handle.offset as u64));
        footer.extend_from_slice(&varint(index_handle.size as u64));
        footer.resize(40, 0);
        footer.extend_from_slice(&[0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb]);
        out.extend_from_slice(&footer);
        out
    }

    #[test]
    fn reads_log_values_and_latest_sequence_wins() {
        let temp = tempfile::tempdir().unwrap();
        let key = local_key(ORIGIN, "ompdesktop-prompts");
        let batch_one = write_batch(
            1,
            &[
                (true, key.clone(), utf16_value(r#"{"global":[]}"#)),
                (
                    true,
                    local_key(ORIGIN, "ompdesktop-personas"),
                    latin_value(r#"{"personas":[]}"#),
                ),
            ],
        );
        let batch_two = write_batch(
            2,
            &[
                (true, key.clone(), utf16_value(r#"{"global":[{"id":"p1"}]}"#)),
                (
                    false,
                    local_key(ORIGIN, "ompdesktop-session-memories"),
                    Vec::new(),
                ),
            ],
        );
        let mut log = log_record(1, &batch_one);
        log.extend_from_slice(&log_record(1, &batch_two));
        fs::write(temp.path().join("000001.log"), log).unwrap();
        let map = read_local_storage(temp.path()).unwrap();
        assert_eq!(map.get("ompdesktop-prompts").unwrap(), r#"{"global":[{"id":"p1"}]}"#);
        assert_eq!(map.get("ompdesktop-personas").unwrap(), r#"{"personas":[]}"#);
        assert!(!map.contains_key("ompdesktop-session-memories"));
    }

    #[test]
    fn ignores_other_origins_and_reads_sstable_with_and_without_snappy() {
        let temp = tempfile::tempdir().unwrap();
        let plain = sstable_bytes(
            &[(
                internal_key(&local_key(ORIGIN, "ompdesktop-prompts"), 10, 1),
                utf16_value(r#"{"global":[{"id":"a"}]}"#),
            )],
            false,
        );
        let compressed = sstable_bytes(
            &[(
                internal_key(&local_key(ORIGIN, "omp-worktree-owners"), 11, 1),
                latin_value(r#"{"F:/wt/a":"F:/repo"}"#),
            )],
            true,
        );
        let other_origin = sstable_bytes(
            &[(
                internal_key(&local_key("http://127.0.0.1:5173", "ompdesktop-settings"), 12, 1),
                latin_value(r#"{"chatMode":"full"}"#),
            )],
            false,
        );
        fs::write(temp.path().join("000010.ldb"), plain).unwrap();
        fs::write(temp.path().join("000011.ldb"), compressed).unwrap();
        fs::write(temp.path().join("000012.ldb"), other_origin).unwrap();
        let map = read_local_storage(temp.path()).unwrap();
        assert_eq!(map.get("ompdesktop-prompts").unwrap(), r#"{"global":[{"id":"a"}]}"#);
        assert_eq!(map.get("omp-worktree-owners").unwrap(), r#"{"F:/wt/a":"F:/repo"}"#);
        assert!(!map.contains_key("ompdesktop-settings"));
    }

    #[test]
    fn reads_tauri_leveldb_copy_when_present() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let source = PathBuf::from(local)
            .join("com.argustang.ompdesktop")
            .join("EBWebView/Default/Local Storage/leveldb");
        if !source.is_dir() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let mut copied = 0;
        for entry in fs::read_dir(&source).unwrap().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("");
            if matches!(extension, "ldb" | "log") {
                fs::copy(&path, temp.path().join(entry.file_name())).unwrap();
                copied += 1;
            }
        }
        if copied == 0 {
            return;
        }
        let map = read_local_storage(temp.path()).unwrap();
        if map.is_empty() {
            return;
        }
        assert!(map.keys().any(|key| key.starts_with("ompdesktop-")));
        if let Some(raw) = map.get("ompdesktop-prompts") {
            let value: serde_json::Value = serde_json::from_str(raw).unwrap();
            assert!(value.is_object());
        }
    }

    #[test]
    fn ignores_truncated_and_corrupt_files() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("000001.log"), b"\x00\x01\x02").unwrap();
        fs::write(temp.path().join("000002.ldb"), b"not a sstable").unwrap();
        let map = read_local_storage(temp.path()).unwrap();
        assert!(map.is_empty());
    }
}

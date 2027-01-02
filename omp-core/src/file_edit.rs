//! 文件预览编辑的纯逻辑：严格 UTF-8 读取、保存冲突检测与选区对话提示词。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// 与文件预览一致的大小上限。
pub const MAX_EDITABLE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    pub mtime_ms: u64,
    pub size: u64,
    pub hash: u64,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

pub fn fingerprint(path: &Path) -> Result<FileFingerprint, String> {
    let metadata = std::fs::metadata(path).map_err(|error| format!("读取文件信息失败：{error}"))?;
    if !metadata.is_file() {
        return Err("目标不是普通文件".into());
    }
    let bytes = std::fs::read(path).map_err(|error| format!("读取文件失败：{error}"))?;
    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    Ok(FileFingerprint {
        mtime_ms,
        size: bytes.len() as u64,
        hash: hash_bytes(&bytes),
    })
}

/// 读取可编辑文本：仅 UTF-8、无 NUL、大小不超过 1 MiB。
pub fn read_editable_text(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|error| format!("读取文件信息失败：{error}"))?;
    if metadata.len() > MAX_EDITABLE_BYTES {
        return Err("文件超过 1 MiB，暂不支持编辑".into());
    }
    let bytes = std::fs::read(path).map_err(|error| format!("读取文件失败：{error}"))?;
    if bytes.contains(&0) {
        return Err("二进制文件不可编辑".into());
    }
    String::from_utf8(bytes).map_err(|_| "文件不是 UTF-8 编码，仅支持只读预览".into())
}

/// 保存文本：先比较指纹，文件被外部修改时拒绝写入；写回后返回新指纹。
pub fn save_text(
    path: &Path,
    expected: &FileFingerprint,
    text: &str,
) -> Result<FileFingerprint, String> {
    let current = fingerprint(path)?;
    if &current != expected {
        return Err("文件已被外部修改，请重新加载后再保存".into());
    }
    crate::file_storage::atomic_write(path, text.as_bytes())?;
    fingerprint(path)
}

/// 选区对话提示词：文件名 + 行范围 + 选中代码。
pub fn selection_prompt(path: &str, start_line: usize, end_line: usize, code: &str) -> String {
    let end_line = end_line.max(start_line);
    format!("关于 {path} 第 {start_line}-{end_line} 行的代码：\n\n```\n{code}\n```\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_editable_text_rejects_non_utf8_and_binary() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("gbk.txt");
        std::fs::write(&bad, [0xC4, 0xE3, 0xBA, 0xC3]).unwrap();
        assert!(read_editable_text(&bad).is_err());
        let bin = dir.path().join("a.bin");
        std::fs::write(&bin, b"abc\0def").unwrap();
        assert!(read_editable_text(&bin).is_err());
        let ok = dir.path().join("a.txt");
        std::fs::write(&ok, "你好\nworld\n").unwrap();
        assert_eq!(read_editable_text(&ok).unwrap(), "你好\nworld\n");
    }

    #[test]
    fn save_text_detects_external_modification() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "v1").unwrap();
        let fp = fingerprint(&path).unwrap();
        std::fs::write(&path, "external").unwrap();
        let error = save_text(&path, &fp, "v2").unwrap_err();
        assert!(error.contains("已被外部修改"), "{error}");
        let fp = fingerprint(&path).unwrap();
        let next = save_text(&path, &fp, "v2").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2");
        assert_ne!(next.hash, fp.hash);
    }

    #[test]
    fn selection_prompt_contains_range_and_code() {
        let prompt = selection_prompt("src/a.rs", 3, 5, "fn main() {}");
        assert!(prompt.contains("src/a.rs 第 3-5 行"));
        assert!(prompt.contains("fn main() {}"));
        assert!(selection_prompt("a.rs", 7, 2, "x").contains("第 7-7 行"));
    }
}

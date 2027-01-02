//! Diff 评论范围归一化与提示词拼装（对应 Tauri `diff-comment.ts`）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::host::AppDirs;

pub struct DiffCommentInput<'a> {
    pub path: &'a str,
    pub start_line: f64,
    pub end_line: f64,
    pub text: &'a str,
    pub comment: &'a str,
}

/// 行号归一化：非有限值按 1，向下取整且不小于 1，起止交换成升序。
pub fn normalize_diff_line_range(start_line: f64, end_line: f64) -> (u32, u32) {
    let a = if start_line.is_finite() {
        start_line.trunc().max(1.0) as u32
    } else {
        1
    };
    let b = if end_line.is_finite() {
        end_line.trunc().max(1.0) as u32
    } else {
        1
    };
    (a.min(b), a.max(b))
}

fn longest_backtick_run(text: &str) -> usize {
    let mut best = 0usize;
    let mut current = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            best = best.max(current);
        } else {
            current = 0;
        }
    }
    best
}

/// 拼装发送给会话的 Diff 评审提示词；path 或 comment 为空返回空串。
pub fn build_diff_comment_prompt(input: &DiffCommentInput<'_>) -> String {
    let path = input.path.trim();
    let comment = input.comment.trim();
    if path.is_empty() || comment.is_empty() {
        return String::new();
    }
    let (start, end) = normalize_diff_line_range(input.start_line, input.end_line);
    let range = if start == end {
        format!("第 {start} 行")
    } else {
        format!("第 {start}-{end} 行")
    };
    let body = input.text.trim_end();
    let fence = "`".repeat((longest_backtick_run(body) + 1).max(3));
    let excerpt = if body.is_empty() {
        String::new()
    } else {
        format!("\n{fence}diff\n{body}\n{fence}")
    };
    format!("请评审 {path} 的{range}改动：{excerpt}\n修改意见：{comment}\n")
}

/// 持久化的 diff 行评论。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDiffComment {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub text: String,
    pub comment: String,
    pub created_at: i64,
}

fn comments_file(dirs: &AppDirs, session_id: &str) -> Result<PathBuf, String> {
    let id = session_id.trim();
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(format!("会话 id 无效：{session_id}"));
    }
    Ok(dirs
        .data_dir()
        .join("diff-comments")
        .join(format!("{id}.json")))
}

/// 读取会话的 diff 评论（文件缺失或损坏时返回空列表）。
pub fn load_comments(dirs: &AppDirs, session_id: &str) -> Vec<StoredDiffComment> {
    let Ok(path) = comments_file(dirs, session_id) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 保存会话的 diff 评论（原子写入）。
pub fn save_comments(
    dirs: &AppDirs,
    session_id: &str,
    comments: &[StoredDiffComment],
) -> Result<(), String> {
    let path = comments_file(dirs, session_id)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建评论目录失败：{error}"))?;
    }
    let json = serde_json::to_string_pretty(comments)
        .map_err(|error| format!("序列化评论失败：{error}"))?;
    crate::file_storage::atomic_write(&path, json.as_bytes())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_normalizes_order_and_bounds() {
        assert_eq!(normalize_diff_line_range(12.0, 3.0), (3, 12));
        assert_eq!(normalize_diff_line_range(0.0, -5.0), (1, 1));
        assert_eq!(normalize_diff_line_range(f64::NAN, 4.9), (1, 4));
        assert_eq!(normalize_diff_line_range(7.9, 7.1), (7, 7));
    }

    #[test]
    fn prompt_matches_tauri_shape_for_single_line() {
        let prompt = build_diff_comment_prompt(&DiffCommentInput {
            path: " src/a.rs ",
            start_line: 5.0,
            end_line: 5.0,
            text: "+let x = 1;\n",
            comment: " 改名字 ",
        });
        assert_eq!(
            prompt,
            "请评审 src/a.rs 的第 5 行改动：\n```diff\n+let x = 1;\n```\n修改意见：改名字\n"
        );
    }

    #[test]
    fn prompt_uses_longer_fence_when_excerpt_contains_backticks() {
        let prompt = build_diff_comment_prompt(&DiffCommentInput {
            path: "a.rs",
            start_line: 9.0,
            end_line: 2.0,
            text: "+```js\n+x\n+```",
            comment: "调整",
        });
        assert!(prompt.starts_with("请评审 a.rs 的第 2-9 行改动：\n````diff\n"));
        assert!(prompt.ends_with("\n````\n修改意见：调整\n"));
    }

    #[test]
    fn prompt_empty_without_path_or_comment() {
        let empty_comment = DiffCommentInput {
            path: "a.rs",
            start_line: 1.0,
            end_line: 1.0,
            text: "x",
            comment: "  ",
        };
        assert!(build_diff_comment_prompt(&empty_comment).is_empty());
        let empty_path = DiffCommentInput {
            path: " ",
            start_line: 1.0,
            end_line: 1.0,
            text: "x",
            comment: "y",
        };
        assert!(build_diff_comment_prompt(&empty_path).is_empty());
    }

    #[test]
    fn stored_comments_roundtrip_and_reject_bad_session_id() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "t",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let comment = StoredDiffComment {
            path: "a.rs".into(),
            start_line: 1,
            end_line: 2,
            text: "+x".into(),
            comment: "改一下".into(),
            created_at: 5,
        };
        save_comments(&dirs, "s1", &[comment.clone()]).unwrap();
        assert_eq!(load_comments(&dirs, "s1"), vec![comment]);
        assert!(load_comments(&dirs, "missing").is_empty());
        assert!(save_comments(&dirs, "../evil", &[]).is_err());
        assert!(save_comments(&dirs, "", &[]).is_err());
    }
}

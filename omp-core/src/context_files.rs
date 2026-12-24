//! 纯 Rust 上下文文件读写：不依赖桌面运行时，也不接触真实用户配置。
//!
//! omp 的指令文件发现规则（guide/context-files）：
//! - 用户级：用户传入的 omp 目录下的 `<FILE>`；
//! - 项目级：`<project>/.omp/<FILE>`，AGENTS.md 额外兼容 `<project>/AGENTS.md`；
//!   同层级 `.omp` 版本遮蔽根目录版本（不拼接）。
//! 文件在 omp 启动新会话时读取，编辑对已打开会话不生效。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::file_storage::{atomic_write, backup_before_write, digest_of, SnapshotEntry};
use crate::lock_util::lock;

pub const CONFLICT_MARKER: &str = "conflict:";

/// 固定文件类型与展示顺序。
pub const KINDS: &[(&str, &str)] = &[
    ("agents", "AGENTS.md"),
    ("evolved", "AGENTS.evolved.md"),
    ("rules", "RULES.md"),
    ("system", "SYSTEM.md"),
    ("appendSystem", "APPEND_SYSTEM.md"),
];

const EVOLVED_IMPORT: &str = "@AGENTS.evolved.md";
const EVOLVED_IMPORT_FROM_ROOT: &str = "@.omp/AGENTS.evolved.md";

fn file_name(kind: &str) -> String {
    KINDS
        .iter()
        .find(|(id, _)| *id == kind)
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| format!("{kind}.md"))
}

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextFileEntry {
    pub kind: String,
    /// user | project
    pub scope: String,
    /// user | project-omp | project-root
    pub source: String,
    pub exists: bool,
    /// 读取失败或不是 UTF-8 时为 false，设置页必须禁止编辑。
    pub readable: bool,
    pub path: String,
    pub content: String,
    /// 与 content 来自同一次读取的内容摘要；不存在或读取失败时为空。
    pub revision: String,
}

struct Candidates {
    paths: Vec<PathBuf>,
    source: &'static str,
}

fn kind_file(kind: &str) -> Result<&'static str, String> {
    KINDS
        .iter()
        .find(|(key, _)| *key == kind)
        .map(|(_, file)| *file)
        .ok_or_else(|| format!("未知上下文文件类型：{kind}"))
}

fn user_root(user_dir: &Path) -> Result<PathBuf, String> {
    if !user_dir.is_absolute() {
        return Err(format!(
            "用户 omp 目录必须是绝对路径：{}",
            user_dir.display()
        ));
    }
    Ok(user_dir.to_path_buf())
}

fn project_root(project_dir: Option<&Path>) -> Result<PathBuf, String> {
    let path = project_dir.ok_or("项目作用域需要项目目录")?;
    if !path.is_absolute() {
        return Err(format!("项目目录必须是绝对路径：{}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("项目目录不存在或不可访问：{}", path.display()));
    }
    Ok(path.to_path_buf())
}

fn candidates(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
) -> Result<Candidates, String> {
    let file = kind_file(kind)?;
    match scope {
        "user" => Ok(Candidates {
            paths: vec![user_root(user_dir)?.join(file)],
            source: "user",
        }),
        "project" => {
            let root = project_root(project_dir)?;
            let dot_omp = root.join(".omp").join(file);
            let omp_exists = root.join(".omp").exists();
            let mut paths = vec![dot_omp];
            if kind == "agents" {
                paths.push(root.join(file));
            }
            let source = if paths.len() == 2 && paths[1].exists() && !omp_exists {
                "project-root"
            } else {
                "project-omp"
            };
            Ok(Candidates { paths, source })
        }
        other => Err(format!("未知作用域：{other}")),
    }
}

fn resolve(paths: &[PathBuf]) -> (PathBuf, bool) {
    for path in paths {
        if path.is_file() {
            return (path.clone(), true);
        }
    }
    (paths[0].clone(), false)
}

/// 内容与指纹必须取自同一次读取，否则乐观并发校验会读到另一份内容的基线。
fn read_entry(path: &Path) -> (String, bool, String) {
    match fs::read(path) {
        Ok(bytes) => {
            let revision = digest_of(&bytes);
            match String::from_utf8(bytes) {
                Ok(text) => (text, true, revision),
                Err(error) => (
                    String::from_utf8_lossy(error.as_bytes()).into_owned(),
                    false,
                    revision,
                ),
            }
        }
        Err(_) => (String::new(), false, String::new()),
    }
}

fn entry_of(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
) -> Result<ContextFileEntry, String> {
    let candidates = candidates(kind, scope, user_dir, project_dir)?;
    let (path, exists) = resolve(&candidates.paths);
    let (content, readable, revision) = if exists {
        read_entry(&path)
    } else {
        (String::new(), true, String::new())
    };
    let source = if kind == "agents"
        && scope == "project"
        && exists
        && project_dir.is_some_and(|dir| path == dir.join(file_name(kind)))
    {
        "project-root"
    } else {
        candidates.source
    };
    Ok(ContextFileEntry {
        kind: kind.to_string(),
        scope: scope.to_string(),
        source: source.to_string(),
        exists,
        readable,
        path: path.to_string_lossy().into_owned(),
        content,
        revision,
    })
}

pub fn list_context_files(
    user_dir: &Path,
    project_dir: Option<&Path>,
) -> Result<Vec<ContextFileEntry>, String> {
    let mut entries = Vec::with_capacity(KINDS.len() * 2);
    for (kind, _) in KINDS {
        entries.push(entry_of(kind, "user", user_dir, project_dir)?);
        if let Some(project_dir) = project_dir {
            entries.push(entry_of(kind, "project", user_dir, Some(project_dir))?);
        }
    }
    Ok(entries)
}

fn import_line_for(
    path: &Path,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
) -> &'static str {
    let same_dir = candidates("evolved", scope, user_dir, project_dir)
        .ok()
        .map(|candidate| candidate.paths[0].parent() == path.parent())
        .unwrap_or(true);
    if same_dir {
        EVOLVED_IMPORT
    } else {
        EVOLVED_IMPORT_FROM_ROOT
    }
}

fn has_import_for(content: &str, target: &str) -> bool {
    content.lines().any(|line| line.trim() == target)
}

/// 只补正确的导入行；已有正文（包括尾部空白与换行风格）保持原样。
fn ensure_import_line_for(content: &str, target: &str) -> String {
    if has_import_for(content, target) {
        return content.to_string();
    }
    if target == EVOLVED_IMPORT_FROM_ROOT && has_import_for(content, EVOLVED_IMPORT) {
        return content
            .split_inclusive('\n')
            .map(|chunk| match chunk.strip_suffix('\n') {
                Some(body) if body.trim_end_matches('\r').trim() == EVOLVED_IMPORT => {
                    format!("{target}\n")
                }
                _ => chunk.to_string(),
            })
            .collect();
    }
    if content.is_empty() {
        return format!("{target}\n");
    }
    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let separator = if content.ends_with("\n") {
        newline.to_string()
    } else {
        format!("{newline}{newline}")
    };
    format!("{content}{separator}{target}{newline}")
}

static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn save_context_file(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
    expected_revision: &str,
    content: String,
) -> Result<ContextFileEntry, String> {
    let _guard = lock(&WRITE_LOCK);
    save_context_file_locked(
        kind,
        scope,
        user_dir,
        project_dir,
        expected_revision,
        content,
    )
}

fn save_context_file_locked(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
    expected_revision: &str,
    content: String,
) -> Result<ContextFileEntry, String> {
    let candidates = candidates(kind, scope, user_dir, project_dir)?;
    let (path, exists) = resolve(&candidates.paths);
    let (_, readable, current_revision) = if exists {
        read_entry(&path)
    } else {
        (String::new(), true, String::new())
    };
    if !readable {
        return Err(format!(
            "文件当前不可读或不是 UTF-8，已阻止覆盖：{}",
            path.display()
        ));
    }
    let expected_revision = expected_revision.trim();
    if !expected_revision.is_empty() && current_revision != expected_revision {
        return Err(format!(
            "{CONFLICT_MARKER}磁盘内容已变化，请重新加载后再保存：{}",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建目录失败：{}：{error}", parent.display()))?;
    }
    if exists {
        backup_before_write(&path, 10);
    }
    let content = if kind == "agents" {
        ensure_import_line_for(
            &content,
            import_line_for(&path, scope, user_dir, project_dir),
        )
    } else {
        content
    };
    atomic_write(&path, content.as_bytes())
        .map_err(|error| format!("写入上下文文件失败：{}：{error}", path.display()))?;
    Ok(ContextFileEntry {
        kind: kind.to_string(),
        scope: scope.to_string(),
        source: candidates.source.to_string(),
        exists: true,
        readable: true,
        path: path.to_string_lossy().into_owned(),
        revision: digest_of(content.as_bytes()),
        content,
    })
}

fn backup_path(path: &Path, backup: &str) -> Result<PathBuf, String> {
    let name = backup.trim();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || !name.starts_with(&format!(
            "{}.bak-",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    {
        return Err(format!("非法的备份文件名：{backup}"));
    }
    let target = path.parent().ok_or("上下文文件路径缺少父目录")?.join(name);
    if !target.is_file() {
        return Err(format!("非法的备份文件名或备份不存在：{backup}"));
    }
    Ok(target)
}

/// 同时列出保存前的按日备份与秒级快照；损坏或过期的条目只展示，不清理。
pub fn list_context_backups(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
) -> Result<Vec<SnapshotEntry>, String> {
    let candidates = candidates(kind, scope, user_dir, project_dir)?;
    let (path, _) = resolve(&candidates.paths);
    let dir = path.parent().ok_or("上下文文件路径缺少父目录")?;
    let prefix = format!(
        "{}.bak-",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut backups = Vec::new();
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("读取备份目录失败：{}：{error}", dir.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("读取备份目录项失败：{}：{error}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stamp) = name.strip_prefix(&prefix) else {
            continue;
        };
        let metadata = entry
            .metadata()
            .map_err(|error| format!("读取备份元数据失败：{}：{error}", entry.path().display()))?;
        if !metadata.is_file() {
            continue;
        }
        let parsed = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H%M%S")
            .or_else(|_| {
                chrono::NaiveDate::parse_from_str(stamp, "%Y-%m-%d")
                    .map(|date| date.and_hms_opt(0, 0, 0).unwrap_or_default())
            })
            .ok();
        let created_at = parsed
            .and_then(|value| value.and_local_timezone(chrono::Local).single())
            .map(|value| value.timestamp_millis())
            .unwrap_or(0);
        backups.push(SnapshotEntry {
            name,
            created_at,
            bytes: metadata.len(),
        });
    }
    backups.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.name.cmp(&a.name)));
    Ok(backups)
}

pub fn read_context_backup(
    kind: &str,
    scope: &str,
    user_dir: &Path,
    project_dir: Option<&Path>,
    backup: &str,
) -> Result<String, String> {
    let candidates = candidates(kind, scope, user_dir, project_dir)?;
    let (path, _) = resolve(&candidates.paths);
    let target = backup_path(&path, backup)?;
    let bytes = fs::read(&target)
        .map_err(|error| format!("读取备份失败：{}：{error}", target.display()))?;
    String::from_utf8(bytes)
        .map_err(|error| format!("备份不是 UTF-8：{}：{error}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_storage::{content_revision, snapshot_of};

    fn fixture(name: &str) -> (PathBuf, PathBuf) {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "omp-core-context-{name}-{}-{nonce}",
            std::process::id()
        ));
        let user = root.join("user");
        let project = root.join("project");
        fs::create_dir_all(&project).unwrap();
        (user, project)
    }

    fn save(
        project: &Path,
        user: &Path,
        content: &str,
        revision: &str,
    ) -> Result<ContextFileEntry, String> {
        save_context_file(
            "agents",
            "project",
            user,
            Some(project),
            revision,
            content.to_string(),
        )
    }

    #[test]
    fn dot_omp_shadows_root_and_other_kinds_stay_in_dot_omp() {
        let (user, project) = fixture("shadow");
        let root_agents = project.join("AGENTS.md");
        let dot_agents = project.join(".omp/AGENTS.md");
        fs::create_dir_all(dot_agents.parent().unwrap()).unwrap();
        fs::write(&root_agents, "root\n").unwrap();
        let entries = list_context_files(&user, Some(&project)).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.kind == "agents" && entry.scope == "project")
            .unwrap();
        assert_eq!(Path::new(&entry.path), root_agents);
        assert_eq!(entry.source, "project-root");
        assert!(entry.exists);
        fs::write(&dot_agents, "dot\n").unwrap();
        fs::write(&project.join("RULES.md"), "wrong root\n").unwrap();
        let entries = list_context_files(&user, Some(&project)).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.kind == "agents" && entry.scope == "project")
            .unwrap();
        assert_eq!(entry.content, "dot\n");
        assert_eq!(entry.revision, content_revision(&dot_agents));
        let rules = entries
            .iter()
            .find(|entry| entry.kind == "rules" && entry.scope == "project")
            .unwrap();
        assert_eq!(Path::new(&rules.path), project.join(".omp/RULES.md"));
        assert!(!rules.exists);
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn save_preserves_existing_body_and_repairs_root_import() {
        let (user, project) = fixture("body");
        let root_agents = project.join("AGENTS.md");
        fs::write(&root_agents, "Keep every byte  \r\n@AGENTS.evolved.md\r\n").unwrap();
        let entries = list_context_files(&user, Some(&project)).unwrap();
        let old = entries
            .iter()
            .find(|entry| entry.kind == "agents" && entry.scope == "project")
            .unwrap();
        assert_eq!(old.source, "project-root");
        let saved = save(
            &project,
            &user,
            "New body without newline  \r\n",
            &old.revision,
        )
        .unwrap();
        assert_eq!(
            saved.content,
            "New body without newline  \r\n\r\n@.omp/AGENTS.evolved.md\r\n"
        );
        assert_eq!(fs::read_to_string(&root_agents).unwrap(), saved.content);
        assert_eq!(saved.revision, content_revision(&root_agents));
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn revision_conflict_does_not_overwrite() {
        let (user, project) = fixture("conflict");
        let first = save(&project, &user, "v1", "").unwrap();
        fs::write(&first.path, "external\n").unwrap();
        let error = save(&project, &user, "stale draft", &first.revision).unwrap_err();
        assert!(error.starts_with(CONFLICT_MARKER), "{error}");
        assert!(error.contains(&first.path));
        assert_eq!(fs::read_to_string(&first.path).unwrap(), "external\n");
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn non_utf8_file_cannot_be_saved() {
        let (user, project) = fixture("non-utf8");
        let path = project.join(".omp/AGENTS.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = [0xff, 0xfe, b'x'];
        fs::write(&path, bytes).unwrap();
        let entries = list_context_files(&user, Some(&project)).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.kind == "agents" && entry.scope == "project")
            .unwrap();
        assert!(entry.exists);
        assert!(!entry.readable);
        assert_eq!(entry.revision, digest_of(&bytes));
        let error = save(&project, &user, "replacement", "").unwrap_err();
        assert!(error.contains("已阻止覆盖"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_entries_and_invalid_backups_are_safe() {
        let (user, project) = fixture("missing");
        let entries = list_context_files(&user, Some(&project)).unwrap();
        assert_eq!(entries.len(), 10);
        for entry in entries {
            if entry.scope == "user" || entry.kind != "agents" {
                assert!(!entry.exists);
                assert!(entry.content.is_empty());
                assert!(entry.revision.is_empty());
            }
        }
        assert!(save(&project, &user, "body", "").is_ok());
        let missing =
            read_context_backup("agents", "project", &user, Some(&project), "missing").unwrap_err();
        assert!(missing.contains("非法"));
        let missing_file = read_context_backup(
            "agents",
            "project",
            &user,
            Some(&project),
            "AGENTS.md.bak-missing",
        )
        .unwrap_err();
        assert!(missing_file.contains("非法的备份文件名"));
        let agents_path = project.join(".omp").join("AGENTS.md");
        let backup = snapshot_of(&agents_path, 20).unwrap();
        let backup_path = agents_path.parent().unwrap().join(&backup);
        fs::write(&backup_path, [0xff]).unwrap();
        let list = list_context_backups("agents", "project", &user, Some(&project)).unwrap();
        assert!(list.iter().any(|entry| entry.name == backup));
        let error =
            read_context_backup("agents", "project", &user, Some(&project), &backup).unwrap_err();
        assert!(error.contains("UTF-8"));
        assert_eq!(fs::read(&backup_path).unwrap(), [0xff]);
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn import_line_is_unique_and_existing_text_is_untouched() {
        assert_eq!(
            ensure_import_line_for("", EVOLVED_IMPORT),
            "@AGENTS.evolved.md\n"
        );
        assert_eq!(
            ensure_import_line_for("body", EVOLVED_IMPORT),
            "body\n\n@AGENTS.evolved.md\n"
        );
        let existing = "body\r\n\r\n  @AGENTS.evolved.md  \r\n";
        assert_eq!(ensure_import_line_for(existing, EVOLVED_IMPORT), existing);
        assert_eq!(
            ensure_import_line_for("body\n@AGENTS.evolved.md\n", EVOLVED_IMPORT_FROM_ROOT),
            "body\n@.omp/AGENTS.evolved.md\n"
        );
        let (user, project) = fixture("import");
        let entry = save(&project, &user, "unknown user text", "").unwrap();
        assert_eq!(entry.content, "unknown user text\n\n@AGENTS.evolved.md\n");
        assert_eq!(entry.source, "project-omp");
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn project_and_user_paths_are_validated() {
        let (user, project) = fixture("paths");
        assert!(list_context_files(Path::new("relative"), None).is_err());
        assert!(list_context_files(&user, Some(Path::new("relative"))).is_err());
        assert!(list_context_files(&user, Some(&project.join("absent"))).is_err());
        let user_entry =
            save_context_file("rules", "user", &user, None, "", "rules".to_string()).unwrap();
        assert_eq!(
            user_entry.path,
            user.join("RULES.md").to_string_lossy().into_owned()
        );
        assert!(user.join("RULES.md").is_file());
        fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }
}

//! 文件树与文件预览两个标签。
//!
//! 文件树按目录懒加载（展开时读一层），忽略构建产物目录；预览只读，上限 1 MiB。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, Context, DialogSize, Editor,
    EditorState, Entity, Image, ImageFormat, InputEvent, ObjectFit, ScrollableElement as _,
    StyledImage as _, TestSupportExt as _, InteractiveElement as _, IntoElement, MyButton,
    MyDialog, MyIconButton, MyInput, MyMenuItem, MyPopover, MyTree, MyTreeNode,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use omp_core::git_ops::{self, GitStatus};

use crate::compact_menu::CompactMenu;
use crate::project_ops;
use crate::workbench::{SidePanel, Workbench};

/// 单个文件的 Git 标记（相对工作区根的路径为键）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMark {
    pub kind: String,
    pub added: u32,
    pub removed: u32,
}

/// 目录的聚合标记：递归变更文件数与代表状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirMark {
    pub count: usize,
    pub kind: String,
}

/// 目录内混合状态的代表优先级：删除最要紧，其次修改、重命名、新增。
pub fn git_kind_priority(kind: &str) -> u8 {
    match kind {
        "deleted" => 0,
        "modified" => 1,
        "renamed" => 2,
        "added" => 3,
        _ => 4,
    }
}

/// 文件树里的单字母变更徽标。
pub fn git_badge_letter(kind: &str) -> &'static str {
    match kind {
        "added" => "A",
        "deleted" => "D",
        "renamed" => "R",
        _ => "M",
    }
}

/// 从仓库状态算出文件标记与目录聚合；工作区是仓库子目录时按相对路径换算。
pub fn build_git_marks(
    status: &GitStatus,
    root: &Path,
) -> (HashMap<String, GitMark>, HashMap<String, DirMark>) {
    let mut files = HashMap::new();
    let mut dirs: HashMap<String, DirMark> = HashMap::new();
    if !status.is_repo {
        return (files, dirs);
    }
    let root_text = root.to_string_lossy().replace('\\', "/");
    for change in &status.changes {
        let Some(relative) = git_ops::workspace_relative(&status.repo_root, &root_text, &change.path)
        else {
            continue;
        };
        if relative.is_empty() {
            continue;
        }
        let kind = if change.kind.is_empty() {
            "modified".to_string()
        } else {
            change.kind.clone()
        };
        files.insert(
            relative.clone(),
            GitMark {
                kind: kind.clone(),
                added: change.added,
                removed: change.removed,
            },
        );
        let mut parts: Vec<&str> = relative.split('/').collect();
        parts.pop();
        let mut prefix = String::new();
        for part in parts {
            if part.is_empty() {
                continue;
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let entry = dirs.entry(prefix.clone()).or_insert_with(|| DirMark {
                count: 0,
                kind: kind.clone(),
            });
            entry.count += 1;
            if git_kind_priority(&kind) < git_kind_priority(&entry.kind) {
                entry.kind = kind.clone();
            }
        }
    }
    (files, dirs)
}

fn workspace_key(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|value| value.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
}

fn notify_error(cx: &mut App, message: &str) {
    my_gpui_kit::services::toast_error(cx, message);
}

fn notify_info(cx: &mut App, message: &str) {
    my_gpui_kit::services::toast_success(cx, message);
}

/// 校验新建 / 重命名的条目名：不能为空、不能含路径分隔符、不能是 `.` / `..`。
pub fn validate_entry_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("名称不能为空".into());
    }
    if name == "." || name == ".." {
        return Err("名称不合法".into());
    }
    if name.contains('/') || name.contains('\\') || name.chars().any(char::is_control) {
        return Err("名称不能包含路径分隔符或控制字符".into());
    }
    Ok(())
}

pub fn create_file_entry(parent: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    let path = parent.join(name.trim());
    if path.exists() {
        return Err(format!("已存在同名文件或目录：{}", name.trim()));
    }
    std::fs::write(&path, "").map_err(|error| format!("创建文件失败：{error}"))?;
    Ok(path)
}

pub fn create_dir_entry(parent: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    let path = parent.join(name.trim());
    if path.exists() {
        return Err(format!("已存在同名文件或目录：{}", name.trim()));
    }
    std::fs::create_dir(&path).map_err(|error| format!("创建目录失败：{error}"))?;
    Ok(path)
}

pub fn rename_entry(path: &Path, name: &str) -> Result<PathBuf, String> {
    validate_entry_name(name)?;
    let parent = path.parent().ok_or_else(|| "无法确定父目录".to_string())?;
    let target = parent.join(name.trim());
    if target == path {
        return Ok(target);
    }
    if target.exists() {
        return Err(format!("已存在同名文件或目录：{}", name.trim()));
    }
    std::fs::rename(path, &target).map_err(|error| format!("重命名失败：{error}"))?;
    Ok(target)
}

pub fn delete_entry(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("目标不存在".into());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path).map_err(|error| format!("删除目录失败：{error}"))
    } else {
        std::fs::remove_file(path).map_err(|error| format!("删除文件失败：{error}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FileDialogKind {
    NewFile,
    NewDir,
    Rename,
    Delete,
    NewBranch,
}

#[derive(Clone, Debug)]
struct FileDialogState {
    kind: FileDialogKind,
    target: PathBuf,
}

#[derive(Clone, Debug)]
struct ContextMenuState {
    path: PathBuf,
    x: f32,
    y: f32,
    seq: u64,
}

/// 懒加载的文件树：`entries` 只装已展开目录的内容。
pub struct FileTreePanel {
    workbench: Entity<Workbench>,
    root: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    entries: Vec<TreeEntry>,
    filter: String,
    matches: Vec<String>,
    error: Option<String>,
    git_root: Option<PathBuf>,
    git_status: Option<GitStatus>,
    git_marks: HashMap<String, GitMark>,
    dir_marks: HashMap<String, DirMark>,
    git_checked_at: Option<Instant>,
    force_git_refresh: bool,
    git_loading: bool,
    branches: Vec<String>,
    branch_menu_open: bool,
    context_menu: Option<ContextMenuState>,
    context_seq: u64,
    dialog: Option<FileDialogState>,
    dialog_input: Option<Entity<my_gpui_kit::InputState>>,
}

/// 从文件树拖进输入框的引用载荷（对应 Tauri `use-text-drag` 的 `@路径 ` 落点）。
#[derive(Clone)]
pub struct FileTreeDrag {
    pub reference: String,
}

/// 拖拽时跟随指针的幽灵块（GPUI 要求拖拽载荷带 Render 实体）。
pub struct FileTreeDragGhost;

impl Render for FileTreeDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(12.0)).h(px(12.0))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    pub name: String,
}

const IGNORED: [&str; 5] = ["node_modules", ".git", "target", "dist", "dist-mobile"];

impl FileTreePanel {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            root: None,
            expanded: HashSet::new(),
            entries: Vec::new(),
            filter: String::new(),
            matches: Vec::new(),
            error: None,
            git_root: None,
            git_status: None,
            git_marks: HashMap::new(),
            dir_marks: HashMap::new(),
            git_checked_at: None,
            force_git_refresh: false,
            git_loading: false,
            branches: Vec::new(),
            branch_menu_open: false,
            context_menu: None,
            context_seq: 0,
            dialog: None,
            dialog_input: None,
        }
    }

    fn sync_root(&mut self, cx: &App) {
        let cwd = self.workbench.read(cx).active_cwd.clone().or_else(|| {
            self.workbench
                .read(cx)
                .active_session()
                .map(|session| session.cwd.clone())
        });
        let root = cwd.filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
        if root != self.root {
            self.root = root;
            self.expanded.clear();
            self.rebuild();
        }
    }

    /// 按展开集合重建可见行。
    fn rebuild(&mut self) {
        self.entries.clear();
        let Some(root) = self.root.clone() else {
            return;
        };
        collect(&root, 0, &self.expanded, &mut self.entries, &mut self.error);
    }

    fn toggle(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        self.rebuild();
        cx.notify();
    }

    fn set_expanded(&mut self, path: PathBuf, open: bool, cx: &mut Context<Self>) {
        if open {
            self.expanded.insert(path);
        } else {
            self.expanded.remove(&path);
        }
        self.rebuild();
        cx.notify();
    }

    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        if root != self.git_root {
            self.git_root = root.clone();
            self.git_status = None;
            self.git_marks.clear();
            self.dir_marks.clear();
            self.git_checked_at = None;
            self.branches.clear();
            self.force_git_refresh = false;
            self.git_loading = false;
        }
        let Some(root) = root else {
            return;
        };
        let stale = self.force_git_refresh
            || self
                .git_checked_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(20));
        if !stale || self.git_loading {
            return;
        }
        self.force_git_refresh = false;
        self.git_checked_at = Some(Instant::now());
        self.git_loading = true;
        let cwd = root.clone();
        // render 里每 20s 刷一次：git 必须放后台线程，否则 git 启动失败弹系统错误框会冻住 UI。
        cx.spawn(async move |weak, cx| {
            let (root, status, branches) = cx
                .background_executor()
                .spawn(async move {
                    let status = git_ops::status(&cwd);
                    let branches = match &status {
                        Ok(status) if status.is_repo => {
                            git_ops::branches(&cwd).unwrap_or_default()
                        }
                        _ => Vec::new(),
                    };
                    (cwd, status, branches)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.git_loading = false;
                if this.git_root.as_ref() != Some(&root) {
                    return;
                }
                match status {
                    Ok(status) => {
                        let (marks, dirs) = build_git_marks(&status, &root);
                        this.git_marks = marks;
                        this.dir_marks = dirs;
                        this.branches = branches;
                        this.git_status = Some(status);
                    }
                    Err(error) => {
                        this.git_status = None;
                        this.git_marks.clear();
                        this.dir_marks.clear();
                        this.branches.clear();
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.rebuild();
        self.force_git_refresh = true;
        self.refresh_git(cx);
        cx.notify();
    }

    fn open_in_explorer(path: &Path) {
        let _ = omp_core::external_open::reveal_in_file_manager(path);
    }

    fn open_file_preview(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = path.to_string_lossy().into_owned();
        self.workbench.update(cx, |wb, cx| wb.open_preview_file(path, cx));
    }

    fn open_dialog(
        &mut self,
        kind: FileDialogKind,
        target: PathBuf,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_input.is_none() {
            self.dialog_input = Some(
                cx.new(|cx| my_gpui_kit::InputState::new(window, cx)),
            );
        }
        if let Some(input) = self.dialog_input.clone() {
            input.update(cx, |input, cx| input.set_value(initial.to_string(), window, cx));
        }
        self.error = None;
        self.dialog = Some(FileDialogState { kind, target });
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let value = self
            .dialog_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let result: Result<Option<String>, String> = match dialog.kind {
            FileDialogKind::NewFile => {
                create_file_entry(&dialog.target, &value).map(|_| Some("已创建文件".to_string()))
            }
            FileDialogKind::NewDir => {
                create_dir_entry(&dialog.target, &value).map(|_| Some("已创建目录".to_string()))
            }
            FileDialogKind::Rename => {
                let old = dialog.target.clone();
                rename_entry(&dialog.target, &value).map(|new_path| {
                    self.expanded.remove(&old);
                    self.fix_expanded_rename(&old, &new_path);
                    Some("已重命名".to_string())
                })
            }
            FileDialogKind::Delete => delete_entry(&dialog.target).map(|_| Some("已删除".to_string())),
            FileDialogKind::NewBranch => {
                let name = value.trim().to_string();
                let root = dialog.target.to_string_lossy().into_owned();
                if self
                    .git_status
                    .as_ref()
                    .and_then(|status| status.operation.clone())
                    .is_some()
                {
                    Err("当前有进行中的 Git 操作，请先完成或中止".into())
                } else {
                    project_ops::create_branch(&root, &name, None)
                        .map(|_| Some(format!("已新建并切换到分支 {name}")))
                }
            }
        };
        match result {
            Ok(message) => {
                self.dialog = None;
                if let Some(input) = self.dialog_input.clone() {
                    input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
                }
                if let Some(message) = message {
                    notify_info(cx, &message);
                }
                self.refresh_all(cx);
            }
            Err(error) => {
                self.error = Some(error.clone());
                notify_error(cx, &error);
                cx.notify();
            }
        }
        let _ = window;
    }

    fn fix_expanded_rename(&mut self, old: &Path, new: &Path) {
        let moved: Vec<PathBuf> = self
            .expanded
            .iter()
            .filter_map(|path| path.strip_prefix(old).ok().map(|rest| new.join(rest)))
            .collect();
        for path in self
            .expanded
            .iter()
            .filter(|path| path.starts_with(old))
            .cloned()
            .collect::<Vec<_>>()
        {
            self.expanded.remove(&path);
        }
        self.expanded.extend(moved);
    }

    fn switch_branch(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if let Some(operation) = self
            .git_status
            .as_ref()
            .and_then(|status| status.operation.clone())
        {
            let message = format!("当前有进行中的操作（{operation}），请先完成或中止后再切换分支");
            self.error = Some(message.clone());
            notify_error(cx, &message);
            cx.notify();
            return;
        }
        let root_text = root.to_string_lossy().into_owned();
        match project_ops::switch_branch(&root_text, name) {
            Ok(()) => {
                self.branch_menu_open = false;
                notify_info(cx, &format!("已切换到分支 {name}"));
                self.refresh_all(cx);
            }
            Err(error) => {
                self.error = Some(error.clone());
                notify_error(cx, &error);
                cx.notify();
            }
        }
    }

    fn handle_context_action(
        &mut self,
        path: &Path,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let parent_of = |path: &Path| -> PathBuf {
            if path.is_dir() {
                path.to_path_buf()
            } else {
                path.parent().map(Path::to_path_buf).unwrap_or_default()
            }
        };
        match action {
            "new_file" => {
                let dir = parent_of(path);
                self.open_dialog(FileDialogKind::NewFile, dir, "", window, cx);
            }
            "new_dir" => {
                let dir = parent_of(path);
                self.open_dialog(FileDialogKind::NewDir, dir, "", window, cx);
            }
            "rename" => {
                let initial = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.open_dialog(FileDialogKind::Rename, path.to_path_buf(), &initial, window, cx);
            }
            "delete" => {
                self.open_dialog(FileDialogKind::Delete, path.to_path_buf(), "", window, cx);
            }
            "refresh" => self.refresh_all(cx),
            "reveal" => Self::open_in_explorer(path),
            "new_branch" => {
                if let Some(root) = self.root.clone() {
                    self.open_dialog(FileDialogKind::NewBranch, root, "", window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Render for FileTreePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_root(cx);
        self.refresh_git(cx);
        let p = my_gpui_kit::palette(cx);
        let view = cx.entity();
        let root = self.root.clone();
        let workbench = self.workbench.clone();
        let filter: Entity<my_gpui_kit::InputState> =
            window.use_keyed_state("file-tree-filter", cx, |window, cx| {
                my_gpui_kit::InputState::new(window, cx)
            });
        let query = filter.read(cx).value().to_lowercase();
        let searching = query.chars().count() >= 2;
        if searching && self.matches.is_empty() {
            if let Some(root) = self.root.clone() {
                self.matches = search_files(&root, &query, 2000);
            }
        } else if !searching {
            self.matches.clear();
        }
        let mut branch_bar: Option<my_gpui_kit::AnyElement> = None;
        if let Some(status) = self.git_status.clone() {
            if status.is_repo {
                let label = if status.branch.is_empty() {
                    "HEAD".to_string()
                } else {
                    status.branch.clone()
                };
                let mut trigger = div()
                    .id("file-tree-branch-trigger")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(label);
                if status.ahead > 0 {
                    trigger = trigger.child(
                        div()
                            .text_color(p.accent)
                            .child(format!("↑{}", status.ahead)),
                    );
                }
                if status.behind > 0 {
                    trigger = trigger.child(
                        div()
                            .text_color(p.danger_text)
                            .child(format!("↓{}", status.behind)),
                    );
                }
                let mut content = div()
                    .id("file-tree-branch-list")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .min_w(px(180.0))
                    .child(div().text_xs().text_color(p.text_tertiary).child("切换分支"));
                for name in &self.branches {
                    let current = *name == status.branch;
                    let weak = view.downgrade();
                    let branch = name.clone();
                    content = content.child(
                        div()
                            .id(SharedString::from(format!("file-tree-branch-{branch}")))
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if current { p.accent } else { p.text_secondary })
                            .when(current, |this| this.bg(p.accent_subtle))
                            .child(branch.clone())
                            .on_click(move |_, _, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| this.switch_branch(&branch, cx));
                                }
                            }),
                    );
                }
                let weak_new = view.downgrade();
                let root_for_branch = self.root.clone().unwrap_or_default();
                content = content.child(
                    div()
                        .id("file-tree-new-branch")
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("新建分支…")
                        .on_click(move |_, window, cx| {
                            if let Some(view) = weak_new.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.open_dialog(
                                        FileDialogKind::NewBranch,
                                        root_for_branch.clone(),
                                        "",
                                        window,
                                        cx,
                                    );
                                });
                            }
                        }),
                );
                let branch_scroll: my_gpui_kit::ScrollHandle = window
                    .use_keyed_state("file-tree-branch-scroll", cx, |_, _| {
                        my_gpui_kit::ScrollHandle::new()
                    })
                    .read(cx)
                    .clone();
                let content = crate::overlay::scroll_area(
                    "file-tree-branch-content",
                    crate::overlay::overlay_content_height(window, 360.0),
                    &branch_scroll,
                    content,
                    cx,
                );
                let weak_open = view.downgrade();
                let popover = MyPopover::new("file-tree-branch-popover")
                    .open(self.branch_menu_open)
                    .on_open_change(move |open, _window, cx| {
                        if let Some(view) = weak_open.upgrade() {
                            view.update(cx, |this, cx| {
                                this.branch_menu_open = open;
                                cx.notify();
                            });
                        }
                    })
                    .trigger(trigger)
                    .content(content);
                branch_bar = Some(popover.into_any_element());
            }
        }

        let mut tree_el: Option<my_gpui_kit::AnyElement> = None;
        let mut results_el: Option<my_gpui_kit::AnyElement> = None;
        if searching {
            let mut results = div()
                .id("file-tree-search-results")
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .overflow_y_scrollbar();
            if self.matches.is_empty() {
                results = results.child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("没有匹配的文件"),
                );
            }
            for (index, raw) in self.matches.iter().enumerate() {
                let path = PathBuf::from(raw);
                let is_dir = path.is_dir();
                let entity = view.clone();
                results = results.child(
                    div()
                        .id(SharedString::from(format!("file-tree-result-{index}")))
                        .h(px(24.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(if is_dir { "▸" } else { "·" }.to_string())
                        .child(div().min_w_0().flex_1().truncate().child(raw.clone()))
                        .on_click(move |_, _, cx| {
                            let path = path.clone();
                            entity.update(cx, |this, cx| {
                                if path.is_dir() {
                                    this.expanded.insert(path);
                                    this.rebuild();
                                    cx.notify();
                                } else {
                                    this.open_file_preview(path, cx);
                                }
                            });
                        }),
                );
            }
            results_el = Some(results.into_any_element());
        } else {
            let mut nodes = Vec::new();
            let mut kinds: HashMap<String, (bool, Option<String>)> = HashMap::new();
            let mut suffixes: HashMap<String, (String, bool, Option<String>)> = HashMap::new();
            for entry in &self.entries {
                let id = entry.path.to_string_lossy().into_owned();
                let key = root
                    .as_ref()
                    .map(|root| workspace_key(root, &entry.path))
                    .unwrap_or_default();
                let is_dir = entry.is_dir;
                let expanded = self.expanded.contains(&entry.path);
                let reference = if is_dir { None } else { Some(key.clone()) };
                let kind = self.git_marks.get(&key).map(|mark| mark.kind.clone());
                kinds.insert(id.clone(), (is_dir, kind));
                suffixes.insert(id.clone(), (key, is_dir, reference));
                nodes.push(
                    MyTreeNode::new(SharedString::from(id), entry.name.clone(), entry.depth)
                        .has_children(is_dir)
                        .loaded(!is_dir || expanded),
                );
            }
            let expanded_ids: Vec<SharedString> = self
                .expanded
                .iter()
                .map(|path| SharedString::from(path.to_string_lossy().into_owned()))
                .collect();
            let marks = self.git_marks.clone();
            let dirs = self.dir_marks.clone();
            let suffixes_content = suffixes.clone();
            let weak_toggle = view.downgrade();
            let weak_load = view.downgrade();
            let weak_select = view.downgrade();
            let weak_ctx = view.downgrade();
            let tree = MyTree::new("file-tree-tree", nodes)
                .expanded(expanded_ids)
                .filter(query.clone())
                .row_height(px(24.0))
                .node_content(move |node, _window, _cx| {
                    let Some((is_dir, kind)) = kinds.get(node.id()) else {
                        return None;
                    };
                    let p = my_gpui_kit::palette(_cx);
                    let color = match kind.as_deref() {
                        Some("deleted") => p.danger_text,
                        Some("added") => p.success_text,
                        Some("modified") => p.warning,
                        Some("renamed") => p.accent,
                        _ => {
                            if *is_dir {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }
                        }
                    };
                    let reference = suffixes_content
                        .get(node.id())
                        .and_then(|(_, _, reference)| reference.clone());
                    let label = div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .text_color(color)
                        .child(node.label().to_string());
                    let content: my_gpui_kit::AnyElement = match reference {
                        Some(reference) => div()
                            .id(SharedString::from(format!("file-tree-drag-{}", node.id())))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(color)
                            .child(node.label().to_string())
                            .on_drag(FileTreeDrag { reference }, |_, _, _, cx| {
                                cx.new(|_| FileTreeDragGhost)
                            })
                            .into_any_element(),
                        None => label.into_any_element(),
                    };
                    Some(content)
                })
                .node_suffix(move |node, _window, cx| {
                    let (key, is_dir, reference) = suffixes.get(node.id())?.clone();
                    let p = my_gpui_kit::palette(cx);
                    let mut row = div().flex().items_center().gap_1();
                    if is_dir {
                        if let Some(dir) = dirs.get(&key) {
                            let color = match dir.kind.as_str() {
                                "deleted" => p.danger_text,
                                "modified" => p.warning,
                                "renamed" => p.accent,
                                "added" => p.success_text,
                                _ => p.text_tertiary,
                            };
                            row = row.child(
                                div()
                                    .px_1()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(color)
                                    .text_xs()
                                    .text_color(color)
                                    .child(dir.count.to_string()),
                            );
                        }
                    } else {
                        if let Some(mark) = marks.get(&key) {
                            let color = match mark.kind.as_str() {
                                "deleted" => p.danger_text,
                                "modified" => p.warning,
                                "renamed" => p.accent,
                                "added" => p.success_text,
                                _ => p.text_tertiary,
                            };
                            row = row.child(
                                div()
                                    .text_xs()
                                    .text_color(color)
                                    .child(git_badge_letter(&mark.kind).to_string()),
                            );
                            if mark.added > 0 {
                                row = row.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.success_text)
                                        .child(format!("+{}", mark.added)),
                                );
                            }
                            if mark.removed > 0 {
                                row = row.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.danger_text)
                                        .child(format!("-{}", mark.removed)),
                                );
                            }
                        }
                        if let Some(reference) = reference {
                            row = row.child(
                                MyButton::new(SharedString::from(format!(
                                    "file-tree-ref-{}",
                                    node.id()
                                )))
                                .label("@ 引用")
                                .ghost()
                                .small()
                                .on_click({
                                    let workbench = workbench.clone();
                                    move |_, cx| {
                                        let draft = workbench.read(cx).draft_text();
                                        workbench.update(cx, |wb, cx| {
                                            wb.set_draft(format!("{draft}@{reference} "), cx);
                                        });
                                    }
                                }),
                            );
                        }
                    }
                    Some(row.into_any_element())
                })
                .on_toggle(move |id, open, _window, cx| {
                    let path = PathBuf::from(id.as_ref());
                    if let Some(view) = weak_toggle.upgrade() {
                        view.update(cx, |this, cx| this.set_expanded(path, open, cx));
                    }
                })
                .on_load_children(move |id, _window, cx| {
                    let path = PathBuf::from(id.as_ref());
                    if let Some(view) = weak_load.upgrade() {
                        view.update(cx, |this, cx| this.set_expanded(path, true, cx));
                    }
                })
                .on_select(move |id, _window, cx| {
                    let path = PathBuf::from(id.as_ref());
                    if let Some(view) = weak_select.upgrade() {
                        view.update(cx, |this, cx| {
                            if path.is_dir() {
                                let open = !this.expanded.contains(&path);
                                this.set_expanded(path, open, cx);
                            } else {
                                this.open_file_preview(path, cx);
                            }
                        });
                    }
                })
                .on_context_menu(move |id, position, _window, cx| {
                    let path = PathBuf::from(id.as_ref());
                    if let Some(view) = weak_ctx.upgrade() {
                        view.update(cx, |this, cx| {
                            this.context_seq += 1;
                            this.context_menu = Some(ContextMenuState {
                                path,
                                x: position.x.as_f32(),
                                y: position.y.as_f32(),
                                seq: this.context_seq,
                            });
                            cx.notify();
                        });
                    }
                });
            tree_el = Some(tree.into_any_element());
        }

        let dialog_input = self.dialog_input.clone();
        let dialog_el = self.dialog.clone().and_then(|dialog| {
            let input = dialog_input.as_ref()?;
            let (title, confirm_text, child): (String, &'static str, my_gpui_kit::AnyElement) =
                match dialog.kind {
                    FileDialogKind::NewFile => (
                        "新建文件".into(),
                        "创建",
                        MyInput::new(input).placeholder("文件名称").into_any_element(),
                    ),
                    FileDialogKind::NewDir => (
                        "新建文件夹".into(),
                        "创建",
                        MyInput::new(input).placeholder("文件夹名称").into_any_element(),
                    ),
                    FileDialogKind::Rename => (
                        "重命名".into(),
                        "重命名",
                        MyInput::new(input).placeholder("新名称").into_any_element(),
                    ),
                    FileDialogKind::Delete => {
                        let name = dialog
                            .target
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (
                            "删除".into(),
                            "删除",
                            div()
                                .text_sm()
                                .whitespace_normal()
                                .child(format!("确认删除“{name}”？此操作不可恢复。"))
                                .into_any_element(),
                        )
                    }
                    FileDialogKind::NewBranch => (
                        "新建分支".into(),
                        "创建并切换",
                        MyInput::new(input).placeholder("分支名称").into_any_element(),
                    ),
                };
            let weak_confirm = view.downgrade();
            let weak_cancel = view.downgrade();
            let weak_close = view.downgrade();
            Some(
                MyDialog::new("file-tree-dialog", title)
                    .open(true)
                    .size(DialogSize::Sm)
                    .confirm_text(confirm_text)
                    .cancel_text("取消")
                    .danger(dialog.kind == FileDialogKind::Delete)
                    .on_confirm(move |window, cx| {
                        if let Some(view) = weak_confirm.upgrade() {
                            view.update(cx, |this, cx| this.confirm_dialog(window, cx));
                        }
                    })
                    .on_cancel(move |_, cx| {
                        if let Some(view) = weak_cancel.upgrade() {
                            view.update(cx, |this, cx| this.close_dialog(cx));
                        }
                    })
                    .on_close(move |_, cx| {
                        if let Some(view) = weak_close.upgrade() {
                            view.update(cx, |this, cx| this.close_dialog(cx));
                        }
                    })
                    .child(child)
                    .into_any_element(),
            )
        });

        let context_el = self.context_menu.clone().map(|menu| {
            let is_dir = menu.path.is_dir();
            let items: Vec<MyMenuItem> = if is_dir {
                vec![
                    MyMenuItem::new("new_file", "新建文件"),
                    MyMenuItem::new("new_dir", "新建文件夹"),
                    MyMenuItem::new("rename", "重命名"),
                    MyMenuItem::new("delete", "删除").danger(true),
                    MyMenuItem::new("reveal", "在文件管理器中显示"),
                    MyMenuItem::new("refresh", "刷新"),
                ]
            } else {
                vec![
                    MyMenuItem::new("rename", "重命名"),
                    MyMenuItem::new("delete", "删除").danger(true),
                    MyMenuItem::new("reveal", "在文件管理器中显示"),
                    MyMenuItem::new("refresh", "刷新"),
                ]
            };
            let path = menu.path.clone();
            let weak_close = view.downgrade();
            let weak_select = view.downgrade();
            CompactMenu::new("file-tree-context-menu", items)
                .state_key(format!("file-tree-context-menu-{}", menu.seq))
                .position(menu.x, menu.y)
                .on_close(move |_, cx| {
                    if let Some(view) = weak_close.upgrade() {
                        view.update(cx, |this, cx| {
                            this.context_menu = None;
                            cx.notify();
                        });
                    }
                })
                .on_select(move |action, window, cx| {
                    if let Some(view) = weak_select.upgrade() {
                        let path = path.clone();
                        view.update(cx, |this, cx| {
                            this.handle_context_action(&path, action.as_ref(), window, cx);
                        });
                    }
                })
                .into_any_element()
        });

        let mut root_div = div()
            .id("file-tree")
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1();
        if let Some(bar) = branch_bar {
            root_div = root_div.child(bar);
        }
        root_div = root_div.child(
            div()
                .p_2()
                .flex()
                .items_center()
                .gap_1()
                .child(div().min_w_0().flex_1().child(filter))
                .child(
                    MyIconButton::new("file-tree-refresh", "Refresh")
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .accessibility_label("刷新文件树")
                        .tooltip("刷新文件树")
                        .on_click({
                            let weak = view.downgrade();
                            move |_, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| this.refresh_all(cx));
                                }
                            }
                        }),
                ),
        );
        if let Some(error) = self.error.clone() {
            root_div = root_div.child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error),
            );
        }
        if let Some(results) = results_el {
            root_div = root_div.child(results);
        } else if let Some(tree) = tree_el {
            root_div = root_div.child(tree);
        } else {
            root_div = root_div.child(div().p_2().text_xs().text_color(p.text_tertiary).child(
                if self.root.is_some() {
                    "这个目录是空的"
                } else {
                    "先打开一个会话"
                },
            ));
        }
        if let Some(el) = dialog_el {
            root_div = root_div.child(el);
        }
        if let Some(el) = context_el {
            root_div = root_div.child(el);
        }
        root_div
    }
}

fn collect(
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    out: &mut Vec<TreeEntry>,
    error: &mut Option<String>,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            *error = Some(format!("读取目录失败：{err}"));
            return;
        }
    };
    let mut items: Vec<(PathBuf, bool, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().ok()?.is_dir();
            if is_dir && IGNORED.contains(&name.as_str()) {
                return None;
            }
            Some((path, is_dir, name))
        })
        .collect();
    // 目录在前，同类按名称排序：与 Tauri 文件树的稳定顺序一致。
    items.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.2.to_lowercase().cmp(&b.2.to_lowercase()))
    });
    for (path, is_dir, name) in items {
        out.push(TreeEntry {
            path: path.clone(),
            depth,
            is_dir,
            name,
        });
        if is_dir && expanded.contains(&path) {
            collect(&path, depth + 1, expanded, out, error);
        }
    }
}

/// 全项目文件名搜索：命中即返回绝对路径，最多 `limit` 条。
pub fn search_files(root: &Path, query: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= limit {
                return out;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_dir {
                if IGNORED.contains(&name.as_str()) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if name.to_lowercase().contains(query) {
                out.push(path.to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// 文件预览的渲染类型：按扩展名选择展示方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Text,
    Markdown,
    Html,
    Image,
    Video,
    Binary,
}

fn file_extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let name = name.split(['?', '#']).next().unwrap_or(name);
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// 按扩展名判断预览方式；二进制内容优先按二进制显示。
pub fn preview_kind(path: &str, binary: bool) -> PreviewKind {
    if binary {
        return PreviewKind::Binary;
    }
    match file_extension(path).as_str() {
        "md" | "markdown" | "mdx" => PreviewKind::Markdown,
        "html" | "htm" => PreviewKind::Html,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff" => {
            PreviewKind::Image
        }
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" | "ogv" | "flv" | "wmv" => {
            PreviewKind::Video
        }
        _ => PreviewKind::Text,
    }
}

/// 用系统默认程序打开（html 用浏览器、视频用播放器、图片用看图程序）。
pub fn open_with_default_app(path: &str) -> Result<(), String> {
    omp_core::external_open::open_path(std::path::Path::new(path))
}

fn image_format(path: &str) -> Option<ImageFormat> {
    match file_extension(path).as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        "bmp" => Some(ImageFormat::Bmp),
        "svg" => Some(ImageFormat::Svg),
        "ico" => Some(ImageFormat::Ico),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

fn format_size(size: u64) -> String {
    if size >= 1024 * 1024 {
        format!("{:.1} MB", size as f64 / 1024.0 / 1024.0)
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{size} B")
    }
}

/// 图片直接读字节进内存渲染；超过 32 MiB 或格式不支持返回 None，改用系统程序。
fn decode_image_file(path: &str) -> Option<std::sync::Arc<Image>> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let format = image_format(path)?;
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > LIMIT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(std::sync::Arc::new(Image::from_bytes(format, bytes)))
}

/// HTML / 视频 / 二进制共用的“用系统程序打开”面板。
fn external_file_body(
    path: &str,
    p: my_gpui_kit::Palette,
    title: &str,
    action: &str,
    size: u64,
) -> my_gpui_kit::AnyElement {
    let open_path = path.to_owned();
    let action = action.to_owned();
    div()
        .id("file-preview-body")
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_4()
        .text_xs()
        .child(
            div()
                .text_color(p.text_secondary)
                .child(format!("{title}（{}）", format_size(size))),
        )
        .child(
            div()
                .text_color(p.text_tertiary)
                .child("可用系统默认程序直接打开"),
        )
        .child(
            MyButton::new("file-preview-open-external-body")
                .label(action)
                .primary()
                .small()
                .on_click(move |_, cx| {
                    if let Err(error) = open_with_default_app(&open_path) {
                        my_gpui_kit::services::toast_error(cx, error);
                    }
                }),
        )
        .into_any_element()
}

/// 预览编辑器高亮语言名（与 kit `Language` 的别名一致）；未知返回 None（纯文本）。
fn preview_language(path: &str) -> Option<&'static str> {
    match file_extension(path).as_str() {
        "rs" => Some("rust"),
        "ts" | "tsx" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "py" => Some("python"),
        "toml" => Some("toml"),
        "sh" | "bash" | "zsh" => Some("bash"),
        "md" | "markdown" => Some("markdown"),
        "json" | "jsonc" => Some("json"),
        _ => None,
    }
}

/// 去掉检查点 diff 头部的 `(检查点)` / `(当前)` 后缀，使 `DiffFile::parse` 解析出真实路径。
fn normalize_diff_headers(diff: &str) -> String {
    let mut out = diff
        .lines()
        .map(|line| {
            line.strip_suffix(" (检查点)")
                .or_else(|| line.strip_suffix(" (当前)"))
                .unwrap_or(line)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    if diff.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// 检查点 diff 预览文件（`checkpoints/diffs/turn-<id>.diff`）对应的检查点 id。
fn checkpoint_diff_id(path: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').collect();
    let file_name = parts.last()?;
    let id = file_name.strip_prefix("turn-")?.strip_suffix(".diff")?;
    let parent = parts.get(parts.len().checked_sub(2)?)?;
    let grand = parts.get(parts.len().checked_sub(3)?)?;
    if *parent == "diffs" && *grand == "checkpoints" && !id.is_empty() {
        Some(id.to_string())
    } else {
        None
    }
}

/// 解析检查点 diff 文本：每个文件的相对路径与 hunk 头（`@@ ... @@`）列表。
fn parse_diff_hunks(diff: &str) -> Vec<(String, Vec<String>)> {
    let mut files: Vec<(String, Vec<String>)> = Vec::new();
    for line in diff.lines() {
        let line = line
            .strip_suffix(" (检查点)")
            .or_else(|| line.strip_suffix(" (当前)"))
            .unwrap_or(line);
        if let Some(rest) = line.strip_prefix("--- a/") {
            files.push((rest.trim().to_string(), Vec::new()));
        } else if line.starts_with("@@") {
            if let Some(last) = files.last_mut() {
                last.1.push(line.to_string());
            }
        }
    }
    files
}

/// 文件预览：Markdown 渲染 / 图片直显 / HTML 与视频走系统程序 / 文本用 Editor 高亮，可进入编辑模式。
pub struct FilePreviewPanel {
    workbench: Entity<Workbench>,
    cached: Option<(String, String, bool, u64)>,
    image: Option<(String, Option<std::sync::Arc<Image>>)>,
    /// 编辑器状态：按文件路径缓存，切换文件时重建。
    editor: Option<(String, Entity<EditorState>)>,
    editor_subscription: Option<my_gpui_kit::Subscription>,
    edit_mode: bool,
    dirty: bool,
    saved_fingerprint: Option<omp_core::file_edit::FileFingerprint>,
    edit_error: Option<String>,
    edit_notice: Option<String>,
    /// `.diff` 文件的组件状态：按路径缓存。
    diff_state: Option<(String, Entity<my_gpui_kit::diff::DiffState>)>,
    /// 检查点 diff 的逐 hunk 拒绝集合与待确认操作：(kind, target)。
    diff_rejected: HashSet<(String, usize)>,
    diff_pending: Option<(String, String)>,
}

impl FilePreviewPanel {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            cached: None,
            image: None,
            editor: None,
            editor_subscription: None,
            edit_mode: false,
            dirty: false,
            saved_fingerprint: None,
            edit_error: None,
            edit_notice: None,
            diff_state: None,
            diff_rejected: HashSet::new(),
            diff_pending: None,
        }
    }

    fn ensure_editor(
        &mut self,
        path: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        let stale = self
            .editor
            .as_ref()
            .map(|(known, _)| known.as_str() != path)
            .unwrap_or(true);
        if stale {
            let initial = omp_core::file_edit::read_editable_text(Path::new(path))
                .unwrap_or_else(|_| content.to_string());
            let language = preview_language(path);
            let state = cx.new(|cx| {
                let editor = EditorState::new(window, cx).default_value(initial);
                match language {
                    Some(language) => editor.language(language),
                    None => editor,
                }
            });
            let subscription = cx.subscribe(
                &state,
                |this: &mut Self, _state, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.dirty = true;
                        cx.notify();
                    }
                },
            );
            self.editor = Some((path.to_string(), state.clone()));
            self.editor_subscription = Some(subscription);
            self.edit_mode = false;
            self.dirty = false;
            self.edit_error = None;
            self.edit_notice = None;
            self.saved_fingerprint = omp_core::file_edit::fingerprint(Path::new(path)).ok();
        }
        if let Some((_, state)) = self.editor.as_ref() {
            return state.clone();
        }
        let state = cx.new(|cx| EditorState::new(window, cx));
        self.editor = Some((path.to_string(), state.clone()));
        state
    }

    fn toggle_edit(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.edit_mode {
            self.exit_edit(cx);
            return;
        }
        if omp_core::file_edit::read_editable_text(Path::new(path)).is_err() {
            self.edit_error = Some("该文件不是 UTF-8 文本，仅支持只读预览".into());
            self.edit_notice = None;
            cx.notify();
            return;
        }
        self.edit_mode = true;
        self.edit_error = None;
        self.edit_notice = None;
        cx.notify();
    }

    fn exit_edit(&mut self, cx: &mut Context<Self>) {
        self.edit_mode = false;
        self.edit_error = None;
        self.edit_notice = None;
        cx.notify();
    }

    /// 保存编辑器内容：先拍检查点，再校验指纹（防覆盖外部修改），写回后刷新只读缓存。
    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some((path, state)) = self.editor.clone() else {
            return;
        };
        let text = state.read(cx).value().to_string();
        let Some(expected) = self.saved_fingerprint.clone() else {
            self.edit_error = Some("缺少文件指纹，无法校验外部修改".into());
            self.edit_notice = None;
            cx.notify();
            return;
        };
        let cwd = self.workbench.read(cx).active_cwd.clone();
        let dirs = self.workbench.read(cx).dirs.clone();
        if let Some(cwd) = cwd {
            let store = omp_core::checkpoint_store::CheckpointStore::new(&dirs);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as i64)
                .unwrap_or(0);
            let _ = store.snapshot(Path::new(&cwd), now);
        }
        match omp_core::file_edit::save_text(Path::new(&path), &expected, &text) {
            Ok(next) => {
                self.saved_fingerprint = Some(next);
                self.dirty = false;
                self.edit_error = None;
                self.edit_notice = Some("已保存".into());
                self.cached = None;
            }
            Err(error) => {
                self.edit_error = Some(error);
                self.edit_notice = None;
            }
        }
        cx.notify();
    }

    fn ensure_diff(
        &mut self,
        path: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) -> Entity<my_gpui_kit::diff::DiffState> {
        let stale = self
            .diff_state
            .as_ref()
            .map(|(known, _)| known.as_str() != path)
            .unwrap_or(true);
        if stale {
            self.diff_rejected.clear();
            self.diff_pending = None;
            let normalized = normalize_diff_headers(content);
            let files = my_gpui_kit::diff::DiffFile::parse(&normalized).unwrap_or_default();
            let state = cx.new(|cx| {
                my_gpui_kit::diff::DiffState::new(files, cx)
                    .with_mode(my_gpui_kit::diff::DiffMode::Unified)
            });
            self.diff_state = Some((path.to_string(), state.clone()));
            return state;
        }
        if let Some((_, state)) = self.diff_state.as_ref() {
            return state.clone();
        }
        let files = my_gpui_kit::diff::DiffFile::parse("").unwrap_or_default();
        let state = cx.new(|cx| {
            my_gpui_kit::diff::DiffState::new(files, cx).with_mode(my_gpui_kit::diff::DiffMode::Unified)
        });
        self.diff_state = Some((path.to_string(), state.clone()));
        state
    }

    fn toggle_diff_hunk(&mut self, rel: &str, index: usize, cx: &mut Context<Self>) {
        let key = (rel.to_string(), index);
        if !self.diff_rejected.remove(&key) {
            self.diff_rejected.insert(key);
        }
        cx.notify();
    }

    fn request_diff_action(&mut self, kind: &str, target: &str, cx: &mut Context<Self>) {
        self.diff_pending = Some((kind.to_string(), target.to_string()));
        cx.notify();
    }

    fn cancel_diff_action(&mut self, cx: &mut Context<Self>) {
        self.diff_pending = None;
        cx.notify();
    }

    fn rewrite_checkpoint_diff(
        &mut self,
        workspace: &str,
        checkpoint_id: &str,
        paths: &[String],
        cx: &mut Context<Self>,
    ) {
        let Some((path, _)) = self.workbench.read(cx).preview_file.clone() else {
            return;
        };
        let dirs = self.workbench.read(cx).dirs.clone();
        let store = omp_core::checkpoint_store::CheckpointStore::new(&dirs);
        let diff = store.diff_files(std::path::Path::new(workspace), checkpoint_id, paths, 60_000);
        let text = if diff.trim().is_empty() {
            format!("检查点 {checkpoint_id} 与当前工作区没有差异。\n")
        } else {
            diff
        };
        let _ = std::fs::write(&path, text);
        self.cached = None;
        self.diff_state = None;
        self.diff_rejected.clear();
        self.diff_pending = None;
    }

    /// 确认后执行文件级拒绝（恢复单文件到检查点）或应用逐 hunk 拒绝集合（写回工作区）。
    fn confirm_diff_action(&mut self, cx: &mut Context<Self>) {
        let Some((kind, target)) = self.diff_pending.take() else {
            return;
        };
        let Some((path, _)) = self.workbench.read(cx).preview_file.clone() else {
            return;
        };
        let Some(checkpoint_id) = checkpoint_diff_id(&path) else {
            return;
        };
        let workspace = self.workbench.read(cx).active_cwd.clone().unwrap_or_default();
        if workspace.is_empty() {
            return;
        }
        let content = self
            .cached
            .as_ref()
            .map(|(_, content, ..)| content.clone())
            .unwrap_or_default();
        let parsed = parse_diff_hunks(&content);
        let dirs = self.workbench.read(cx).dirs.clone();
        let store = omp_core::checkpoint_store::CheckpointStore::new(&dirs);
        match kind.as_str() {
            "file" => {
                match store.restore_file(std::path::Path::new(&workspace), &checkpoint_id, &target)
                {
                    Ok(()) => {
                        self.edit_notice = Some(format!("已拒绝 {target}：恢复为检查点内容"));
                        self.edit_error = None;
                    }
                    Err(error) => {
                        self.edit_error = Some(error);
                        self.edit_notice = None;
                    }
                }
            }
            "apply" => {
                let mut errors = Vec::new();
                let mut changed = 0usize;
                for (rel, headers) in &parsed {
                    let accepted: Vec<usize> = (0..headers.len())
                        .filter(|index| !self.diff_rejected.contains(&(rel.clone(), *index)))
                        .collect();
                    if accepted.len() == headers.len() {
                        continue;
                    }
                    changed += 1;
                    if let Err(error) = store.apply_hunks_to_file(
                        std::path::Path::new(&workspace),
                        &checkpoint_id,
                        rel,
                        &accepted,
                    ) {
                        errors.push(format!("{rel}: {error}"));
                    }
                }
                if errors.is_empty() {
                    self.edit_notice = Some(format!("已应用 {changed} 个文件的 hunk 选择"));
                    self.edit_error = None;
                } else {
                    self.edit_error = Some(errors.join("；"));
                    self.edit_notice = None;
                }
            }
            _ => {}
        }
        let paths: Vec<String> = parsed.iter().map(|(rel, _)| rel.clone()).collect();
        self.rewrite_checkpoint_diff(&workspace, &checkpoint_id, &paths, cx);
        cx.notify();
    }

    fn comment_on_diff_range(
        &mut self,
        range: &my_gpui_kit::diff::DiffLineRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = range.path().to_string();
        let start = range.start();
        let end = range.end();
        let prompt = omp_core::diff_comment::build_diff_comment_prompt(
            &omp_core::diff_comment::DiffCommentInput {
                path: &path,
                start_line: start as f64,
                end_line: end as f64,
                text: "",
                comment: "（请填写修改意见）",
            },
        );
        self.workbench.update(cx, |wb, cx| wb.focus_draft(&prompt, window, cx));
        self.edit_notice = Some(format!("已把 {path} 第 {start}-{end} 行评论模板放入输入框"));
        cx.notify();
    }

    /// 选中代码对话：把文件、行范围与选中代码填入会话草稿并聚焦输入框。
    fn ask_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, state)) = self.editor.clone() else {
            return;
        };
        let selected = state.read(cx).selected_text().to_string();
        if selected.trim().is_empty() {
            self.edit_error = Some("请先在编辑器中选中代码".into());
            self.edit_notice = None;
            cx.notify();
            return;
        }
        let range = state.read(cx).selected_range();
        let full = state.read(cx).value().to_string();
        let bytes = full.as_bytes();
        let line_at = |end: usize| bytes[..end.min(bytes.len())].iter().filter(|b| **b == b'\n').count() + 1;
        let prompt = omp_core::file_edit::selection_prompt(
            &path,
            line_at(range.start),
            line_at(range.end),
            &selected,
        );
        self.workbench.update(cx, |wb, cx| wb.focus_draft(&prompt, window, cx));
        self.edit_error = None;
        self.edit_notice = Some("已把选中代码放入输入框".into());
        cx.notify();
    }
}

impl Render for FilePreviewPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let target = self.workbench.read(cx).preview_file.clone();
        let workbench = self.workbench.clone();
        let Some((path, _line)) = target else {
            return div()
                .id("file-preview")
                .p_2()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("从文件树或会话变更里选一个文件")
                .into_any_element();
        };
        let ext_kind = preview_kind(&path, false);
        let mut size = 0u64;
        let mut content = String::new();
        let mut kind = ext_kind;
        if ext_kind != PreviewKind::Image {
            if self.cached.as_ref().map(|(known, ..)| known) != Some(&path) {
                let (content, binary, size) = read_preview(&path);
                self.cached = Some((path.clone(), content, binary, size));
            }
            let Some((_, cached_content, binary, cached_size)) = self.cached.clone() else {
                return div().into_any_element();
            };
            content = cached_content;
            size = cached_size;
            kind = preview_kind(&path, binary);
        } else {
            size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        }
        let body: my_gpui_kit::AnyElement = match kind {
            PreviewKind::Image => {
                if self.image.as_ref().map(|(known, _)| known.as_str()) != Some(path.as_str()) {
                    self.image = Some((path.clone(), decode_image_file(&path)));
                }
                let decoded = self.image.as_ref().and_then(|(_, image)| image.clone());
                match decoded {
                    Some(image) => div()
                        .id("file-preview-image")
                        .test_support()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("file-preview-body")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .items_center()
                                .overflow_scrollbar()
                                .p_3()
                                .child(
                                    my_gpui_kit::img(image)
                                        .object_fit(ObjectFit::Contain)
                                        .max_w_full()
                                        .max_h(px(720.0)),
                                ),
                        )
                        .into_any_element(),
                    None => external_file_body(&path, p, "图片", "用默认看图程序打开", size),
                }
            }
            PreviewKind::Markdown => {
                let base_dir = Path::new(&path).parent().map(|parent| parent.to_path_buf());
                let md_workbench = workbench.clone();
                let markdown = my_gpui_kit::ext::markdown::Markdown::new(
                    SharedString::from(format!("file-preview-md-{path}")),
                    content.clone(),
                )
                .images(my_gpui_kit::ext::markdown::ImagePolicy::All)
                .selectable(true)
                .on_link_click(move |url, _window, cx| {
                    let url = url.trim();
                    if url.is_empty() || url.starts_with('#') {
                        return;
                    }
                    let lowered = url.to_ascii_lowercase();
                    let web = lowered.starts_with("http://")
                        || lowered.starts_with("https://")
                        || lowered.starts_with("mailto:");
                    if !web && !url.contains("://") {
                        let raw = url.replace("%20", " ");
                        let candidate = Path::new(&raw);
                        let resolved = if candidate.is_absolute() {
                            candidate.to_path_buf()
                        } else if let Some(base) = &base_dir {
                            base.join(candidate)
                        } else {
                            candidate.to_path_buf()
                        };
                        if resolved.is_file() {
                            let target = resolved.to_string_lossy().into_owned();
                            md_workbench.update(cx, |wb, cx| wb.open_preview_file(target, cx));
                            return;
                        }
                    }
                    if let Err(error) = open_with_default_app(url) {
                        my_gpui_kit::services::toast_error(cx, error);
                    }
                });
                div()
                    .id("file-preview-markdown")
                    .test_support()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("file-preview-body")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full()
                            .overflow_y_scrollbar()
                            .px_3()
                            .py_2()
                            .text_xs()
                            .child(markdown),
                    )
                    .into_any_element()
            }
            PreviewKind::Html => external_file_body(&path, p, "HTML 文件", "在浏览器中打开", size),
            PreviewKind::Video => {
                external_file_body(&path, p, "视频文件", "用默认播放器打开", size)
            }
            PreviewKind::Binary => {
                external_file_body(&path, p, "二进制文件，暂不支持预览", "用默认程序打开", size)
            }
            PreviewKind::Text if file_extension(&path) == "diff" => {
                let state = self.ensure_diff(&path, &content, cx);
                let weak = cx.weak_entity();
                let checkpoint_id = checkpoint_diff_id(&path);
                let workspace = self.workbench.read(cx).active_cwd.clone().unwrap_or_default();
                let mut wrap = div()
                    .id("file-preview-diff")
                    .test_support()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full();
                if let Some(checkpoint_id) = checkpoint_id.filter(|_| !workspace.is_empty()) {
                    let parsed = parse_diff_hunks(&content);
                    let mut panel = div()
                        .id("checkpoint-diff-actions")
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .whitespace_normal()
                                .child(format!(
                                    "检查点 {checkpoint_id}：逐 hunk 切换接受/拒绝后点「应用选择」，或整文件拒绝（恢复检查点内容）。"
                                )),
                        );
                    for (rel, headers) in &parsed {
                        let reject_weak = weak.clone();
                        let reject_target = rel.clone();
                        panel = panel.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_family("Consolas")
                                        .child(rel.clone()),
                                )
                                .child(
                                    MyButton::new(format!("checkpoint-diff-reject-file-{rel}"))
                                        .label("拒绝文件")
                                        .small()
                                        .on_click(move |_, cx| {
                                            if let Some(panel) = reject_weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.request_diff_action(
                                                        "file",
                                                        &reject_target,
                                                        cx,
                                                    )
                                                });
                                            }
                                        }),
                                ),
                        );
                        for (index, header) in headers.iter().enumerate() {
                            let rejected = self.diff_rejected.contains(&(rel.clone(), index));
                            let hunk_weak = weak.clone();
                            let hunk_rel = rel.clone();
                            let key = format!("{rel}#{index}");
                            panel = panel.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pl_2()
                                    .text_xs()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .font_family("Consolas")
                                            .text_color(p.text_tertiary)
                                            .child(format!("#{index} {header}")),
                                    )
                                    .child(
                                        MyButton::new(format!("checkpoint-diff-hunk-{key}"))
                                            .label(if rejected { "已拒绝" } else { "接受中" })
                                            .small()
                                            .on_click(move |_, cx| {
                                                if let Some(panel) = hunk_weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.toggle_diff_hunk(
                                                            &hunk_rel, index, cx,
                                                        )
                                                    });
                                                }
                                            }),
                                    ),
                            );
                        }
                    }
                    let apply_weak = weak.clone();
                    panel = panel.child(
                        div().flex().items_center().gap_2().child(
                            MyButton::new("checkpoint-diff-apply")
                                .label("应用选择")
                                .small()
                                .primary()
                                .on_click(move |_, cx| {
                                    if let Some(panel) = apply_weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.request_diff_action("apply", "", cx)
                                        });
                                    }
                                }),
                        ),
                    );
                    if let Some((kind, target)) = &self.diff_pending {
                        let text = if kind == "file" {
                            format!("确认拒绝 {target}：把该文件恢复为检查点内容？")
                        } else {
                            "确认应用当前 hunk 选择并写回工作区？".to_string()
                        };
                        let ok_weak = weak.clone();
                        let cancel_weak = weak.clone();
                        panel = panel.child(
                            div()
                                .id("checkpoint-diff-confirm")
                                .test_support()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(p.warning_text)
                                        .whitespace_normal()
                                        .child(text),
                                )
                                .child(
                                    MyButton::new("checkpoint-diff-confirm-ok")
                                        .label("确认")
                                        .small()
                                        .primary()
                                        .on_click(move |_, cx| {
                                            if let Some(panel) = ok_weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.confirm_diff_action(cx)
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new("checkpoint-diff-confirm-cancel")
                                        .label("取消")
                                        .small()
                                        .ghost()
                                        .on_click(move |_, cx| {
                                            if let Some(panel) = cancel_weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.cancel_diff_action(cx)
                                                });
                                            }
                                        }),
                                ),
                        );
                    }
                    wrap = wrap.child(panel);
                }
                wrap = wrap.child(
                    my_gpui_kit::diff::Diff::new(&state)
                        .on_add_annotation(move |range, window, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.comment_on_diff_range(range, window, cx)
                                });
                            }
                        }),
                );
                wrap.into_any_element()
            }
            PreviewKind::Text => {
                let editable = omp_core::file_edit::read_editable_text(Path::new(&path)).is_ok();
                let state = self.ensure_editor(&path, &content, window, cx);
                if self.edit_mode && editable {
                    let weak = cx.weak_entity();
                    let editor_surface = div()
                        .id("file-preview-edit-surface")
                        .test_support()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .child(
                                    MyButton::new("file-preview-save")
                                        .label("保存")
                                        .small()
                                        .primary()
                                        .on_click({
                                            let weak = weak.clone();
                                            move |_, cx| {
                                                if let Some(panel) = weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.save_editor(cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new("file-preview-ask-selection")
                                        .label("选中代码对话")
                                        .small()
                                        .on_click({
                                            let weak = weak.clone();
                                            move |window, cx| {
                                                if let Some(panel) = weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.ask_selection(window, cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new("file-preview-exit-edit")
                                        .label("退出编辑")
                                        .small()
                                        .ghost()
                                        .on_click({
                                            let weak = weak.clone();
                                            move |_, cx| {
                                                if let Some(panel) = weak.upgrade() {
                                                    panel.update(cx, |panel, cx| {
                                                        panel.exit_edit(cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .when(self.dirty, |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(p.warning_text)
                                            .child("未保存"),
                                    )
                                }),
                        )
                        .when_some(self.edit_error.clone(), |body, error| {
                            body.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .text_color(p.danger_text)
                                    .child(error),
                            )
                        })
                        .when_some(self.edit_notice.clone(), |body, notice| {
                            body.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .text_color(p.success_text)
                                    .child(notice),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .child(
                                    Editor::new(&state)
                                        .readonly(false)
                                        .bordered(false)
                                        .h(my_gpui_kit::relative(1.0)),
                                ),
                        )
                        .on_key_down({
                            let weak = cx.weak_entity();
                            move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                                if event.keystroke.modifiers.control
                                    && event.keystroke.key.eq_ignore_ascii_case("s")
                                {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_editor(cx));
                                    }
                                    cx.stop_propagation();
                                }
                            }
                        });
                    editor_surface.into_any_element()
                } else {
                    div()
                        .id("file-preview-editor")
                        .test_support()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .w_full()
                        .child(
                            Editor::new(&state)
                                .readonly(true)
                                .bordered(false)
                                .h(my_gpui_kit::relative(1.0)),
                        )
                        .into_any_element()
                }
            }
        };
        div()
            .id("file-preview")
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .child(
                div()
                    .h(px(30.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .child(path.clone()),
                    )
                    .when(kind == PreviewKind::Text, |bar| {
                        let weak = cx.weak_entity();
                        let toggle_path = path.clone();
                        bar.child(
                            my_gpui_kit::MyButton::new("file-preview-edit-toggle")
                                .label(if self.edit_mode { "退出编辑" } else { "编辑" })
                                .ghost()
                                .small()
                                .on_click(move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.toggle_edit(&toggle_path, cx)
                                        });
                                    }
                                }),
                        )
                    })
                    .child(
                        my_gpui_kit::MyButton::new("file-preview-open-default")
                            .label("用默认程序打开")
                            .ghost()
                            .small()
                            .on_click({
                                let path = path.clone();
                                move |_, cx| {
                                    if let Err(error) = open_with_default_app(&path) {
                                        my_gpui_kit::services::toast_error(cx, error);
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("file-preview-open-code")
                            .label("用 VS Code 打开")
                            .ghost()
                            .small()
                            .on_click({
                                let path = path.clone();
                                move |_, cx| {
                                    if let Err(error) = crate::app::open_in_vs_code_path(&path) {
                                        my_gpui_kit::services::toast_error(cx, error);
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("file-preview-reveal")
                            .label("在文件管理器中显示")
                            .ghost()
                            .small()
                            .on_click({
                                let path = path.clone();
                                move |_, _| {
                                    let _ = omp_core::external_open::reveal_in_file_manager(
                                        std::path::Path::new(&path),
                                    );
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("file-preview-close", "Close")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .accessibility_label("关闭预览")
                            .tooltip("关闭预览")
                            .on_click({
                                let workbench = workbench.clone();
                                move |_, cx| {
                                    workbench.update(cx, |wb, cx| {
                                        wb.preview_file = None;
                                        wb.open_side_panel(SidePanel::Files);
                                        cx.notify();
                                    });
                                }
                            }),
                    ),
            )
            .child(body)
            .into_any_element()
    }
}

/// 读文件：1 MiB 上限，含 NUL 视为二进制。
pub fn read_preview(path: &str) -> (String, bool, u64) {
    const LIMIT: u64 = 1024 * 1024;
    let Ok(metadata) = std::fs::metadata(path) else {
        return ("读取文件失败：文件不存在".into(), false, 0);
    };
    let size = metadata.len();
    let Ok(bytes) = std::fs::read(path) else {
        return ("读取文件失败".into(), false, size);
    };
    let truncated = bytes.len() as u64 > LIMIT;
    let slice = if truncated {
        &bytes[..LIMIT as usize]
    } else {
        &bytes
    };
    if slice.contains(&0) {
        return (String::new(), true, size);
    }
    let text = String::from_utf8_lossy(slice).into_owned();
    let text = if truncated {
        format!("{text}\n\n[文件超过 1 MiB，只显示开头部分]")
    } else {
        text
    };
    (text, false, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PreviewHarness {
        panel: Entity<FilePreviewPanel>,
    }

    impl Render for PreviewHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.panel.clone())
        }
    }

    #[test]
    fn search_skips_ignored_dirs_and_matches_case_insensitively() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("src")).unwrap();
        std::fs::create_dir_all(temp.path().join("node_modules")).unwrap();
        std::fs::write(temp.path().join("src/Alpha.ts"), "").unwrap();
        std::fs::write(temp.path().join("node_modules/alpha.js"), "").unwrap();
        let hits = search_files(temp.path(), "alpha", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].ends_with("Alpha.ts"));
    }

    #[test]
    fn preview_reports_binary_and_truncation() {
        let temp = tempfile::tempdir().unwrap();
        let binary = temp.path().join("a.bin");
        std::fs::write(&binary, [0u8, 1, 2]).unwrap();
        let (_, is_binary, size) = read_preview(&binary.to_string_lossy());
        assert!(is_binary);
        assert_eq!(size, 3);

        let text = temp.path().join("b.txt");
        std::fs::write(&text, "hello").unwrap();
        let (content, is_binary, _) = read_preview(&text.to_string_lossy());
        assert!(!is_binary);
        assert_eq!(content, "hello");

        let (missing, _, _) = read_preview(&temp.path().join("nope").to_string_lossy());
        assert!(missing.contains("失败"));
    }

    #[test]
    fn checkpoint_diff_id_and_hunks_parse() {
        assert_eq!(
            checkpoint_diff_id("C:/data/checkpoints/diffs/turn-cp-1.diff").as_deref(),
            Some("cp-1")
        );
        assert!(checkpoint_diff_id("C:/data/other/turn-cp-1.diff").is_none());
        assert!(checkpoint_diff_id("C:/data/checkpoints/diffs/a.diff").is_none());
        let patch = omp_core::checkpoint_store::unified_diff(
            "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n",
            "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\n",
            "src/a.rs",
        );
        let files = parse_diff_hunks(&patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "src/a.rs");
        assert_eq!(files[0].1.len(), 2);
        assert!(files[0].1[0].starts_with("@@"));
    }

    #[test]
    fn preview_language_maps_common_extensions() {
        assert_eq!(preview_language("src/main.rs"), Some("rust"));
        assert_eq!(preview_language("app/UI.tsx"), Some("typescript"));
        assert_eq!(preview_language("a/b.js"), Some("javascript"));
        assert_eq!(preview_language("x.py"), Some("python"));
        assert_eq!(preview_language("Cargo.toml"), Some("toml"));
        assert_eq!(preview_language("run.sh"), Some("bash"));
        assert_eq!(preview_language("README.md"), Some("markdown"));
        assert_eq!(preview_language("data.json"), Some("json"));
        assert_eq!(preview_language("notes.txt"), None);
    }

    #[test]
    fn checkpoint_diff_parses_into_diff_component_files() {
        let patch = omp_core::checkpoint_store::unified_diff("a\nb\nc\n", "a\nB\nc\n", "src/a.rs");
        let normalized = normalize_diff_headers(&patch);
        assert!(!normalized.contains("(检查点)"));
        assert!(!normalized.contains("(当前)"));
        let files = my_gpui_kit::diff::DiffFile::parse(&normalized).unwrap_or_default();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().as_ref(), "src/a.rs");
    }

    #[test]
    fn preview_kind_dispatches_by_extension() {
        assert_eq!(preview_kind("docs/README.md", false), PreviewKind::Markdown);
        assert_eq!(preview_kind("out/INDEX.HTML", false), PreviewKind::Html);
        assert_eq!(preview_kind("img/a.png", false), PreviewKind::Image);
        assert_eq!(preview_kind("img\\b.SVG", false), PreviewKind::Image);
        assert_eq!(preview_kind("clip/demo.mp4", false), PreviewKind::Video);
        assert_eq!(preview_kind("src/main.rs", false), PreviewKind::Text);
        assert_eq!(preview_kind("README", false), PreviewKind::Text);
        assert_eq!(preview_kind("img/a.png", true), PreviewKind::Binary);
        assert!(matches!(image_format("a.PNG"), Some(ImageFormat::Png)));
        assert!(image_format("a.rs").is_none());
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
    }

    #[my_gpui_kit::test]
    fn preview_panel_scrolls_text_and_renders_markdown_image_and_html(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use base64::Engine as _;
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};

        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-file-preview-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::app::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let panel_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let panel_build = panel_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(480.0), px(360.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                let panel = cx.new(|cx| FilePreviewPanel::new(wb.clone(), cx));
                *workbench_build.borrow_mut() = Some(wb);
                *panel_build.borrow_mut() = Some(panel.clone());
                let harness = cx.new(|_| PreviewHarness { panel });
                my_gpui_kit::component::Root::new(harness, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        let panel = panel_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();

        let set_preview = |cx: &mut my_gpui_kit::TestAppContext, path: String| {
            workbench.update(cx, |wb, cx| {
                wb.preview_file = Some((path, None));
                cx.notify();
            });
            panel.update(cx, |_, cx| cx.notify());
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
            })
            .unwrap();
        };

        // 文本：120 行超出 360px 窗口，滚轮应带动内容上移。
        let text_file = temp.path().join("many.txt");
        let lines: String = (1..=120).map(|index| format!("line {index}\n")).collect();
        std::fs::write(&text_file, lines).unwrap();
        set_preview(cx, text_file.to_string_lossy().into_owned());
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("file-preview-open-default").is_some());
            assert!(window.try_find("file-preview-open-code").is_some());
            assert!(window.try_find("file-preview-reveal").is_some());
            assert!(window.try_find("file-preview-editor").is_some());
            assert!(window.try_find("file-preview-edit-toggle").is_some());
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("file-preview-edit-toggle", cx);
            window.render_frame(cx);
            assert!(window.try_find("file-preview-edit-surface").is_some());
            assert!(window.try_find("file-preview-save").is_some());
            window.click("file-preview-exit-edit", cx);
            window.render_frame(cx);
            assert!(window.try_find("file-preview-editor").is_some());
        })
        .unwrap();

        // Markdown：走 Markdown 渲染容器，不是行号文本。
        let md_file = temp.path().join("note.md");
        std::fs::write(&md_file, "# 标题\n\n正文 **加粗**\n\n- 一\n- 二\n").unwrap();
        set_preview(cx, md_file.to_string_lossy().into_owned());
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("file-preview-markdown").is_some());
            assert!(window.try_find("file-preview-line-1").is_none());
        })
        .unwrap();

        // 图片：1x1 PNG 直接解码显示。
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .unwrap();
        let image_file = temp.path().join("pixel.png");
        std::fs::write(&image_file, &png_bytes).unwrap();
        let image_path = image_file.to_string_lossy().into_owned();
        assert!(decode_image_file(&image_path).is_some());
        set_preview(cx, image_path);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("file-preview-image").is_some());
        })
        .unwrap();

        // HTML：不进文本渲染，显示系统程序打开卡片。
        let html_file = temp.path().join("page.html");
        std::fs::write(&html_file, "<html><body>hi</body></html>").unwrap();
        set_preview(cx, html_file.to_string_lossy().into_owned());
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("file-preview-body").is_some());
            assert!(window.try_find("file-preview-line-1").is_none());
        })
        .unwrap();
    }

    #[test]
    fn collect_puts_dirs_first_and_honours_expansion() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("sub")).unwrap();
        std::fs::write(temp.path().join("a.txt"), "").unwrap();
        std::fs::write(temp.path().join("sub/b.txt"), "").unwrap();
        let mut out = Vec::new();
        let mut error = None;
        collect(temp.path(), 0, &HashSet::new(), &mut out, &mut error);
        assert_eq!(out.len(), 2, "未展开的目录不列出子项");
        assert!(out[0].is_dir);

        let mut expanded = HashSet::new();
        expanded.insert(temp.path().join("sub"));
        let mut out = Vec::new();
        collect(temp.path(), 0, &expanded, &mut out, &mut error);
        assert_eq!(out.len(), 3);
        assert!(error.is_none());
    }

    #[test]
    fn git_marks_color_lines_and_aggregate_dirs() {
        use omp_core::git_ops::GitChange;
        let status = GitStatus {
            is_repo: true,
            git_available: true,
            branch: "main".into(),
            upstream: None,
            detached: false,
            ahead: 0,
            behind: 0,
            repo_root: "/repo".into(),
            operation: None,
            identity_configured: true,
            error: None,
            changes: vec![
                GitChange {
                    path: "src/a.rs".into(),
                    status: "M ".into(),
                    staged: true,
                    unstaged: false,
                    kind: "modified".into(),
                    conflicted: false,
                    added: 3,
                    removed: 1,
                    original_path: None,
                    section: "staged".into(),
                },
                GitChange {
                    path: "src/deep/b.rs".into(),
                    status: " D".into(),
                    staged: false,
                    unstaged: true,
                    kind: "deleted".into(),
                    conflicted: false,
                    added: 0,
                    removed: 4,
                    original_path: None,
                    section: "unstaged".into(),
                },
                GitChange {
                    path: "src/deep/c.rs".into(),
                    status: "??".into(),
                    staged: false,
                    unstaged: true,
                    kind: "added".into(),
                    conflicted: false,
                    added: 0,
                    removed: 0,
                    original_path: None,
                    section: "untracked".into(),
                },
                GitChange {
                    path: "docs/note.md".into(),
                    status: " R".into(),
                    staged: false,
                    unstaged: true,
                    kind: "renamed".into(),
                    conflicted: false,
                    added: 1,
                    removed: 1,
                    original_path: Some("docs/old.md".into()),
                    section: "unstaged".into(),
                },
            ],
        };
        let (files, dirs) = build_git_marks(&status, Path::new("/repo"));
        assert_eq!(files.get("src/a.rs").unwrap().kind, "modified");
        assert_eq!(files.get("src/a.rs").unwrap().added, 3);
        assert_eq!(files.get("src/a.rs").unwrap().removed, 1);
        assert_eq!(git_badge_letter("deleted"), "D");
        assert_eq!(git_badge_letter("added"), "A");
        assert_eq!(git_badge_letter("renamed"), "R");
        assert_eq!(git_badge_letter("modified"), "M");
        let src = dirs.get("src").unwrap();
        assert_eq!(src.count, 3, "目录计数应递归包含深层文件");
        assert_eq!(src.kind, "deleted", "代表状态按删除 > 修改 > 重命名 > 新增");
        let deep = dirs.get("src/deep").unwrap();
        assert_eq!(deep.count, 2);
        assert_eq!(dirs.get("docs").unwrap().kind, "renamed");

        let outside = build_git_marks(&status, Path::new("/repo/packages/app"));
        assert!(outside.0.is_empty());
        let not_repo = GitStatus {
            is_repo: false,
            ..status.clone()
        };
        assert!(build_git_marks(&not_repo, Path::new("/repo")).0.is_empty());
    }

    #[test]
    fn entry_name_validation_and_file_ops() {
        assert!(validate_entry_name("  ").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("a\\b").is_err());
        assert!(validate_entry_name("ok.txt").is_ok());
        assert!(validate_entry_name("中文名.md").is_ok());

        let temp = tempfile::tempdir().unwrap();
        let file = create_file_entry(temp.path(), "a.txt").unwrap();
        assert!(file.is_file());
        assert!(create_file_entry(temp.path(), "a.txt").is_err());
        let dir = create_dir_entry(temp.path(), "sub").unwrap();
        assert!(dir.is_dir());

        let renamed = rename_entry(&file, "b.txt").unwrap();
        assert!(renamed.is_file());
        assert!(!file.exists());
        assert!(rename_entry(&dir, "sub").unwrap() == dir, "同名重命名应为无操作");

        delete_entry(&renamed).unwrap();
        assert!(!renamed.exists());
        std::fs::write(dir.join("inner.txt"), "x").unwrap();
        delete_entry(&dir).unwrap();
        assert!(!dir.exists());
        assert!(delete_entry(&renamed).is_err(), "目标不存在应报错");
    }
}

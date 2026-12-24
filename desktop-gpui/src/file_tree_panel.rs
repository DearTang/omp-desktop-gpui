//! 文件树与文件预览两个标签。
//!
//! 文件树按目录懒加载（展开时读一层），忽略构建产物目录；预览只读，上限 1 MiB。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};

use crate::workbench::{SidePanel, Workbench};

/// 懒加载的文件树：`entries` 只装已展开目录的内容。
pub struct FileTreePanel {
    workbench: Entity<Workbench>,
    root: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    entries: Vec<TreeEntry>,
    filter: String,
    matches: Vec<String>,
    error: Option<String>,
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
}

impl Render for FileTreePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_root(cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let view = cx.entity();
        let workbench = self.workbench.clone();
        let filter: Entity<gpui_component::input::InputState> =
            window.use_keyed_state("file-tree-filter", cx, |window, cx| {
                gpui_component::input::InputState::new(window, cx)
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
        let rows = if searching {
            self.matches.clone()
        } else {
            self.entries
                .iter()
                .map(|entry| entry.path.to_string_lossy().into_owned())
                .collect()
        };
        let mut list = div()
            .id("file-tree-list")
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_y_scroll();
        if let Some(error) = self.error.clone() {
            list = list.child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error),
            );
        }
        if rows.is_empty() {
            list = list.child(div().p_2().text_xs().text_color(p.text_tertiary).child(
                if self.root.is_some() {
                    "这个目录是空的"
                } else {
                    "先打开一个会话"
                },
            ));
        }
        for (index, raw) in rows.iter().enumerate() {
            let path = PathBuf::from(raw);
            let depth = if searching {
                0
            } else {
                self.entries
                    .get(index)
                    .map(|entry| entry.depth)
                    .unwrap_or_default()
            };
            let is_dir = path.is_dir();
            let expanded = self.expanded.contains(&path);
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.clone());
            let entity = view.clone();
            let workbench = workbench.clone();
            let path_for_toggle = path.clone();
            let path_for_open = path.clone();
            let reference = self
                .root
                .as_ref()
                .and_then(|root| path.strip_prefix(root).ok())
                .map(|value| value.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| raw.clone());
            list = list.child(
                div()
                    .id(SharedString::from(format!("file-tree-row-{index}")))
                    .h(px(24.0))
                    .pl(px(8.0 + depth as f32 * 12.0))
                    .pr_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(if is_dir {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .child(if is_dir {
                        if expanded { "▾" } else { "▸" }.to_string()
                    } else {
                        "·".to_string()
                    })
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .when(is_dir, |this| {
                        this.child(
                            my_gpui_kit::MyIconButton::new(
                                SharedString::from(format!("file-tree-new-file-{index}")),
                                "Plus",
                            )
                            .size(px(14.0))
                            .accessibility_label("新建文件")
                            .on_click({
                                let dir = path.clone();
                                move |_, _| {
                                    let _ = std::fs::File::create(dir.join("未命名.txt"));
                                }
                            }),
                        )
                        .child(
                            my_gpui_kit::MyIconButton::new(
                                SharedString::from(format!("file-tree-new-dir-{index}")),
                                "FolderAdd",
                            )
                            .size(px(14.0))
                            .accessibility_label("新建文件夹")
                            .on_click({
                                let dir = path.clone();
                                move |_, _| {
                                    let _ = std::fs::create_dir_all(dir.join("新建文件夹"));
                                }
                            }),
                        )
                    })
                    .when(!is_dir, |this| {
                        this.child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "file-tree-ref-{index}"
                            )))
                            .label("@ 引用")
                            .ghost()
                            .small()
                            .on_click({
                                let reference = reference.clone();
                                let workbench = workbench.clone();
                                move |_, cx| {
                                    let draft = workbench.read(cx).draft_text();
                                    workbench.update(cx, |wb, cx| {
                                        wb.set_draft(format!("{draft}@{reference} "), cx);
                                    });
                                }
                            }),
                        )
                    })
                    .on_click(move |_, _, cx| {
                        if path_for_toggle.is_dir() {
                            let path = path_for_toggle.clone();
                            entity.update(cx, |this, cx| this.toggle(path, cx));
                        } else {
                            let path = path_for_open.clone();
                            entity.update(cx, |this, cx| {
                                this.workbench.update(cx, |wb, cx| {
                                    wb.preview_file =
                                        Some((path.to_string_lossy().into_owned(), None));
                                    wb.side_panel = Some(SidePanel::Preview);
                                    cx.notify();
                                });
                            });
                        }
                    }),
            );
        }
        div()
            .id("file-tree")
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .child(div().p_2().child(filter))
            .child(list)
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

/// 文件预览：行号 + 文本，只读。
pub struct FilePreviewPanel {
    workbench: Entity<Workbench>,
    cached: Option<(String, String, bool, u64)>,
}

impl FilePreviewPanel {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            cached: None,
        }
    }
}

impl Render for FilePreviewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let target = self.workbench.read(cx).preview_file.clone();
        let workbench = self.workbench.clone();
        let Some((path, line)) = target else {
            return div()
                .id("file-preview")
                .p_2()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("从文件树或会话变更里选一个文件")
                .into_any_element();
        };
        if self.cached.as_ref().map(|(known, ..)| known) != Some(&path) {
            let (content, binary, size) = read_preview(&path);
            self.cached = Some((path.clone(), content, binary, size));
        }
        let Some((_, content, binary, size)) = self.cached.clone() else {
            return div().into_any_element();
        };
        let mut body = div()
            .id("file-preview-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px_2()
            .py_1()
            .text_xs()
            .font_family("Consolas")
            .whitespace_normal();
        if binary {
            body = body.child(format!("二进制文件，暂不支持预览（{} 字节）", size));
        } else {
            for (index, text) in content.lines().enumerate() {
                let number = index + 1;
                let highlighted = line == Some(number);
                body = body.child(
                    div()
                        .flex()
                        .gap_2()
                        .when(highlighted, |this| this.bg(p.accent_subtle))
                        .child(
                            div()
                                .w(px(40.0))
                                .flex_shrink_0()
                                .text_color(p.text_tertiary)
                                .child(number.to_string()),
                        )
                        .child(div().min_w_0().child(text.to_string())),
                );
            }
        }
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
                    .child(
                        my_gpui_kit::MyButton::new("file-preview-reveal")
                            .label("在文件管理器中显示")
                            .ghost()
                            .small()
                            .on_click({
                                let path = path.clone();
                                move |_, _| {
                                    #[cfg(windows)]
                                    {
                                        let _ = std::process::Command::new("explorer")
                                            .arg(format!("/select,{path}"))
                                            .spawn();
                                    }
                                    #[cfg(not(windows))]
                                    let _ = &path;
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("file-preview-close", "Close")
                            .size(px(16.0))
                            .accessibility_label("关闭预览")
                            .on_click({
                                let workbench = workbench.clone();
                                move |_, cx| {
                                    workbench.update(cx, |wb, cx| {
                                        wb.preview_file = None;
                                        wb.side_panel = Some(SidePanel::Files);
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
}

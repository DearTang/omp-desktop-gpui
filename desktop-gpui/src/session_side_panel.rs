//! 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 智能体 / 会话变更。
//!
//! 标签由 `Workbench.side_panel` 决定；宽度由 `Workbench.side_panel_width` 决定，
//! 拖拽松开时一次性写进设置。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::workbench::{SidePanel, Workbench};

pub struct SessionSidePanel {
    workbench: Entity<Workbench>,
    /// 拖拽起点：(按下时的 x, 起始宽度)。
    resize: Option<(f32, f32)>,
    browser_url: String,
}

impl SessionSidePanel {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            resize: None,
            browser_url: String::new(),
        }
    }
}

impl Render for SessionSidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let Some(tab) = self.workbench.read(cx).side_panel else {
            return div().into_any_element();
        };
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let width = self.workbench.read(cx).side_panel_width;
        let file_tree = window.use_keyed_state("side-panel-file-tree", cx, |_, cx| {
            crate::file_tree_panel::FileTreePanel::new(workbench.clone(), cx)
        });
        let preview = window.use_keyed_state("side-panel-file-preview", cx, |_, cx| {
            crate::file_tree_panel::FilePreviewPanel::new(workbench.clone(), cx)
        });
        let agent_detail = window.use_keyed_state("side-panel-agent-detail", cx, |_, cx| {
            crate::agent_panels::AgentDetail::new(workbench.clone(), cx)
        });
        let git_dialog = self
            .workbench
            .read(cx)
            .git_dialog
            .as_ref()
            .and_then(|weak| weak.upgrade());
        let changes = self
            .workbench
            .read(cx)
            .active_id
            .as_ref()
            .and_then(|id| self.workbench.read(cx).transcripts.get(id))
            .map(|transcript| transcript.tool_files.clone())
            .unwrap_or_default();
        let mut header = div()
            .h(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(p.accent_subtle)
                    .text_xs()
                    .text_color(p.accent)
                    .child(tab.label()),
            )
            .child(div().flex_1());
        for other in SidePanel::ALL {
            if other == tab {
                continue;
            }
            let entity = view.clone();
            header = header.child(
                my_gpui_kit::MyIconButton::new(
                    SharedString::from(format!("side-panel-switch-{}", other.label())),
                    other.icon(),
                )
                .size(px(18.0))
                .accessibility_label(other.label())
                .on_click(move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.workbench.update(cx, |wb, cx| {
                            wb.side_panel = Some(other);
                            cx.notify();
                        });
                    });
                }),
            );
        }
        header = header.child(
            my_gpui_kit::MyIconButton::new("side-panel-close", "Close")
                .size(px(18.0))
                .accessibility_label("关闭会话侧栏")
                .on_click({
                    let entity = view.clone();
                    move |_, cx| {
                        entity.update(cx, |this, cx| {
                            this.workbench.update(cx, |wb, cx| {
                                wb.side_panel = None;
                                cx.notify();
                            });
                        });
                    }
                }),
        );
        let mut body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col();
        match tab {
            SidePanel::Git => {
                body = body.child(match git_dialog {
                    Some(dialog) => div()
                        .id("side-panel-git-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(dialog)
                        .into_any_element(),
                    None => div()
                        .p_2()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("Git 管理尚未就绪")
                        .into_any_element(),
                });
            }
            SidePanel::Files => {
                body = body.child(file_tree);
            }
            SidePanel::Preview => {
                body = body.child(preview);
            }
            SidePanel::Agents => {
                body = body.child(agent_detail);
            }
            SidePanel::Browser => {
                body = body.child(self.browser(cx));
            }
            SidePanel::Changes => {
                body = body.child(changes_list(&changes, &workbench, &view, cx));
            }
        }
        div()
            .id("session-side-panel")
            .w(px(width))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .rounded(px(10.0))
            .border_1()
            .border_color(p.border_base)
            .bg(p.bg_surface)
            .overflow_hidden()
            .child(
                div()
                    .id("side-panel-resizer")
                    .w(px(4.0))
                    .h_full()
                    .flex_shrink_0()
                    .cursor(my_gpui_kit::CursorStyle::ResizeLeftRight)
                    .bg(if self.resize.is_some() {
                        p.accent_subtle
                    } else {
                        p.border_subtle
                    })
                    .on_mouse_down(my_gpui_kit::MouseButton::Left, {
                        let entity = view.clone();
                        move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                            let start = event.position.x.as_f32();
                            entity.update(cx, |this, cx| {
                                let width = this.workbench.read(cx).side_panel_width;
                                this.resize = Some((start, width));
                                cx.notify();
                            });
                        }
                    })
                    .on_drag(SidePanelResize, |_, _, _, cx| {
                        cx.new(|_| SidePanelResizeGhost)
                    })
                    .on_drag_move({
                        let entity = view.clone();
                        move |event: &my_gpui_kit::DragMoveEvent<SidePanelResize>, _, cx| {
                            entity.update(cx, |this, cx| {
                                let Some((start_x, start_width)) = this.resize else {
                                    return;
                                };
                                // 侧栏在右侧：往左拖变宽，所以取反。
                                let width = (start_width
                                    - (event.event.position.x.as_f32() - start_x))
                                    .clamp(240.0, 720.0);
                                this.workbench.update(cx, |wb, cx| {
                                    wb.side_panel_width = width;
                                    cx.notify();
                                });
                            });
                        }
                    })
                    .on_mouse_up(my_gpui_kit::MouseButton::Left, {
                        let entity = view.clone();
                        move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                if this.resize.take().is_none() {
                                    return;
                                }
                                let width = this.workbench.read(cx).side_panel_width;
                                let settings = this.workbench.read(cx).settings.clone();
                                if let Some(settings) = settings {
                                    settings.update(cx, |settings, cx| {
                                        settings.on_event(
                                            crate::settings::state::SettingsEvent::SidePanelWidth(
                                                width,
                                            ),
                                            cx,
                                        );
                                    });
                                }
                            });
                        }
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(body),
            )
            .into_any_element()
    }
}

impl SessionSidePanel {
    fn browser(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let url = self.browser_url.clone();
        let port = self
            .workbench
            .read(cx)
            .active_cwd
            .as_ref()
            .and_then(|cwd| detect_dev_port(std::path::Path::new(cwd)));
        let placeholder = port
            .map(|port| format!("http://localhost:{port}"))
            .unwrap_or_else(|| "http://localhost:5173".into());
        let view = cx.entity();
        div()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .whitespace_normal()
                    .child("GPUI 版暂不支持内嵌网页预览，点击后会在系统浏览器里打开。"),
            )
            .child(
                div()
                    .id("side-panel-browser-url")
                    .h(px(28.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.control_border)
                    .text_xs()
                    .child(if url.is_empty() {
                        placeholder.clone()
                    } else {
                        url.clone()
                    })
                    .on_key_down({
                        let view = view.clone();
                        move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                            if let Some(text) = &event.keystroke.key_char {
                                view.update(cx, |this, cx| {
                                    this.browser_url.push_str(text);
                                    cx.notify();
                                });
                                cx.stop_propagation();
                            }
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("side-panel-browser-open")
                    .label("在浏览器中打开")
                    .primary()
                    .small()
                    .on_click({
                        let view = view.clone();
                        let fallback = placeholder.clone();
                        move |_, cx| {
                            let url = {
                                let this = view.read(cx);
                                if this.browser_url.trim().is_empty() {
                                    fallback.clone()
                                } else {
                                    this.browser_url.clone()
                                }
                            };
                            #[cfg(windows)]
                            {
                                let _ = std::process::Command::new("explorer").arg(&url).spawn();
                            }
                            #[cfg(not(windows))]
                            let _ = &url;
                        }
                    }),
            )
    }
}

/// 会话变更列表：只列写操作，按路径去重保留最后一次。
pub fn changes_list(
    changes: &[(String, String, String)],
    workbench: &Entity<Workbench>,
    view: &Entity<SessionSidePanel>,
    cx: &mut App,
) -> impl IntoElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let merged = merge_changes(changes);
    let mut list = div().flex().flex_col().gap_1().p_2().w_full().min_w_0();
    if merged.is_empty() {
        list = list.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("本会话还没有改动文件"),
        );
    }
    for (path, op) in merged {
        let entity = view.clone();
        let _ = workbench;
        let open_path = path.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("changes-row-{path}")))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(p.bg_elevated)
                .child(
                    div()
                        .px_1()
                        .rounded(px(4.0))
                        .bg(match op.as_str() {
                            "delete" => p.danger_subtle,
                            "write" => p.accent_subtle,
                            _ => p.warning_subtle,
                        })
                        .text_xs()
                        .child(match op.as_str() {
                            "delete" => "删除",
                            "write" => "新建",
                            _ => "修改",
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .child(file_name(&path)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(parent_dir(&path)),
                )
                .on_click(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.workbench.update(cx, |wb, cx| {
                            wb.preview_file = Some((open_path.clone(), None));
                            wb.side_panel = Some(SidePanel::Preview);
                            cx.notify();
                        });
                    });
                })
                .child({
                    let reveal = path.clone();
                    my_gpui_kit::MyIconButton::new(
                        SharedString::from(format!("changes-reveal-{path}")),
                        "FolderOpened",
                    )
                    .size(px(16.0))
                    .accessibility_label("在文件管理器中显示")
                    .on_click(move |_, _| {
                        #[cfg(windows)]
                        {
                            let _ = std::process::Command::new("explorer")
                                .arg(format!("/select,{reveal}"))
                                .spawn();
                        }
                        #[cfg(not(windows))]
                        let _ = &reveal;
                    })
                }),
        );
    }
    list
}

/// 把 (消息 id, 路径, 操作) 归并成 (路径, 操作)：只留写操作，同路径取最后一次。
pub fn merge_changes(changes: &[(String, String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, path, op) in changes {
        if op == "read" {
            continue;
        }
        match out.iter_mut().find(|(known, _)| known == path) {
            Some(entry) => entry.1 = op.clone(),
            None => out.push((path.clone(), op.clone())),
        }
    }
    out
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn parent_dir(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = normalized.split('/').collect();
    parts.pop();
    let joined = parts.join("/");
    let mut chars = joined.chars().rev().take(28).collect::<Vec<_>>();
    chars.reverse();
    chars.into_iter().collect()
}

/// 从 `package.json` 的 dev 脚本或 vite 配置里探测开发端口。
pub fn detect_dev_port(root: &std::path::Path) -> Option<u16> {
    // package.json 可能不存在（纯 Rust / 无前端项目），此时继续看 vite 配置。
    let script = std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|package| serde_json::from_str::<serde_json::Value>(&package).ok())
        .and_then(|value| {
            value
                .get("scripts")
                .and_then(|scripts| scripts.get("dev"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    for token in script.split_whitespace() {
        if let Some(port) = token.strip_prefix("--port=") {
            if let Ok(port) = port.parse() {
                return Some(port);
            }
        }
    }
    if let Some(index) = script.find("--port") {
        let rest = &script[index + "--port".len()..];
        let digits: String = rest
            .chars()
            .skip_while(|ch| !ch.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(port) = digits.parse() {
            return Some(port);
        }
    }
    for name in ["vite.config.ts", "vite.config.js", "vite.config.mjs"] {
        let Ok(text) = std::fs::read_to_string(root.join(name)) else {
            continue;
        };
        if let Some(index) = text.find("port:") {
            let digits: String = text[index + "port:".len()..]
                .chars()
                .skip_while(|ch| !ch.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(port) = digits.parse() {
                return Some(port);
            }
        }
    }
    None
}

struct SidePanelResize;
struct SidePanelResizeGhost;

impl Render for SidePanelResizeGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(1.0)).h(px(32.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_changes_drops_reads_and_dedupes() {
        let changes = vec![
            ("m1".into(), "src/a.rs".into(), "edit".into()),
            ("m2".into(), "src/b.rs".into(), "read".into()),
            ("m3".into(), "src/a.rs".into(), "write".into()),
        ];
        assert_eq!(
            merge_changes(&changes),
            vec![("src/a.rs".to_string(), "write".to_string())]
        );
    }

    #[test]
    fn path_helpers_handle_both_separators() {
        assert_eq!(file_name("G:/x/src/a.rs"), "a.rs");
        assert_eq!(file_name("a.rs"), "a.rs");
        assert!(parent_dir("G:/x/src/a.rs").ends_with("x/src"));
    }

    #[test]
    fn detects_port_from_package_json_and_vite_config() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("package.json"),
            r#"{"scripts":{"dev":"vite --port 5199"}}"#,
        )
        .unwrap();
        assert_eq!(detect_dev_port(temp.path()), Some(5199));

        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("vite.config.ts"),
            "export default { server: { port: 4173 } }",
        )
        .unwrap();
        assert_eq!(detect_dev_port(temp.path()), Some(4173));

        let temp = tempfile::tempdir().unwrap();
        assert_eq!(detect_dev_port(temp.path()), None);
    }
}

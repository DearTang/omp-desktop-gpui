//! 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 子智能体 / 终端 / 会话变更。
//!
//! 标签由 `Workbench.side_panel` 决定；宽度由 `Workbench.side_window_split`
//! 按会话区百分比分配（20–60，默认 30），分隔条支持拖拽、键盘和双击复位。

use my_gpui_kit::{
    div, hsla, prelude::FluentBuilder as _, px, App, AppContext as _, Context, DragMoveEvent,
    Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Orientation, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::settings::state::SettingsEvent;
use crate::workbench::{
    clamp_side_window_split, SidePanel, Workbench, SIDE_RESIZER_WIDTH, SIDE_WINDOW_SPLIT_DEFAULT,
    SIDE_WINDOW_SPLIT_MAX, SIDE_WINDOW_SPLIT_MIN,
};

pub struct SessionSidePanel {
    workbench: Entity<Workbench>,
    /// 拖拽起点：(按下时的 x, 起始占比, 会话区宽度)。
    resize: Option<(f32, f32, f32)>,
    focus: FocusHandle,
    browser_url: String,
}

impl SessionSidePanel {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            resize: None,
            focus: cx.focus_handle().tab_stop(true),
            browser_url: String::new(),
        }
    }

    /// 设置主副窗口占比：更新工作台状态，并同步到设置实体持久化。
    fn set_split(&mut self, split: f32, cx: &mut Context<Self>) {
        let split = clamp_side_window_split(split);
        self.workbench.update(cx, |wb, cx| {
            if (wb.side_window_split - split).abs() > f32::EPSILON {
                wb.side_window_split = split;
                cx.notify();
            }
        });
        self.persist_split(split, cx);
    }

    fn persist_split(&self, split: f32, cx: &mut Context<Self>) {
        let settings = self.workbench.read(cx).settings.clone();
        if let Some(settings) = settings {
            settings.update(cx, |settings, cx| {
                settings.on_event(SettingsEvent::SideWindowSplit(split), cx);
            });
        }
    }
}

impl Render for SessionSidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        // 旧调用方直接写 `side_panel` 时，已打开集合在这里补齐。
        self.workbench.update(cx, |wb, _| wb.sync_side_panel_tabs());
        let Some(tab) = self.workbench.read(cx).effective_side_panel() else {
            return div().into_any_element();
        };
        let in_welcome = self.workbench.read(cx).active_id.is_none();
        let remote = self.workbench.read(cx).is_remote_active();
        let allowed = |panel: SidePanel| panel.allowed_in_scope(remote, in_welcome);
        let open_tabs: Vec<SidePanel> = self
            .workbench
            .read(cx)
            .side_panel_tabs
            .iter()
            .copied()
            .filter(|panel| allowed(*panel))
            .collect();
        let (visible_tabs, overflow_tabs) = crate::workbench::split_side_panel_tabs(
            &open_tabs,
            tab,
            crate::workbench::SIDE_PANEL_VISIBLE_TABS,
        );
        let closed_tabs: Vec<SidePanel> = SidePanel::ALL
            .iter()
            .copied()
            .filter(|panel| allowed(*panel) && !open_tabs.contains(panel))
            .collect();
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let split = self.workbench.read(cx).side_window_split;
        let file_tree = window.use_keyed_state("side-panel-file-tree", cx, |_, cx| {
            crate::file_tree_panel::FileTreePanel::new(workbench.clone(), cx)
        });
        let preview = window.use_keyed_state("side-panel-file-preview", cx, |_, cx| {
            crate::file_tree_panel::FilePreviewPanel::new(workbench.clone(), cx)
        });
        let agent_detail = window.use_keyed_state("side-panel-agent-detail", cx, |_, cx| {
            crate::agent_panels::AgentDetail::new(workbench.clone(), cx)
        });
        let terminal_run = window.use_keyed_state("side-panel-terminal-run", cx, |_, cx| {
            crate::terminal_run::TerminalRunPanel::new(workbench.clone(), cx)
        });
        let git_panel = window.use_keyed_state("side-panel-git", cx, |window, cx| {
            crate::git_panel::GitPanel::new(workbench.clone(), window, cx)
        });
        // 卡片式标签页：选中标签与内容面板同色并盖住底线，未选中标签淡色底
        let mut header = div()
            .h(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .min_w_0()
            .relative()
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.0)).bg(p.border_subtle));
        let mut tab_strip = div().h_full().flex().items_end().gap_1().min_w_0();
        for other in &visible_tabs {
            let other = *other;
            let active = other == tab;
            let entity = view.clone();
            let close_entity = view.clone();
            tab_strip = tab_strip.child(
                div()
                    .id(SharedString::from(format!("side-panel-tab-{}", other.label())))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .rounded_t(px(8.0))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_xs()
                    .when(active, |this| this.bg(p.bg_surface).text_color(p.accent).border_t_1().border_l_1().border_r_1().border_color(p.border_subtle))
                    .when(!active, |this| this.bg(p.accent_subtle).text_color(p.text_secondary).border_b_1().border_color(p.border_subtle).hover(|style| style.bg(p.bg_elevated).text_color(p.text_primary)))
                    .child(other.label())
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.workbench.update(cx, |wb, cx| {
                                wb.open_side_panel(other);
                                cx.notify();
                            });
                            cx.notify();
                        });
                    })
                    .child(
                        // 阻止关闭按钮的点击冒泡到标签本身，否则会立刻重新打开该标签
                        div()
                            .id(SharedString::from(format!(
                                "side-panel-tab-close-wrap-{}",
                                other.label()
                            )))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                my_gpui_kit::MyIconButton::new(
                                    SharedString::from(format!(
                                        "side-panel-tab-close-{}",
                                        other.label()
                                    )),
                                    "Close",
                                )
                                .size(px(crate::ui_metrics::icon::BUTTON))
                                .accessibility_label(format!("关闭{}", other.label()))
                                .tooltip(format!("关闭{}", other.label()))
                                .on_click(move |_, cx| {
                                    close_entity.update(cx, |this, cx| {
                                        this.workbench.update(cx, |wb, cx| {
                                            wb.close_side_panel_tab(other);
                                            cx.notify();
                                        });
                                        cx.notify();
                                    });
                                }),
                            ),
                    ),
            );
        }
        header = header.child(tab_strip);
        header = header.child(div().flex_1());
        if !overflow_tabs.is_empty() {
            let mut menu = my_gpui_kit::MyDropdown::new(
                "side-panel-overflow-menu",
                format!("还有 {} 个标签", overflow_tabs.len()),
            )
            .width(px(160.0))
            .placement(my_gpui_kit::DropdownPlacement::BottomEnd)
            .trigger(
                my_gpui_kit::MyIconButton::new("side-panel-overflow", "More")
                    .size(px(crate::ui_metrics::icon::BUTTON))
                    .accessibility_label("更多标签")
                    .tooltip("更多标签"),
            );
            for panel in &overflow_tabs {
                let panel = *panel;
                let entity = view.clone();
                menu = menu.item(
                    my_gpui_kit::MyDropdownItem::new(panel.label())
                        .value(panel.label())
                        .icon(panel.icon())
                        .on_click(move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.workbench.update(cx, |wb, cx| {
                                    wb.open_side_panel(panel);
                                    cx.notify();
                                });
                                cx.notify();
                            });
                        }),
                );
            }
            header = header.child(menu);
        }
        if !closed_tabs.is_empty() {
            let mut menu = my_gpui_kit::MyDropdown::new("side-panel-add-menu", "打开标签")
                .width(px(160.0))
                .placement(my_gpui_kit::DropdownPlacement::BottomEnd)
                .trigger(
                    my_gpui_kit::MyIconButton::new("side-panel-add", "Plus")
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .accessibility_label("打开侧栏标签")
                        .tooltip("打开侧栏标签"),
                );
            for panel in &closed_tabs {
                let panel = *panel;
                let entity = view.clone();
                menu = menu.item(
                    my_gpui_kit::MyDropdownItem::new(panel.label())
                        .value(panel.label())
                        .icon(panel.icon())
                        .on_click(move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.workbench.update(cx, |wb, cx| {
                                    wb.open_side_panel(panel);
                                    cx.notify();
                                });
                                cx.notify();
                            });
                        }),
                );
            }
            header = header.child(menu);
        }
        header = header.child(
            my_gpui_kit::MyIconButton::new("side-panel-close", "Close")
                .size(px(crate::ui_metrics::icon::BUTTON))
                .accessibility_label("关闭会话侧栏")
                .tooltip("关闭会话侧栏")
                .on_click({
                    let entity = view.clone();
                    move |_, cx| {
                        entity.update(cx, |this, cx| {
                            this.workbench.update(cx, |wb, cx| {
                                wb.close_side_panel_window();
                                cx.notify();
                            });
                            cx.notify();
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
                body = body.child(git_panel);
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
            SidePanel::Terminal => {
                body = body.child(terminal_run);
            }
            SidePanel::Browser => {
                body = body.child(self.browser(cx));
            }
            SidePanel::Changes => {
                // 与输入栏变更胶囊共用同一份数据（主会话 + 子智能体 + Git 统计）。
                let rows = if let Some(pill) = self.workbench.read(cx).session_changes_pill.clone() {
                    pill.update(cx, |pill, cx| pill.sync_for_view(cx));
                    pill.read(cx).panel_rows()
                } else {
                    Vec::new()
                };
                body = body.child(changes_list(&rows, &view, cx));
            }
        }
        let resizing = self.resize.is_some();
        let resizer = div()
            .id("side-panel-resizer")
            .test_support()
            .w(px(SIDE_RESIZER_WIDTH))
            .h_full()
            .flex_shrink_0()
            .cursor(my_gpui_kit::CursorStyle::ResizeLeftRight)
            .role(Role::Splitter)
            .aria_orientation(Orientation::Vertical)
            .aria_label("调整主副窗口宽度")
            .aria_description(
                "拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）",
            )
            .aria_numeric_value(split as f64)
            .aria_min_numeric_value(SIDE_WINDOW_SPLIT_MIN as f64)
            .aria_max_numeric_value(SIDE_WINDOW_SPLIT_MAX as f64)
            .aria_numeric_value_step(2.0)
            .track_focus(&self.focus)
            .bg(if resizing {
                p.accent
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            })
            .hover(|style| style.bg(p.accent))
            .focus(|style| style.bg(p.accent))
            .focus_visible(|style| style.bg(p.accent))
            .on_mouse_down(MouseButton::Left, {
                let entity = view.clone();
                let focus = self.focus.clone();
                move |event: &MouseDownEvent, window, cx| {
                    window.focus(&focus, cx);
                    let reset = event.click_count >= 2;
                    let start_x = event.position.x.as_f32();
                    entity.update(cx, |this, cx| {
                        if reset {
                            this.resize = None;
                            this.set_split(SIDE_WINDOW_SPLIT_DEFAULT, cx);
                            cx.notify();
                            return;
                        }
                        let (current_split, area_width) = {
                            let wb = this.workbench.read(cx);
                            let area_width = if wb.side_split_area_width > 0.0 {
                                wb.side_split_area_width
                            } else {
                                wb.side_panel_layout().0
                            };
                            (wb.side_window_split, area_width)
                        };
                        if area_width <= 0.0 {
                            return;
                        }
                        this.resize = Some((start_x, current_split, area_width));
                        cx.notify();
                    });
                }
            })
            .on_drag(SidePanelResize, |_, _, _, cx| {
                cx.new(|_| SidePanelResizeGhost)
            })
            .on_drag_move({
                let entity = view.clone();
                move |event: &DragMoveEvent<SidePanelResize>, _, cx| {
                    entity.update(cx, |this, cx| {
                        let Some((start_x, start_split, area_width)) = this.resize else {
                            return;
                        };
                        if area_width <= 0.0 {
                            return;
                        }
                        // 侧栏在右侧：往左拖变宽，所以取反。
                        let delta = event.event.position.x.as_f32() - start_x;
                        let next =
                            clamp_side_window_split(start_split - delta / area_width * 100.0);
                        this.workbench.update(cx, |wb, cx| {
                            if (wb.side_window_split - next).abs() > f32::EPSILON {
                                wb.side_window_split = next;
                                cx.notify();
                            }
                        });
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let entity = view.clone();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        if this.resize.take().is_none() {
                            return;
                        }
                        let split = this.workbench.read(cx).side_window_split;
                        this.persist_split(split, cx);
                        cx.notify();
                    });
                }
            })
            .on_key_down({
                let entity = view.clone();
                move |event: &KeyDownEvent, _, cx: &mut App| {
                    let step = if event.keystroke.modifiers.shift {
                        10.0
                    } else {
                        2.0
                    };
                    let current = entity.read(cx).workbench.read(cx).side_window_split;
                    let next = match event.keystroke.key.as_str() {
                        "left" => current - step,
                        "right" => current + step,
                        "home" => SIDE_WINDOW_SPLIT_MIN,
                        "end" => SIDE_WINDOW_SPLIT_MAX,
                        _ => return,
                    };
                    entity.update(cx, |this, cx| this.set_split(next, cx));
                    cx.stop_propagation();
                }
            });
        div()
            .id("session-side-panel")
            .test_support()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_row()
            .child(resizer)
            .child(
                div()
                    .id("session-side-panel-card")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(p.border_base)
                    .bg(p.bg_surface)
                    .overflow_hidden()
                    .child(header)
                    .child(body),
            )
            .into_any_element()
    }
}

impl SessionSidePanel {
    fn browser(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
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

/// 会话变更列表：只列当前会话执行过的文件修改（含子智能体记录与 Git ± 行数）。
pub fn changes_list(
    rows: &[(omp_core::session_changes::SessionFileChange, Option<(u32, u32)>)],
    view: &Entity<SessionSidePanel>,
    cx: &mut App,
) -> impl IntoElement {
    let p = my_gpui_kit::palette(cx);
    let mut list = div().flex().flex_col().gap_1().p_2().w_full().min_w_0();
    if rows.is_empty() {
        list = list.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("本会话还没有改动文件"),
        );
    }
    for (item, stat) in rows {
        let entity = view.clone();
        let path = item.path.clone();
        let full_path = join_change_root(&item.root, &item.path);
        let open_path = full_path.clone();
        let status_color = if item.status == "success" {
            p.success
        } else if item.status == "error" {
            p.danger
        } else {
            p.text_tertiary
        };
        let source = change_source_label(&item.source);
        let time = if item.last_at > 0 {
            chrono::DateTime::from_timestamp_millis(item.last_at)
                .map(|stamp| {
                    use chrono::Timelike as _;
                    let stamp = stamp.with_timezone(&chrono::Local);
                    format!("{:02}:{:02}:{:02}", stamp.hour(), stamp.minute(), stamp.second())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut row = div()
            .id(SharedString::from(format!(
                "changes-row-{}-{}",
                item.root, item.path
            )))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .cursor_pointer()
            .bg(p.bg_elevated)
            .child(
                my_gpui_kit::MyIcon::new("Document")
                    .size(px(crate::ui_metrics::icon::INLINE))
                    .color(status_color),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_xs()
                    .child(path.clone()),
            );
        if let Some((added, removed)) = stat {
            row = row
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(p.success_text)
                        .child(format!("+{added}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(format!("-{removed}")),
                );
        }
        row = row
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("{} 次", item.count)),
            )
            .when(!time.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(time.clone()),
                )
            })
            .when(!source.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(source.clone()),
                )
            })
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    this.workbench.update(cx, |wb, cx| {
                        wb.open_preview_file(open_path.clone(), cx);
                    });
                });
            })
            .child({
                let reveal = full_path;
                my_gpui_kit::MyIconButton::new(
                    SharedString::from(format!(
                        "changes-reveal-{}-{}",
                        item.root, item.path
                    )),
                    "FolderOpened",
                )
                .size(px(crate::ui_metrics::icon::BUTTON))
                .accessibility_label("在文件管理器中显示")
                .tooltip("在文件管理器中显示")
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
            });
        list = list.child(row);
    }
    list
}

fn join_change_root(root: &str, path: &str) -> String {
    if root.is_empty() {
        path.to_string()
    } else {
        format!("{}/{}", root.trim_end_matches(['/', '\\']), path)
    }
}

fn change_source_label(source: &str) -> String {
    if source == "main" {
        "主会话".to_string()
    } else if let Some(rest) = source.strip_prefix("subagent:") {
        // subagent:<id>:<label> → 只展示标签。
        rest.split_once(':')
            .map(|(_, label)| label.to_string())
            .unwrap_or_else(|| rest.to_string())
    } else {
        source.to_string()
    }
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
    fn change_source_label_shortens_subagent_prefix() {
        assert_eq!(change_source_label("main"), "主会话");
        assert_eq!(change_source_label("subagent:s1:探查"), "探查");
        assert_eq!(change_source_label("other"), "other");
    }

    #[test]
    fn join_change_root_handles_empty_and_trailing_separators() {
        assert_eq!(join_change_root("", "src/a.rs"), "src/a.rs");
        assert_eq!(join_change_root("G:/x/", "src/a.rs"), "G:/x/src/a.rs");
        assert_eq!(join_change_root("G:\\x\\", "src/a.rs"), "G:\\x/src/a.rs");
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

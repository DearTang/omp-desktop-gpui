//! 工作区：项目、终端、远程开发、omp 配置浏览与远程访问配置。

use std::collections::BTreeMap;

use my_gpui_kit::component::input::InputState;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::omp_config::{self, ConfigEntry, ConfigEntryPatch, OmpConfigSnapshot};
use omp_core::remote_host::{self, RemoteHost, RemoteHostsFile};
use omp_core::session_sync::{self, RemoteAccessConfig};
use omp_core::sidebar_state::{ProjectMeta, ProjectsState};
use serde_json::Value;

use super::form::FormState;
use super::state::{SettingsEvent, SettingsState};
use super::store;

fn parse_setting_number<T: std::str::FromStr>(raw: &str, label: &str) -> Result<T, String> {
    raw.trim()
        .parse::<T>()
        .map_err(|_| format!("{label}不是有效数字：{}", raw.trim()))
}

fn input_row(label: &str, input: &Entity<InputState>) -> impl IntoElement {
    my_gpui_kit::MyInput::new(input).label(label.to_string())
}

fn default_host() -> RemoteHost {
    RemoteHost {
        id: String::new(),
        name: String::new(),
        host: String::new(),
        user: None,
        port: 22,
        identity_file: None,
        workspace: None,
        profile: None,
    }
}

pub struct ProjectsPanel {
    dirs: AppDirs,
    state: ProjectsState,
    form: FormState,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl ProjectsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            state: ProjectsState::default(),
            form: FormState::default(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        match ProjectsState::load(&self.dirs) {
            Ok(state) => self.state = state,
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn add_project(&mut self, cx: &mut Context<Self>) {
        let path = self.form.input_value(cx, "projects-path").trim().to_string();
        if path.is_empty() {
            self.error = Some("项目路径不能为空".into());
            cx.notify();
            return;
        }
        let mut state = self.state.clone();
        state.projects.entry(path.clone()).or_insert_with(|| ProjectMeta {
            path: path.clone(),
            ..Default::default()
        });
        if !state.project_order.contains(&path) {
            state.project_order.push(path.clone());
        }
        match state.save(&self.dirs) {
            Ok(()) => {
                self.state = state;
                self.notice = Some(format!("已添加项目 {path}"));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn remove_project(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut state = self.state.clone();
        state.projects.remove(path);
        state.project_order.retain(|item| item != path);
        match state.save(&self.dirs) {
            Ok(()) => {
                self.state = state;
                self.notice = Some(format!("已移除项目 {path}"));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}

impl Render for ProjectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let input = self.form.input(window, cx, "projects-path", "", "输入项目绝对路径");
        let mut paths = self
            .state
            .projects
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        paths.sort();
        let mut root = div()
            .id("settings-projects-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("项目列表（{}）", paths.len())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("项目登记保存在状态目录的 projects.json；回收站设置见“数据与系统 / 回收站”。"),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(input_row("项目路径", &input)))
                    .child(
                        my_gpui_kit::MyButton::new("projects-add")
                            .label("添加项目")
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.add_project(cx));
                                    }
                                }
                            }),
                    ),
            );
        for path in paths {
            let meta = self.state.projects.get(&path).cloned().unwrap_or_default();
            let weak = weak.clone();
            let remove_path = path.clone();
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .truncate()
                                    .child(meta.name.unwrap_or_else(|| path.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(path),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("projects-remove-{remove_path}"))
                            .label("移除")
                            .danger()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.remove_project(&remove_path, cx)
                                    });
                                }
                            }),
                    ),
            );
        }
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("projects-error", error)
                    .title("项目错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("projects-notice", notice)
                    .title("项目")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// 终端偏好（10 项），写入 settings.json 的 gpui 字段。
pub struct TerminalPanel {
    dirs: AppDirs,
    settings: my_gpui_kit::WeakEntity<SettingsState>,
    form: FormState,
    values: store::SettingsValues,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl TerminalPanel {
    pub fn new(dirs: &AppDirs, settings: my_gpui_kit::WeakEntity<SettingsState>) -> Self {
        Self {
            dirs: dirs.clone(),
            settings,
            form: FormState::default(),
            values: store::SettingsValues::default(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        match store::load(&self.dirs) {
            Ok(values) => self.values = values,
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let mut values = self.values.clone();
        values.terminal_font_family = self.form.input_value(cx, "terminal-font-family").trim().into();
        let font_size = self.form.input_value(cx, "terminal-font-size");
        values.terminal_font_size = match parse_setting_number(&font_size, "终端字号") {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let line_height = self.form.input_value(cx, "terminal-line-height");
        values.terminal_line_height = match parse_setting_number(&line_height, "终端行高") {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let letter_spacing = self.form.input_value(cx, "terminal-letter-spacing");
        values.terminal_letter_spacing = match parse_setting_number(&letter_spacing, "终端字间距") {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let bg_opacity = self.form.input_value(cx, "terminal-bg-opacity");
        values.terminal_bg_opacity = match parse_setting_number(&bg_opacity, "终端背景不透明度") {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let scrollback = self.form.input_value(cx, "terminal-scrollback");
        values.terminal_scrollback = match parse_setting_number(&scrollback, "终端回滚行数") {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        values.terminal_shell = self.form.input_value(cx, "terminal-shell").trim().into();
        match values.validate().and_then(|_| store::save(&self.dirs, &values)) {
            Ok(()) => {
                self.values = values;
                self.error = None;
                self.notice = Some("终端设置已保存，新终端生效".into());
                if let Some(settings) = self.settings.upgrade() {
                    settings.update(cx, |settings, cx| {
                        settings.on_event(SettingsEvent::ReloadValues, cx)
                    });
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let v = self.values.clone();
        let fields = [
            ("terminal-font-family", "字体（留空使用系统等宽）", v.terminal_font_family.clone()),
            ("terminal-font-size", "字号（10-20）", v.terminal_font_size.to_string()),
            ("terminal-line-height", "行高（1.0-2.0）", v.terminal_line_height.to_string()),
            ("terminal-letter-spacing", "字间距", v.terminal_letter_spacing.to_string()),
            ("terminal-bg-opacity", "背景不透明度（0.3-1）", v.terminal_bg_opacity.to_string()),
            ("terminal-scrollback", "回滚行数（100-100000）", v.terminal_scrollback.to_string()),
            ("terminal-shell", "Shell（留空使用系统默认）", v.terminal_shell.clone()),
        ];
        let mut root = div()
            .id("settings-terminal-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("终端偏好"),
            )
            .child(
                my_gpui_kit::MyToggle::new("terminal-font-auto")
                    .label("自动选择等宽字体")
                    .checked(v.terminal_font_auto)
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.values.terminal_font_auto = checked;
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );
        for (id, label, value) in fields {
            let input = self.form.input(window, cx, id, &value, "");
            root = root.child(input_row(label, &input));
        }
        let cursor = matches!(v.terminal_cursor_style.as_str(), "bar" | "underline")
            .then(|| if v.terminal_cursor_style == "bar" { 1 } else { 2 })
            .unwrap_or(0);
        root = root.child(
            my_gpui_kit::MySelect::new("terminal-cursor-style")
                .option("block", "方块")
                .option("bar", "竖线")
                .option("underline", "下划线")
                .selected(Some(cursor))
                .on_change({
                    let weak = weak.clone();
                    move |index, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.values.terminal_cursor_style = match index {
                                    1 => "bar".into(),
                                    2 => "underline".into(),
                                    _ => "block".into(),
                                };
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        root = root.child(
            my_gpui_kit::MyToggle::new("terminal-cursor-blink")
                .label("光标闪烁")
                .checked(v.terminal_cursor_blink)
                .on_change({
                    let weak = weak.clone();
                    move |checked, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.values.terminal_cursor_blink = checked;
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .child(div().text_xs().text_color(p.text_secondary).child("终端主题预览"))
                .child(
                    div()
                        .p_2()
                        .rounded(px(4.0))
                        .bg(p.bg_base.opacity(v.terminal_bg_opacity))
                        .text_size(px(v.terminal_font_size))
                        .line_height(px(v.terminal_font_size * v.terminal_line_height))
                        .font_family(if v.terminal_font_family.trim().is_empty() {
                            "Consolas".to_string()
                        } else {
                            v.terminal_font_family.clone()
                        })
                        .child(format!(
                            "PS F:\\workspace> omp --version {}",
                            match v.terminal_cursor_style.as_str() {
                                "bar" => "│",
                                "underline" => "_",
                                _ => "█",
                            }
                        )),
                )
                .child(
                    div().text_xs().text_color(p.text_secondary).child(format!(
                        "字体自动：{} · 光标：{} · 闪烁：{} · 回滚：{} 行 · Shell：{}",
                        v.terminal_font_auto,
                        v.terminal_cursor_style,
                        v.terminal_cursor_blink,
                        v.terminal_scrollback,
                        if v.terminal_shell.trim().is_empty() {
                            "系统默认"
                        } else {
                            v.terminal_shell.as_str()
                        }
                    )),
                ),
        );
        root = root.child(
            my_gpui_kit::MyButton::new("terminal-save")
                .label("保存终端设置")
                .primary()
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| panel.save(cx));
                        }
                    }
                }),
        );
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("terminal-error", error)
                    .title("终端设置错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("terminal-notice", notice)
                    .title("终端设置")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// 远程开发主机。
pub struct RemoteHostsPanel {
    hosts: RemoteHostsFile,
    selected: Option<String>,
    draft: RemoteHost,
    form: FormState,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl RemoteHostsPanel {
    pub fn new() -> Self {
        Self {
            hosts: RemoteHostsFile::default(),
            selected: None,
            draft: default_host(),
            form: FormState::default(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        match remote_host::load() {
            Ok(hosts) => self.hosts = hosts,
            Err(error) => self.error = Some(error),
        }
        self.form.forget("host-");
        cx.notify();
    }

    fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.draft = self
            .hosts
            .hosts
            .iter()
            .find(|host| host.id == id)
            .cloned()
            .unwrap_or_else(default_host);
        self.form.forget("host-");
        cx.notify();
    }

    fn start_new(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.draft = default_host();
        self.form.forget("host-");
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.form.input_value(cx, "host-name").trim().to_string();
        let host = self.form.input_value(cx, "host-address").trim().to_string();
        if host.is_empty() {
            self.error = Some("主机地址不能为空".into());
            self.notice = None;
            cx.notify();
            return;
        }
        let mut draft = self.draft.clone();
        if draft.id.trim().is_empty() {
            let base = format!(
                "host-{}",
                host.replace('.', "-").replace(':', "-")
            );
            let mut id = base.clone();
            let mut suffix = 2;
            while self.hosts.hosts.iter().any(|item| item.id == id) {
                id = format!("{base}-{suffix}");
                suffix += 1;
            }
            draft.id = id;
        }
        draft.name = if name.is_empty() { host.clone() } else { name };
        draft.host = host;
        draft.user = Some(self.form.input_value(cx, "host-user").trim().to_string())
            .filter(|value| !value.is_empty());
        draft.port = self
            .form
            .input_value(cx, "host-port")
            .trim()
            .parse()
            .unwrap_or(22);
        draft.identity_file = Some(self.form.input_value(cx, "host-key").trim().to_string())
            .filter(|value| !value.is_empty());
        draft.workspace = Some(self.form.input_value(cx, "host-workspace").trim().to_string())
            .filter(|value| !value.is_empty());
        let mut hosts = self.hosts.clone();
        if let Some(existing) = hosts.hosts.iter_mut().find(|item| item.id == draft.id) {
            *existing = draft.clone();
        } else {
            hosts.hosts.push(draft.clone());
        }
        match remote_host::save(&hosts) {
            Ok(()) => {
                self.hosts = hosts;
                self.selected = Some(draft.id.clone());
                self.draft = draft;
                self.notice = Some("远程主机已保存".into());
                self.error = None;
                self.form.forget("host-");
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut hosts = self.hosts.clone();
        hosts.hosts.retain(|host| host.id != id);
        match remote_host::save(&hosts) {
            Ok(()) => {
                self.hosts = hosts;
                if self.selected.as_deref() == Some(id) {
                    self.selected = None;
                    self.draft = default_host();
                    self.form.forget("host-");
                }
                self.notice = Some(format!("已删除主机 {id}"));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn import_ssh(&mut self, cx: &mut Context<Self>) {
        match remote_host::remote_host_import_ssh_config_sync() {
            Ok(imported) => {
                let mut hosts = self.hosts.clone();
                let mut added = 0;
                for item in imported {
                    if hosts.hosts.iter().any(|host| host.host == item.host && host.name == item.alias) {
                        continue;
                    }
                    let id = format!("ssh-{}", item.alias);
                    if hosts.hosts.iter().any(|host| host.id == id) {
                        continue;
                    }
                    hosts.hosts.push(RemoteHost {
                        id,
                        name: item.alias,
                        host: item.host,
                        user: item.user,
                        port: item.port,
                        identity_file: item.identity_file,
                        workspace: None,
                        profile: None,
                    });
                    added += 1;
                }
                match remote_host::save(&hosts) {
                    Ok(()) => {
                        self.hosts = hosts;
                        self.notice = Some(format!("已从 ~/.ssh/config 导入 {added} 台主机"));
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.draft.clone();
        let values = [
            ("host-name", draft.name.clone()),
            ("host-address", draft.host.clone()),
            ("host-user", draft.user.clone().unwrap_or_default()),
            ("host-port", draft.port.to_string()),
            ("host-key", draft.identity_file.clone().unwrap_or_default()),
            ("host-workspace", draft.workspace.clone().unwrap_or_default()),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
    }
}

impl Render for RemoteHostsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let hosts = self.hosts.hosts.clone();
        let mut root = div()
            .id("settings-remote-hosts-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(format!("远程主机（{}）", hosts.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                my_gpui_kit::MyButton::new("host-import-ssh")
                                    .label("导入 SSH 配置")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| panel.import_ssh(cx));
                                            }
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new("host-new")
                                    .label("新增主机")
                                    .primary()
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| panel.start_new(cx));
                                            }
                                        }
                                    }),
                            ),
                    ),
            );
        for host in hosts {
            let selected = self.selected.as_deref() == Some(host.id.as_str());
            let id = host.id.clone();
            let weak = weak.clone();
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(if selected { p.accent } else { p.border_subtle })
                    .child(
                        my_gpui_kit::MyListRow::new(format!("host-row-{}", host.id))
                            .aria_label(host.name.clone())
                            .selected(selected)
                            .child(format!(
                                "{} · {}@{}:{}",
                                host.name,
                                host.user.clone().unwrap_or_else(|| "当前用户".into()),
                                host.host,
                                host.port
                            ))
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.select(&id, cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("host-remove-{}", host.id))
                            .label("删除")
                            .danger()
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.remove(&id, cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        self.sync_form(window, cx);
        let mut editor = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child(if self.selected.is_some() { "编辑远程主机" } else { "新增远程主机" }),
            );
        let fields = [
            ("host-name", "显示名称"),
            ("host-address", "主机地址"),
            ("host-user", "用户名（可空）"),
            ("host-port", "端口（默认 22）"),
            ("host-key", "私钥路径（可空）"),
            ("host-workspace", "默认工作区（可空）"),
        ];
        for (id, label) in fields {
            if let Some(input) = self.form.input_entity(id) {
                editor = editor.child(input_row(label, &input));
            }
        }
        editor = editor.child(
            my_gpui_kit::MyButton::new("host-save")
                .label("保存主机")
                .primary()
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| panel.save(cx));
                        }
                    }
                }),
        );
        root = root.child(editor);
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("host-error", error)
                    .title("远程主机错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("host-notice", notice)
                    .title("远程主机")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// omp config.yml 浏览与编辑（19 字段）。
pub struct OmpConfigPanel {
    dirs: AppDirs,
    workspace: String,
    snapshot: Option<OmpConfigSnapshot>,
    form: FormState,
    raw_text: String,
    draft: BTreeMap<String, Value>,
    entries: Vec<ConfigEntry>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl OmpConfigPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            workspace: String::new(),
            snapshot: None,
            form: FormState::default(),
            raw_text: String::new(),
            draft: BTreeMap::new(),
            entries: Vec::new(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, workspace: &str, cx: &mut Context<Self>) {
        self.loaded = true;
        self.workspace = workspace.to_string();
        self.error = None;
        self.notice = None;
        self.draft.clear();
        self.form.forget("ompcfg-");
        self.form.forget("ompcfg-entry::");
        match omp_config::read_config(&self.dirs, Some(workspace)) {
            Ok(snapshot) => {
                self.raw_text = snapshot.raw.clone();
                self.snapshot = Some(snapshot);
            }
            Err(error) => {
                self.error = Some(error);
                self.snapshot = None;
            }
        }
        self.reload_entries();
        cx.notify();
    }

    fn reload_entries(&mut self) {
        match omp_config::list_entries(&self.dirs) {
            Ok(entries) => self.entries = entries,
            Err(error) => {
                self.entries.clear();
                self.error.get_or_insert(error);
            }
        }
    }

    pub fn set_workspace(&mut self, workspace: &str, cx: &mut Context<Self>) {
        if self.workspace == workspace {
            return;
        }
        self.workspace = workspace.to_string();
        self.refresh(workspace, cx);
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.clone() else {
            return;
        };
        let values = [
            ("ompcfg-theme-dark", snapshot.theme_dark.clone()),
            ("ompcfg-theme-light", snapshot.theme_light.clone()),
            ("ompcfg-symbol-preset", snapshot.symbol_preset.clone()),
            ("ompcfg-memory-backend", snapshot.memory_backend.clone()),
            ("ompcfg-approval-mode", snapshot.approval_mode.clone()),
            (
                "ompcfg-marketplace-auto-update",
                snapshot.marketplace_auto_update.clone(),
            ),
            (
                "ompcfg-task-concurrency",
                snapshot
                    .task_max_concurrency
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            ),
            (
                "ompcfg-task-per-call-model",
                snapshot.task_per_call_model.clone(),
            ),
            ("ompcfg-task-max-effort", snapshot.task_max_effort.clone()),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
        self.form
            .textarea(window, cx, "ompcfg-raw", &self.raw_text.clone(), "YAML 原文");
        for (index, entry) in self.entries.iter().enumerate() {
            self.form.input(
                window,
                cx,
                &format!("ompcfg-entry::{index}"),
                &entry.value,
                "",
            );
        }
    }

    fn save_entries(&mut self, cx: &mut Context<Self>) {
        let mut patches = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.redacted {
                continue;
            }
            let value = self
                .form
                .input_value(cx, &format!("ompcfg-entry::{index}"));
            if value != entry.value {
                patches.push(ConfigEntryPatch {
                    key: entry.key.clone(),
                    kind: entry.kind.clone(),
                    value,
                });
            }
        }
        if patches.is_empty() {
            self.notice = Some("没有修改任何配置项".into());
            cx.notify();
            return;
        }
        match omp_config::save_entries(&self.dirs, &patches) {
            Ok(snapshot) => {
                self.raw_text = snapshot.raw.clone();
                self.snapshot = Some(snapshot);
                self.error = None;
                self.notice = Some(format!("已写回 {} 个配置项", patches.len()));
                self.form.forget("ompcfg-");
                self.form.forget("ompcfg-entry::");
                self.reload_entries();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn save_patch(&mut self, cx: &mut Context<Self>) {
        let mut patch = serde_json::Map::new();
        let mut set_string = |key: &str, value: String| {
            if value.trim().is_empty() {
                patch.insert(key.into(), Value::Null);
            } else {
                patch.insert(key.into(), Value::String(value.trim().to_string()));
            }
        };
        set_string("themeDark", self.form.input_value(cx, "ompcfg-theme-dark"));
        set_string("themeLight", self.form.input_value(cx, "ompcfg-theme-light"));
        set_string("symbolPreset", self.form.input_value(cx, "ompcfg-symbol-preset"));
        set_string("memoryBackend", self.form.input_value(cx, "ompcfg-memory-backend"));
        set_string("approvalMode", self.form.input_value(cx, "ompcfg-approval-mode"));
        set_string(
            "marketplaceAutoUpdate",
            self.form.input_value(cx, "ompcfg-marketplace-auto-update"),
        );
        set_string(
            "taskPerCallModel",
            self.form.input_value(cx, "ompcfg-task-per-call-model"),
        );
        set_string(
            "taskMaxEffort",
            self.form.input_value(cx, "ompcfg-task-max-effort"),
        );
        let concurrency = self.form.input_value(cx, "ompcfg-task-concurrency");
        if !concurrency.trim().is_empty() {
            match concurrency.trim().parse::<u32>() {
                Ok(value) => {
                    patch.insert("taskMaxConcurrency".into(), Value::from(value));
                }
                Err(_) => {
                    self.error = Some(format!("任务并发不是数字：{concurrency}"));
                    cx.notify();
                    return;
                }
            }
        }
        for (key, field) in [
            ("startupQuiet", "ompcfg-startup-quiet"),
            ("startupShowSplash", "ompcfg-startup-splash"),
            ("webSearchEnabled", "ompcfg-web-search"),
            ("hindsightGlobalScope", "ompcfg-hindsight-scope"),
            ("btwInject", "ompcfg-btw-inject"),
            ("composerPredictionAlternatives", "ompcfg-prediction-alternatives"),
        ] {
            if let Some(value) = self.draft.get(field) {
                patch.insert(key.into(), value.clone());
            }
        }
        if let Some(value) = self.draft.get("ompcfg-role-storage") {
            patch.insert("modelRoleStorage".into(), value.clone());
        }
        if let Some(value) = self.draft.get("ompcfg-update-auto") {
            patch.insert("updateAuto".into(), value.clone());
        }
        let workspace = self.workspace.clone();
        match omp_config::save_config_patch(&self.dirs, Some(&workspace), &Value::Object(patch)) {
            Ok(snapshot) => {
                self.raw_text = snapshot.raw.clone();
                self.snapshot = Some(snapshot);
                self.notice = Some("omp 配置已保存".into());
                self.error = None;
                self.draft.clear();
                self.form.forget("ompcfg-");
                self.form.forget("ompcfg-entry::");
                self.reload_entries();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn save_raw(&mut self, cx: &mut Context<Self>) {
        let raw = self.form.textarea_value(cx, "ompcfg-raw");
        match omp_config::save_config_raw(&self.dirs, &raw) {
            Ok(snapshot) => {
                self.raw_text = snapshot.raw.clone();
                self.snapshot = Some(snapshot);
                self.notice = Some("config.yml 原始内容已保存".into());
                self.error = None;
                self.form.forget("ompcfg-");
                self.form.forget("ompcfg-entry::");
                self.reload_entries();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, field: &str, value: bool) {
        self.draft.insert(field.to_string(), Value::Bool(value));
    }

    fn toggle_value(&self, field: &str, default: bool) -> bool {
        self.draft
            .get(field)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }
}

impl Render for OmpConfigPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let Some(snapshot) = self.snapshot.clone() else {
            return div()
                .id("settings-omp-config-panel")
                .test_support()
                .p_3()
                .child(
                    my_gpui_kit::MyAlert::new(
                        "ompcfg-error",
                        self.error.clone().unwrap_or_else(|| "尚未读取配置".into()),
                    )
                    .title("omp 配置")
                    .tone(my_gpui_kit::MyTone::Danger),
                );
        };
        self.sync_form(window, cx);
        let mut root = div()
            .id("settings-omp-config-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("omp 配置（config.yml）"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("全局配置：{}", snapshot.path)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!(
                        "项目配置：{}（{}）",
                        snapshot.project_path,
                        if snapshot.project_exists { "存在" } else { "不存在" }
                    )),
            );
        let fields = [
            ("ompcfg-theme-dark", "深色主题"),
            ("ompcfg-theme-light", "浅色主题"),
            ("ompcfg-symbol-preset", "符号预设（unicode/nerd/ascii）"),
            ("ompcfg-memory-backend", "记忆后端（off/local/hindsight/mnemopi）"),
            ("ompcfg-approval-mode", "审批模式（always-ask/write/yolo）"),
            ("ompcfg-marketplace-auto-update", "市场自动更新（off/notify/auto）"),
            ("ompcfg-task-concurrency", "任务并发（1-64）"),
            ("ompcfg-task-per-call-model", "任务单次调用模型"),
            ("ompcfg-task-max-effort", "任务最大推理强度"),
        ];
        for (id, label) in fields {
            if let Some(input) = self.form.input_entity(id) {
                root = root.child(input_row(label, &input));
            }
        }
        let role_storage = self
            .draft
            .get("ompcfg-role-storage")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| snapshot.model_role_storage.clone());
        let selected_role = match role_storage.as_str() {
            "project" => 1,
            _ => 0,
        };
        root = root.child(
            my_gpui_kit::MySelect::new("ompcfg-role-storage")
                .option("global", "全局")
                .option("project", "项目")
                .selected(Some(selected_role))
                .on_change({
                    let weak = weak.clone();
                    move |index, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.draft.insert(
                                    "ompcfg-role-storage".into(),
                                    Value::String(if index == 1 { "project" } else { "global" }.into()),
                                );
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        let toggles = [
            ("ompcfg-startup-quiet", "启动安静模式", snapshot.startup_quiet.unwrap_or(false)),
            ("ompcfg-startup-splash", "启动显示 Splash", snapshot.startup_show_splash.unwrap_or(true)),
            ("ompcfg-update-auto", "自动更新", snapshot.update_auto.unwrap_or(true)),
            ("ompcfg-web-search", "启用网页搜索", snapshot.web_search_enabled.unwrap_or(true)),
            ("ompcfg-hindsight-scope", "Hindsight 全局作用域", snapshot.hindsight_global_scope.unwrap_or(false)),
            ("ompcfg-btw-inject", "注入旁路上下文", snapshot.btw_inject.unwrap_or(false)),
            (
                "ompcfg-prediction-alternatives",
                "输入预测候选",
                snapshot.composer_prediction_alternatives.unwrap_or(true),
            ),
        ];
        for (id, label, default) in toggles {
            let checked = self.toggle_value(id, default);
            let id = id.to_string();
            root = root.child(
                my_gpui_kit::MyToggle::new(id.clone())
                    .label(label.to_string())
                    .checked(checked)
                    .on_change({
                        let weak = weak.clone();
                        move |value, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.toggle(&id, value);
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );
        }
        if let Some(area) = self.form.textarea_entity("ompcfg-raw") {
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(my_gpui_kit::MyTextArea::new(&area).rows(8).label("config.yml 原文"))
                    .child(
                        my_gpui_kit::MyButton::new("ompcfg-raw-save")
                            .label("保存原始配置")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_raw(cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        root = root.child(
            my_gpui_kit::MyButton::new("ompcfg-save")
                .label("保存配置")
                .primary()
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| panel.save_patch(cx));
                        }
                    }
                }),
        );
        if !self.entries.is_empty() {
            let mut browser = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child(format!("全量配置项（{}）", self.entries.len())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("只写回修改过的条目；数组/record 填 JSON，布尔填 true/false，留空删除。"),
                );
            for (index, entry) in self.entries.iter().enumerate() {
                let label = format!(
                    "{}（{} · {}{}）",
                    entry.key,
                    entry.tab,
                    entry.kind,
                    if entry.set { "" } else { " · 未设置" }
                );
                let label = if entry.redacted {
                    format!("{label} · 已脱敏，不可编辑")
                } else {
                    label
                };
                let input = self.form.input_entity(&format!("ompcfg-entry::{index}"));
                if let Some(input) = input {
                    browser = browser.child(
                        my_gpui_kit::MyInput::new(&input)
                            .label(label)
                            .disabled(entry.redacted),
                    );
                }
            }
            browser = browser.child(
                my_gpui_kit::MyButton::new("ompcfg-entries-save")
                    .label("保存修改的配置项")
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.save_entries(cx));
                            }
                        }
                    }),
            );
            root = root.child(browser);
        }
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("ompcfg-error", error)
                    .title("omp 配置错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("ompcfg-notice", notice)
                    .title("omp 配置")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// 远程访问配置（remote.json）。GPUI 暂无 relay/同步服务，只读写配置并如实提示。
pub struct RemoteControlPanel {
    dirs: AppDirs,
    config: RemoteAccessConfig,
    form: FormState,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl RemoteControlPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            config: RemoteAccessConfig::default(),
            form: FormState::default(),
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        self.form.forget("remote-");
        match session_sync::load_remote_access(&self.dirs) {
            Ok(config) => self.config = config,
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.config.clone();
        let room = serde_json::to_string_pretty(&config.room_options).unwrap_or_else(|_| "[]".into());
        let values = [
            ("remote-relay-url", config.relay_url.clone()),
            ("remote-secret", config.secret.clone()),
            ("remote-enroll-id", config.enroll_id.clone()),
            ("remote-code-mode", config.code_mode.clone()),
            ("remote-models-sync-key", config.models_sync_key.clone()),
            ("remote-models-sync-last", config.models_sync_last.clone()),
            ("remote-session-sync-key", config.session_sync_key.clone()),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
        self.form
            .textarea(window, cx, "remote-room-options", &room, "JSON 数组");
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let mut config = self.config.clone();
        config.relay_url = self.form.input_value(cx, "remote-relay-url").trim().into();
        config.secret = self.form.input_value(cx, "remote-secret").trim().into();
        config.enroll_id = self.form.input_value(cx, "remote-enroll-id").trim().into();
        config.code_mode = self.form.input_value(cx, "remote-code-mode").trim().into();
        config.models_sync_key = self.form.input_value(cx, "remote-models-sync-key").trim().into();
        config.models_sync_last = self.form.input_value(cx, "remote-models-sync-last").trim().into();
        config.session_sync_key = self.form.input_value(cx, "remote-session-sync-key").trim().into();
        let room = self.form.textarea_value(cx, "remote-room-options");
        match serde_json::from_str::<Value>(if room.trim().is_empty() { "[]" } else { &room }) {
            Ok(value) => config.room_options = value,
            Err(error) => {
                self.error = Some(format!("roomOptions 不是有效 JSON：{error}"));
                cx.notify();
                return;
            }
        }
        match session_sync::save_remote_access(&self.dirs, &config) {
            Ok(saved) => {
                self.config = saved;
                self.error = None;
                self.notice = Some("远程访问配置已保存到 remote.json；relay 服务未接通，未发起同步".into());
                self.form.forget("remote-");
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn not_connected(&mut self, cx: &mut Context<Self>) {
        self.notice = Some("GPUI 桌面端暂未接通远程访问 relay 服务，本次仅保存本地配置".into());
        self.error = None;
        cx.notify();
    }
}

impl Render for RemoteControlPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        let config = self.config.clone();
        self.sync_form(window, cx);
        let mut root = div()
            .id("settings-remote-access-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("远程访问与会话同步"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("配置保存在 remote.json；GPUI 暂未内置 relay、设备登记与同步服务。"),
            );
        let fields = [
            ("remote-relay-url", "Relay URL"),
            ("remote-secret", "注册码 / Secret"),
            ("remote-enroll-id", "设备登记 ID"),
            ("remote-code-mode", "验证码模式"),
            ("remote-models-sync-key", "模型同步 Key"),
            ("remote-models-sync-last", "上次模型同步"),
            ("remote-session-sync-key", "会话同步 Key"),
        ];
        for (id, label) in fields {
            if let Some(input) = self.form.input_entity(id) {
                root = root.child(input_row(label, &input));
            }
        }
        if let Some(area) = self.form.textarea_entity("remote-room-options") {
            root = root.child(my_gpui_kit::MyTextArea::new(&area).rows(4).label("房间选项 JSON"));
        }
        let toggles = [
            ("remote-models-sync", "启用模型同步", config.models_sync_enabled),
            ("remote-session-sync", "启用会话同步", config.session_sync_enabled),
            ("remote-session-sync-auto", "自动同步会话", config.session_sync_auto),
        ];
        for (id, label, checked) in toggles {
            let id = id.to_string();
            root = root.child(
                my_gpui_kit::MyToggle::new(id.clone())
                    .label(label.to_string())
                    .checked(checked)
                    .on_change({
                        let weak = weak.clone();
                        move |value, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    match id.as_str() {
                                        "remote-models-sync" => panel.config.models_sync_enabled = value,
                                        "remote-session-sync" => panel.config.session_sync_enabled = value,
                                        _ => panel.config.session_sync_auto = value,
                                    }
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );
        }
        root = root.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("remote-save")
                        .label("保存远程配置")
                        .primary()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.save(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("remote-enroll")
                        .label("设备登记")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.not_connected(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("remote-sync-models")
                        .label("立即同步模型")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.not_connected(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("remote-sync-sessions")
                        .label("立即同步会话")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.not_connected(cx));
                                }
                            }
                        }),
                ),
        );
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("remote-error", error)
                    .title("远程访问错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("remote-notice", notice)
                    .title("远程访问")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::AppContext as _;

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        let dirs = AppDirs::new(
            "workspace-view-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        dirs
    }

    #[my_gpui_kit::test]
    fn omp_config_panel_refresh_reads_config_snapshot(cx: &mut my_gpui_kit::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let patch = serde_json::json!({
            "themeDark": "titanium",
            "themeLight": "light",
            "approvalMode": "write",
        });
        omp_config::save_config_patch(&dirs, None, &patch).unwrap();
        let panel = cx.new(|_| OmpConfigPanel::new(&dirs));
        panel.update(cx, |panel, cx| panel.refresh("", cx));
        let (loaded, approval_mode, error) = panel.update(cx, |panel, _| {
            (
                panel.loaded,
                panel
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.approval_mode.clone()),
                panel.error.clone(),
            )
        });
        assert!(loaded);
        assert_eq!(approval_mode.as_deref(), Some("write"));
        assert!(error.is_none());
    }

    #[my_gpui_kit::test]
    fn remote_control_panel_refresh_reads_remote_json(cx: &mut my_gpui_kit::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let mut config = RemoteAccessConfig::default();
        config.relay_url = "https://relay.example.com".into();
        config.session_sync_enabled = true;
        session_sync::save_remote_access(&dirs, &config).unwrap();
        let panel = cx.new(|_| RemoteControlPanel::new(&dirs));
        panel.update(cx, |panel, cx| panel.refresh(cx));
        let (loaded, relay_url, session_sync_enabled, error) = panel.update(cx, |panel, _| {
            (
                panel.loaded,
                panel.config.relay_url.clone(),
                panel.config.session_sync_enabled,
                panel.error.clone(),
            )
        });
        assert!(loaded);
        assert_eq!(relay_url, "https://relay.example.com");
        assert!(session_sync_enabled);
        assert!(error.is_none());
    }
}

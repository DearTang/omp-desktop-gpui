//! 扩展设置 6 页：MCP、技能、插件、命令与钩子、工具、子智能体。
//!
//! 本地配置读写（`~/.omp`、项目 `.omp`）+ 插件/技能安装卸载委托 `omp plugin|skill` CLI（后台线程执行）。

use std::fs;
use std::path::{Path, PathBuf};

use my_gpui_kit::component::input::{InputEvent, InputState};
use my_gpui_kit::{
    div, input_state, prelude::FluentBuilder as _, px, AnyElement, AppContext as _, Context,
    Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use omp_core::host::AppDirs;
use omp_core::{expert_teams, mcp_config, plugin_market, skill_market};

use super::form::FormState;
use super::model::Catalog;
use super::state::SettingsState;

/// 非空参数校验后返回去空白字符串。
fn non_empty_arg(value: &str, empty_message: &'static str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(empty_message.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// `omp plugin install <spec>` 参数（spec 作单个 argv，不经 shell 拼接）。
pub(crate) fn plugin_install_args(spec: &str) -> Result<Vec<String>, String> {
    let spec = non_empty_arg(spec, "请输入插件包名或路径")?;
    Ok(vec!["plugin".into(), "install".into(), spec])
}

/// `omp plugin uninstall <name>` 参数。
pub(crate) fn plugin_uninstall_args(name: &str) -> Result<Vec<String>, String> {
    let name = non_empty_arg(name, "插件名不能为空")?;
    Ok(vec!["plugin".into(), "uninstall".into(), name])
}

/// `omp skill install -g -y <spec>` 参数（全局安装 Skillshare 注册表技能）。
pub(crate) fn skill_install_args(spec: &str) -> Result<Vec<String>, String> {
    let spec = non_empty_arg(spec, "请输入注册表技能包名（如 @alice/pdf-tools）或本地路径")?;
    Ok(vec![
        "skill".into(),
        "install".into(),
        "-g".into(),
        "-y".into(),
        spec,
    ])
}

/// 扩展域 6 个子页（与 settings-fields.json 的 extensions 域一致）。
pub const EXTENSION_PAGES: [&str; 6] = [
    "extensions.mcp",
    "extensions.skills",
    "extensions.plugins",
    "extensions.commands",
    "extensions.tools",
    "extensions.subagents",
];

/// 扩展域页面统一渲染入口；非扩展页返回 `None`。
pub fn render_page(
    state: &SettingsState,
    page: &str,
    window: &mut Window,
    cx: &mut Context<SettingsState>,
) -> Option<AnyElement> {
    if !EXTENSION_PAGES.contains(&page) {
        return None;
    }
    let catalog = Catalog::get();
    let mut content = div()
        .flex()
        .flex_col()
        .gap_3()
        .id(format!("settings-extensions-page-{page}"))
        .test_support();
    for (_, fields) in catalog.groups_on(page) {
        let group = fields
            .first()
            .map(|field| field.group_label.clone())
            .unwrap_or_default();
        content = content.child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(group),
        );
    }
    let dirs = state.dirs.clone();
    let cwd = state.current_workspace.clone();
    match page {
        "extensions.mcp" => {
            let panel = window.use_keyed_state("settings-ext-mcp", cx, |_, cx| {
                McpPanel::new(&dirs)
            });
            if panel.read(cx).cwd() != cwd {
                panel.update(cx, |panel, cx| panel.set_cwd(cwd, cx));
            }
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        "extensions.skills" => {
            let panel = window.use_keyed_state("settings-ext-skills", cx, |_, cx| {
                SkillsPanel::new(&dirs)
            });
            if panel.read(cx).cwd() != cwd {
                panel.update(cx, |panel, cx| panel.set_cwd(cwd, cx));
            }
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        "extensions.plugins" => {
            let panel = window.use_keyed_state("settings-ext-plugins", cx, |_, cx| {
                PluginsPanel::new(&dirs)
            });
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        "extensions.commands" => {
            let panel = window.use_keyed_state("settings-ext-commands", cx, |_, cx| {
                CommandsPanel::new(&dirs)
            });
            if panel.read(cx).cwd() != cwd {
                panel.update(cx, |panel, cx| panel.set_cwd(cwd, cx));
            }
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        "extensions.tools" => {
            let panel = window.use_keyed_state("settings-ext-tools", cx, |_, cx| {
                ToolsPanel::new(&dirs)
            });
            if panel.read(cx).cwd() != cwd {
                panel.update(cx, |panel, cx| panel.set_cwd(cwd, cx));
            }
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        "extensions.subagents" => {
            let panel = window.use_keyed_state("settings-ext-subagents", cx, |_, cx| {
                SubagentsPanel::new(&dirs)
            });
            if panel.read(cx).cwd() != cwd {
                panel.update(cx, |panel, cx| panel.set_cwd(cwd, cx));
            }
            if !panel.read(cx).is_loaded() {
                panel.update(cx, |panel, cx| panel.refresh(cx));
            }
            content = content.child(panel);
        }
        _ => {}
    }
    Some(content.into_any_element())
}

// ───────────────────────────── 扫描辅助 ─────────────────────────────

/// 项目级 + 用户级配置根：项目在前，同名条目优先项目级。
fn config_roots(dirs: &AppDirs, cwd: &str, sub: &str) -> Vec<(PathBuf, &'static str)> {
    let mut roots = Vec::new();
    let cwd = cwd.trim();
    if !cwd.is_empty() {
        roots.push((Path::new(cwd).join(".omp").join(sub), "project"));
    }
    if let Ok(agent) = dirs.omp_dir() {
        roots.push((agent.join(sub), "user"));
    }
    roots
}

fn frontmatter_description(text: &str) -> String {
    skill_market::parse_frontmatter(text)
        .get("description")
        .cloned()
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandItem {
    pub name: String,
    pub description: String,
    pub source: String,
}

/// 扫描斜杠命令目录下的 `*.md`，读取 frontmatter description。
pub fn scan_commands(roots: &[(PathBuf, &'static str)]) -> Vec<CommandItem> {
    let mut items = Vec::new();
    for (root, source) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let text = fs::read_to_string(&path).unwrap_or_default();
            items.push(CommandItem {
                name: name.to_string(),
                description: frontmatter_description(&text),
                source: (*source).to_string(),
            });
        }
    }
    items.sort_by(|left, right| left.name.cmp(&right.name));
    items.dedup_by(|left, right| left.name == right.name);
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookItem {
    pub phase: String,
    pub tool: String,
    pub file: String,
    pub source: String,
}

/// 扫描 `hooks/{pre,post}/<tool>.<ext>`。
pub fn scan_hooks(roots: &[(PathBuf, &'static str)]) -> Vec<HookItem> {
    let mut items = Vec::new();
    for (root, source) in roots {
        for phase in ["pre", "post"] {
            let Ok(entries) = fs::read_dir(root.join(phase)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                let tool = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(file);
                items.push(HookItem {
                    phase: phase.to_string(),
                    tool: tool.to_string(),
                    file: file.to_string(),
                    source: (*source).to_string(),
                });
            }
        }
    }
    items.sort_by(|left, right| {
        left.phase
            .cmp(&right.phase)
            .then_with(|| left.tool.cmp(&right.tool))
            .then_with(|| left.source.cmp(&right.source))
    });
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolItem {
    pub name: String,
    pub kind: String,
    pub source: String,
}

/// 扫描自定义工具目录下的文件。
pub fn scan_tools(roots: &[(PathBuf, &'static str)]) -> Vec<ToolItem> {
    let mut items = Vec::new();
    for (root, source) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let kind = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_string();
            items.push(ToolItem {
                name: name.to_string(),
                kind,
                source: (*source).to_string(),
            });
        }
    }
    items.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.source.cmp(&right.source))
    });
    items.dedup_by(|left, right| left.name == right.name);
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentItem {
    pub name: String,
    pub description: String,
    pub source: String,
}

/// 扫描子智能体目录下的 `*.md`，名称优先取 frontmatter `name`。
pub fn scan_subagents(roots: &[(PathBuf, &'static str)]) -> Vec<AgentItem> {
    let mut items = Vec::new();
    for (root, source) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let text = fs::read_to_string(&path).unwrap_or_default();
            let meta = skill_market::parse_frontmatter(&text);
            let name = meta
                .get("name")
                .filter(|value| !value.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| stem.to_string());
            let description = meta.get("description").cloned().unwrap_or_default();
            items.push(AgentItem {
                name,
                description,
                source: (*source).to_string(),
            });
        }
    }
    items.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.source.cmp(&right.source))
    });
    items.dedup_by(|left, right| left.name == right.name);
    items
}

fn error_alert(id: &str, error: &str) -> AnyElement {
    my_gpui_kit::MyAlert::new(id.to_string(), error.to_string())
        .title("操作失败")
        .tone(my_gpui_kit::MyTone::Danger)
        .into_any_element()
}

fn notice_tag(text: &str) -> AnyElement {
    my_gpui_kit::MyTag::new(text.to_string())
        .tone(my_gpui_kit::MyTone::Success)
        .into_any_element()
}

fn empty_hint(id: &str, text: &str, p: my_gpui_kit::theme::Palette) -> AnyElement {
    div()
        .id(id.to_string())
        .test_support()
        .text_xs()
        .text_color(p.text_tertiary)
        .child(text.to_string())
        .into_any_element()
}

fn section_card(
    title: &str,
    p: my_gpui_kit::theme::Palette,
) -> my_gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
}

// ───────────────────────────── MCP 面板 ─────────────────────────────

struct McpPrefill {
    name: String,
    command: String,
    args: String,
    url: String,
    env: String,
}

pub struct McpPanel {
    dirs: AppDirs,
    cwd: String,
    servers: Vec<mcp_config::McpServerEntry>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
    form: FormState,
    transport: String,
    scope: String,
    editing: Option<String>,
    editing_scope: Option<String>,
    prefill: Option<McpPrefill>,
}

impl McpPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            cwd: String::new(),
            servers: Vec::new(),
            error: None,
            notice: None,
            loaded: false,
            form: FormState::default(),
            transport: "stdio".into(),
            scope: "user".into(),
            editing: None,
            editing_scope: None,
            prefill: None,
        }
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.reload();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        match mcp_config::list_servers(&self.dirs, cwd) {
            Ok(servers) => {
                self.servers = servers;
                self.error = None;
            }
            Err(error) => {
                self.servers.clear();
                self.error = Some(error);
            }
        }
    }

    fn edit(&mut self, entry: &mcp_config::McpServerEntry) {
        self.editing = Some(entry.name.clone());
        self.editing_scope = Some(entry.source.clone());
        self.transport = entry.transport.clone();
        self.scope = entry.source.clone();
        self.prefill = Some(McpPrefill {
            name: entry.name.clone(),
            command: entry.command.clone(),
            args: mcp_config::format_mcp_args(&entry.args),
            url: entry.url.clone(),
            env: entry.env.clone(),
        });
        self.notice = Some(format!("正在编辑：{}", entry.name));
    }

    fn reset(&mut self) {
        self.editing = None;
        self.editing_scope = None;
        self.prefill = Some(McpPrefill {
            name: String::new(),
            command: String::new(),
            args: String::new(),
            url: String::new(),
            env: String::new(),
        });
        self.form.forget("mcp-");
        self.notice = Some("已清空编辑表单".into());
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let draft = mcp_config::McpServerDraft {
            name: self.form.input_value(cx, "mcp-name"),
            transport: self.transport.clone(),
            command: self.form.input_value(cx, "mcp-command"),
            args: self.form.input_value(cx, "mcp-args"),
            url: self.form.input_value(cx, "mcp-url"),
            env: self.form.textarea_value(cx, "mcp-env"),
            scope: self.scope.clone(),
        };
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        let previous = self.editing.clone();
        let previous_scope = self.editing_scope.clone();
        match mcp_config::save_server(&self.dirs, cwd, &draft) {
            Ok(()) => {
                self.editing = None;
                self.editing_scope = None;
                self.error = None;
                let renamed = previous.as_deref().is_some_and(|old| {
                    old != draft.name.trim() || previous_scope.as_deref() != Some(draft.scope.as_str())
                });
                let mut remove_error = None;
                if renamed {
                    if let Some((old, old_scope)) = previous.as_deref().zip(previous_scope.as_deref()) {
                        if let Err(error) = mcp_config::delete_server(&self.dirs, cwd, old_scope, old) {
                            remove_error = Some(format!("新条目已保存，但旧条目 {old} 未能移除：{error}"));
                        }
                    }
                }
                self.notice = Some(format!("已保存 MCP 服务器：{}", draft.name.trim()));
                self.form.forget("mcp-");
                self.prefill = Some(McpPrefill {
                    name: String::new(),
                    command: String::new(),
                    args: String::new(),
                    url: String::new(),
                    env: String::new(),
                });
                self.reload();
                if remove_error.is_some() {
                    self.error = remove_error;
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn delete(&mut self, name: &str, scope: &str, cx: &mut Context<Self>) {
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        match mcp_config::delete_server(&self.dirs, cwd, scope, name) {
            Ok(()) => {
                self.notice = Some(format!("已删除 MCP 服务器：{name}"));
                self.error = None;
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, name: &str, scope: &str, enabled: bool, cx: &mut Context<Self>) {
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        match mcp_config::set_server_enabled(&self.dirs, cwd, scope, name, enabled) {
            Ok(()) => {
                self.error = None;
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }
}

impl Render for McpPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let mut root = section_card("MCP 服务器", p)
            .id("settings-mcp-panel")
            .test_support();
        root = root.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("读取用户 ~/.omp/agent/mcp.json 与项目 .omp/mcp.json；探活与工具枚举由会话侧完成。"),
        );
        if self.servers.is_empty() {
            root = root.child(empty_hint("mcp-empty", "尚未配置 MCP 服务器", p));
        }
        for entry in self.servers.clone() {
            let name = entry.name.clone();
            let scope = entry.source.clone();
            let enabled = entry.enabled;
            let row = div()
                .id(format!("mcp-row-{}", entry.name))
                .test_support()
                .flex()
                .items_center()
                .gap_3()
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
                        .child(div().text_sm().truncate().child(entry.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .truncate()
                                .child(entry.endpoint_label()),
                        ),
                )
                .child(
                    my_gpui_kit::MyTag::new(if scope == "project" { "项目" } else { "用户" })
                        .outline(),
                )
                .child(
                    my_gpui_kit::MyToggle::new(format!("mcp-toggle-{}", entry.name))
                        .label("启用")
                        .checked(enabled)
                        .on_change({
                            let weak = weak.clone();
                            let name = name.clone();
                            let scope = scope.clone();
                            move |checked, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.toggle(&name, &scope, checked, cx)
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("mcp-edit-{}", entry.name))
                        .label("编辑")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let entry = entry.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.edit(&entry);
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("mcp-delete-{}", entry.name))
                        .label("删除")
                        .small()
                        .danger()
                        .on_click({
                            let weak = weak.clone();
                            let name = name.clone();
                            let scope = scope.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.delete(&name, &scope, cx));
                                }
                            }
                        }),
                );
            root = root.child(row);
        }
        root = root.child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(match &self.editing {
                    Some(name) => format!("编辑服务器：{name}"),
                    None => "新增服务器".to_string(),
                }),
        );
        let name_input = self.form.input(window, cx, "mcp-name", "", "服务器名称");
        let command_input = self.form.input(window, cx, "mcp-command", "", "启动命令（stdio）");
        let args_input = self.form.input(window, cx, "mcp-args", "", "参数（支持引号与逗号）");
        let url_input = self.form.input(window, cx, "mcp-url", "", "URL（非 stdio）");
        let env_area = self.form.textarea(window, cx, "mcp-env", "", "每行 KEY=VALUE");
        if let Some(prefill) = self.prefill.take() {
            self.form.set_input(window, cx, "mcp-name", &prefill.name);
            self.form.set_input(window, cx, "mcp-command", &prefill.command);
            self.form.set_input(window, cx, "mcp-args", &prefill.args);
            self.form.set_input(window, cx, "mcp-url", &prefill.url);
            self.form.set_textarea(window, cx, "mcp-env", &prefill.env);
            cx.notify();
        }
        root = root
            .child(my_gpui_kit::MyInput::new(&name_input).label("名称"))
            .child(
                my_gpui_kit::MySelect::new("mcp-transport")
                    .option("stdio", "stdio")
                    .option("sse", "sse")
                    .option("http", "http")
                    .selected(Some(match self.transport.as_str() {
                        "sse" => 1,
                        "http" => 2,
                        _ => 0,
                    }))
                    .on_change({
                        let weak = weak.clone();
                        move |index, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.transport = match index {
                                        1 => "sse".into(),
                                        2 => "http".into(),
                                        _ => "stdio".into(),
                                    };
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
            .child(my_gpui_kit::MyInput::new(&command_input).label("命令"))
            .child(my_gpui_kit::MyInput::new(&args_input).label("参数"))
            .child(my_gpui_kit::MyInput::new(&url_input).label("URL"))
            .child(my_gpui_kit::MyTextArea::new(&env_area).rows(3).label("环境变量（每行 KEY=VALUE）"))
            .child(
                my_gpui_kit::MySelect::new("mcp-scope")
                    .option("user", "用户级")
                    .option("project", "项目级")
                    .selected(Some(if self.scope == "project" { 1 } else { 0 }))
                    .on_change({
                        let weak = weak.clone();
                        move |index, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.scope = if index == 1 { "project".into() } else { "user".into() };
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("mcp-save")
                            .label("保存服务器")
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
                        my_gpui_kit::MyButton::new("mcp-reset")
                            .label("清空表单")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.reset();
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("MCP 市场与工具列表（McpMarketPanel/McpToolsDialog）需要网络与运行中的服务器，GPUI 仅管理本地配置（降级登记）。"),
            );
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(error_alert("mcp-error", &error))
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(notice_tag(&notice))
        });
        root.into_any_element()
    }
}

// ───────────────────────────── 技能面板 ─────────────────────────────

pub struct SkillsPanel {
    dirs: AppDirs,
    cwd: String,
    skills: Vec<skill_market::SkillEntry>,
    market: Vec<skill_market::MarketSkill>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
    query: String,
    search: Option<Entity<InputState>>,
    search_subscription: Option<Subscription>,
    form: FormState,
    form_open: bool,
    form_scope: String,
    confirm_delete: Option<(String, String)>,
    /// 注册表安装输入（`omp skill install`）。
    install_spec: String,
    install_input: Option<Entity<InputState>>,
    install_subscription: Option<Subscription>,
    busy: bool,
    /// 注册表搜索结果（`omp skill search --json`）。
    registry_hits: Vec<skill_market::RegistrySkillHit>,
    registry_busy: bool,
    /// 发布输入（技能目录）与预检/发布状态。
    publish_dir: String,
    publish_input: Option<Entity<InputState>>,
    publish_subscription: Option<Subscription>,
    publish_busy: bool,
    publish_preview: Option<String>,
    publish_confirm: bool,
}

impl SkillsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            cwd: String::new(),
            skills: Vec::new(),
            market: Vec::new(),
            error: None,
            notice: None,
            loaded: false,
            query: String::new(),
            search: None,
            search_subscription: None,
            form: FormState::default(),
            form_open: false,
            form_scope: "user".into(),
            confirm_delete: None,
            install_spec: String::new(),
            install_input: None,
            install_subscription: None,
            busy: false,
            registry_hits: Vec::new(),
            registry_busy: false,
            publish_dir: String::new(),
            publish_input: None,
            publish_subscription: None,
            publish_busy: false,
            publish_preview: None,
            publish_confirm: false,
        }
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.reload();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        self.error = None;
        self.skills = match skill_market::list_skills(&self.dirs, cwd) {
            Ok(skills) => skills,
            Err(error) => {
                self.error = Some(error);
                Vec::new()
            }
        };
        self.market = match skill_market::list_market_skills(&self.dirs) {
            Ok(market) => market,
            Err(error) => {
                self.error = Some(error);
                Vec::new()
            }
        };
    }

    fn toggle(&mut self, name: &str, enabled: bool, cx: &mut Context<Self>) {
        match omp_core::omp_config::set_skill_enabled(&self.dirs, name, enabled) {
            Ok(_) => {
                self.notice = Some(format!(
                    "已{}技能：{name}",
                    if enabled { "启用" } else { "禁用" }
                ));
                self.error = None;
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn request_delete(&mut self, name: &str, scope: &str, cx: &mut Context<Self>) {
        self.confirm_delete = Some((name.to_string(), scope.to_string()));
        cx.notify();
    }

    fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some((name, scope)) = self.confirm_delete.take() else {
            return;
        };
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        match skill_market::delete_skill(&self.dirs, cwd, &scope, &name) {
            Ok(()) => {
                self.notice = Some(format!("已删除技能：{name}"));
                self.error = None;
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn toggle_form(&mut self, cx: &mut Context<Self>) {
        self.form_open = !self.form_open;
        if !self.form_open {
            self.form.forget("skill-");
        }
        cx.notify();
    }

    fn save_form(&mut self, cx: &mut Context<Self>) {
        let name = self.form.input_value(cx, "skill-name");
        let description = self.form.input_value(cx, "skill-desc");
        let content = self.form.textarea_value(cx, "skill-body");
        let scope = self.form_scope.clone();
        let cwd = self.cwd.trim();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        match skill_market::save_skill(&self.dirs, cwd, &scope, &name, &description, &content, None)
        {
            Ok(()) => {
                self.notice = Some(format!("已保存技能：{}", name.trim()));
                self.error = None;
                self.form_open = false;
                self.form.forget("skill-");
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    /// 从 Skillshare 注册表安装技能：后台跑 `omp skill install -g -y <spec>`，完成后刷新本地技能列表。
    fn start_install(&mut self, cx: &mut Context<Self>) {
        let args = match skill_install_args(&self.install_spec) {
            Ok(args) => args,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let spec = self.install_spec.trim().to_string();
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(300),
                        None,
                        "技能安装",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.error = None;
                        panel.notice = Some(format!("已安装技能：{spec}"));
                    }
                    Ok(out) => {
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                panel.reload();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 后台跑 `omp skill search <query> --json`，结果写入注册表列表。
    fn search_registry(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            self.error = Some("请输入搜索关键词".into());
            self.notice = None;
            cx.notify();
            return;
        }
        if self.registry_busy {
            return;
        }
        self.registry_busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec![
                "skill".to_string(),
                "search".to_string(),
                query,
                "--json".to_string(),
            ];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(60),
                        None,
                        "搜索技能注册表",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.registry_busy = false;
                match result {
                    Ok(out) if out.ok => match skill_market::parse_skill_search(&out.output) {
                        Ok(hits) => {
                            panel.registry_hits = hits;
                            panel.error = None;
                            if panel.registry_hits.is_empty() {
                                panel.notice = Some("注册表没有匹配的技能".into());
                            }
                        }
                        Err(error) => panel.error = Some(error),
                    },
                    Ok(out) => {
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_hit(&mut self, spec: String, cx: &mut Context<Self>) {
        self.install_spec = spec;
        self.start_install(cx);
    }

    /// 发布预检：后台跑 `omp skill publish <dir> --dry-run`，成功后进入确认态。
    fn precheck_publish(&mut self, cx: &mut Context<Self>) {
        let dir = self.publish_dir.trim().to_string();
        if dir.is_empty() {
            self.error = Some("请填写要发布的技能目录".into());
            self.notice = None;
            cx.notify();
            return;
        }
        if self.publish_busy {
            return;
        }
        self.publish_busy = true;
        self.publish_preview = None;
        self.publish_confirm = false;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec![
                "skill".to_string(),
                "publish".to_string(),
                dir,
                "--dry-run".to_string(),
            ];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(120),
                        None,
                        "技能发布预检",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.publish_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.publish_preview = Some(out.output.trim().to_string());
                        panel.publish_confirm = true;
                        panel.error = None;
                    }
                    Ok(out) => {
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_publish(&mut self, cx: &mut Context<Self>) {
        self.publish_confirm = false;
        cx.notify();
    }

    /// 确认后后台跑 `omp skill publish <dir>`；缺 registry token 时错误明示。
    fn confirm_publish(&mut self, cx: &mut Context<Self>) {
        let dir = self.publish_dir.trim().to_string();
        if dir.is_empty() || self.publish_busy {
            return;
        }
        self.publish_confirm = false;
        self.publish_busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec!["skill".to_string(), "publish".to_string(), dir];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(300),
                        None,
                        "技能发布",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.publish_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.publish_preview = Some(out.output.trim().to_string());
                        panel.notice = Some("技能已发布".into());
                        panel.error = None;
                    }
                    Ok(out) => {
                        panel.publish_preview = Some(out.output.trim().to_string());
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn source_label(skill: &skill_market::SkillEntry) -> String {
        match skill.source.as_str() {
            "project" => "项目".into(),
            "user" => "用户".into(),
            "managed" => "自动习得".into(),
            "agents" => "agents".into(),
            "plugin" => match &skill.plugin_name {
                Some(plugin) => format!("插件 · {plugin}"),
                None => "插件".into(),
            },
            other => other.to_string(),
        }
    }
}

fn visibility_label(source: &str) -> String {
    match source {
        "claude" => "Claude".into(),
        "plugin" => "插件".into(),
        "agents" => "agents".into(),
        "managed" => "自动习得".into(),
        "user" => "用户".into(),
        "project" => "项目".into(),
        other => other.to_string(),
    }
}

impl Render for SkillsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        if self.search.is_none() {
            let search = input_state::input(window, cx, &self.query, "搜索技能名、描述或来源");
            let subscription =
                cx.subscribe(&search, |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    this.query = input_state::value(&input, cx);
                    cx.notify();
                });
            self.search = Some(search);
            self.search_subscription = Some(subscription);
        }
        let Some(search_input) = self.search.clone() else {
            return div().into_any_element();
        };
        let mut root = section_card("已安装技能", p)
            .id("settings-skills-panel")
            .test_support();
        root = root.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("来源：项目 > 用户 > 自动习得 > agents 兼容目录 > 插件；同名副本只显示生效条目并标出遮蔽来源。"),
        );
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(my_gpui_kit::MyInput::new(&search_input)),
                )
                .child(
                    my_gpui_kit::MyButton::new("skill-new-toggle")
                        .label(if self.form_open { "取消新建" } else { "新建技能" })
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.toggle_form(cx));
                                }
                            }
                        }),
                ),
        );
        if self.install_input.is_none() {
            let input = input_state::input(
                window,
                cx,
                &self.install_spec,
                "Skillshare 技能包名（如 @alice/pdf-tools）或本地路径",
            );
            let subscription =
                cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    this.install_spec = input_state::value(&input, cx);
                    cx.notify();
                });
            self.install_input = Some(input);
            self.install_subscription = Some(subscription);
        }
        let Some(install_input) = self.install_input.clone() else {
            return div().into_any_element();
        };
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(my_gpui_kit::MyInput::new(&install_input)))
                .child(
                    my_gpui_kit::MyButton::new("skill-install")
                        .label(if self.busy { "安装中…" } else { "从注册表安装" })
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.start_install(cx));
                                }
                            }
                        }),
                ),
        );
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("skill-registry-search")
                        .label(if self.registry_busy { "搜索中…" } else { "搜索注册表" })
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.search_registry(cx));
                                }
                            }
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("用上方关键词调用 omp skill search --json"),
                ),
        );
        for hit in self.registry_hits.clone() {
            let spec = hit.spec.clone();
            root = root.child(
                div()
                    .id(format!("skill-registry-row-{}", hit.spec))
                    .test_support()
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
                                    .child(format!(
                                        "{} {}",
                                        hit.name,
                                        if hit.version.is_empty() {
                                            String::new()
                                        } else {
                                            format!("v{}", hit.version)
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(format!(
                                        "{} · 下载 {}",
                                        hit.description, hit.downloads
                                    )),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!(
                            "skill-registry-install-{}",
                            hit.spec
                        ))
                        .label("安装")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let spec = spec.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.install_hit(spec.clone(), cx)
                                    });
                                }
                            }
                        }),
                    ),
            );
        }
        if self.publish_input.is_none() {
            let input = input_state::input(
                window,
                cx,
                &self.publish_dir,
                "要发布的技能目录（含 SKILL.md）",
            );
            let subscription =
                cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    this.publish_dir = input_state::value(&input, cx);
                    this.publish_confirm = false;
                    cx.notify();
                });
            self.publish_input = Some(input);
            self.publish_subscription = Some(subscription);
        }
        let Some(publish_input) = self.publish_input.clone() else {
            return div().into_any_element();
        };
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(my_gpui_kit::MyInput::new(&publish_input)))
                .child(
                    my_gpui_kit::MyButton::new("skill-publish-precheck")
                        .label(if self.publish_busy { "处理中…" } else { "发布预检" })
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.precheck_publish(cx));
                                }
                            }
                        }),
                ),
        );
        if let Some(preview) = &self.publish_preview {
            root = root.child(
                div()
                    .id("skill-publish-preview")
                    .test_support()
                    .w_full()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(p.bg_base)
                    .font_family("Consolas")
                    .text_xs()
                    .text_color(p.text_primary)
                    .whitespace_normal()
                    .child(preview.clone()),
            );
        }
        if self.publish_confirm {
            root = root.child(
                div()
                    .id("skill-publish-confirm-bar")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child("预检通过，确认发布到 Skillshare 注册表？")
                    .child(
                        my_gpui_kit::MyButton::new("skill-publish-confirm")
                            .label("确认发布")
                            .small()
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.confirm_publish(cx));
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("skill-publish-cancel")
                            .label("取消")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.cancel_publish(cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        if self.form_open {
            let name_input = self
                .form
                .input(window, cx, "skill-name", "", "技能名（ASCII 字母、数字、-、_、.）");
            let desc_input = self.form.input(window, cx, "skill-desc", "", "描述");
            let body_area = self
                .form
                .textarea(window, cx, "skill-body", "", "技能正文（Markdown）");
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(my_gpui_kit::MyInput::new(&name_input).label("技能名"))
                    .child(my_gpui_kit::MyInput::new(&desc_input).label("描述"))
                    .child(my_gpui_kit::MyTextArea::new(&body_area).rows(5).label("正文"))
                    .child(
                        my_gpui_kit::MySelect::new("skill-form-scope")
                            .option("user", "用户（~/.omp/agent/skills）")
                            .option("project", "项目（当前工作区 .omp/skills）")
                            .selected(Some(if self.form_scope == "project" { 1 } else { 0 }))
                            .on_change({
                                let weak = weak.clone();
                                move |index, _, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.form_scope =
                                                if index == 1 { "project".into() } else { "user".into() };
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("skill-form-save")
                            .label("保存技能")
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.save_form(cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        let query = self.query.trim().to_lowercase();
        let visible: Vec<skill_market::SkillEntry> = self
            .skills
            .iter()
            .filter(|skill| {
                query.is_empty()
                    || skill.name.to_lowercase().contains(&query)
                    || skill.description.to_lowercase().contains(&query)
                    || Self::source_label(skill).to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        if self.skills.is_empty() {
            root = root.child(empty_hint(
                "skills-empty",
                "尚未发现技能（项目 .omp/skills、~/.omp/agent/skills、managed-skills、.agent(s)/skills 或插件）",
                p,
            ));
        } else if visible.is_empty() {
            root = root.child(empty_hint("skills-no-match", "没有匹配搜索条件的技能", p));
        }
        for skill in visible {
            let name = skill.name.clone();
            let source = skill.source.clone();
            let deletable = matches!(source.as_str(), "user" | "managed");
            let mut row = div()
                .id(format!("skill-row-{}", skill.name))
                .test_support()
                .flex()
                .items_center()
                .gap_3()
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
                        .child(div().text_sm().truncate().child(skill.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .truncate()
                                .child(skill.description.clone()),
                        ),
                )
                .child(my_gpui_kit::MyTag::new(Self::source_label(&skill)).outline())
                .when_some(skill.shadowed_by.clone(), |row, shadow| {
                    let labels = shadow
                        .split(", ")
                        .map(visibility_label)
                        .collect::<Vec<_>>()
                        .join("、");
                    row.child(
                        my_gpui_kit::MyTag::new(format!("被遮蔽：{labels}")).outline(),
                    )
                })
                .when(skill.disabled, |row| {
                    row.child(
                        my_gpui_kit::MyTag::new("已禁用")
                            .tone(my_gpui_kit::MyTone::Warning),
                    )
                })
                .child(
                    my_gpui_kit::MyToggle::new(format!("skill-toggle-{}", skill.name))
                        .label("启用")
                        .checked(!skill.disabled)
                        .on_change({
                            let weak = weak.clone();
                            let name = name.clone();
                            move |checked, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.toggle(&name, checked, cx));
                                }
                            }
                        }),
                );
            if deletable {
                row = row.child(
                    my_gpui_kit::MyButton::new(format!("skill-delete-{}", skill.name))
                        .label("删除")
                        .small()
                        .danger()
                        .on_click({
                            let weak = weak.clone();
                            let name = name.clone();
                            let source = source.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.request_delete(&name, &source, cx)
                                    });
                                }
                            }
                        }),
                );
            }
            root = root.child(row);
            if self
                .confirm_delete
                .as_ref()
                .is_some_and(|(confirm, scope)| confirm == &name && scope == &source)
            {
                root = root.child(
                    div()
                        .id(format!("skill-confirm-row-{name}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(format!("确认删除技能 {name}？此操作不可撤销。"))
                        .child(
                            my_gpui_kit::MyButton::new(format!("skill-confirm-delete-{name}"))
                                .label("确认删除")
                                .small()
                                .danger()
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| panel.confirm_delete(cx));
                                        }
                                    }
                                }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(format!("skill-cancel-delete-{name}"))
                                .label("取消")
                                .small()
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| panel.cancel_delete(cx));
                                        }
                                    }
                                }),
                        ),
                );
            }
        }
        let mut market = section_card("技能市场（缓存）", p)
            .id("settings-skill-market")
            .test_support();
        if self.market.is_empty() {
            market = market.child(empty_hint(
                "skill-market-empty",
                "市场缓存为空；刷新市场由 omp CLI 负责（降级登记）",
                p,
            ));
        }
        for skill in self.market.clone() {
            market = market.child(
                div()
                    .id(format!("skill-market-row-{}-{}", skill.marketplace, skill.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().truncate().child(skill.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(format!("{} · {}", skill.marketplace, skill.description)),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if skill.installed { "已安装" } else { "未安装" })
                            .tone(if skill.installed { my_gpui_kit::MyTone::Success } else { my_gpui_kit::MyTone::Neutral }),
                    ),
            );
        }
        market = market.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("支持从注册表安装（omp skill install -g）；市场缓存刷新仍由 omp CLI 负责。"),
        );
        root = root.child(market);
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(error_alert("skills-error", &error))
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(notice_tag(&notice))
        });
        root.into_any_element()
    }
}

// ───────────────────────────── 插件面板 ─────────────────────────────

pub struct PluginsPanel {
    dirs: AppDirs,
    installed: Vec<plugin_market::InstalledPlugin>,
    market: Vec<plugin_market::MarketPlugin>,
    sources: Vec<plugin_market::MarketplaceSource>,
    teams: Vec<expert_teams::ExpertTeam>,
    selected: Option<String>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
    /// 插件安装输入（`omp plugin install`）。
    install_spec: String,
    install_input: Option<Entity<InputState>>,
    install_subscription: Option<Subscription>,
    busy: bool,
    /// 待确认卸载的插件名。
    confirm_uninstall: Option<String>,
    /// 浏览器扩展（omp browser-relay）安装确认与输出。
    relay_confirm: bool,
    relay_busy: bool,
    relay_output: String,
    /// 插件 doctor 诊断结果与修复确认。
    doctor: Vec<plugin_market::PluginDoctorItem>,
    doctor_busy: bool,
    doctor_confirm_fix: bool,
    doctor_output: String,
}

impl PluginsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            installed: Vec::new(),
            market: Vec::new(),
            sources: Vec::new(),
            teams: Vec::new(),
            selected: None,
            error: None,
            notice: None,
            loaded: false,
            install_spec: String::new(),
            install_input: None,
            install_subscription: None,
            busy: false,
            confirm_uninstall: None,
            relay_confirm: false,
            relay_busy: false,
            relay_output: String::new(),
            doctor: Vec::new(),
            doctor_busy: false,
            doctor_confirm_fix: false,
            doctor_output: String::new(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        self.error = None;
        self.installed = match plugin_market::list_installed_plugins(&self.dirs) {
            Ok(installed) => installed,
            Err(error) => {
                self.error = Some(error);
                Vec::new()
            }
        };
        self.market = match plugin_market::list_market_plugins(&self.dirs) {
            Ok(market) => market,
            Err(error) => {
                self.error = Some(error);
                Vec::new()
            }
        };
        self.sources = match plugin_market::list_marketplace_sources(&self.dirs) {
            Ok(sources) => sources,
            Err(error) => {
                self.error = Some(error);
                Vec::new()
            }
        };
        self.teams = expert_teams::list_expert_teams(&self.dirs, None);
    }

    /// 安装插件：后台跑 `omp plugin install <spec>`，完成后刷新本地清单。
    fn start_install(&mut self, cx: &mut Context<Self>) {
        let args = match plugin_install_args(&self.install_spec) {
            Ok(args) => args,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let spec = self.install_spec.trim().to_string();
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(300),
                        None,
                        "插件安装",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.error = None;
                        panel.notice = Some(format!("已安装插件：{spec}"));
                    }
                    Ok(out) => {
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                panel.reload();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_uninstall(&mut self, name: &str, cx: &mut Context<Self>) {
        self.confirm_uninstall = Some(name.to_string());
        cx.notify();
    }

    fn cancel_uninstall(&mut self, cx: &mut Context<Self>) {
        self.confirm_uninstall = None;
        cx.notify();
    }

    /// 确认后卸载：后台跑 `omp plugin uninstall <name>`，完成后刷新本地清单。
    fn confirm_uninstall(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.confirm_uninstall.take() else {
            return;
        };
        let args = match plugin_uninstall_args(&name) {
            Ok(args) => args,
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(300),
                        None,
                        "插件卸载",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.error = None;
                        panel.notice = Some(format!("已卸载插件：{name}"));
                    }
                    Ok(out) => {
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                panel.reload();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle(&mut self, plugin: &plugin_market::InstalledPlugin, enabled: bool, cx: &mut Context<Self>) {
        let marketplace = (!plugin.marketplace.is_empty()).then_some(plugin.marketplace.as_str());
        match plugin_market::set_plugin_enabled(&self.dirs, &plugin.name, marketplace, enabled) {
            Ok(()) => {
                self.error = None;
                self.notice = Some(format!(
                    "{}插件：{}",
                    if enabled { "已启用" } else { "已禁用" },
                    plugin.name
                ));
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    /// 后台跑 `omp plugin doctor --json` 并展示结果。
    fn run_doctor(&mut self, cx: &mut Context<Self>) {
        if self.doctor_busy {
            return;
        }
        self.doctor_busy = true;
        self.doctor_confirm_fix = false;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec![
                "plugin".to_string(),
                "doctor".to_string(),
                "--json".to_string(),
            ];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(120),
                        None,
                        "插件 doctor",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.doctor_busy = false;
                match result {
                    Ok(out) if out.ok => match plugin_market::parse_plugin_doctor(&out.output) {
                        Ok(items) => {
                            panel.doctor = items;
                            panel.doctor_output = out.output.trim().to_string();
                            panel.error = None;
                        }
                        Err(error) => {
                            panel.doctor = Vec::new();
                            panel.doctor_output = out.output.trim().to_string();
                            panel.error = Some(error);
                        }
                    },
                    Ok(out) => {
                        panel.doctor = Vec::new();
                        panel.doctor_output = out.output.trim().to_string();
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_doctor_fix(&mut self, cx: &mut Context<Self>) {
        self.doctor_confirm_fix = true;
        cx.notify();
    }

    fn cancel_doctor_fix(&mut self, cx: &mut Context<Self>) {
        self.doctor_confirm_fix = false;
        cx.notify();
    }

    /// 确认后跑 `omp plugin doctor --fix --json`（不加载扩展代码，避免执行插件），再刷新结果。
    fn confirm_doctor_fix(&mut self, cx: &mut Context<Self>) {
        if self.doctor_busy {
            return;
        }
        self.doctor_confirm_fix = false;
        self.doctor_busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec![
                "plugin".to_string(),
                "doctor".to_string(),
                "--fix".to_string(),
                "--json".to_string(),
            ];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(120),
                        None,
                        "插件 doctor 修复",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.doctor_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.doctor_output = out.output.trim().to_string();
                        if let Ok(items) = plugin_market::parse_plugin_doctor(&out.output) {
                            panel.doctor = items;
                        }
                        panel.notice = Some("插件修复已执行".into());
                        panel.error = None;
                    }
                    Ok(out) => {
                        panel.doctor_output = out.output.trim().to_string();
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 请求安装浏览器扩展：先进入二次确认态。
    fn request_browser_relay(&mut self, cx: &mut Context<Self>) {
        self.relay_confirm = true;
        cx.notify();
    }

    fn cancel_browser_relay(&mut self, cx: &mut Context<Self>) {
        self.relay_confirm = false;
        cx.notify();
    }

    /// 确认后后台跑 `omp browser-relay install`，回显输出；会修改用户 Chrome 配置。
    fn confirm_browser_relay(&mut self, cx: &mut Context<Self>) {
        if self.relay_busy {
            return;
        }
        self.relay_confirm = false;
        self.relay_busy = true;
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let args = vec!["browser-relay".to_string(), "install".to_string()];
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_cli_run_sync(
                        &args,
                        std::time::Duration::from_secs(120),
                        None,
                        "安装浏览器扩展",
                    )
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.relay_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.relay_output = out.output.trim().to_string();
                        panel.error = None;
                        panel.notice = Some("浏览器扩展已安装".into());
                    }
                    Ok(out) => {
                        panel.relay_output = out.output.trim().to_string();
                        panel.notice = None;
                        panel.error = Some(out.error);
                    }
                    Err(error) => {
                        panel.notice = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_source(&mut self, name: &str, uri: &str, cx: &mut Context<Self>) {
        match plugin_market::add_marketplace_source(&self.dirs, name, "github", uri) {
            Ok(_) => {
                self.error = None;
                self.notice = Some(format!("已添加市场来源：{name}"));
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn remove_source(&mut self, name: &str, cx: &mut Context<Self>) {
        match plugin_market::remove_marketplace_source(&self.dirs, name) {
            Ok(()) => {
                self.error = None;
                self.notice = Some(format!("已移除市场来源：{name}"));
                self.reload();
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }
}

impl Render for PluginsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let mut root = section_card("已安装插件", p)
            .id("settings-plugins-panel")
            .test_support();
        if self.install_input.is_none() {
            let input = input_state::input(
                window,
                cx,
                &self.install_spec,
                "插件包名 / 路径 / 市场插件名（omp plugin install）",
            );
            let subscription =
                cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    this.install_spec = input_state::value(&input, cx);
                    cx.notify();
                });
            self.install_input = Some(input);
            self.install_subscription = Some(subscription);
        }
        let Some(install_input) = self.install_input.clone() else {
            return div().into_any_element();
        };
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(my_gpui_kit::MyInput::new(&install_input)))
                .child(
                    my_gpui_kit::MyButton::new("plugin-install")
                        .label(if self.busy { "处理中…" } else { "安装插件" })
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.start_install(cx));
                                }
                            }
                        }),
                ),
        );
        if self.installed.is_empty() {
            root = root.child(empty_hint("plugins-empty", "尚未安装插件（~/.omp/plugins/installed_plugins.json）", p));
        }
        for plugin in self.installed.clone() {
            let key = plugin.key.clone();
            let selected = self.selected.as_deref() == Some(key.as_str());
            let mut row = div()
                .id(format!("plugin-row-{}", plugin.key))
                .test_support()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(if selected { p.accent } else { p.border_subtle })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex_col()
                                .gap_1()
                                .child(div().text_sm().truncate().child(plugin.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .truncate()
                                        .child(format!(
                                            "{} · v{} · {}",
                                            if plugin.marketplace.is_empty() { "本地" } else { plugin.marketplace.as_str() },
                                            if plugin.version.is_empty() { "-" } else { plugin.version.as_str() },
                                            plugin.scope
                                        )),
                                ),
                        )
                        .child(
                            my_gpui_kit::MyToggle::new(format!("plugin-toggle-{}", plugin.key))
                                .label("启用")
                                .checked(plugin.enabled)
                                .on_change({
                                    let weak = weak.clone();
                                    let plugin = plugin.clone();
                                    move |checked, _, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                panel.toggle(&plugin, checked, cx)
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(format!("plugin-detail-{}", plugin.key))
                                .label("详情")
                                .small()
                                .on_click({
                                    let weak = weak.clone();
                                    let key = key.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                panel.selected = if panel.selected.as_deref() == Some(key.as_str()) {
                                                    None
                                                } else {
                                                    Some(key.clone())
                                                };
                                                cx.notify();
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(format!("plugin-uninstall-{}", plugin.key))
                                .label("卸载")
                                .small()
                                .danger()
                                .on_click({
                                    let weak = weak.clone();
                                    let name = plugin.name.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                panel.request_uninstall(&name, cx)
                                            });
                                        }
                                    }
                                }),
                        ),
                );
            if selected {
                row = row.child(
                    div()
                        .id(format!("plugin-detail-{}", plugin.key))
                        .test_support()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!(
                            "锁键：{} · 安装路径：{}",
                            plugin.key,
                            if plugin.install_path.is_empty() { "-" } else { plugin.install_path.as_str() }
                        )),
                );
            }
            root = root.child(row);
            if self.confirm_uninstall.as_deref() == Some(plugin.name.as_str()) {
                root = root.child(
                    div()
                        .id(format!("plugin-confirm-uninstall-{}", plugin.key))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(format!("确认卸载插件 {}？此操作不可撤销。", plugin.name))
                        .child(
                            my_gpui_kit::MyButton::new(format!(
                                "plugin-confirm-uninstall-btn-{}",
                                plugin.key
                            ))
                            .label("确认卸载")
                            .small()
                            .danger()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.confirm_uninstall(cx));
                                    }
                                }
                            }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(format!(
                                "plugin-cancel-uninstall-{}",
                                plugin.key
                            ))
                            .label("取消")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.cancel_uninstall(cx));
                                    }
                                }
                            }),
                        ),
                );
            }
        }
        let mut market = section_card("插件市场（缓存）", p)
            .id("settings-plugin-market")
            .test_support();
        if self.market.is_empty() {
            market = market.child(empty_hint("plugin-market-empty", "市场缓存为空；刷新市场由 omp CLI 负责（降级登记）", p));
        }
        for plugin in self.market.clone() {
            market = market.child(
                div()
                    .id(format!("plugin-market-row-{}-{}", plugin.marketplace, plugin.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().truncate().child(plugin.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(format!(
                                        "{} · {} · {}",
                                        plugin.marketplace,
                                        if plugin.category.is_empty() { "未分类" } else { plugin.category.as_str() },
                                        plugin.description
                                    )),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if plugin.installed { "已安装" } else { "未安装" })
                            .tone(if plugin.installed { my_gpui_kit::MyTone::Success } else { my_gpui_kit::MyTone::Neutral }),
                    ),
            );
        }
        root = root.child(market);
        let mut sources = section_card("市场来源", p)
            .id("settings-market-sources")
            .test_support();
        for source in self.sources.clone() {
            sources = sources.child(
                div()
                    .id(format!("market-source-row-{}", source.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().truncate().child(source.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(format!("{} · {}", source.source_type, source.source_uri)),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("market-source-remove-{}", source.name))
                            .label("移除")
                            .small()
                            .danger()
                            .on_click({
                                let weak = weak.clone();
                                let name = source.name.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.remove_source(&name, cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        for (name, source_type, uri) in plugin_market::RECOMMENDED_SOURCES {
            let exists = self.sources.iter().any(|source| source.name == *name);
            if exists {
                continue;
            }
            sources = sources.child(
                div()
                    .id(format!("market-recommended-{}", name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .child(format!("推荐：{name}（{source_type} · {uri}）")),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("market-recommended-add-{}", name))
                            .label("添加")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let name = name.to_string();
                                let uri = uri.to_string();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| panel.add_source(&name, &uri, cx));
                                    }
                                }
                            }),
                    ),
            );
        }
        root = root.child(sources);
        let mut teams = section_card("专家库", p)
            .id("settings-expert-library")
            .test_support();
        if self.teams.is_empty() {
            teams = teams.child(empty_hint("expert-empty", "尚未发现专家团队（~/.omp/agent/agents/team-*.md）", p));
        }
        for team in self.teams.clone() {
            teams = teams.child(
                div()
                    .id(format!("expert-row-{}", team.id))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .child(div().text_sm().child(team.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!(
                                "{} · 成员：{} · 主理人：{}",
                                team.description,
                                team.members.join("、"),
                                team.lead
                            )),
                    ),
            );
        }
        root = root.child(teams);
        let mut relay = section_card("浏览器扩展（browser relay）", p)
            .id("settings-browser-relay")
            .test_support();
        relay = relay.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(
                    "为 omp 的浏览器工具安装 Chrome 扩展与本地中继（会修改 Chrome 配置）；桌面端不内嵌网页预览。",
                ),
        );
        if !self.relay_output.is_empty() {
            relay = relay.child(
                div()
                    .id("browser-relay-output")
                    .test_support()
                    .w_full()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(p.bg_base)
                    .font_family("Consolas")
                    .text_xs()
                    .text_color(p.text_primary)
                    .whitespace_normal()
                    .child(self.relay_output.clone()),
            );
        }
        if self.relay_confirm {
            relay = relay.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.warning_text)
                            .child("将执行 omp browser-relay install：注册 Chrome 扩展与 native host，确认继续？"),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("browser-relay-confirm")
                            .label("确认安装")
                            .small()
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.confirm_browser_relay(cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("browser-relay-cancel")
                            .label("取消")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.cancel_browser_relay(cx)
                                        });
                                    }
                                }
                            }),
                    ),
            );
        } else {
            relay = relay.child(
                my_gpui_kit::MyButton::new("browser-relay-install")
                    .label(if self.relay_busy {
                        "正在安装…"
                    } else {
                        "安装浏览器扩展"
                    })
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.request_browser_relay(cx)
                                });
                            }
                        }
                    }),
            );
        }
        root = root.child(relay);
        let mut doctor = section_card("插件诊断（doctor）", p)
            .id("settings-plugin-doctor")
            .test_support();
        if self.doctor.is_empty() && self.doctor_output.is_empty() {
            doctor = doctor.child(empty_hint(
                "plugin-doctor-empty",
                "运行 omp plugin doctor 检查插件目录、清单、node_modules 与各插件状态。",
                p,
            ));
        } else {
            for (index, item) in self.doctor.iter().enumerate() {
                let ok = item.status == "ok";
                doctor = doctor.child(
                    div()
                        .id(format!("plugin-doctor-row-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex_col()
                                .gap_1()
                                .child(div().text_sm().truncate().child(item.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .whitespace_normal()
                                        .child(item.message.clone()),
                                ),
                        )
                        .child(
                            my_gpui_kit::MyTag::new(if ok {
                                "正常".to_string()
                            } else {
                                item.status.clone()
                            })
                            .tone(if ok {
                                my_gpui_kit::MyTone::Success
                            } else {
                                my_gpui_kit::MyTone::Warning
                            }),
                        ),
                );
            }
            if self.doctor.is_empty() && !self.doctor_output.is_empty() {
                doctor = doctor.child(
                    div()
                        .id("plugin-doctor-output")
                        .test_support()
                        .w_full()
                        .p_2()
                        .rounded(px(6.0))
                        .bg(p.bg_base)
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(p.text_primary)
                        .whitespace_normal()
                        .child(self.doctor_output.clone()),
                );
            }
        }
        let unhealthy =
            !self.doctor.is_empty() && !plugin_market::plugin_doctor_healthy(&self.doctor);
        if self.doctor_confirm_fix {
            doctor = doctor.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.warning_text)
                            .whitespace_normal()
                            .child("将执行 omp plugin doctor --fix（不加载扩展代码），确认继续？"),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("plugin-doctor-fix-confirm")
                            .label("确认修复")
                            .small()
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.confirm_doctor_fix(cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("plugin-doctor-fix-cancel")
                            .label("取消")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.cancel_doctor_fix(cx)
                                        });
                                    }
                                }
                            }),
                    ),
            );
        } else {
            let mut row = div().flex().items_center().gap_2().child(
                my_gpui_kit::MyButton::new("plugin-doctor-run")
                    .label(if self.doctor_busy {
                        "检查中…"
                    } else {
                        "运行 doctor"
                    })
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.run_doctor(cx));
                            }
                        }
                    }),
            );
            if unhealthy {
                row = row.child(
                    my_gpui_kit::MyButton::new("plugin-doctor-fix")
                        .label("尝试修复")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.request_doctor_fix(cx));
                                }
                            }
                        }),
                );
            }
            doctor = doctor.child(row);
        }
        root = root.child(doctor);
        root = root.child(
            div()
                .id("settings-evolution-note")
                .test_support()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("EvolutionPanel：未发现 ~/.omp/agent/evolution 配置，GPUI 仅展示说明（降级登记）。"),
        );
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(error_alert("plugins-error", &error))
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(notice_tag(&notice))
        });
        root.into_any_element()
    }
}

// ───────────────────────────── 命令与钩子面板 ─────────────────────────────

pub struct CommandsPanel {
    dirs: AppDirs,
    cwd: String,
    commands: Vec<CommandItem>,
    hooks: Vec<HookItem>,
    loaded: bool,
}

impl CommandsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            cwd: String::new(),
            commands: Vec::new(),
            hooks: Vec::new(),
            loaded: false,
        }
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.reload();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        self.commands = scan_commands(&config_roots(&self.dirs, &self.cwd, "commands"));
        self.hooks = scan_hooks(&config_roots(&self.dirs, &self.cwd, "hooks"));
    }
}

impl Render for CommandsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let mut root = section_card("斜杠命令", p)
            .id("settings-commands-panel")
            .test_support();
        if self.commands.is_empty() {
            root = root.child(empty_hint("commands-empty", "尚未发现斜杠命令（commands/*.md）", p));
        }
        for command in self.commands.clone() {
            root = root.child(
                div()
                    .id(format!("command-row-{}", command.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().truncate().child(format!("/{}", command.name)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(command.description.clone()),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if command.source == "project" { "项目" } else { "用户" })
                            .outline(),
                    ),
            );
        }
        let mut hooks = section_card("钩子", p)
            .id("settings-hooks-panel")
            .test_support();
        if self.hooks.is_empty() {
            hooks = hooks.child(empty_hint("hooks-empty", "尚未发现钩子（hooks/pre 与 hooks/post）", p));
        }
        for hook in self.hooks.clone() {
            hooks = hooks.child(
                div()
                    .id(format!("hook-row-{}-{}", hook.phase, hook.file))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(format!("{} · {} · {}", hook.phase, hook.tool, hook.file)),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if hook.source == "project" { "项目" } else { "用户" })
                            .outline(),
                    ),
            );
        }
        hooks = hooks.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("禁用命令/钩子需写入 config.yml 的 disabledExtensions，GPUI 当前只读（降级登记）。"),
        );
        root = root.child(hooks);
        root
    }
}

// ───────────────────────────── 工具面板 ─────────────────────────────

pub struct ToolsPanel {
    dirs: AppDirs,
    cwd: String,
    tools: Vec<ToolItem>,
    loaded: bool,
}

impl ToolsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            cwd: String::new(),
            tools: Vec::new(),
            loaded: false,
        }
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.reload();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        self.tools = scan_tools(&config_roots(&self.dirs, &self.cwd, "tools"));
    }
}

impl Render for ToolsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let mut root = section_card("自定义工具", p)
            .id("settings-tools-panel")
            .test_support();
        if self.tools.is_empty() {
            root = root.child(empty_hint("tools-empty", "尚未发现自定义工具（tools/*）", p));
        }
        for tool in self.tools.clone() {
            root = root.child(
                div()
                    .id(format!("tool-row-{}", tool.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(format!(
                                "{}{}",
                                tool.name,
                                if tool.kind.is_empty() {
                                    String::new()
                                } else {
                                    format!(".{}", tool.kind)
                                }
                            )),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if tool.source == "project" { "项目" } else { "用户" })
                            .outline(),
                    ),
            );
        }
        root = root.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("ToolsPanel 的启停与参数编辑需写入 config.yml，GPUI 当前只读（降级登记）。"),
        );
        root
    }
}

// ───────────────────────────── 子智能体面板 ─────────────────────────────

pub struct SubagentsPanel {
    dirs: AppDirs,
    cwd: String,
    agents: Vec<AgentItem>,
    teams: Vec<expert_teams::ExpertTeam>,
    loaded: bool,
}

impl SubagentsPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            cwd: String::new(),
            agents: Vec::new(),
            teams: Vec::new(),
            loaded: false,
        }
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.reload();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn reload(&mut self) {
        self.loaded = true;
        self.agents = scan_subagents(&config_roots(&self.dirs, &self.cwd, "agents"));
        let cwd = self.cwd.trim();
        self.teams = expert_teams::list_expert_teams(&self.dirs, (!cwd.is_empty()).then_some(cwd));
    }
}

impl Render for SubagentsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let mut root = section_card("子智能体", p)
            .id("settings-subagents-panel")
            .test_support();
        if self.agents.is_empty() {
            root = root.child(empty_hint("subagents-empty", "尚未发现子智能体（agents/*.md）", p));
        }
        for agent in self.agents.clone() {
            root = root.child(
                div()
                    .id(format!("subagent-row-{}", agent.name))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().truncate().child(agent.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(agent.description.clone()),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyTag::new(if agent.source == "project" { "项目" } else { "用户" })
                            .outline(),
                    ),
            );
        }
        if !self.teams.is_empty() {
            root = root.child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("专家团队"),
            );
            for team in self.teams.clone() {
                root = root.child(
                    div()
                        .id(format!("subagent-team-row-{}", team.id))
                        .test_support()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!("{}：{}", team.name, team.members.join("、"))),
                );
            }
        }
        root = root.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("禁用子智能体需写入 config.yml 的 task.disabledAgents，GPUI 当前只读（降级登记）。"),
        );
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "ext-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn extension_pages_match_catalog_domain() {
        let catalog = Catalog::get();
        let pages: Vec<&str> = catalog
            .domain_pages("extensions")
            .into_iter()
            .map(|page| page.id.as_str())
            .collect();
        assert_eq!(pages, EXTENSION_PAGES.to_vec());
    }

    #[test]
    fn scan_commands_reads_frontmatter_and_prefers_project() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("proj/.omp/commands");
        let user = temp.path().join("agent/commands");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&user).unwrap();
        fs::write(
            project.join("review.md"),
            "---\ndescription: 项目审查\n---\n正文",
        )
        .unwrap();
        fs::write(user.join("review.md"), "---\ndescription: 用户审查\n---").unwrap();
        fs::write(user.join("deploy.md"), "---\ndescription: 部署\n---").unwrap();
        let items = scan_commands(&[(project, "project"), (user, "user")]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "deploy");
        assert_eq!(items[0].source, "user");
        assert_eq!(items[1].name, "review");
        assert_eq!(items[1].description, "项目审查");
        assert_eq!(items[1].source, "project");
    }

    #[test]
    fn scan_hooks_lists_pre_and_post_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("agent/hooks");
        fs::create_dir_all(root.join("pre")).unwrap();
        fs::create_dir_all(root.join("post")).unwrap();
        fs::write(root.join("pre/bash.ps1"), "").unwrap();
        fs::write(root.join("post/edit.sh"), "").unwrap();
        let items = scan_hooks(&[(root, "user")]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].phase, "post");
        assert_eq!(items[0].tool, "edit");
        assert_eq!(items[1].phase, "pre");
        assert_eq!(items[1].tool, "bash");
        assert_eq!(items[1].file, "bash.ps1");
    }

    #[test]
    fn scan_tools_and_subagents_dedup_by_name() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("proj/.omp/tools");
        let user = temp.path().join("agent/tools");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&user).unwrap();
        fs::write(project.join("lint.json"), "{}").unwrap();
        fs::write(user.join("lint.json"), "{}").unwrap();
        fs::write(user.join("fmt.ps1"), "").unwrap();
        let tools = scan_tools(&[(project, "project"), (user, "user")]);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "fmt");
        assert_eq!(tools[1].name, "lint");
        assert_eq!(tools[1].source, "project");

        let project_agents = temp.path().join("proj/.omp/agents");
        let user_agents = temp.path().join("agent/agents");
        fs::create_dir_all(&project_agents).unwrap();
        fs::create_dir_all(&user_agents).unwrap();
        fs::write(
            project_agents.join("team-a.md"),
            "---\nname: 团队A\ndescription: 项目团队\n---",
        )
        .unwrap();
        fs::write(user_agents.join("helper.md"), "---\nname: helper\n---").unwrap();
        let agents = scan_subagents(&[(project_agents, "project"), (user_agents, "user")]);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].name, "helper");
        assert_eq!(agents[1].name, "团队A");
        assert_eq!(agents[1].source, "project");
    }

    #[test]
    fn config_roots_orders_project_before_user() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let roots = config_roots(&dirs, "F:/work/demo", "commands");
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].1, "project");
        assert!(roots[0].0.ends_with(".omp/commands") || roots[0].0.ends_with(".omp\\commands"));
        assert_eq!(roots[1].1, "user");
    }

    #[test]
    fn cli_arg_builders_reject_empty_and_keep_spec_single_arg() {
        assert_eq!(
            plugin_install_args("  @scope/pkg  ").unwrap(),
            vec!["plugin", "install", "@scope/pkg"]
        );
        assert_eq!(
            plugin_uninstall_args("my-plugin").unwrap(),
            vec!["plugin", "uninstall", "my-plugin"]
        );
        assert_eq!(
            skill_install_args("@alice/pdf-tools  local").unwrap(),
            vec!["skill", "install", "-g", "-y", "@alice/pdf-tools  local"]
        );
        assert!(plugin_install_args("   ").is_err());
        assert!(plugin_uninstall_args("").is_err());
        assert!(skill_install_args("").is_err());
    }

    #[test]
    fn mcp_panel_starts_unloaded() {
        let temp = tempfile::tempdir().unwrap();
        let panel = McpPanel::new(&dirs(temp.path()));
        assert!(!panel.is_loaded());
        assert!(panel.cwd().is_empty());
    }

    #[my_gpui_kit::test]
    fn skills_panel_renders_sources_search_form_and_confirm_delete(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let user_skill = temp.path().join(".omp/agent/skills/alpha");
        fs::create_dir_all(&user_skill).unwrap();
        fs::write(
            user_skill.join("SKILL.md"),
            "---\nname: alpha\ndescription: 用户技能\n---\n",
        )
        .unwrap();
        let managed = temp.path().join(".omp/agent/managed-skills/beta");
        fs::create_dir_all(&managed).unwrap();
        fs::write(
            managed.join("SKILL.md"),
            "---\nname: beta\ndescription: 自动习得\n---\n",
        )
        .unwrap();
        fs::write(
            temp.path().join(".omp/agent/config.yml"),
            "disabledExtensions:\n  - skill:beta\n",
        )
        .unwrap();
        cx.update(|app| my_gpui_kit::init(app));
        let panel = cx.new(|_| SkillsPanel::new(&dirs));
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(700.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            panel.update(cx, |panel, cx| panel.refresh(cx));
            window.render_frame(cx);
            assert!(window.try_find("skill-row-alpha").is_some());
            assert!(window.try_find("skill-row-beta").is_some());
            assert!(panel
                .read(cx)
                .skills
                .iter()
                .any(|skill| skill.name == "alpha" && !skill.disabled));
            assert!(panel
                .read(cx)
                .skills
                .iter()
                .any(|skill| skill.name == "beta" && skill.disabled));

            assert!(window.try_find("skill-registry-search").is_some());
            assert!(window.try_find("skill-publish-precheck").is_some());

            window.click("skill-new-toggle", cx);
            window.render_frame(cx);
            assert!(window.try_find("skill-form-save").is_some());

            window.click("skill-delete-alpha", cx);
            window.render_frame(cx);
            assert!(panel.read(cx).confirm_delete.is_some());
            assert!(window.try_find("skill-confirm-delete-alpha").is_some());
            window.click("skill-cancel-delete-alpha", cx);
            window.render_frame(cx);
            assert!(panel.read(cx).confirm_delete.is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn plugins_panel_renders_relay_and_doctor_entries(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        cx.update(|app| my_gpui_kit::init(app));
        let panel = cx.new(|_| PluginsPanel::new(&dirs));
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(2400.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            panel.update(cx, |panel, cx| panel.refresh(cx));
            window.render_frame(cx);
            assert!(window.try_find("settings-browser-relay").is_some());
            assert!(window.try_find("browser-relay-install").is_some());
            assert!(window.try_find("settings-plugin-doctor").is_some());
            assert!(window.try_find("plugin-doctor-run").is_some());
        })
        .unwrap();
    }
}

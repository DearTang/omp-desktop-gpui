//! 数据与系统：回收站、配置目录、应用控制、关于与配额。

use std::sync::mpsc::Receiver;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::app_control::{self, AppControlSettings};
use omp_core::host::AppDirs;
use omp_core::sidebar_state::ProjectsState;

use crate::StatusSnapshot;

use super::form::FormState;
use super::state::{SettingsEvent, SettingsState};
use super::store;

fn input_row(
    label: &str,
    input: &Entity<my_gpui_kit::component::input::InputState>,
) -> impl IntoElement {
    my_gpui_kit::MyInput::new(input).label(label.to_string())
}

const GC_FLAGS: [(&str, &str); 6] = [
    ("--blobs", "无引用 blob"),
    ("--archive", "冷归档"),
    ("--wal", "WAL"),
    ("--stale", "过期崩溃报告"),
    ("--compress", "压缩冷会话"),
    ("--strip", "剥离思考签名/缓存"),
];

/// 回收站与提示历史（5 字段），以及 omp 引擎侧存储回收（`omp gc`）。
pub struct RecyclePanel {
    dirs: AppDirs,
    settings: my_gpui_kit::WeakEntity<SettingsState>,
    state: ProjectsState,
    values: store::SettingsValues,
    form: FormState,
    gc_flags: Vec<&'static str>,
    gc_output: String,
    gc_error: Option<String>,
    gc_note: Option<String>,
    gc_running: bool,
    gc_confirm: bool,
    gc_receiver: Option<Receiver<Result<omp_core::omp_env::OmpGcResult, String>>>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

fn default_gc_flags() -> Vec<&'static str> {
    GC_FLAGS
        .iter()
        .map(|(flag, _)| *flag)
        .filter(|flag| *flag != "--strip")
        .collect()
}

impl RecyclePanel {
    pub fn new(dirs: &AppDirs, settings: my_gpui_kit::WeakEntity<SettingsState>) -> Self {
        Self {
            dirs: dirs.clone(),
            settings,
            state: ProjectsState::default(),
            values: store::SettingsValues::default(),
            form: FormState::default(),
            gc_flags: default_gc_flags(),
            gc_output: String::new(),
            gc_error: None,
            gc_note: None,
            gc_running: false,
            gc_confirm: false,
            gc_receiver: None,
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    fn poll_gc(&mut self, cx: &mut Context<Self>) {
        let Some(receiver) = &self.gc_receiver else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.gc_receiver = None;
                self.gc_running = false;
                match result {
                    Ok(value) => {
                        self.gc_output = value.output;
                        if value.ok {
                            self.gc_error = None;
                            self.gc_note = Some(if value.applied {
                                "清理已执行".into()
                            } else {
                                "预览完成，未改动任何文件".into()
                            });
                        } else {
                            let reason = if value.error.is_empty() {
                                format!("omp gc 退出码异常：{:?}", value.exit_code)
                            } else {
                                value.error.clone()
                            };
                            self.gc_error = Some(reason.clone());
                            self.gc_note = Some(format!("清理失败：{reason}"));
                        }
                    }
                    Err(error) => {
                        self.gc_error = Some(error.clone());
                        self.gc_note = Some(format!("清理失败：{error}"));
                    }
                }
                cx.notify();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.gc_receiver = None;
                self.gc_running = false;
                self.gc_error = Some("清理任务已中断".into());
                self.gc_note = Some("清理失败：清理任务已中断".into());
                cx.notify();
            }
        }
    }

    fn run_gc(&mut self, apply: bool, cx: &mut Context<Self>) {
        if self.gc_running {
            return;
        }
        if self.gc_flags.is_empty() {
            self.gc_error = Some("至少选择一项清理范围".into());
            cx.notify();
            return;
        }
        self.gc_running = true;
        self.gc_confirm = false;
        self.gc_output.clear();
        self.gc_error = None;
        self.gc_note = None;
        let flags: Vec<String> = self.gc_flags.iter().map(|flag| flag.to_string()).collect();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.gc_receiver = Some(receiver);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if apply {
                        omp_core::omp_env::omp_gc_apply_sync(flags)
                    } else {
                        omp_core::omp_env::omp_gc_preview_sync(flags)
                    }
                })
                .await;
            let _ = sender.send(result);
            let _ = this.update(cx, |panel, cx| {
                panel.poll_gc(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        self.gc_confirm = false;
        self.form.forget("recycle-");
        if let Err(error) = ProjectsState::load(&self.dirs).map(|state| self.state = state) {
            self.error = Some(error);
        }
        match store::load(&self.dirs) {
            Ok(values) => self.values = values,
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let mut state = self.state.clone();
        state.recycle_retention_days = match self
            .form
            .input_value(cx, "recycle-retention")
            .trim()
            .parse()
        {
            Ok(days) => days,
            Err(_) => {
                self.error = Some("回收站保留天数必须是 1 到 365 的整数".into());
                cx.notify();
                return;
            }
        };
        state.auto_archive_days = match self
            .form
            .input_value(cx, "recycle-auto-idle")
            .trim()
            .parse()
        {
            Ok(days) => days,
            Err(_) => {
                self.error = Some("自动归档闲置天数必须是 1 到 365 的整数".into());
                cx.notify();
                return;
            }
        };
        if !(1..=365).contains(&state.recycle_retention_days) {
            self.error = Some("回收站保留天数必须在 1 到 365 之间".into());
            cx.notify();
            return;
        }
        if !(1..=365).contains(&state.auto_archive_days) {
            self.error = Some("自动归档闲置天数必须在 1 到 365 之间".into());
            cx.notify();
            return;
        }
        // 只写 ProjectsState 自己的字段；settings 用磁盘最新值，避免旧快照把主题等覆盖回去。
        let values = store::load(&self.dirs).unwrap_or_else(|_| self.values.clone());
        match state
            .save(&self.dirs)
            .and_then(|_| store::save(&self.dirs, &values))
        {
            Ok(()) => {
                self.state = state;
                self.values = values;
                self.error = None;
                self.notice = Some("回收站与提示历史设置已保存".into());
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

impl Render for RecyclePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.poll_gc(cx);
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let retention = self.form.input(
            window,
            cx,
            "recycle-retention",
            &state.recycle_retention_days.to_string(),
            "",
        );
        let idle = self.form.input(
            window,
            cx,
            "recycle-auto-idle",
            &state.auto_archive_days.to_string(),
            "",
        );
        let mut root = div()
            .id("settings-recycle-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("回收站与提示历史"),
            )
            .child(
                my_gpui_kit::MyToggle::new("recycle-enabled")
                    .label("启用回收站")
                    .checked(state.recycle_bin_enabled)
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.state.recycle_bin_enabled = checked;
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
            .child(input_row("回收站保留天数（1-365）", &retention))
            .child(
                my_gpui_kit::MyToggle::new("recycle-auto-archive")
                    .label("启用自动归档")
                    .checked(state.auto_archive_enabled)
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    panel.state.auto_archive_enabled = checked;
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
            .child(input_row("自动归档闲置天数（1-365）", &idle))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!(
                                "提示历史保留条数：{}（0-200，步进 10）",
                                self.values.recycle_prompt_history_limit
                            )),
                    )
                    .child(super::slider::scale_slider(
                        "recycle-prompt-history",
                        self.values.recycle_prompt_history_limit as f32,
                        0.0,
                        200.0,
                        10.0,
                        "条",
                        false,
                        &p,
                        {
                            let weak = weak.clone();
                            move |value, _, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.values.recycle_prompt_history_limit = value as u32;
                                        cx.notify();
                                    });
                                }
                            }
                        },
                    )),
            )
            .child(
                my_gpui_kit::MyButton::new("recycle-save")
                    .label("保存回收站设置")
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
                div()
                    .mt_3()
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
                            .child("omp 引擎存储回收（omp gc）"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("与本应用回收站是两套数据；先预览再执行，执行前需二次确认。"),
                    )
                    .child(div().flex().flex_wrap().gap_3().children(
                        GC_FLAGS.iter().map(|(flag, label)| {
                            let flag = *flag;
                            let checked = self.gc_flags.contains(&flag);
                            my_gpui_kit::MyCheckbox::new(format!("omp-gc-{flag}"))
                                .checked(checked)
                                .on_change({
                                    let weak = weak.clone();
                                    move |next, _, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                if next {
                                                    if !panel.gc_flags.contains(&flag) {
                                                        panel.gc_flags.push(flag);
                                                    }
                                                } else {
                                                    panel.gc_flags.retain(|item| *item != flag);
                                                }
                                                cx.notify();
                                            });
                                        }
                                    }
                                })
                        }),
                    ))
                    .child(
                        div().flex().items_center().gap_2().child(
                            my_gpui_kit::MyButton::new("omp-gc-preview")
                                .label("预览清理")
                                .disabled(self.gc_running || self.gc_flags.is_empty())
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| panel.run_gc(false, cx));
                                        }
                                    }
                                }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new("omp-gc-apply")
                                .label(if self.gc_confirm {
                                    "确认执行（不可逆）"
                                } else {
                                    "执行清理"
                                })
                                .disabled(self.gc_running || self.gc_flags.is_empty())
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(panel) = weak.upgrade() {
                                            panel.update(cx, |panel, cx| {
                                                if panel.gc_confirm {
                                                    panel.run_gc(true, cx);
                                                } else {
                                                    panel.gc_confirm = true;
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    }
                                }),
                        )
                        .when(self.gc_confirm, |row| {
                            row.child(
                                my_gpui_kit::MyButton::new("omp-gc-cancel")
                                    .label("取消")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            if let Some(panel) = weak.upgrade() {
                                                panel.update(cx, |panel, cx| {
                                                    panel.gc_confirm = false;
                                                    cx.notify();
                                                });
                                            }
                                        }
                                    }),
                            )
                        }),
                    )
                    .when(!self.gc_output.is_empty(), |section| {
                        section.child(
                            div()
                                .p_2()
                                .rounded(px(4.0))
                                .bg(p.bg_base)
                                .text_xs()
                                .font_family("Consolas")
                                .whitespace_normal()
                                .child(self.gc_output.clone()),
                        )
                    })
                    .when_some(self.gc_note.clone(), |section, note| {
                        section.child(div().text_xs().text_color(p.text_secondary).child(note))
                    })
                    .when_some(self.gc_error.clone(), |section, error| {
                        section.child(
                            div()
                                .text_xs()
                                .text_color(p.danger_text)
                                .child(format!("错误：{error}")),
                        )
                    }),
            );
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("recycle-error", error)
                    .title("回收站错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("recycle-notice", notice)
                    .title("回收站")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// 配置目录：展示 omp 目录状态，并按 `decide_config_migration` 提供迁移/忽略入口。
pub struct ConfigDirPanel {
    dirs: AppDirs,
    status: Option<omp_core::omp_config::OmpConfigDirStatus>,
    decision: &'static str,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
    form: FormState,
    import_busy: bool,
    import_output: Option<String>,
}

impl ConfigDirPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            status: None,
            decision: "skip",
            error: None,
            notice: None,
            loaded: false,
            form: FormState::default(),
            import_busy: false,
            import_output: None,
        }
    }

    fn load(&mut self) {
        self.loaded = true;
        match omp_core::omp_config::inspect_config_dir(&self.dirs) {
            Ok(status) => {
                let (dismissed, notified) =
                    omp_core::omp_config::config_migration_flags(&self.dirs);
                self.decision =
                    omp_core::omp_config::decide_config_migration(&status, dismissed, notified);
                if self.decision == "notice" {
                    let _ = omp_core::omp_config::mark_config_migration_notified(&self.dirs);
                }
                self.status = Some(status);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.load();
        cx.notify();
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        match omp_core::omp_config::mark_config_migration_dismissed(&self.dirs) {
            Ok(()) => self.load(),
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// 导入 Claude Code 会话 JSONL：后台跑 `omp session import-claude <path> [--cwd <dir>]`。
    fn import_claude(&mut self, cx: &mut Context<Self>) {
        let path = self.form.input_value(cx, "import-claude-path");
        let cwd = self.form.input_value(cx, "import-claude-cwd");
        let cwd = cwd.trim().to_string();
        let cwd = (!cwd.is_empty()).then_some(cwd);
        if path.trim().is_empty() {
            self.error = Some("请填写 Claude 会话 JSONL 路径".into());
            self.notice = None;
            cx.notify();
            return;
        }
        if self.import_busy {
            return;
        }
        self.import_busy = true;
        self.error = None;
        self.notice = None;
        self.import_output = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::session_files::import_claude_session_sync(path.trim(), cwd.as_deref())
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.import_busy = false;
                match result {
                    Ok(out) if out.ok => {
                        panel.import_output = Some(out.output.trim().to_string());
                        panel.notice = Some("已导入 Claude 会话".into());
                        panel.error = None;
                    }
                    Ok(out) => {
                        panel.import_output = Some(out.output.trim().to_string());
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

    fn migrate(&mut self, target: String, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        match omp_core::omp_config::migrate_config_dir(&self.dirs, &target) {
            Ok(outcome) => {
                let mut text = format!("已迁移配置目录到 {}", outcome.target);
                if let Some(backup) = &outcome.backup_left {
                    text.push_str(&format!("；旧目录备份保留在 {backup}"));
                }
                if let Some(summary) =
                    omp_core::omp_config::skipped_links_summary(&outcome.skipped_links)
                {
                    text.push_str(&format!(
                        "；跳过 {} 个符号链接：{}",
                        summary.count, summary.paths
                    ));
                }
                self.notice = Some(text);
                self.load();
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}

impl Render for ConfigDirPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.loaded {
            self.load();
        }
        let p = my_gpui_kit::palette(cx).clone();
        let omp_dir = self
            .dirs
            .omp_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|error| format!("无法定位：{error}"));
        let data_dir = self.dirs.data_dir().display().to_string();
        let config_dir = self.dirs.config_dir().display().to_string();
        let open_target = self.dirs.omp_dir().ok();
        let mut root = div()
            .id("settings-config-dir-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("配置目录"),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(format!("omp 目录：{omp_dir}")))
            .child(div().text_xs().text_color(p.text_secondary).child(format!("数据目录：{data_dir}")))
            .child(div().text_xs().text_color(p.text_secondary).child(format!("配置目录：{config_dir}")));
        if let Some(status) = &self.status {
            let state_text = if status.is_linked {
                format!("已链接到：{}", status.target.clone().unwrap_or_default())
            } else if status.exists {
                "普通目录（可迁移到其他位置）".into()
            } else {
                "尚未创建".into()
            };
            root = root.child(div().text_xs().text_color(p.text_secondary).child(state_text));
        }
        if self.decision == "notice" {
            root = root.child(div().text_xs().child("配置目录已迁移到其他位置，当前通过链接使用。"));
        }
        if let Some(notice) = &self.notice {
            root = root.child(div().text_xs().child(notice.clone()));
        }
        if let Some(error) = &self.error {
            root = root.child(div().text_xs().text_color(p.danger_text).child(error.clone()));
        }
        let mut actions = div().flex().gap_2().items_center();
        if self.decision == "prompt" {
            let weak = cx.weak_entity();
            actions = actions.child(
                my_gpui_kit::MyButton::new("config-dir-migrate")
                    .label("迁移配置目录…")
                    .on_click(move |window: &mut Window, cx: &mut my_gpui_kit::App| {
                        let weak = weak.clone();
                        let options = my_gpui_kit::ext::file_dialog::PickFolderOptions {
                            prompt: Some("选择新的 omp 配置目录位置".into()),
                            ..Default::default()
                        };
                        my_gpui_kit::ext::file_dialog::pick_folder(
                            window,
                            cx,
                            options,
                            move |path, _, cx| {
                                if let (my_gpui_kit::ext::FileDialogOutcome::Picked(path), Some(entity)) = (path, weak.upgrade()) {
                                    let target = path.to_string_lossy().into_owned();
                                    entity.update(cx, |panel, cx| panel.migrate(target, cx));
                                }
                            },
                        );
                    }),
            );
            let weak = cx.weak_entity();
            actions = actions.child(
                my_gpui_kit::MyButton::new("config-dir-dismiss")
                    .label("忽略")
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |panel, cx| panel.dismiss(cx));
                        }
                    }),
            );
        }
        let weak = cx.weak_entity();
        actions = actions.child(
            my_gpui_kit::MyButton::new("config-dir-refresh")
                .label("刷新状态")
                .on_click(move |_, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |panel, cx| panel.refresh(cx));
                    }
                }),
        );
        root = root.child(actions);
        root = root.child(
            my_gpui_kit::MyButton::new("config-dir-open")
                .label("打开配置目录")
                .on_click(move |_, _| {
                    if let Some(path) = &open_target {
                        let _ = crate::app::open_path(path);
                    }
                }),
        );
        let path_input = self.form.input(
            window,
            cx,
            "import-claude-path",
            "",
            "Claude Code 会话 JSONL 路径（如 ~/.claude/projects/.../xxx.jsonl）",
        );
        let cwd_input = self.form.input(
            window,
            cx,
            "import-claude-cwd",
            "",
            "目标项目目录（可选，对应 --cwd）",
        );
        let weak = cx.weak_entity();
        root = root
            .child(
                div()
                    .id("config-dir-import")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child("导入外部会话（Claude Code）"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .whitespace_normal()
                            .child("调用 omp session import-claude 导入 Claude Code 会话 JSONL；Codex / Antigravity 仅支持交互式启动导入，暂未接入（降级登记）。"),
                    )
                    .child(my_gpui_kit::MyInput::new(&path_input))
                    .child(my_gpui_kit::MyInput::new(&cwd_input))
                    .child(
                        my_gpui_kit::MyButton::new("import-claude-run")
                            .label(if self.import_busy { "导入中…" } else { "导入 Claude 会话" })
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.import_claude(cx));
                                }
                            }),
                    ),
            )
            .when_some(self.import_output.clone(), |root, output| {
                root.child(
                    div()
                        .id("import-claude-output")
                        .test_support()
                        .w_full()
                        .p_2()
                        .rounded(px(6.0))
                        .bg(p.bg_base)
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(p.text_primary)
                        .whitespace_normal()
                        .child(output),
                )
            });
        root
    }
}

/// 凭据名仅允许字母、数字、点、下划线与连字符（防参数注入与路径穿越）。
fn valid_secret_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// 应用控制与状态审计。
pub struct AppControlPanel {
    dirs: AppDirs,
    settings: AppControlSettings,
    source_text: String,
    status_text: String,
    audit: Vec<String>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
    /// 凭据（omp secrets）：列表快照、输入与确认删除。
    secrets: omp_core::omp_env::SecretsSnapshot,
    secrets_loaded: bool,
    secrets_busy: bool,
    secrets_confirm_remove: Option<String>,
    secrets_form: FormState,
}

impl AppControlPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            settings: AppControlSettings::default(),
            source_text: String::new(),
            status_text: String::new(),
            audit: Vec::new(),
            error: None,
            notice: None,
            loaded: false,
            secrets: omp_core::omp_env::SecretsSnapshot::default(),
            secrets_loaded: false,
            secrets_busy: false,
            secrets_confirm_remove: None,
            secrets_form: FormState::default(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.error = None;
        self.notice = None;
        match app_control::settings_get(&self.dirs) {
            Ok(settings) => self.settings = settings,
            Err(error) => self.error = Some(error),
        }
        match app_control::state_status(&self.dirs) {
            Ok(status) => {
                self.source_text = if std::path::Path::new(&status.dir).exists() {
                    "文件（本地状态目录）".into()
                } else {
                    "无（状态目录尚未创建）".into()
                };
                self.status_text = format!(
                    "状态目录：{} · 只读：{} · schema：{} · 锁 PID：{} · 文件：{}",
                    status.dir,
                    status.read_only,
                    status.schema_version,
                    status
                        .lock_pid
                        .map(|pid| pid.to_string())
                        .unwrap_or_else(|| "无".into()),
                    status.files.len()
                );
                if let Some(last_error) = status.last_error {
                    self.status_text.push_str(&format!(" · 最近错误：{last_error}"));
                }
            }
            Err(error) => self.error = Some(error),
        }
        match app_control::audit_tail(&self.dirs, 30) {
            Ok(entries) => {
                self.audit = entries
                    .into_iter()
                    .map(|entry| {
                        format!(
                            "{} {} {} {}",
                            entry.ts, entry.action, entry.risk, entry.outcome
                        )
                    })
                    .collect();
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match app_control::settings_set(&self.dirs, self.settings.clone()) {
            Ok(saved) => {
                self.settings = saved;
                self.error = None;
                self.notice = Some("应用控制设置已保存".into());
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn clear_audit(&mut self, cx: &mut Context<Self>) {
        match app_control::audit_clear(&self.dirs) {
            Ok(()) => {
                self.audit.clear();
                self.notice = Some("审计日志已清空".into());
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn load_secrets(&mut self, cx: &mut Context<Self>) {
        if self.secrets_busy {
            return;
        }
        self.secrets_busy = true;
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { omp_core::omp_env::omp_secrets_list_sync() })
                .await;
            let _ = weak.update(cx, |panel, cx| {
                panel.secrets_busy = false;
                match result {
                    Ok(snapshot) => {
                        panel.secrets = snapshot;
                        panel.error = None;
                    }
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.secrets_form.input_value(cx, "secrets-name");
        let value = self.secrets_form.input_value(cx, "secrets-value");
        let name = name.trim().to_string();
        if !valid_secret_name(&name) {
            self.error = Some("密钥名仅允许字母、数字、点、下划线和连字符".into());
            self.notice = None;
            cx.notify();
            return;
        }
        if value.is_empty() {
            self.error = Some("密钥值不能为空".into());
            self.notice = None;
            cx.notify();
            return;
        }
        if self.secrets_busy {
            return;
        }
        self.secrets_busy = true;
        self.error = None;
        self.notice = None;
        // 提交后立刻清空值输入，界面不保留明文。
        self.secrets_form
            .set_input(window, cx, "secrets-value", "");
        let name_for_spawn = name.clone();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    omp_core::omp_env::omp_secrets_add_sync(&name_for_spawn, &value)
                })
                .await;
            let _ = weak.update(cx, |panel, cx| {
                panel.secrets_busy = false;
                match result {
                    Ok(_) => {
                        panel.notice = Some(format!("已保存密钥：{name}"));
                        panel.error = None;
                        panel.load_secrets(cx);
                    }
                    Err(error) => {
                        panel.error = Some(error);
                        panel.notice = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_remove_secret(&mut self, name: &str, cx: &mut Context<Self>) {
        self.secrets_confirm_remove = Some(name.to_string());
        cx.notify();
    }

    fn cancel_remove_secret(&mut self, cx: &mut Context<Self>) {
        self.secrets_confirm_remove = None;
        cx.notify();
    }

    fn confirm_remove_secret(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.secrets_confirm_remove.take() else {
            return;
        };
        if self.secrets_busy {
            return;
        }
        self.secrets_busy = true;
        self.error = None;
        self.notice = None;
        let name_for_spawn = name.clone();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { omp_core::omp_env::omp_secrets_remove_sync(&name_for_spawn) })
                .await;
            let _ = weak.update(cx, |panel, cx| {
                panel.secrets_busy = false;
                match result {
                    Ok(_) => {
                        panel.notice = Some(format!("已删除密钥：{name}"));
                        panel.error = None;
                        panel.load_secrets(cx);
                    }
                    Err(error) => {
                        panel.error = Some(error);
                        panel.notice = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for AppControlPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        if !self.secrets_loaded {
            self.secrets_loaded = true;
            self.load_secrets(cx);
        }
        let mut root = div()
            .id("settings-app-control-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("应用控制与状态审计"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("控制来源：{}", self.source_text)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(self.status_text.clone()),
            );
        let toggles = [
            ("app-control-enabled", "允许应用控制", self.settings.enabled, 0),
            ("app-control-write", "允许写入状态", self.settings.write_enabled, 1),
            ("app-control-admin", "允许管理操作", self.settings.admin_enabled, 2),
        ];
        for (id, label, checked, index) in toggles {
            root = root.child(
                my_gpui_kit::MyToggle::new(id)
                    .label(label)
                    .checked(checked)
                    .on_change({
                        let weak = weak.clone();
                        move |value, _, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    match index {
                                        0 => panel.settings.enabled = value,
                                        1 => panel.settings.write_enabled = value,
                                        _ => panel.settings.admin_enabled = value,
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
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("app-control-save")
                        .label("保存应用控制")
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
                    my_gpui_kit::MyButton::new("app-control-audit-clear")
                        .label("清空审计日志")
                        .danger()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.clear_audit(cx));
                                }
                            }
                        }),
                ),
        );
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .child(div().text_xs().child(format!("最近审计（{} 条）", self.audit.len())))
                .children(self.audit.iter().take(10).cloned().map(|line| {
                    div().text_xs().text_color(p.text_secondary).child(line)
                })),
        );
        let name_input = self.secrets_form.input(
            window,
            cx,
            "secrets-name",
            "",
            "密钥名称（如 OPENAI_API_KEY）",
        );
        let value_input = self.secrets_form.input(
            window,
            cx,
            "secrets-value",
            "",
            "密钥值（经 stdin 提交，不回显）",
        );
        let mut secrets_rows = div().flex().flex_col().gap_1();
        if self.secrets.secrets.is_empty() {
            secrets_rows = secrets_rows.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if self.secrets_busy {
                        "正在读取凭据…"
                    } else {
                        "暂无已保存的密钥"
                    }),
            );
        }
        for meta in self.secrets.secrets.clone() {
            let name_for_remove = meta.name.clone();
            let weak_remove = weak.clone();
            secrets_rows = secrets_rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_xs().child(meta.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(meta.updated_at.clone()),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("secrets-remove-{}", meta.name))
                            .label("删除")
                            .small()
                            .danger()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak_remove.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.request_remove_secret(&name_for_remove, cx)
                                    });
                                }
                            }),
                    ),
            );
        }
        let weak_add = weak.clone();
        let weak_refresh = weak.clone();
        let mut secrets_card = div()
            .id("settings-secrets-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.0))
            .border_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("凭据（omp secrets）"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .whitespace_normal()
                    .child("值经标准输入交给 omp secrets 加密保存，界面不展示值；不提供导出/导入凭据。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!(
                        "存储：{}（{}）",
                        if self.secrets.storage.is_empty() {
                            "未知"
                        } else {
                            self.secrets.storage.as_str()
                        },
                        if self.secrets.encrypted {
                            "已加密"
                        } else {
                            "未启用系统密钥库"
                        }
                    )),
            )
            .child(secrets_rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(my_gpui_kit::MyInput::new(&name_input)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(my_gpui_kit::MyInput::new(&value_input).masked(true)),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("secrets-add-run")
                            .label(if self.secrets_busy { "处理中…" } else { "保存密钥" })
                            .small()
                            .on_click(move |window, cx| {
                                if let Some(panel) = weak_add.upgrade() {
                                    panel.update(cx, |panel, cx| panel.add_secret(window, cx));
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("secrets-refresh")
                            .label("刷新")
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak_refresh.upgrade() {
                                    panel.update(cx, |panel, cx| panel.load_secrets(cx));
                                }
                            }),
                    ),
            );
        if let Some(name) = self.secrets_confirm_remove.clone() {
            let weak_cancel = weak.clone();
            let weak_confirm = weak.clone();
            secrets_card = secrets_card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.danger_text)
                            .child(format!("确认删除密钥 {name}？此操作不可撤销。")),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("secrets-remove-cancel")
                            .label("取消")
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak_cancel.upgrade() {
                                    panel.update(cx, |panel, cx| panel.cancel_remove_secret(cx));
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("secrets-remove-confirm")
                            .label("确认删除")
                            .small()
                            .danger()
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak_confirm.upgrade() {
                                    panel.update(cx, |panel, cx| panel.confirm_remove_secret(cx));
                                }
                            }),
                    ),
            );
        }
        root = root.child(secrets_card);
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("app-control-error", error)
                    .title("应用控制错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("app-control-notice", notice)
                    .title("应用控制")
                    .tone(my_gpui_kit::MyTone::Success),
            )
        });
        root
    }
}

/// 关于页的更新检查状态（与关于对话框的版本行展示对齐）。
enum AboutUpdateState {
    Idle,
    Checking,
    /// `Some(version)` 表示有新版本，`None` 表示已是最新。
    Latest(Option<String>),
    Error(String),
}

/// 关于页面。
pub struct AboutPanel {
    dirs: AppDirs,
    status: StatusSnapshot,
    update_state: AboutUpdateState,
    checking: bool,
    receiver: Option<Receiver<Result<Option<String>, String>>>,
    build_time_text: String,
    omp_auto_update: bool,
    omp_auto_update_error: Option<String>,
}

impl AboutPanel {
    pub fn new(dirs: &AppDirs, status: StatusSnapshot) -> Self {
        let (omp_auto_update, omp_auto_update_error) =
            match omp_core::omp_env::omp_auto_update_enabled(dirs) {
                Ok(value) => (value, None),
                Err(error) => (false, Some(format!("读取 omp 自动更新设置失败：{error}"))),
            };
        Self {
            dirs: dirs.clone(),
            status,
            update_state: AboutUpdateState::Idle,
            checking: false,
            receiver: None,
            build_time_text: crate::home_dialogs::about_build_time_text(),
            omp_auto_update,
            omp_auto_update_error,
        }
    }

    fn set_omp_auto_update(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let previous = self.omp_auto_update;
        self.omp_auto_update = enabled;
        match omp_core::omp_env::set_omp_auto_update(&self.dirs, enabled) {
            Ok(value) => {
                self.omp_auto_update = value;
                self.omp_auto_update_error = None;
            }
            Err(error) => {
                self.omp_auto_update = previous;
                self.omp_auto_update_error =
                    Some(format!("保存 omp 自动更新设置失败：{error}"));
            }
        }
        cx.notify();
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(receiver) = &self.receiver else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.receiver = None;
                self.checking = false;
                self.update_state = match result {
                    Ok(Some(version)) => AboutUpdateState::Latest(Some(version)),
                    Ok(None) => AboutUpdateState::Latest(None),
                    Err(error) => AboutUpdateState::Error(error),
                };
                cx.notify();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.receiver = None;
                self.checking = false;
                self.update_state = AboutUpdateState::Error("检查更新任务已中断".into());
                cx.notify();
            }
        }
    }

    fn check_update(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.update_state = AboutUpdateState::Checking;
        let dirs = self.dirs.clone();
        let current = self.status.app_version.to_string();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.receiver = Some(receiver);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { omp_core::app_update::latest_version(&dirs, &current, force) })
                .await;
            let _ = sender.send(result);
            let _ = this.update(cx, |panel, cx| {
                panel.poll(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for AboutPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.poll(cx);
        let pal = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let omp_version = crate::home_dialogs::about_omp_version(&self.status);
        let mut root = div()
            .id("settings-about-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3();

        // 建议版本提示放最上面：先看到结论再看到版本表。
        let support_warning = match self.status.omp_support {
            omp_core::omp_env::OmpVersionSupport::UpdateAvailable => Some(format!(
                "当前 omp {omp_version} 低于建议版本 {}，部分功能可能不完整",
                self.status
                    .omp_recommended_version
                    .clone()
                    .unwrap_or_else(|| "未知".into())
            )),
            omp_core::omp_env::OmpVersionSupport::TooOld => Some(format!(
                "当前 omp {omp_version} 低于最低要求 {}，请尽快更新",
                self.status
                    .omp_minimum_version
                    .clone()
                    .unwrap_or_else(|| "未知".into())
            )),
            _ => None,
        };
        if let Some(warning) = support_warning {
            root = root.child(
                my_gpui_kit::MyAlert::new("about-omp-support", warning)
                    .tone(my_gpui_kit::MyTone::Warning),
            );
        }

        // 应用版本行：版本号 + 检查状态标签。
        let mut app_row = div().flex().items_center().gap_2().child(
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(format!("v{}", self.status.app_version)),
        );
        match &self.update_state {
            AboutUpdateState::Idle => {}
            AboutUpdateState::Checking => {
                app_row = app_row.child(
                    my_gpui_kit::MyTag::new("正在检查…").tone(my_gpui_kit::MyTone::Info),
                );
            }
            AboutUpdateState::Latest(Some(version)) => {
                app_row = app_row.child(
                    my_gpui_kit::MyTag::new(format!(
                        "OMP Desktop 有新版本 v{}",
                        version.trim().trim_start_matches(['v', 'V'])
                    ))
                    .tone(my_gpui_kit::MyTone::Warning),
                );
            }
            AboutUpdateState::Latest(None) => {
                app_row = app_row.child(
                    my_gpui_kit::MyTag::new("已是最新版本").tone(my_gpui_kit::MyTone::Success),
                );
            }
            AboutUpdateState::Error(_) => {
                app_row = app_row.child(
                    my_gpui_kit::MyTag::new("更新检查失败").tone(my_gpui_kit::MyTone::Info),
                );
            }
        }
        root = root.child(crate::home_dialogs::about_version_row_width(
            "应用版本", &pal, app_row, 120.0,
        ));
        if let AboutUpdateState::Error(error) = &self.update_state {
            root = root.child(crate::home_dialogs::about_hint_width(
                &pal,
                format!("检查更新失败：{error}"),
                true,
                120.0,
            ));
        }

        root = root.child(crate::home_dialogs::about_version_row_width(
            "构建时间",
            &pal,
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(self.build_time_text.clone()),
            120.0,
        ));

        // omp CLI 行：版本号 + 状态标签。
        let mut omp_row = div().flex().items_center().gap_2().child(
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(omp_version.clone()),
        );
        match self.status.install_state {
            crate::app::InstallState::Missing => {
                omp_row = omp_row.child(
                    my_gpui_kit::MyTag::new("未安装").tone(my_gpui_kit::MyTone::Danger),
                );
            }
            crate::app::InstallState::ProbeFailed => {
                omp_row = omp_row.child(
                    my_gpui_kit::MyTag::new("无法启动").tone(my_gpui_kit::MyTone::Danger),
                );
            }
            crate::app::InstallState::Ready => match self.status.omp_support {
                omp_core::omp_env::OmpVersionSupport::Current => {
                    omp_row = omp_row.child(
                        my_gpui_kit::MyTag::new("已是最新").tone(my_gpui_kit::MyTone::Success),
                    );
                }
                omp_core::omp_env::OmpVersionSupport::UpdateAvailable => {
                    omp_row = omp_row.child(
                        my_gpui_kit::MyTag::new(format!(
                            "有更新 · {}",
                            self.status
                                .omp_recommended_version
                                .clone()
                                .unwrap_or_else(|| "未知".into())
                        ))
                        .tone(my_gpui_kit::MyTone::Warning),
                    );
                }
                omp_core::omp_env::OmpVersionSupport::TooOld => {
                    omp_row = omp_row.child(
                        my_gpui_kit::MyTag::new(format!(
                            "版本过旧 · 最低要求 {}",
                            self.status
                                .omp_minimum_version
                                .clone()
                                .unwrap_or_else(|| "未知".into())
                        ))
                        .tone(my_gpui_kit::MyTone::Danger),
                    );
                }
                omp_core::omp_env::OmpVersionSupport::Unknown => {}
            },
        }
        root = root.child(crate::home_dialogs::about_version_row_width(
            "omp CLI", &pal, omp_row, 120.0,
        ));

        // omp 自动更新开关。
        let auto_update_weak = weak.clone();
        let read_failed = self
            .omp_auto_update_error
            .as_deref()
            .is_some_and(|error| error.starts_with("读取"));
        let auto_row = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                my_gpui_kit::MyToggle::new("about-omp-auto-update")
                    .label("omp 自动更新")
                    .bare(true)
                    .checked(self.omp_auto_update)
                    .size(my_gpui_kit::ControlSize::Small)
                    .disabled(read_failed)
                    .on_change(move |next, _, cx| {
                        if let Some(panel) = auto_update_weak.upgrade() {
                            panel.update(cx, |panel, cx| panel.set_omp_auto_update(next, cx));
                        }
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(pal.text_tertiary)
                    .child("开启后本应用启动时若发现 omp 有新版本，会在后台装好；已开着的会话仍跑旧版，重开后才生效（omp 18.16+）。"),
            );
        root = root.child(crate::home_dialogs::about_version_row_width(
            "omp 自动更新", &pal, auto_row, 120.0,
        ));
        if let Some(error) = &self.omp_auto_update_error {
            root = root.child(crate::home_dialogs::about_hint_width(
                &pal,
                error.clone(),
                true,
                120.0,
            ));
        }

        // 其余信息行。
        root = root.child(crate::home_dialogs::about_version_row_width(
            "界面框架",
            &pal,
            div()
                .text_sm()
                .text_color(pal.text_primary)
                .child("GPUI + my-gpui-kit"),
            120.0,
        ));
        root = root.child(crate::home_dialogs::about_version_row_width(
            "应用标识",
            &pal,
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(crate::APP_IDENTIFIER),
            120.0,
        ));

        // 操作按钮与值列左缘对齐。
        let check_weak = weak.clone();
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .ml(px(136.0))
                .child(
                    my_gpui_kit::MyButton::new("about-check-update")
                        .label("检查更新")
                        .secondary()
                        .outline()
                        .loading(self.checking)
                        .on_click(move |_, cx| {
                            if let Some(panel) = check_weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.check_update(true, cx));
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("about-releases")
                        .label("打开发布页")
                        .secondary()
                        .on_click(move |_, _| {
                            crate::home_dialogs::open_external(omp_core::app_update::RELEASES_URL)
                        }),
                ),
        );
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::AppContext as _;

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        let dirs = AppDirs::new(
            "data-view-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        dirs
    }

    #[my_gpui_kit::test]
    fn app_control_panel_refresh_reads_saved_settings(cx: &mut my_gpui_kit::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let settings = AppControlSettings {
            enabled: false,
            write_enabled: false,
            admin_enabled: true,
        };
        app_control::settings_set(&dirs, settings).unwrap();
        let panel = cx.new(|_| AppControlPanel::new(&dirs));
        panel.update(cx, |panel, cx| panel.refresh(cx));
        let (loaded, settings, error) = panel.update(cx, |panel, _| {
            (panel.loaded, panel.settings.clone(), panel.error.clone())
        });
        assert!(loaded);
        assert!(!settings.enabled);
        assert!(!settings.write_enabled);
        assert!(settings.admin_enabled);
        assert!(error.is_none());
    }

    #[test]
    fn gc_default_flags_skip_strip() {
        let flags = default_gc_flags();
        assert_eq!(flags.len(), GC_FLAGS.len() - 1);
        assert!(!flags.contains(&"--strip"));
        assert!(flags.contains(&"--blobs"));
    }

    #[my_gpui_kit::test]
    fn config_dir_panel_renders_import_entry(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        cx.update(|app| my_gpui_kit::init(app));
        let panel = cx.new(|_| ConfigDirPanel::new(&dirs));
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(900.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("config-dir-import").is_some());
            assert!(window.try_find("import-claude-run").is_some());
        })
        .unwrap();
    }

    #[test]
    fn valid_secret_name_allows_common_chars_only() {
        assert!(valid_secret_name("OPENAI_API_KEY"));
        assert!(valid_secret_name("my.secret-1"));
        assert!(!valid_secret_name(""));
        assert!(!valid_secret_name("bad name"));
        assert!(!valid_secret_name("bad;name"));
        assert!(!valid_secret_name("bad/name"));
    }

    #[my_gpui_kit::test]
    fn app_control_panel_renders_secrets_section(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        cx.update(|app| my_gpui_kit::init(app));
        let panel = cx.new(|_| AppControlPanel::new(&dirs));
        let window = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(900.0)),
                |window, cx| my_gpui_kit::component::Root::new(panel.clone(), window, cx),
            )
            .into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("settings-secrets-panel").is_some());
            assert!(window.try_find("secrets-add-run").is_some());
        })
        .unwrap();
    }
}

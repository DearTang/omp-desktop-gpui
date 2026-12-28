//! 数据与系统：回收站、配置目录、应用控制、关于与配额。

use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::app_control::{self, AppControlSettings};
use omp_core::host::AppDirs;
use omp_core::quota::{self, QuotaQueryTrace, QuotaSource};
use omp_core::sidebar_state::ProjectsState;
use serde_json::Value;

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
        let values = self.values.clone();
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
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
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
                    .child(
                        my_gpui_kit::MySlider::new("recycle-prompt-history")
                            .min(0.0)
                            .max(200.0)
                            .step(10.0)
                            .value(self.values.recycle_prompt_history_limit as f32)
                            .suffix("条")
                            .on_change({
                                let weak = weak.clone();
                                move |value, _, cx| {
                                    if let Some(panel) = weak.upgrade() {
                                        panel.update(cx, |panel, cx| {
                                            panel.values.recycle_prompt_history_limit = value as u32;
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    ),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.loaded {
            self.load();
        }
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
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
        root.child(
            my_gpui_kit::MyButton::new("config-dir-open")
                .label("打开配置目录")
                .on_click(move |_, _| {
                    if let Some(path) = &open_target {
                        let _ = crate::app::open_path(path);
                    }
                }),
        )
    }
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
}

impl Render for AppControlPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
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

    fn check_update(&mut self, cx: &mut Context<Self>) {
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
                .spawn(async move { omp_core::app_update::latest_version(&dirs, &current) })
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
        let pal = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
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
                                panel.update(cx, |panel, cx| panel.check_update(cx));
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

/// 配额源管理与试查询（不联网）。
pub struct QuotaPanel {
    dirs: AppDirs,
    sources: Vec<QuotaSource>,
    selected: Option<String>,
    draft: QuotaSource,
    is_new: bool,
    form: FormState,
    trace: Option<QuotaQueryTrace>,
    vars_text: String,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl QuotaPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            sources: Vec::new(),
            selected: None,
            draft: QuotaSource::default(),
            is_new: false,
            form: FormState::default(),
            trace: None,
            vars_text: String::new(),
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
        self.form.forget("quota-");
        self.trace = None;
        match quota::load_sources(&self.dirs) {
            Ok(sources) => self.sources = sources,
            Err(error) => {
                self.error = Some(error);
                self.sources.clear();
            }
        }
        self.selected = self.sources.first().map(|source| source.provider_id.clone());
        self.draft = self
            .selected
            .as_ref()
            .and_then(|id| {
                self.sources
                    .iter()
                    .find(|source| &source.provider_id == id)
                    .cloned()
            })
            .unwrap_or_default();
        self.is_new = self.selected.is_none();
        cx.notify();
    }

    fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.draft = self
            .sources
            .iter()
            .find(|source| source.provider_id == id)
            .cloned()
            .unwrap_or_default();
        self.is_new = false;
        self.form.forget("quota-");
        self.trace = None;
        self.vars_text.clear();
        cx.notify();
    }

    fn start_new(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.draft = QuotaSource::default();
        self.is_new = true;
        self.form.forget("quota-");
        self.trace = None;
        self.vars_text.clear();
        cx.notify();
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.draft.clone();
        let extra = draft
            .extra_vars
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let request = draft
            .request
            .as_ref()
            .map(|value| serde_json::to_string_pretty(value).unwrap_or_default())
            .unwrap_or_default();
        let values = [
            ("quota-provider-id", draft.provider_id.clone()),
            ("quota-provider-name", draft.provider_name.clone()),
            ("quota-preset", draft.preset.clone()),
            ("quota-base-url", draft.base_url.clone()),
            ("quota-extractor", draft.extractor.clone()),
            ("quota-credential", draft.credential.clone()),
            ("quota-custom-credential", draft.custom_credential.clone()),
            (
                "quota-username",
                draft.account_username.clone().unwrap_or_default(),
            ),
            (
                "quota-password",
                draft.account_password.clone().unwrap_or_default(),
            ),
        ];
        for (id, value) in values {
            self.form.input(window, cx, id, &value, "");
        }
        self.form
            .textarea(window, cx, "quota-extra-vars", &extra, "key=value");
        self.form
            .textarea(window, cx, "quota-request", &request, "请求模板 JSON");
    }

    fn collect(&self, cx: &Context<Self>) -> Result<QuotaSource, String> {
        let mut source = self.draft.clone();
        source.provider_id = self.form.input_value(cx, "quota-provider-id").trim().into();
        source.provider_name = self.form.input_value(cx, "quota-provider-name").trim().into();
        source.preset = self.form.input_value(cx, "quota-preset").trim().into();
        source.base_url = self.form.input_value(cx, "quota-base-url").trim().into();
        source.extractor = self.form.input_value(cx, "quota-extractor").trim().into();
        source.credential = self.form.input_value(cx, "quota-credential").trim().into();
        source.custom_credential = self.form.input_value(cx, "quota-custom-credential").trim().into();
        let username = self.form.input_value(cx, "quota-username").trim().to_string();
        let password = self.form.input_value(cx, "quota-password").trim().to_string();
        source.account_username = (!username.is_empty()).then_some(username);
        source.account_password = (!password.is_empty()).then_some(password);
        source.extra_vars = BTreeMap::new();
        for line in self
            .form
            .textarea_value(cx, "quota-extra-vars")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!("附加变量格式应为 key=value：{line}"));
            };
            source
                .extra_vars
                .insert(key.trim().to_string(), value.trim().to_string());
        }
        let request = self.form.textarea_value(cx, "quota-request");
        source.request = if request.trim().is_empty() {
            None
        } else {
            Some(
                serde_json::from_str::<Value>(&request)
                    .map_err(|error| format!("请求模板不是有效 JSON：{error}"))?,
            )
        };
        Ok(source)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let source = match self.collect(cx) {
            Ok(source) => source,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let mut sources = self.sources.clone();
        if let Some(existing) = sources
            .iter_mut()
            .find(|item| item.provider_id == source.provider_id)
        {
            *existing = source.clone();
        } else {
            sources.push(source.clone());
        }
        match quota::save_sources(&self.dirs, &sources) {
            Ok(()) => {
                self.sources = sources;
                self.selected = Some(source.provider_id.clone());
                self.draft = source;
                self.is_new = false;
                self.error = None;
                self.notice = Some("配额源已保存到 quota-sources.json".into());
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn test_query(&mut self, cx: &mut Context<Self>) {
        let source = match self.collect(cx) {
            Ok(source) => source,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        match quota::query_test(&self.dirs, &source, true) {
            Ok(trace) => {
                self.error = None;
                self.notice = Some("已生成配额请求预览；GPUI 未内置适配器，未发起网络请求".into());
                self.trace = Some(trace);
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
        cx.notify();
    }

    fn show_vars(&mut self, cx: &mut Context<Self>) {
        let source = match self.collect(cx) {
            Ok(source) => source,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        match quota::script_vars(&self.dirs, &source.preset, &source) {
            Ok(vars) => {
                self.vars_text = vars
                    .vars
                    .iter()
                    .map(|item| {
                        format!(
                            "{} = {}（{}）",
                            item.name,
                            if item.secret { "<secret>" } else { &item.value },
                            item.origin
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}

impl Render for QuotaPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette.clone();
        let weak = cx.weak_entity();
        self.sync_form(window, cx);
        let mut root = div()
            .id("settings-quota-panel")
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
                            .child(format!("配额源（{}）", self.sources.len())),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("quota-new")
                            .label("新增配额源")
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
            );
        for source in self.sources.clone() {
            let selected = self.selected.as_deref() == Some(source.provider_id.as_str());
            let id = source.provider_id.clone();
            root = root.child(
                my_gpui_kit::MyListRow::new(format!("quota-row-{}", source.provider_id))
                    .aria_label(source.provider_id.clone())
                    .selected(selected)
                    .child(format!(
                        "{}（{}）· {}",
                        if source.provider_name.is_empty() {
                            source.provider_id.clone()
                        } else {
                            source.provider_name.clone()
                        },
                        source.provider_id,
                        source.preset
                    ))
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.select(&id, cx));
                            }
                        }
                    }),
            );
        }
        let fields = [
            ("quota-provider-id", "供应商 ID"),
            ("quota-provider-name", "显示名称"),
            ("quota-preset", "预设（generic-http 等）"),
            ("quota-base-url", "Base URL"),
            ("quota-extractor", "提取器"),
            ("quota-credential", "凭据来源"),
            ("quota-custom-credential", "自定义凭据"),
            ("quota-username", "账号用户名"),
            ("quota-password", "账号密码"),
        ];
        for (id, label) in fields {
            if let Some(input) = self.form.input_entity(id) {
                root = root.child(input_row(label, &input));
            }
        }
        root = root.child(
            my_gpui_kit::MyToggle::new("quota-enabled")
                .label("启用配额源")
                .checked(self.draft.enabled)
                .on_change({
                    let weak = weak.clone();
                    move |checked, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.draft.enabled = checked;
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        root = root.child(
            my_gpui_kit::MyToggle::new("quota-international")
                .label("国际版")
                .checked(self.draft.international)
                .on_change({
                    let weak = weak.clone();
                    move |checked, _, cx| {
                        if let Some(panel) = weak.upgrade() {
                            panel.update(cx, |panel, cx| {
                                panel.draft.international = checked;
                                cx.notify();
                            });
                        }
                    }
                }),
        );
        if let Some(area) = self.form.textarea_entity("quota-extra-vars") {
            root = root.child(my_gpui_kit::MyTextArea::new(&area).rows(3).label("附加变量（key=value）"));
        }
        if let Some(area) = self.form.textarea_entity("quota-request") {
            root = root.child(my_gpui_kit::MyTextArea::new(&area).rows(4).label("请求模板 JSON（可空）"));
        }
        root = root.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("quota-save")
                        .label("保存配额源")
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
                    my_gpui_kit::MyButton::new("quota-test")
                        .label("试查询")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.test_query(cx));
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new("quota-vars")
                        .label("查看脚本变量")
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.show_vars(cx));
                                }
                            }
                        }),
                ),
        );
        if !self.vars_text.is_empty() {
            root = root.child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(self.vars_text.clone()),
            );
        }
        if let Some(trace) = self.trace.clone() {
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .text_xs()
                            .child(format!("配额快照错误：{}", trace.snapshot.error)),
                    )
                    .children(trace.requests.iter().map(|request| {
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!(
                                "{} {} {}",
                                request.name, request.method, request.url
                            ))
                    })),
            );
        }
        root = root.when_some(self.error.clone(), |root, error| {
            root.child(
                my_gpui_kit::MyAlert::new("quota-error", error)
                    .title("配额错误")
                    .tone(my_gpui_kit::MyTone::Danger),
            )
        });
        root = root.when_some(self.notice.clone(), |root, notice| {
            root.child(
                my_gpui_kit::MyAlert::new("quota-notice", notice)
                    .title("配额")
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
    fn quota_panel_refresh_loads_saved_sources(cx: &mut my_gpui_kit::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let mut source = QuotaSource::default();
        source.provider_id = "zai".into();
        source.provider_name = "智谱".into();
        quota::save_sources(&dirs, &[source]).unwrap();
        let panel = cx.new(|_| QuotaPanel::new(&dirs));
        panel.update(cx, |panel, cx| panel.refresh(cx));
        let (loaded, source_count, selected, error) = panel.update(cx, |panel, _| {
            (
                panel.loaded,
                panel.sources.len(),
                panel.selected.clone(),
                panel.error.clone(),
            )
        });
        assert!(loaded);
        assert_eq!(source_count, 1);
        assert_eq!(selected.as_deref(), Some("zai"));
        assert!(error.is_none());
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
}

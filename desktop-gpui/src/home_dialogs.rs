//! 主页/侧栏运行时弹层：关于与更新、omp 安装引导、遥测同意、异常会话启动恢复、
//! 性能面板、远程项目登记与远端目录选择。
//!
//! 对标 Tauri 版 `MainWindowRuntime.vue` 挂载的全局浮层 + `AboutDialog` +
//! `RemoteProjectDialog`/`RemoteDirPicker`；全部由 `UiEvent` 驱动，挂载在根视图。

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use my_gpui_kit::component::input::InputState;
use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    ScrollableElement as _, StatefulInteractiveElement as _, Styled, Window,
};
use my_gpui_kit::{
    MyAlert, MyButton, MyCheckbox, MyDialog, MyInput, MyProgress, MyTag, MyTone, MyToggle,
};
use omp_core::app_update::AppRelease;
use omp_core::catalog::SessionMeta;
use omp_core::host::AppDirs;
use omp_core::remote_host::{RemoteDirEntry, RemoteHost};
use omp_core::session_run_state::RunStateStore;

use crate::app::{InstallState, StatusSnapshot};
use crate::workbench::Workbench;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbnormalItem {
    pub id: String,
    pub title: String,
    pub project: String,
    pub reason: String,
    pub code: u32,
    pub modified: u64,
    /// 是否属于上次异常结束的会话（false = 普通最近会话条）。
    pub abnormal: bool,
}

/// 启动弹窗里普通最近会话段最多补足的条数。
pub const RECENT_SESSION_PICK_LIMIT: usize = 5;

fn project_label(cwd: &str) -> String {
    cwd.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

fn recent_item(session: &SessionMeta) -> AbnormalItem {
    let modified = session.modified.max(0.0) as u64;
    AbnormalItem {
        id: session.id.clone(),
        title: if session.title.trim().is_empty() {
            session.id.clone()
        } else {
            session.title.clone()
        },
        project: project_label(&session.cwd),
        reason: String::new(),
        code: 0,
        modified,
        abnormal: false,
    }
}

/// 普通最近会话段：排除已有异常条目与归档会话，按最后活跃时间倒序补足 `limit` 个。
pub fn recent_session_items(
    sessions: &[SessionMeta],
    exclude: &HashSet<String>,
    archived: &HashSet<String>,
    limit: usize,
) -> Vec<AbnormalItem> {
    let mut recent: Vec<(u64, AbnormalItem)> = sessions
        .iter()
        .filter(|session| {
            !session.id.trim().is_empty()
                && !exclude.contains(&session.id)
                && !archived.contains(&session.id)
        })
        .map(|session| (session.modified.max(0.0) as u64, recent_item(session)))
        .collect();
    recent.sort_by(|left, right| right.0.cmp(&left.0));
    recent.truncate(limit);
    recent.into_iter().map(|(_, item)| item).collect()
}

/// 打开哪个会话弹窗的完整清单：异常段置顶（不受数量限制），普通段按最近活跃补足。
pub fn session_pick_items(
    dirs: &AppDirs,
    sessions: &[SessionMeta],
    archived: &HashSet<String>,
    abnormal_limits: usize,
    recent_limit: usize,
    now: i64,
) -> Vec<AbnormalItem> {
    let mut items = abnormal_items(dirs, sessions, archived, abnormal_limits, now);
    let exclude: HashSet<String> = items.iter().map(|item| item.id.clone()).collect();
    items.extend(recent_session_items(
        sessions,
        &exclude,
        archived,
        recent_limit,
    ));
    items
}

/// 从运行状态存储里挑出上次异常结束（失败/崩溃、未确认、24h 内）且未归档的会话，按最近活跃排序。
pub fn abnormal_items(
    dirs: &AppDirs,
    sessions: &[SessionMeta],
    archived: &HashSet<String>,
    limit: usize,
    now: i64,
) -> Vec<AbnormalItem> {
    let Ok(store) = RunStateStore::load(dirs) else {
        return Vec::new();
    };
    let mut items: Vec<(u64, AbnormalItem)> = sessions
        .iter()
        .filter(|session| !archived.contains(&session.id))
        .filter_map(|session| {
            if !store.is_abnormal(&session.id, now) {
                return None;
            }
            let record = store.records.get(&session.id)?;
            let project = session
                .cwd
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty())
                .unwrap_or(&session.cwd)
                .to_string();
            let modified = session.modified.max(0.0) as u64;
            Some((
                modified,
                AbnormalItem {
                    id: session.id.clone(),
                    title: if session.title.trim().is_empty() {
                        session.id.clone()
                    } else {
                        session.title.clone()
                    },
                    project,
                    reason: record.reason.clone(),
                    code: record.code,
                    modified,
                    abnormal: true,
                },
            ))
        })
        .collect();
    items.sort_by(|left, right| right.0.cmp(&left.0));
    items.truncate(limit);
    items.into_iter().map(|(_, item)| item).collect()
}

/// 启动提示默认勾选：有异常项全选异常；否则选第一条（对齐 Tauri）。
pub fn default_selection(items: &[AbnormalItem]) -> HashSet<String> {
    let abnormal: HashSet<String> = items
        .iter()
        .filter(|item| item.abnormal)
        .map(|item| item.id.clone())
        .collect();
    if !abnormal.is_empty() {
        return abnormal;
    }
    items.first().map(|item| item.id.clone()).into_iter().collect()
}

pub fn open_external(url: &str) {
    if let Err(error) = omp_core::external_open::open_url(url) {
        log::warn!("打开外部链接失败 url={url}: {error}");
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UpdateState {
    Idle,
    Checking,
    Latest(Option<AppRelease>),
    Error(String),
}

/// 遥测首次同意弹窗的完整披露文本（对齐 Tauri 版 `TelemetryConsentDialog`）。
pub const TELEMETRY_DISCLOSURE: &[(&str, &str)] = &[
    (
        "采集范围",
        "仅采集应用版本、构建号、安装渠道、操作系统、架构、随机安装 ID，以及启动、心跳、更新结果、会话退出分类、RPC 传输状态和遥测健康指标；诊断字段使用封闭枚举、分桶与匿名聚类指纹，不上报页面路径或任何原始错误文本。",
    ),
    (
        "安装 ID",
        "随机生成的安装 ID 用于去重和区分安装，不上传用户名、硬件序列号或账号信息。",
    ),
    (
        "错误信息",
        "前端错误只上报类别、发生阶段与可选的 HTTP 状态，不包含错误正文、堆栈、项目、文件路径或 URL。",
    ),
    (
        "安全保护",
        "数据通过 TLS 加密传输；接收端实施访问控制与限流，降低未授权访问和服务过载风险，但不能保证绝对安全。",
    ),
    (
        "保留期限",
        "接收端按遥测服务的数据保留策略到期删除，原始事件明细保留 30 天，每小时聚合与每日版本健康数据保留 180 天，不长期保留。",
    ),
    (
        "用户控制",
        "你可以关闭遥测；关闭后会清空本机待发送队列，之后不再采集或发送。之后可在「设置 → 基础 → 匿名使用统计」开启或关闭遥测功能。",
    ),
    (
        "当前构建",
        "仅当本构建配置了接收端且你同意后才会发送；未配置接收端时只在本机记录同意状态，不发送数据。",
    ),
];

/// 手动命令复制后的反馈状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallCopyState {
    Idle,
    Copied,
    Failed,
}

impl InstallCopyState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "复制",
            Self::Copied => "已复制",
            Self::Failed => "复制失败，请重试",
        }
    }
}

/// 对比剪贴板读回值与命令文本，决定复制反馈。
pub fn resolve_copy_state(expected: &str, actual: Option<&str>) -> InstallCopyState {
    if actual == Some(expected) {
        InstallCopyState::Copied
    } else {
        InstallCopyState::Failed
    }
}

fn first_nonempty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(160).collect())
}

/// 安装失败的人话原因：优先错误字段，退回输出首行，网络失败补代理指引。
pub fn install_failure_message(result: &omp_core::omp_env::OmpInstallResult) -> String {
    let base = if !result.error.trim().is_empty() {
        result.error.trim().to_string()
    } else if let Some(line) = first_nonempty_line(&result.output) {
        line
    } else {
        "安装失败，请查看输出后重试".to_string()
    };
    if result.error_kind.as_deref() == Some("network") {
        format!("{base}（网络请求失败，请检查网络或代理设置后重试）")
    } else {
        base
    }
}

/// omp 更新结果文案：`Err` 为失败提示，`Ok` 为完成提示（含版本未变化等提醒）。
pub fn omp_update_result_text(
    result: &omp_core::omp_env::OmpUpdateResult,
) -> Result<String, String> {
    if !result.ok {
        let reason = if !result.error.trim().is_empty() {
            result.error.trim().to_string()
        } else if let Some(line) = first_nonempty_line(&result.output) {
            line
        } else {
            format!("更新命令失败（退出码 {:?}）", result.exit_code)
        };
        return Err(format!("OMP 更新失败：{reason}"));
    }
    let before = result.version_before.trim();
    let after = result.version_after.trim();
    if after.is_empty() {
        return Ok("omp 更新完成，但未能读取新版本号，请重启应用后确认。".to_string());
    }
    if !before.is_empty() && before != after {
        Ok(format!("omp 已更新：{before} → {after}"))
    } else {
        Ok("omp 更新完成，版本未变化（当前渠道可能滞后）。".to_string())
    }
}

/// 是否应在启动时自动安装 omp 更新（对齐 Tauri `shouldAutoInstallOmp`）。
pub fn should_auto_install_omp(
    enabled: bool,
    installed: bool,
    busy: bool,
    support: omp_core::omp_env::OmpVersionSupport,
) -> bool {
    enabled
        && installed
        && !busy
        && support == omp_core::omp_env::OmpVersionSupport::UpdateAvailable
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadProgressState {
    pub downloaded: u64,
    pub total: Option<u64>,
}

pub fn format_download_progress(progress: &DownloadProgressState) -> String {
    let mb = |bytes: u64| bytes as f64 / 1048576.0;
    match progress.total.filter(|total| *total > 0) {
        Some(total) => format!(
            "已下载 {:.1} / {:.1} MB（{:.0}%）",
            mb(progress.downloaded),
            mb(total),
            progress.downloaded as f64 * 100.0 / total as f64
        ),
        None => format!("已下载 {:.1} MB", mb(progress.downloaded)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RetryTarget {
    Download,
    Install(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AppUpdatePhase {
    Idle,
    Downloading(DownloadProgressState),
    Ready(PathBuf),
    Installing,
    Failed { message: String, retry: RetryTarget },
}

impl AppUpdatePhase {
    fn busy(&self) -> bool {
        matches!(self, Self::Downloading(_) | Self::Installing)
    }
}

enum DownloadMessage {
    Progress(DownloadProgressState),
    Finished(Result<omp_core::app_update::DownloadOutcome, String>),
    Disconnected,
}

/// 应用一条下载消息；返回阶段是否已终结（成功或失败）。
fn apply_download_message(phase: &mut AppUpdatePhase, message: DownloadMessage) -> bool {
    match message {
        DownloadMessage::Progress(progress) => {
            if matches!(phase, AppUpdatePhase::Downloading(_)) {
                *phase = AppUpdatePhase::Downloading(progress);
            }
            false
        }
        DownloadMessage::Finished(Ok(outcome)) => {
            *phase = AppUpdatePhase::Ready(outcome.path);
            true
        }
        DownloadMessage::Finished(Err(error)) => {
            *phase = AppUpdatePhase::Failed {
                message: format!("下载更新失败：{error}"),
                retry: RetryTarget::Download,
            };
            true
        }
        DownloadMessage::Disconnected => {
            if matches!(phase, AppUpdatePhase::Downloading(_)) {
                *phase = AppUpdatePhase::Failed {
                    message: "下载任务已中断，请重试".to_string(),
                    retry: RetryTarget::Download,
                };
                true
            } else {
                false
            }
        }
    }
}

/// 开始一次下载时从 Idle / Failed 进入 Downloading；忙碌态保持不变。
fn begin_download(phase: &mut AppUpdatePhase) {
    if !phase.busy() {
        *phase = AppUpdatePhase::Downloading(DownloadProgressState::default());
    }
}

/// 下载进度百分比（总大小未知时返回 None）。
fn download_percent(progress: &DownloadProgressState) -> Option<f32> {
    progress.total.filter(|total| *total > 0).map(|total| {
        (progress.downloaded as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32
    })
}

/// 下载中标签文案：总大小已知时带百分比，未知时只显示进行中。
fn download_status_tag(progress: &DownloadProgressState) -> String {
    match download_percent(progress) {
        Some(percent) => format!("正在下载… {percent:.0}%"),
        None => "正在下载…".to_string(),
    }
}

/// 关于对话框展示的 omp 版本号：去掉探测串里的 `omp/` 前缀与退出码后缀。
pub fn about_omp_version(status: &StatusSnapshot) -> String {
    if status.install_state != InstallState::Ready {
        return "—".to_string();
    }
    match omp_core::omp_env::version_tuple(&status.omp_version) {
        Some((major, minor, patch)) => format!("{major}.{minor}.{patch}"),
        None => status.omp_version.trim().to_string(),
    }
}

/// 关于对话框展示的构建时间：去掉「（可执行文件修改时间）」说明后缀。
pub fn about_build_time_text() -> String {
    let text = omp_core::app_update::build_time_text();
    text.split('（').next().unwrap_or(&text).trim().to_string()
}

/// 更新历史的一个版本条目（解析自发布说明 markdown）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangelogEntry {
    pub version: String,
    pub date: String,
    pub sections: Vec<ChangelogSection>,
}

/// 更新历史的一个分组小节（如 Added / Fixed）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangelogSection {
    pub title: String,
    pub items: Vec<String>,
}

/// 解析 `## x.y.z - 日期` 版本标题；`###` 分组标题与非法行返回 None。
fn parse_changelog_heading(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("##")?;
    if !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let (version, date) = rest.trim().split_once(" - ")?;
    let version = version.trim();
    let date = date.trim();
    if version.is_empty() || date.is_empty() {
        return None;
    }
    if !version.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
    {
        return None;
    }
    Some((version.to_string(), date.to_string()))
}

/// 解析发布说明（Keep a Changelog 约定）：`## x.y.z - 日期` 为版本标题、
/// `### 分组` 为小节、`- 条目` 为变更项；只取前 `limit` 个版本。
pub fn parse_changelog(raw: &str, limit: usize) -> Vec<ChangelogEntry> {
    let mut entries: Vec<ChangelogEntry> = Vec::new();
    let mut current: Option<usize> = None;
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if let Some((version, date)) = parse_changelog_heading(line) {
            if entries.len() >= limit {
                break;
            }
            entries.push(ChangelogEntry {
                version,
                date,
                sections: Vec::new(),
            });
            current = Some(entries.len() - 1);
            continue;
        }
        let Some(index) = current else {
            continue;
        };
        if let Some(title) = line.strip_prefix("### ").map(str::trim) {
            if !title.is_empty() {
                entries[index].sections.push(ChangelogSection {
                    title: title.to_string(),
                    items: Vec::new(),
                });
            }
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").map(str::trim) {
            if !item.is_empty() {
                if let Some(section) = entries[index].sections.last_mut() {
                    section.items.push(item.to_string());
                }
            }
        }
    }
    entries
}

/// 关于区块的版本行：固定宽度标签列 + 值/状态标签/操作控件。
pub(crate) fn about_version_row(
    label: &str,
    pal: &my_gpui_kit::Palette,
    content: impl IntoElement,
) -> impl IntoElement {
    about_version_row_width(label, pal, content, 76.0)
}

/// 同上，可指定标签列宽（设置页与同页字段对齐用 120px，对话框用 76px）。
pub(crate) fn about_version_row_width(
    label: &str,
    pal: &my_gpui_kit::Palette,
    content: impl IntoElement,
    label_width: f32,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(my_gpui_kit::px(16.0))
        .child(
            div()
                .w(my_gpui_kit::px(label_width))
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_sm()
                .text_color(pal.text_secondary)
                .child(label.to_string()),
        )
        // 值列占满剩余宽度：长提示文字（如 omp 自动更新说明）才能在行内换行。
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .child(content),
        )
}

/// 关于区块里跟在版本行下方的提示文字（与值列左缘对齐）。
pub(crate) fn about_hint(
    pal: &my_gpui_kit::Palette,
    text: impl Into<String>,
    danger: bool,
) -> impl IntoElement {
    about_hint_width(pal, text, danger, 76.0)
}

/// 同上，可指定与标签列对应的缩进宽度。
pub(crate) fn about_hint_width(
    pal: &my_gpui_kit::Palette,
    text: impl Into<String>,
    danger: bool,
    label_width: f32,
) -> impl IntoElement {
    div()
        .ml(my_gpui_kit::px(label_width + 16.0))
        .text_xs()
        .text_color(if danger {
            pal.danger_text
        } else {
            pal.text_tertiary
        })
        .child(text.into())
}

pub struct HomeDialogs {
    workbench: Entity<Workbench>,
    dirs: AppDirs,
    status: StatusSnapshot,

    about_open: bool,
    update_state: UpdateState,

    guide_open: bool,
    installing: bool,
    install_error: Option<String>,
    install_output: Option<String>,
    install_success_version: Option<String>,
    install_copy: InstallCopyState,
    install_succeeded: bool,
    install_notice_dismissed: bool,

    omp_updating: bool,
    omp_update_error: Option<String>,
    omp_update_notice: Option<String>,
    omp_auto_update: bool,
    omp_auto_update_error: Option<String>,

    telemetry_open: bool,
    telemetry_error: Option<String>,

    app_update: Option<AppRelease>,
    app_update_phase: AppUpdatePhase,
    app_update_error: Option<String>,
    app_update_dismissed: bool,
    ignored_app_version: Option<String>,

    abnormal_open: bool,
    /// 遥测同意弹窗未关闭时暂挂的启动选择器。
    picker_pending: bool,
    abnormal: Vec<AbnormalItem>,
    abnormal_selected: HashSet<String>,

    perf_open: bool,
    perf: Option<omp_core::perf::PerfSnapshot>,
    memory_threshold_gb: i64,

    remote_open: bool,
    remote_hosts: Vec<RemoteHost>,
    remote_host_id: String,
    remote_error: Option<String>,
    remote_path_input: Entity<InputState>,
    remote_name_input: Entity<InputState>,

    dir_picker_open: bool,
    dir_picker_host: Option<RemoteHost>,
    dir_picker_path: String,
    dir_picker_input: Entity<InputState>,
    dir_picker_entries: Vec<RemoteDirEntry>,
    dir_picker_error: Option<String>,
    dir_picker_show_hidden: bool,
    dir_picker_request: u64,
}

impl HomeDialogs {
    /// 后台版本探测刷新后回填状态快照（只更新展示字段并重绘）。
    pub fn set_status(&mut self, status: StatusSnapshot, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    pub fn new(
        workbench: Entity<Workbench>,
        status: StatusSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dirs = workbench.read(cx).dirs.clone();
        let telemetry = omp_core::telemetry::consent_status(&dirs);
        let archived: HashSet<String> = omp_core::sidebar_state::ProjectsState::load(&dirs)
            .map(|state| {
                state
                    .archived_sessions
                    .into_iter()
                    .map(|session| session.id)
                    .collect()
            })
            .unwrap_or_default();
        let settings = crate::settings::store::load(&dirs).unwrap_or_default();
        let startup_picker = settings.startup_picker;
        let memory_threshold_gb = settings.memory_threshold_gb;
        let abnormal = session_pick_items(
            &dirs,
            &workbench.read(cx).sessions,
            &archived,
            20,
            RECENT_SESSION_PICK_LIMIT,
            crate::workbench::now_ms(),
        );
        let abnormal_selected = default_selection(&abnormal);
        let show_picker = startup_picker && !abnormal.is_empty();
        let telemetry_open = telemetry.consent_required;
        let remote_hosts = omp_core::remote_host::load()
            .map(|file| file.hosts)
            .unwrap_or_default();
        let remote_host_id = remote_hosts
            .first()
            .map(|host| host.id.clone())
            .unwrap_or_default();
        let remote_path_input = window.use_keyed_state("remote-project-path", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let remote_name_input = window.use_keyed_state("remote-project-name", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let dir_picker_input = window.use_keyed_state("remote-dir-picker-path", cx, |window, cx| {
            InputState::new(window, cx)
        });
        let (omp_auto_update, omp_auto_update_error) =
            match omp_core::omp_env::omp_auto_update_enabled(&dirs) {
                Ok(enabled) => (enabled, None),
                Err(error) => (false, Some(format!("读取 omp 自动更新设置失败：{error}"))),
            };
        let ignored_app_version = omp_core::app_update::ignored_version(&dirs);
        Self {
            workbench,
            dirs,
            guide_open: status.install_state != InstallState::Ready,
            status,
            about_open: false,
            update_state: UpdateState::Idle,
            installing: false,
            install_error: None,
            install_output: None,
            install_success_version: None,
            install_copy: InstallCopyState::Idle,
            install_succeeded: false,
            install_notice_dismissed: false,
            omp_updating: false,
            omp_update_error: None,
            omp_update_notice: None,
            omp_auto_update,
            omp_auto_update_error,
            telemetry_open,
            telemetry_error: None,
            app_update: None,
            app_update_phase: AppUpdatePhase::Idle,
            app_update_error: None,
            app_update_dismissed: false,
            ignored_app_version,
            // 遥测同意弹窗优先：它关掉之后才弹启动选择器。
            abnormal_open: show_picker && !telemetry_open,
            picker_pending: show_picker && telemetry_open,
            abnormal,
            abnormal_selected,
            perf_open: false,
            perf: None,
            memory_threshold_gb,
            remote_open: false,
            remote_hosts,
            remote_host_id,
            remote_error: None,
            remote_path_input,
            remote_name_input,
            dir_picker_open: false,
            dir_picker_host: None,
            dir_picker_path: String::new(),
            dir_picker_input,
            dir_picker_entries: Vec::new(),
            dir_picker_error: None,
            dir_picker_show_hidden: false,
            dir_picker_request: 0,
        }
    }

    /// 后台检查应用更新：关于对话框与左下角更新提示共用同一结果。
    pub fn check_app_update(&mut self, force: bool, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        self.update_state = UpdateState::Checking;
        cx.notify();
        let dirs = self.dirs.clone();
        let current = self.status.app_version;
        cx.spawn(async move |this, cx| {
            let result =
                crate::workbench::blocking_task(cx, move || {
                    omp_core::app_update::latest_release(&dirs, current, force)
                })
                .await
                .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            match &result {
                Ok(_) => omp_core::telemetry::record_update(
                    "check", "ok", "unknown", false, None,
                ),
                Err(error) => {
                    let reason = omp_core::telemetry::classify_update_reason(error);
                    omp_core::telemetry::record_update(
                        "check",
                        "failed",
                        reason,
                        matches!(reason, "network" | "http" | "tls" | "io"),
                        omp_core::telemetry::extract_http_status(error),
                    );
                }
            }
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(release)) => {
                        this.update_state = UpdateState::Latest(Some(release.clone()));
                        this.app_update = Some(release);
                    }
                    Ok(None) => {
                        this.update_state = UpdateState::Latest(None);
                        this.app_update = None;
                    }
                    Err(error) => this.update_state = UpdateState::Error(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = true;
        cx.notify();
        if matches!(self.update_state, UpdateState::Idle) {
            self.check_app_update(false, cx);
        }
    }

    /// 启动时按 `update.auto` 配置自动更新过旧的 omp（每会话只触发一次调用方保证）。
    pub fn maybe_auto_update_omp(&mut self, cx: &mut Context<Self>) {
        if should_auto_install_omp(
            self.omp_auto_update,
            self.status.install_state == InstallState::Ready,
            self.omp_updating,
            self.status.omp_support,
        ) {
            self.update_omp(cx);
        }
    }

    fn update_omp(&mut self, cx: &mut Context<Self>) {
        if self.omp_updating {
            return;
        }
        self.omp_updating = true;
        self.omp_update_error = None;
        self.omp_update_notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| format!("创建异步运行时失败：{error}"))?;
                runtime.block_on(async move {
                    let status = omp_core::omp_env::check_omp_install().await;
                    let registry = Some(status.npm_registry.clone()).filter(|value| !value.trim().is_empty());
                    let latest = omp_core::omp_env::latest_omp_version(
                        status.channel.clone(),
                        registry,
                        status.platform.clone(),
                        status.arch.clone(),
                    )
                    .await
                    .map_err(|error| format!("获取 omp 最新版本失败：{error}"))?;
                    omp_core::omp_env::update_omp(status.channel.clone(), Some(latest.version)).await
                })
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = this.update(cx, |this, cx| {
                this.omp_updating = false;
                match result {
                    Ok(result) => match omp_update_result_text(&result) {
                        Ok(notice) => {
                            // 更新成功后立即刷新关于对话框里的 omp 版本行。
                            let after = result.version_after.trim();
                            if !after.is_empty() {
                                this.status.omp_version = format!("omp/{after}");
                                this.status.omp_support =
                                    omp_core::omp_env::classify_version(after);
                            }
                            this.omp_update_notice = Some(notice);
                        }
                        Err(error) => this.omp_update_error = Some(error),
                    },
                    Err(error) => {
                        this.omp_update_error = Some(format!("OMP 更新失败：{error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_omp_auto_update(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let previous = self.omp_auto_update;
        self.omp_auto_update = enabled;
        self.omp_auto_update_error = None;
        match omp_core::omp_env::set_omp_auto_update(&self.dirs, enabled) {
            Ok(value) => self.omp_auto_update = value,
            Err(error) => {
                self.omp_auto_update = previous;
                self.omp_auto_update_error =
                    Some(format!("保存 omp 自动更新设置失败：{error}"));
            }
        }
        cx.notify();
    }

    fn acknowledge_telemetry(&mut self, enabled: bool, cx: &mut Context<Self>) {
        match omp_core::telemetry::acknowledge_consent(&self.dirs, enabled) {
            Ok(_) => {
                self.telemetry_open = false;
                self.telemetry_error = None;
                if self.picker_pending {
                    self.picker_pending = false;
                    self.abnormal_open = !self.abnormal.is_empty();
                }
            }
            Err(error) => {
                self.telemetry_error = Some(format!("保存失败，请重试：{error}"));
            }
        }
        cx.notify();
    }

    fn manual_install_command(&self) -> String {
        omp_core::omp_env::manual_install_command("unknown", std::env::consts::OS)
    }

    fn copy_manual_command(&mut self, cx: &mut Context<Self>) {
        let command = self.manual_install_command();
        my_gpui_kit::services::copy_text(cx, command.clone());
        let actual = cx.read_from_clipboard().and_then(|item| item.text());
        self.install_copy = resolve_copy_state(&command, actual.as_deref());
        cx.notify();
    }

    fn ignore_app_update(&mut self, version: String, cx: &mut Context<Self>) {
        match omp_core::app_update::ignore_version(&self.dirs, &version) {
            Ok(()) => {
                self.ignored_app_version = Some(version.trim().trim_start_matches(['v', 'V']).to_string());
                self.app_update_error = None;
            }
            Err(error) => {
                self.app_update_error = Some(format!("保存忽略版本失败：{error}"));
            }
        }
        cx.notify();
    }

    fn start_download(&mut self, cx: &mut Context<Self>) {
        if self.app_update_phase.busy() {
            return;
        }
        let release = self.app_update.clone();
        let Some(release) = release else {
            self.app_update_phase = AppUpdatePhase::Failed {
                message: "没有可下载的更新版本，请重新检查更新".to_string(),
                retry: RetryTarget::Download,
            };
            cx.notify();
            return;
        };
        begin_download(&mut self.app_update_phase);
        self.app_update_error = None;
        cx.notify();
        let dirs = self.dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let progress_sender = sender.clone();
        std::thread::spawn(move || {
            let result = omp_core::app_update::download_update(&dirs, &release, |progress| {
                let _ = progress_sender.send(DownloadMessage::Progress(
                    DownloadProgressState {
                        downloaded: progress.downloaded,
                        total: progress.total,
                    },
                ));
            });
            match &result {
                Ok(_) => omp_core::telemetry::record_update(
                    "download", "downloaded", "unknown", false, None,
                ),
                Err(error) => {
                    let reason = omp_core::telemetry::classify_update_reason(error);
                    omp_core::telemetry::record_update(
                        "download",
                        "failed",
                        reason,
                        matches!(reason, "network" | "http" | "tls" | "io"),
                        omp_core::telemetry::extract_http_status(error),
                    );
                }
            }
            let _ = sender.send(DownloadMessage::Finished(result));
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Some(entity) = this.upgrade() else {
                break;
            };
            let mut done = false;
            let _ = entity.update(cx, |this, cx| {
                loop {
                    let message = match receiver.try_recv() {
                        Ok(message) => message,
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            DownloadMessage::Disconnected
                        }
                    };
                    if apply_download_message(&mut this.app_update_phase, message) {
                        done = true;
                        break;
                    }
                }
                cx.notify();
            });
            if done {
                break;
            }
        })
        .detach();
    }

    fn start_install(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.app_update_phase.busy() {
            return;
        }
        self.app_update_phase = AppUpdatePhase::Installing;
        self.app_update_error = None;
        cx.notify();
        let dirs = self.dirs.clone();
        let retry_path = path.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                let app_exe = std::env::current_exe()
                    .map_err(|error| format!("获取当前应用路径失败：{error}"))?;
                omp_core::app_update::install_update(&dirs, &path, &app_exe).map(|_| ())
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            match &result {
                Ok(()) => omp_core::telemetry::record_update(
                    "install", "ok", "unknown", false, None,
                ),
                Err(error) => {
                    let reason = omp_core::telemetry::classify_update_reason(error);
                    omp_core::telemetry::record_update(
                        "install",
                        "failed",
                        reason,
                        matches!(reason, "network" | "http" | "tls" | "io"),
                        omp_core::telemetry::extract_http_status(error),
                    );
                }
            }
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.app_update_phase = AppUpdatePhase::Installing;
                    cx.notify();
                    cx.quit();
                }
                Err(error) => {
                    this.app_update_phase = AppUpdatePhase::Failed {
                        message: format!("安装更新失败：{error}"),
                        retry: RetryTarget::Install(retry_path),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn retry_app_update(&mut self, cx: &mut Context<Self>) {
        let retry = match &self.app_update_phase {
            AppUpdatePhase::Failed { retry, .. } => retry.clone(),
            _ => return,
        };
        match retry {
            RetryTarget::Download => self.start_download(cx),
            RetryTarget::Install(path) => self.start_install(path, cx),
        }
    }

    pub fn open_perf(&mut self, cx: &mut Context<Self>) {
        let dirs = self.dirs.clone();
        self.memory_threshold_gb = crate::settings::store::load(&self.dirs)
            .map(|settings| settings.memory_threshold_gb)
            .unwrap_or(omp_core::auto_compact::LIVE_SESSION_MEMORY_THRESHOLD_DEFAULT_GB as i64);
        self.perf_open = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let snapshot = crate::workbench::blocking_task(cx, move || {
                omp_core::perf::snapshot(&dirs)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.perf = snapshot;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_remote(&mut self, cx: &mut Context<Self>) {
        self.remote_hosts = omp_core::remote_host::load()
            .map(|file| file.hosts)
            .unwrap_or_default();
        if !self
            .remote_hosts
            .iter()
            .any(|host| host.id == self.remote_host_id)
        {
            self.remote_host_id = self
                .remote_hosts
                .first()
                .map(|host| host.id.clone())
                .unwrap_or_default();
        }
        self.remote_error = None;
        self.remote_open = true;
        cx.notify();
    }

    fn install_omp(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        if self.installing {
            return;
        }
        self.installing = true;
        self.install_error = None;
        self.install_output = None;
        self.install_success_version = None;
        self.install_copy = InstallCopyState::Idle;
        self.install_succeeded = false;
        self.guide_open = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| format!("创建异步运行时失败：{error}"))?;
                runtime.block_on(omp_core::omp_env::install_omp(mode.to_string()))
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = this.update(cx, |this, cx| {
                this.installing = false;
                match result {
                    Ok(result) if result.ok => {
                        this.install_succeeded = true;
                        let version_after = result.version_after.clone();
                        if !version_after.trim().is_empty() {
                            // 安装/修复成功后立即刷新关于对话框里的 omp 版本行。
                            this.status.install_state = InstallState::Ready;
                            this.status.runtime_error = None;
                            this.status.omp_version =
                                format!("omp/{}", version_after.trim());
                            this.status.omp_support =
                                omp_core::omp_env::classify_version(&version_after);
                        }
                        this.install_success_version = Some(version_after)
                            .filter(|version| !version.trim().is_empty());
                    }
                    Ok(result) => {
                        this.install_error = Some(install_failure_message(&result));
                        let tail = omp_core::omp_env::output_tail(&result.output, 10);
                        this.install_output = (!tail.trim().is_empty()).then_some(tail);
                    }
                    Err(error) => this.install_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self
            .remote_hosts
            .iter()
            .find(|host| host.id == self.remote_host_id)
            .cloned()
        else {
            self.remote_error = Some("请先在设置中配置远程主机".into());
            cx.notify();
            return;
        };
        let initial = self.remote_path_input.read(cx).value().to_string();
        let initial = if initial.trim().is_empty() {
            host.workspace.clone().unwrap_or_else(|| "~".into())
        } else {
            initial.trim().to_string()
        };
        self.dir_picker_input
            .update(cx, |input, cx| input.set_value(initial.clone(), window, cx));
        self.dir_picker_host = Some(host);
        self.dir_picker_path = initial;
        self.dir_picker_entries.clear();
        self.dir_picker_error = None;
        self.dir_picker_open = true;
        self.load_dir_picker(cx);
    }

    fn load_dir_picker(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.dir_picker_host.clone() else {
            return;
        };
        let path = self.dir_picker_input.read(cx).value().to_string();
        self.dir_picker_path = path.clone();
        self.dir_picker_error = None;
        let show_hidden = self.dir_picker_show_hidden;
        self.dir_picker_request = self.dir_picker_request.wrapping_add(1);
        let request = self.dir_picker_request;
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                let mut entries = omp_core::remote_host::list_remote_dirs_sync(&host, &path)?;
                if !show_hidden {
                    entries.retain(|entry| !entry.name.starts_with('.'));
                }
                Ok::<_, String>(entries)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.dir_picker_request != request {
                    return;
                }
                match result {
                    Ok(entries) => {
                        this.dir_picker_entries = entries;
                        this.dir_picker_error = None;
                    }
                    Err(error) => {
                        this.dir_picker_entries.clear();
                        this.dir_picker_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_remote_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self
            .remote_hosts
            .iter()
            .find(|host| host.id == self.remote_host_id)
            .cloned();
        let Some(host) = host else {
            self.remote_error = Some("请选择远程主机".into());
            cx.notify();
            return;
        };
        let raw_path = self.remote_path_input.read(cx).value().to_string();
        let raw_name = self.remote_name_input.read(cx).value().to_string();
        let host_id = host.id.clone();
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                let workspace = omp_core::remote_host::resolve_remote_path_sync(&host, &raw_path)?;
                let name = raw_name.trim();
                let name = if name.is_empty() {
                    workspace
                        .rsplit('/')
                        .find(|part| !part.is_empty())
                        .unwrap_or(&workspace)
                        .to_string()
                } else {
                    name.to_string()
                };
                let (key, existed) = omp_core::sidebar_state::add_remote_project(
                    &dirs, &host_id, &workspace, "omp", &name,
                )?;
                Ok::<_, String>((key, existed))
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((key, _)) => {
                        this.remote_open = false;
                        this.remote_error = None;
                        this.workbench.update(cx, |wb, cx| {
                            wb.select_project(key, cx);
                            cx.emit(crate::workbench::UiEvent::ReloadSidebarProjects);
                        });
                    }
                    Err(error) => this.remote_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        let _ = window;
    }

    fn close_abnormal(&mut self, cx: &mut Context<Self>) {
        // 取消不标已读（对齐 Tauri）：异常项下次启动仍会置顶。
        self.abnormal_open = false;
        cx.notify();
    }

    fn confirm_abnormal(&mut self, cx: &mut Context<Self>) {
        let picks: Vec<(String, bool)> = self
            .abnormal
            .iter()
            .filter(|item| self.abnormal_selected.contains(&item.id))
            .map(|item| (item.id.clone(), item.abnormal))
            .collect();
        self.close_abnormal(cx);
        if !picks.is_empty() {
            self.workbench.update(cx, |wb, cx| {
                wb.open_picked_sessions(&picks, cx);
            });
        }
    }
}

impl Render for HomeDialogs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();

        // 关于对话框（对齐 Tauri 版 AboutDialog：版本行 + 更新状态 + 更新历史）
        let about_weak = weak.clone();
        let about_close = weak.clone();
        let about_release = weak.clone();
        let pal = my_gpui_kit::config(cx).theme.palette.clone();
        let release = self.app_update.clone();
        let omp_version = about_omp_version(&self.status);

        let mut about_body = div().flex().flex_col().gap_2();

        // 建议版本提示放在最上面：先看到结论再看到版本表。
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
            about_body = about_body
                .child(MyAlert::new("about-omp-support", warning).tone(MyTone::Warning));
        }

        // 应用版本行：版本号 + 更新状态标签 + 状态机操作按钮。
        let mut app_row = div().flex().items_center().gap_2().child(
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(format!("v{}", self.status.app_version)),
        );
        match &self.update_state {
            UpdateState::Idle | UpdateState::Checking => {
                app_row = app_row.child(MyTag::new("正在检查…").tone(MyTone::Info));
            }
            UpdateState::Latest(Some(release)) => {
                app_row = app_row.child(
                    MyTag::new(format!("OMP Desktop 有新版本 {}", release.tag))
                        .tone(MyTone::Warning),
                );
            }
            UpdateState::Latest(None) => {
                app_row = app_row.child(MyTag::new("已是最新版本").tone(MyTone::Success));
            }
            UpdateState::Error(_) => {
                app_row = app_row.child(MyTag::new("更新检查失败").tone(MyTone::Info));
            }
        }
        if let Some(release) = &release {
            match &self.app_update_phase {
                AppUpdatePhase::Idle => {
                    if release.asset_url.is_some() {
                        let download_weak = about_weak.clone();
                        app_row = app_row.child(
                            MyButton::new("about-update-download")
                                .label("更新")
                                .primary()
                                .small()
                                .on_click(move |_, cx| {
                                    if let Some(entity) = download_weak.upgrade() {
                                        entity.update(cx, |this, cx| this.start_download(cx));
                                    }
                                }),
                        );
                    }
                }
                AppUpdatePhase::Downloading(progress) => {
                    app_row = app_row
                        .child(MyTag::new(download_status_tag(progress)).tone(MyTone::Info));
                }
                AppUpdatePhase::Ready(path) => {
                    let install_weak = about_weak.clone();
                    let path = path.clone();
                    app_row = app_row.child(
                        MyButton::new("about-update-install")
                            .label("安装并重启")
                            .primary()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(entity) = install_weak.upgrade() {
                                    let path = path.clone();
                                    entity.update(cx, |this, cx| this.start_install(path, cx));
                                }
                            }),
                    );
                }
                AppUpdatePhase::Installing => {
                    app_row = app_row.child(MyTag::new("正在安装…").tone(MyTone::Info));
                }
                AppUpdatePhase::Failed { .. } => {
                    let retry_weak = about_weak.clone();
                    app_row = app_row.child(
                        MyButton::new("about-update-retry")
                            .label("重试")
                            .secondary()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(entity) = retry_weak.upgrade() {
                                    entity.update(cx, |this, cx| this.retry_app_update(cx));
                                }
                            }),
                    );
                }
            }
        }
        about_body = about_body.child(about_version_row("应用版本", &pal, app_row));

        // 下载进度条（与左下角更新提示同源：同一状态机的 phase/progress）。
        if let AppUpdatePhase::Downloading(progress) = &self.app_update_phase {
            if let Some(percent) = download_percent(progress) {
                about_body = about_body.child(
                    MyProgress::new("about-update-progress", percent)
                        .thickness(my_gpui_kit::px(3.0)),
                );
            }
        }
        // 应用更新相关提示（与状态机一一对应）。
        if let UpdateState::Error(error) = &self.update_state {
            about_body = about_body.child(about_hint(&pal, format!("检查更新失败：{error}"), true));
        }
        if let Some(release) = &release {
            match &self.app_update_phase {
                AppUpdatePhase::Idle if release.asset_url.is_none() => {
                    about_body = about_body.child(about_hint(
                        &pal,
                        "当前发布未提供本平台安装包，请前往下载页手动下载。",
                        false,
                    ));
                }
                AppUpdatePhase::Ready(_) => {
                    about_body = about_body.child(about_hint(
                        &pal,
                        "下载完成，点击安装并重启应用",
                        false,
                    ));
                }
                AppUpdatePhase::Failed { message, .. } => {
                    about_body = about_body.child(about_hint(&pal, message.clone(), true));
                }
                _ => {}
            }
        }

        // 构建时间行。
        about_body = about_body.child(about_version_row(
            "构建时间",
            &pal,
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(about_build_time_text()),
        ));

        // omp CLI 行：版本号 + 状态标签 + 操作按钮（更新 / 一键安装 / 一键修复）。
        let mut omp_row = div().flex().items_center().gap_2().child(
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_sm()
                .text_color(pal.text_primary)
                .child(omp_version.clone()),
        );
        match self.status.install_state {
            InstallState::Missing => {
                omp_row = omp_row.child(MyTag::new("未安装").tone(MyTone::Danger));
                let guide_weak = about_weak.clone();
                omp_row = omp_row.child(
                    MyButton::new("about-omp-install")
                        .label("一键安装")
                        .primary()
                        .small()
                        .on_click(move |_, cx| {
                            if let Some(entity) = guide_weak.upgrade() {
                                entity.update(cx, |this, cx| {
                                    this.guide_open = true;
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            InstallState::ProbeFailed => {
                omp_row = omp_row.child(MyTag::new("无法启动").tone(MyTone::Danger));
                let guide_weak = about_weak.clone();
                omp_row = omp_row.child(
                    MyButton::new("about-omp-repair")
                        .label("一键修复")
                        .primary()
                        .small()
                        .on_click(move |_, cx| {
                            if let Some(entity) = guide_weak.upgrade() {
                                entity.update(cx, |this, cx| {
                                    this.guide_open = true;
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            InstallState::Ready => match self.status.omp_support {
                omp_core::omp_env::OmpVersionSupport::Current => {
                    omp_row = omp_row.child(MyTag::new("已是最新").tone(MyTone::Success));
                }
                omp_core::omp_env::OmpVersionSupport::UpdateAvailable
                | omp_core::omp_env::OmpVersionSupport::TooOld => {
                    let (tag, tone) = if self.status.omp_support
                        == omp_core::omp_env::OmpVersionSupport::TooOld
                    {
                        (
                            format!(
                                "版本过旧 · 最低要求 {}",
                                self.status
                                    .omp_minimum_version
                                    .clone()
                                    .unwrap_or_else(|| "未知".into())
                            ),
                            MyTone::Danger,
                        )
                    } else {
                        (
                            format!(
                                "有更新 · {}",
                                self.status
                                    .omp_recommended_version
                                    .clone()
                                    .unwrap_or_else(|| "未知".into())
                            ),
                            MyTone::Warning,
                        )
                    };
                    omp_row = omp_row.child(MyTag::new(tag).tone(tone));
                    if self.omp_updating {
                        omp_row = omp_row.child(
                            MyButton::new("about-omp-update")
                                .label("更新中…")
                                .secondary()
                                .small()
                                .loading(true)
                                .disabled(true),
                        );
                    } else {
                        let omp_update_weak = about_weak.clone();
                        omp_row = omp_row.child(
                            MyButton::new("about-omp-update")
                                .label("更新")
                                .primary()
                                .small()
                                .on_click(move |_, cx| {
                                    if let Some(entity) = omp_update_weak.upgrade() {
                                        entity.update(cx, |this, cx| this.update_omp(cx));
                                    }
                                }),
                        );
                    }
                }
                omp_core::omp_env::OmpVersionSupport::Unknown => {}
            },
        }
        about_body = about_body.child(about_version_row("omp CLI", &pal, omp_row));
        if self.status.install_state == InstallState::ProbeFailed {
            let raw = self.status.runtime_error.clone().unwrap_or_default();
            about_body = about_body.child(about_hint(
                &pal,
                format!(
                    "启动失败原因：{}",
                    omp_core::omp_env::diagnose_runtime_error(&raw)
                ),
                true,
            ));
        }
        if let Some(notice) = &self.omp_update_notice {
            about_body = about_body.child(
                div()
                    .ml(my_gpui_kit::px(92.0))
                    .text_xs()
                    .text_color(pal.success_text)
                    .child(notice.clone()),
            );
        }
        if let Some(error) = &self.omp_update_error {
            about_body = about_body.child(about_hint(&pal, error.clone(), true));
        }

        // omp 自动更新开关（omp 18.16+ 的 update.auto，落在 omp config.yml）。
        if self.status.install_state == InstallState::Ready {
            let auto_update_weak = about_weak.clone();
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
                    MyToggle::new("about-omp-auto-update")
                        .label("omp 自动更新")
                        .bare(true)
                        .checked(self.omp_auto_update)
                        .size(my_gpui_kit::ControlSize::Small)
                        .disabled(read_failed)
                        .on_change(move |next, _, cx| {
                            if let Some(entity) = auto_update_weak.upgrade() {
                                entity.update(cx, |this, cx| this.set_omp_auto_update(next, cx));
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
            about_body = about_body.child(about_version_row("omp 自动更新", &pal, auto_row));
        }
        if let Some(error) = &self.omp_auto_update_error {
            about_body = about_body.child(about_hint(&pal, error.clone(), true));
        }

        // 更新历史：把发布说明 markdown 解析成版本卡片。
        let entries = release
            .as_ref()
            .map(|release| parse_changelog(&release.changelog, 10))
            .unwrap_or_default();
        let mut history = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .child("更新历史"),
            );
        if entries.is_empty() {
            history = history.child(
                div()
                    .text_xs()
                    .text_color(pal.text_tertiary)
                    .child("暂无更新记录"),
            );
        } else {
            let mut list = div()
                .id("about-changelog")
                .flex()
                .flex_col()
                .gap_3()
                .max_h(my_gpui_kit::px(crate::overlay::overlay_content_height(
                    window, 320.0,
                )))
                .overflow_y_scrollbar()
                .pr_1();
            for entry in entries {
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(my_gpui_kit::px(8.0))
                    .border_1()
                    .border_color(pal.border_subtle)
                    .bg(pal.bg_surface)
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(crate::MONO_FONT_FAMILY)
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(pal.accent)
                                    .child(format!("v{}", entry.version)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_tertiary)
                                    .child(entry.date),
                            ),
                    );
                for section in entry.sections {
                    if !section.title.is_empty() {
                        card = card.child(
                            div()
                                .mt_1()
                                .text_xs()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(section.title),
                        );
                    }
                    for item in section.items {
                        card = card.child(
                            div()
                                .flex()
                                .items_start()
                                .gap_1()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child("•")
                                .child(div().flex_1().min_w_0().child(item)),
                        );
                    }
                }
                list = list.child(card);
            }
            history = history.child(list);
        }
        about_body = about_body.child(history);

        // 底部操作栏：检查更新 / 打开发布页 / 关闭。
        let check_weak = about_close.clone();
        let close_weak = about_close.clone();
        let checking = matches!(self.update_state, UpdateState::Checking);
        let about_footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                MyButton::new("about-check-update")
                    .label("检查更新")
                    .secondary()
                    .outline()
                    .loading(checking)
                    .on_click(move |_, cx| {
                        if let Some(entity) = check_weak.upgrade() {
                            entity.update(cx, |this, cx| this.check_app_update(true, cx));
                        }
                    }),
            )
            .child(
                MyButton::new("about-release-link")
                    .label("打开发布页")
                    .secondary()
                    .on_click(move |_, _| {
                        open_external(omp_core::app_update::RELEASES_URL);
                    }),
            )
            .child(
                MyButton::new("about-close")
                    .label("关闭")
                    .secondary()
                    .on_click(move |_, cx| {
                        if let Some(entity) = close_weak.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.about_open = false;
                                cx.notify();
                            });
                        }
                    }),
            );
        let about = MyDialog::new("about-dialog", "关于 OMP Desktop")
            .open(self.about_open)
            .size(my_gpui_kit::DialogSize::Md)
            .footer(about_footer)
            .on_close(move |_, cx| {
                if let Some(entity) = about_release.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.about_open = false;
                        cx.notify();
                    });
                }
            })
            .child(about_body);

        // omp 安装引导
        let guide_weak = weak.clone();
        let guide_close = weak.clone();
        let guide_install = weak.clone();
        let guide_repair = weak.clone();
        let guide_copy = weak.clone();
        let mode = if self.status.install_state == InstallState::ProbeFailed {
            "repair"
        } else {
            "install"
        };
        let guide_message = match self.status.install_state {
            InstallState::Missing => {
                "本机未找到 omp 命令行工具，OMP Desktop 需要它才能启动会话。可一键安装官方版本，无需预装 Node。".to_string()
            }
            InstallState::ProbeFailed => format!(
                "已找到 omp（{}），但无法启动。",
                self.status.omp_executable.clone().unwrap_or_else(|| "路径未知".into())
            ),
            InstallState::Ready => "omp 已就绪，如需重新安装可继续。".to_string(),
        };
        let guide_diagnosis = if self.status.install_state == InstallState::ProbeFailed {
            let raw = self.status.runtime_error.clone().unwrap_or_default();
            Some(format!(
                "启动失败原因：{}",
                omp_core::omp_env::diagnose_runtime_error(&raw)
            ))
        } else {
            None
        };
        let manual_command = self.manual_install_command();
        let mut guide_body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().child(guide_message))
            .child(
                div()
                    .text_xs()
                    .child(format!("当前状态：{}", self.status.omp_version)),
            );
        if let Some(diagnosis) = guide_diagnosis {
            guide_body = guide_body.child(div().text_xs().child(diagnosis));
        }
        guide_body = guide_body
            .child(div().text_xs().child("或手动执行（PowerShell）："))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .rounded(my_gpui_kit::px(6.0))
                            .bg(my_gpui_kit::config(cx).theme.palette.bg_surface)
                            .text_xs()
                            .child(manual_command),
                    )
                    .child(
                        MyButton::new("omp-install-copy")
                            .label(self.install_copy.label())
                            .on_click(move |_, cx| {
                                if let Some(entity) = guide_copy.upgrade() {
                                    entity.update(cx, |this, cx| this.copy_manual_command(cx));
                                }
                            }),
                    ),
            );
        if self.installing {
            guide_body = guide_body.child(div().text_xs().child(
                "正在安装，无需操作；网络较慢时可能需要几分钟，请勿关闭应用…",
            ));
        }
        if let Some(output) = &self.install_output {
            let mut output_box = div()
                .id("omp-install-output")
                .flex()
                .flex_col()
                .gap_1()
                .max_h(my_gpui_kit::px(crate::overlay::overlay_content_height(
                    window, 140.0,
                )))
                .overflow_y_scrollbar()
                .p_2()
                .rounded(my_gpui_kit::px(6.0))
                .bg(my_gpui_kit::config(cx).theme.palette.bg_surface)
                .child(
                    div()
                        .text_xs()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child("安装输出（末尾）"),
                );
            for line in output.lines() {
                output_box = output_box.child(div().text_xs().child(line.to_string()));
            }
            guide_body = guide_body.child(output_box);
        }
        let guide = MyDialog::new("omp-install-guide", "安装 omp 运行时")
            .open(self.guide_open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text(if mode == "repair" { "一键修复" } else { "一键安装" })
            .confirm_loading(self.installing)
            .confirm_disabled(self.installing)
            .cancel_text("稍后再说")
            .on_confirm(move |_, cx| {
                if let Some(entity) = guide_install.upgrade() {
                    entity.update(cx, |this, cx| this.install_omp(mode, cx));
                }
            })
            .on_cancel(move |_, cx| {
                if let Some(entity) = guide_close.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.guide_open = false;
                        cx.notify();
                    });
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = guide_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.guide_open = false;
                        cx.notify();
                    });
                }
            })
            .child({
                let guide_body = guide_body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            MyButton::new("omp-install-doc")
                                .label("打开 omp.sh")
                                .on_click(move |_, cx| {
                                    open_external(omp_core::omp_env::OMP_DOC_URL);
                                    let _ = cx;
                                }),
                        )
                        .child(
                            MyButton::new("omp-install-repair")
                                .label("改为修复模式")
                                .disabled(self.installing)
                                .on_click(move |_, cx| {
                                    if let Some(entity) = guide_repair.upgrade() {
                                        entity.update(cx, |this, cx| {
                                            this.install_omp("repair", cx)
                                        });
                                    }
                                }),
                        ),
                );
                guide_body
            });

        // 安装进度/结果常驻卡片
        let notice_close = weak.clone();
        let notice_retry = weak.clone();
        let notice_details = weak.clone();
        let notice_visible = !self.install_notice_dismissed
            && (self.installing || self.install_error.is_some() || self.install_succeeded);
        let notice_text = if self.installing {
            "正在安装，无需操作；网络较慢时可能需要几分钟，请勿关闭应用…".to_string()
        } else if let Some(error) = &self.install_error {
            format!("安装失败：{error}")
        } else if self.install_succeeded {
            match &self.install_success_version {
                Some(version) => format!(
                    "安装完成：omp {version}。如会话仍无法启动，重启应用后即可生效。"
                ),
                None => "omp 安装完成，请重启应用后生效。".to_string(),
            }
        } else {
            String::new()
        };
        let notice = div()
            .when(notice_visible, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(my_gpui_kit::px(16.0))
                        .bottom(my_gpui_kit::px(16.0))
                        .w(my_gpui_kit::px(320.0))
                        .p_3()
                        .rounded(my_gpui_kit::px(10.0))
                        .bg(my_gpui_kit::config(cx).theme.palette.bg_elevated)
                        .border_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .id("omp-install-notice")
                        .child(div().text_sm().child(notice_text))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    MyButton::new("omp-install-retry")
                                        .label("重试")
                                        .on_click(move |_, cx| {
                                            if let Some(entity) = notice_retry.upgrade() {
                                                entity.update(cx, |this, cx| {
                                                    let mode = if this.status.install_state
                                                        == InstallState::ProbeFailed
                                                    {
                                                        "repair"
                                                    } else {
                                                        "install"
                                                    };
                                                    this.install_omp(mode, cx);
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new("omp-install-details")
                                        .label("查看详情")
                                        .on_click(move |_, cx| {
                                            if let Some(entity) = notice_details.upgrade() {
                                                entity.update(cx, |this, cx| {
                                                    this.guide_open = true;
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                                .child(MyButton::new("omp-install-dismiss").label("关闭").on_click(
                                    move |_, cx| {
                                        if let Some(entity) = notice_close.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.install_notice_dismissed = true;
                                                cx.notify();
                                            });
                                        }
                                    },
                                )),
                        ),
                )
            })
            .into_any_element();

        // 右下角应用更新提示
        let update_dismiss = weak.clone();
        let update_open = weak.clone();
        let update_release = self.app_update.clone();
        let update_ignored = match (&update_release, &self.ignored_app_version) {
            (Some(release), Some(ignored)) => ignored == &release.version,
            _ => false,
        };
        let app_update_notice = div()
            .when(
                update_release.is_some()
                    && !update_ignored
                    && !self.app_update_dismissed
                    && !self.about_open,
                |this| {
                    let version = update_release
                        .as_ref()
                        .map(|release| release.version.clone())
                        .unwrap_or_default();
                    let version_for_ignore = version.clone();
                    this.child(
                        div()
                            .absolute()
                            .right(my_gpui_kit::px(16.0))
                            .bottom(my_gpui_kit::px(16.0))
                            .p_3()
                            .rounded(my_gpui_kit::px(10.0))
                            .bg(my_gpui_kit::config(cx).theme.palette.bg_elevated)
                            .border_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .id("app-update-notice")
                            .child(div().text_sm().child(format!("发现新版本 v{version}")))
                            .child(
                                MyButton::new("app-update-open")
                                    .label("查看")
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = update_open.upgrade() {
                                            entity.update(cx, |this, cx| this.open_about(cx));
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new("app-update-dismiss")
                                    .label("忽略")
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = update_dismiss.upgrade() {
                                            let version = version_for_ignore.clone();
                                            entity.update(cx, |this, cx| {
                                                this.ignore_app_update(version, cx);
                                            });
                                        }
                                    }),
                            ),
                    )
                },
            )
            .into_any_element();

        // 遥测同意：完整披露 + 不可关闭（只能明确同意或拒绝）
        let telemetry_weak = weak.clone();
        let telemetry_close = weak.clone();
        let telemetry_dismiss = weak.clone();
        let mut telemetry_body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("帮助我们改进 OMP Desktop"),
            );
        for (label, text) in TELEMETRY_DISCLOSURE {
            telemetry_body = telemetry_body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child((*label).to_string()),
                    )
                    .child(div().text_xs().child((*text).to_string())),
            );
        }
        if let Some(error) = &self.telemetry_error {
            telemetry_body = telemetry_body.child(div().text_xs().child(error.clone()));
        }
        let telemetry = MyDialog::new("telemetry-consent", "匿名使用统计说明")
            .open(self.telemetry_open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("同意并继续")
            .cancel_text("不同意并继续")
            .dismissable(false)
            .show_close(false)
            .close_on_click_modal(false)
            .close_on_press_escape(false)
            .on_confirm(move |_, cx| {
                if let Some(entity) = telemetry_weak.upgrade() {
                    entity.update(cx, |this, cx| this.acknowledge_telemetry(true, cx));
                }
            })
            .on_cancel(move |_, cx| {
                if let Some(entity) = telemetry_close.upgrade() {
                    entity.update(cx, |this, cx| this.acknowledge_telemetry(false, cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = telemetry_dismiss.upgrade() {
                    entity.update(cx, |this, cx| this.acknowledge_telemetry(false, cx));
                }
            })
            .child(telemetry_body);

        // 打开哪个会话？启动选择器（对齐 Tauri AbnormalSessionsDialog）
        let abnormal_confirm = weak.clone();
        let abnormal_cancel = weak.clone();
        let select_all_weak = weak.clone();
        let select_none_weak = weak.clone();
        let selected_count = self.abnormal_selected.len();
        let all_selected = !self.abnormal.is_empty() && selected_count >= self.abnormal.len();
        let partial = selected_count > 0 && !all_selected;
        let mut abnormal_rows = div().flex().flex_col().gap_2();
        if self.abnormal.is_empty() {
            abnormal_rows = abnormal_rows.child(div().text_sm().child("没有可打开的会话。"));
        }
        for item in &self.abnormal {
            let id = item.id.clone();
            let selected = self.abnormal_selected.contains(&id);
            let toggle_weak = weak.clone();
            let second_line = if item.abnormal {
                let reason = if item.reason.is_empty() {
                    "运行失败".to_string()
                } else if item.reason == omp_core::session_run_state::INTERRUPTED_REASON {
                    "上次运行被中断".to_string()
                } else {
                    item.reason.clone()
                };
                if item.code > 0 {
                    format!("{reason} · HTTP {}", item.code)
                } else {
                    reason
                }
            } else {
                crate::sidebar_view::relative_time(item.modified as f64)
            };
            let (tag_text, tag_tone) = if item.abnormal {
                ("异常", MyTone::Danger)
            } else {
                ("正常", MyTone::Neutral)
            };
            abnormal_rows = abnormal_rows.child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(
                        MyCheckbox::new(format!("abnormal-{}", item.id))
                            .checked(selected)
                            .on_change(move |next, _, cx| {
                                if let Some(entity) = toggle_weak.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        if next {
                                            this.abnormal_selected.insert(id.clone());
                                        } else {
                                            this.abnormal_selected.remove(&id);
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(MyTag::new(tag_text).tone(tag_tone))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(item.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .child(item.project.clone()),
                                    ),
                            )
                            .child(div().text_xs().child(second_line)),
                    ),
            );
        }
        let abnormal_toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                MyCheckbox::new("abnormal-select-all")
                    .checked(all_selected)
                    .indeterminate(partial)
                    .label("全选")
                    .on_change(move |next, _, cx| {
                        if let Some(entity) = select_all_weak.upgrade() {
                            entity.update(cx, |this, cx| {
                                if next {
                                    this.abnormal_selected = this
                                        .abnormal
                                        .iter()
                                        .map(|item| item.id.clone())
                                        .collect();
                                } else {
                                    this.abnormal_selected.clear();
                                }
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                MyButton::new("abnormal-select-none")
                    .label("全部取消")
                    .secondary()
                    .outline()
                    .on_click(move |_, cx| {
                        if let Some(entity) = select_none_weak.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.abnormal_selected.clear();
                                cx.notify();
                            });
                        }
                    }),
            );
        let abnormal_footer = div()
            .flex()
            .items_center()
            .justify_between()
            .child(div().text_xs().child(format!("已选 {selected_count} 个")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        MyButton::new("abnormal-cancel")
                            .label("取消")
                            .secondary()
                            .outline()
                            .on_click(move |_, cx| {
                                if let Some(entity) = abnormal_cancel.upgrade() {
                                    entity.update(cx, |this, cx| this.close_abnormal(cx));
                                }
                            }),
                    )
                    .child(
                        MyButton::new("abnormal-open")
                            .label("打开")
                            .primary()
                            .disabled(selected_count == 0)
                            .on_click(move |_, cx| {
                                if let Some(entity) = abnormal_confirm.upgrade() {
                                    entity.update(cx, |this, cx| this.confirm_abnormal(cx));
                                }
                            }),
                    ),
            );
        let abnormal = MyDialog::new("abnormal-sessions", "打开哪个会话？")
            .open(self.abnormal_open)
            .size(my_gpui_kit::DialogSize::Md)
            .dismissable(false)
            .footer(abnormal_footer)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div().text_xs().child(
                            "上次未正常结束的会话置顶（默认全选，打开后会各发一条「继续」接着跑）；其余是最近的会话，打开即可、不会发送消息。",
                        ),
                    )
                    .child(abnormal_toolbar)
                    .child(abnormal_rows),
            );

        // 性能面板：与页脚悬停浮层共用 omp desktop 口径的明细面板
        let perf_close = weak.clone();
        let perf_body = {
            let mut body = div()
                .id("app-perf-panel-body")
                .max_h(my_gpui_kit::px(crate::overlay::overlay_content_height(
                    window, 520.0,
                )))
                .overflow_y_scrollbar();
            if self.perf_open {
                let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
                let labels = crate::perf_panel::session_labels(
                    &self.workbench.read(cx).sessions,
                    state.as_ref(),
                    self.workbench.read(cx).session_id_aliases(),
                );
                let palette = my_gpui_kit::palette(cx);
                body = body.child(crate::perf_panel::render_panel(
                    self.perf.as_ref(),
                    &labels,
                    self.memory_threshold_gb,
                    &palette,
                ));
            }
            body
        };
        let perf_dialog = MyDialog::new("app-perf-panel", "进程性能")
            .open(self.perf_open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("刷新")
            .cancel_text("关闭")
            .on_confirm({
                let weak = weak.clone();
                move |_, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |this, cx| this.open_perf(cx));
                    }
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = perf_close.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.perf_open = false;
                        cx.notify();
                    });
                }
            })
            .child(perf_body);

        // 远程项目登记
        let remote_save = weak.clone();
        let remote_cancel = weak.clone();
        let remote_browse = weak.clone();
        let mut host_rows = div().flex().flex_wrap().gap_2();
        if self.remote_hosts.is_empty() {
            host_rows = host_rows.child(
                div()
                    .text_xs()
                    .child("尚未配置远程主机，请先到设置 → 远程开发 添加主机。"),
            );
        }
        for host in &self.remote_hosts {
            let host_id = host.id.clone();
            let selected = host.id == self.remote_host_id;
            let pick_weak = weak.clone();
            host_rows = host_rows.child(
                MyButton::new(format!("remote-host-{}", host.id))
                    .label(format!(
                        "{} ({}){}",
                        host.name,
                        host.host,
                        if selected { " ✓" } else { "" }
                    ))
                    .on_click(move |_, cx| {
                        if let Some(entity) = pick_weak.upgrade() {
                            let host_id = host_id.clone();
                            entity.update(cx, |this, cx| {
                                this.remote_host_id = host_id;
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        let remote = MyDialog::new("remote-project-dialog", "新建远程项目")
            .open(self.remote_open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("保存")
            .cancel_text("取消")
            .on_confirm(move |window, cx| {
                if let Some(entity) = remote_save.upgrade() {
                    entity.update(cx, |this, cx| this.save_remote_project(window, cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = remote_cancel.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.remote_open = false;
                        cx.notify();
                    });
                }
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().child("选择远程主机"))
                    .child(host_rows)
                    .child(MyInput::new(&self.remote_path_input).label("远端路径").placeholder("~/workspace 或 /srv/app"))
                    .child(MyInput::new(&self.remote_name_input).label("显示名称（可选）"))
                    .child(
                        MyButton::new("remote-project-browse")
                            .label("浏览远端目录…")
                            .on_click(move |window, cx| {
                                if let Some(entity) = remote_browse.upgrade() {
                                    entity.update(cx, |this, cx| this.open_dir_picker(window, cx));
                                }
                            }),
                    )
                    .when(self.remote_error.is_some(), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .child(self.remote_error.clone().unwrap_or_default()),
                        )
                    }),
            );

        // 远端目录选择器
        let picker_go = weak.clone();
        let picker_parent = weak.clone();
        let picker_choose = weak.clone();
        let picker_cancel = weak.clone();
        let picker_hidden = weak.clone();
        let mut entry_rows = div().flex().flex_col().gap_1();
        if let Some(error) = &self.dir_picker_error {
            entry_rows = entry_rows.child(div().text_xs().child(error.clone()));
        }
        for entry in &self.dir_picker_entries {
            let path = entry.path.clone();
            let name = entry.name.clone();
            let enter_weak = weak.clone();
            entry_rows = entry_rows.child(
                MyButton::new(format!("remote-dir-{}", entry.path))
                    .label(if entry.is_dir {
                        format!("{name}/")
                    } else {
                        name.clone()
                    })
                    .on_click(move |window, cx| {
                        if let Some(entity) = enter_weak.upgrade() {
                            let path = path.clone();
                            entity.update(cx, |this, cx| {
                                if entry_is_dir(&this.dir_picker_entries, &path) {
                                    this.dir_picker_input.update(cx, |input, cx| {
                                        input.set_value(path.clone(), window, cx);
                                    });
                                    this.load_dir_picker(cx);
                                }
                            });
                        }
                    }),
            );
        }
        let dir_picker = MyDialog::new("remote-dir-picker", "选择远端目录")
            .open(self.dir_picker_open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("选择此目录")
            .cancel_text("取消")
            .on_confirm(move |window, cx| {
                if let Some(entity) = picker_choose.upgrade() {
                    let chosen = entity.read(cx).dir_picker_path.clone();
                    entity.update(cx, |this, cx| {
                        this.remote_path_input
                            .update(cx, |input, cx| input.set_value(chosen, window, cx));
                        this.dir_picker_open = false;
                        cx.notify();
                    });
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = picker_cancel.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.dir_picker_open = false;
                        cx.notify();
                    });
                }
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(MyInput::new(&self.dir_picker_input).label("路径"))
                            .child(
                                MyButton::new("remote-dir-go")
                                    .label("前往")
                                    .on_click(move |window, cx| {
                                        if let Some(entity) = picker_go.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                let path = this
                                                    .dir_picker_input
                                                    .read(cx)
                                                    .value()
                                                    .to_string();
                                                this.dir_picker_input.update(cx, |input, cx| {
                                                    input.set_value(path, window, cx);
                                                });
                                                this.load_dir_picker(cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new("remote-dir-parent")
                                    .label("上一级")
                                    .on_click(move |window, cx| {
                                        if let Some(entity) = picker_parent.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                let current =
                                                    this.dir_picker_input.read(cx).value().to_string();
                                                let parent = omp_core::remote_host::parent_remote_path(&current);
                                                if !parent.is_empty() {
                                                    this.dir_picker_input.update(cx, |input, cx| {
                                                        input.set_value(parent, window, cx);
                                                    });
                                                    this.load_dir_picker(cx);
                                                }
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        MyCheckbox::new("remote-dir-hidden")
                            .label("显示隐藏目录")
                            .checked(self.dir_picker_show_hidden)
                            .on_change(move |next, _, cx| {
                                if let Some(entity) = picker_hidden.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.dir_picker_show_hidden = next;
                                        this.load_dir_picker(cx);
                                    });
                                }
                            }),
                    )
                    .child(div().text_xs().child(format!("当前：{}", self.dir_picker_path)))
                    .child(entry_rows),
            );

        div()
            .child(about)
            .child(guide)
            .child(telemetry)
            .child(abnormal)
            .child(perf_dialog)
            .child(remote)
            .child(dir_picker)
            .child(app_update_notice)
            .child(notice)
    }
}

fn entry_is_dir(entries: &[RemoteDirEntry], path: &str) -> bool {
    entries
        .iter()
        .any(|entry| entry.path == path && entry.is_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::session_run_state::{RunPhase, RunRecord};
    use std::collections::BTreeMap;

    fn dirs(root: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(root.join("home")),
        )
    }

    fn session(id: &str, modified: f64) -> SessionMeta {
        SessionMeta {
            id: id.into(),
            title: format!("会话{id}"),
            cwd: "/work/demo".into(),
            modified,
            ..Default::default()
        }
    }

    #[test]
    fn 会话选择弹窗补普通最近会话条并标注正常标签() {
        let sessions: Vec<SessionMeta> = ["old", "new", "abn"]
            .iter()
            .enumerate()
            .map(|(index, id)| SessionMeta {
                id: (*id).into(),
                title: id.to_string(),
                cwd: "F:/demo/proj".into(),
                modified: (index as f64 + 1.0) * 10.0,
                ..Default::default()
            })
            .collect();
        let exclude: HashSet<String> = ["abn".to_string()].into_iter().collect();
        let archived: HashSet<String> = ["old".to_string()].into_iter().collect();
        let recent = recent_session_items(&sessions, &exclude, &HashSet::new(), RECENT_SESSION_PICK_LIMIT);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].id, "new");
        assert_eq!(recent[1].id, "old");
        assert!(recent.iter().all(|item| !item.abnormal && item.reason.is_empty() && item.code == 0));
        let recent_limited = recent_session_items(&sessions, &exclude, &HashSet::new(), 1);
        assert_eq!(recent_limited.len(), 1);
        assert_eq!(recent_limited[0].project, "proj");
        let recent_archived = recent_session_items(&sessions, &exclude, &archived, RECENT_SESSION_PICK_LIMIT);
        assert_eq!(recent_archived.len(), 1);
        assert_eq!(recent_archived[0].id, "new");
        let normal_selected = vec![recent_item(&sessions[0]), recent_item(&sessions[1])];
        assert_eq!(
            default_selection(&normal_selected),
            HashSet::from(["old".to_string()]),
            "无异常项时默认选第一条"
        );
        let mixed = vec![
            recent_item(&sessions[1]),
            AbnormalItem {
                abnormal: true,
                ..recent_item(&sessions[0])
            },
        ];
        assert_eq!(
            default_selection(&mixed),
            HashSet::from(["old".to_string()]),
            "有异常项时只选异常的全部"
        );
        assert_eq!("正常", if recent[0].abnormal { "异常" } else { "正常" });
    }

    #[test]
    fn abnormal_items_pick_unseen_failed_or_crashed_sessions_newest_first() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(omp_core::app_state::initialize(&dirs));
        let mut store = RunStateStore::default();
        let record = |phase: RunPhase, reason: &str, updated_at: i64, seen_at: Option<i64>| RunRecord {
            phase,
            reason: reason.into(),
            code: 0,
            updated_at,
            seen_at,
            extra: BTreeMap::new(),
        };
        store
            .records
            .insert("a".into(), record(RunPhase::Failed, "超时", 10, None));
        store
            .records
            .insert("b".into(), record(RunPhase::Crashed, "崩溃", 20, None));
        store
            .records
            .insert("c".into(), record(RunPhase::Failed, "已读", 30, Some(30)));
        store
            .records
            .insert("d".into(), record(RunPhase::Done, "", 40, None));
        store.save(&dirs).unwrap();

        let sessions = vec![
            session("a", 1.0),
            session("b", 2.0),
            session("c", 3.0),
            session("d", 4.0),
            session("missing", 5.0),
        ];
        let now = 100;
        let items = abnormal_items(&dirs, &sessions, &HashSet::new(), 20, now);
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a"]);
        assert_eq!(items[0].project, "demo");
        assert_eq!(items[0].reason, "崩溃");
        assert_eq!(default_selection(&items).len(), 2);
        assert!(default_selection(&[]).is_empty());
        // 归档会话不进异常段；超过 24h TTL 的失败不再置顶。
        let archived: HashSet<String> = ["b".to_string()].into_iter().collect();
        let unarchived = abnormal_items(&dirs, &sessions, &archived, 20, now);
        assert_eq!(
            unarchived.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            vec!["a"]
        );
        let expired = abnormal_items(
            &dirs,
            &sessions,
            &HashSet::new(),
            20,
            20 + omp_core::session_run_state::FAILURE_TTL_MS + 1,
        );
        assert!(expired.is_empty());
        omp_core::app_state::release_writer(&dirs);
    }

    #[test]
    fn copy_state_and_install_failure_messages() {
        assert_eq!(resolve_copy_state("omp update", Some("omp update")), InstallCopyState::Copied);
        assert_eq!(resolve_copy_state("omp update", Some("other")), InstallCopyState::Failed);
        assert_eq!(resolve_copy_state("omp update", None), InstallCopyState::Failed);
        assert_eq!(InstallCopyState::Idle.label(), "复制");
        assert_eq!(InstallCopyState::Copied.label(), "已复制");
        assert_eq!(InstallCopyState::Failed.label(), "复制失败，请重试");

        let output = (1..=15)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let result = omp_core::omp_env::OmpInstallResult {
            ok: false,
            mode: "install".into(),
            command: "install".into(),
            output: output.clone(),
            exit_code: Some(1),
            version_before: String::new(),
            version_after: String::new(),
            error: "无法连接安装服务器".into(),
            error_kind: Some("network".into()),
        };
        let message = install_failure_message(&result);
        assert!(message.contains("无法连接安装服务器"));
        assert!(message.contains("网络请求失败"));
        let tail = omp_core::omp_env::output_tail(&output, 10);
        assert!(!tail.contains("line-5"));
        assert!(tail.contains("line-6"));
        assert!(tail.contains("line-15"));
    }

    #[test]
    fn omp_update_result_text_covers_all_outcomes() {
        let result = |ok: bool, error: &str, after: &str| omp_core::omp_env::OmpUpdateResult {
            ok,
            channel: "npm".into(),
            command: "npm install -g omp".into(),
            output: String::new(),
            exit_code: if ok { Some(0) } else { Some(1) },
            version_before: "19.8.0".into(),
            version_after: after.into(),
            error: error.into(),
        };
        assert_eq!(
            omp_update_result_text(&result(false, "网络不可达", "19.8.0")),
            Err("OMP 更新失败：网络不可达".to_string())
        );
        assert!(omp_update_result_text(&result(true, "", ""))
            .unwrap()
            .contains("未能读取新版本号"));
        assert_eq!(
            omp_update_result_text(&result(true, "", "19.8.14")).unwrap(),
            "omp 已更新：19.8.0 → 19.8.14"
        );
        assert!(omp_update_result_text(&result(true, "", "19.8.0"))
            .unwrap()
            .contains("版本未变化"));
    }

    #[test]
    fn auto_install_requires_enabled_installed_idle_and_outdated() {
        use omp_core::omp_env::OmpVersionSupport as S;
        assert!(should_auto_install_omp(true, true, false, S::UpdateAvailable));
        assert!(!should_auto_install_omp(false, true, false, S::UpdateAvailable));
        assert!(!should_auto_install_omp(true, false, false, S::UpdateAvailable));
        assert!(!should_auto_install_omp(true, true, true, S::UpdateAvailable));
        assert!(!should_auto_install_omp(true, true, false, S::Current));
        assert!(!should_auto_install_omp(true, true, false, S::TooOld));
        assert!(!should_auto_install_omp(true, true, false, S::Unknown));
    }

    #[test]
    fn download_phase_tracks_progress_failure_and_retry() {
        let mut phase = AppUpdatePhase::Idle;
        assert!(!phase.busy());
        begin_download(&mut phase);
        assert!(matches!(phase, AppUpdatePhase::Downloading(_)));
        assert!(phase.busy());
        assert!(!apply_download_message(
            &mut phase,
            DownloadMessage::Progress(DownloadProgressState {
                downloaded: 512 * 1024,
                total: Some(2 * 1024 * 1024),
            })
        ));
        match &phase {
            AppUpdatePhase::Downloading(progress) => {
                assert_eq!(progress.downloaded, 512 * 1024);
                assert_eq!(
                    format_download_progress(progress),
                    "已下载 0.5 / 2.0 MB（25%）"
                );
            }
            _ => panic!("应处于下载阶段"),
        }
        // 忙碌态再次 begin 不应重置进度。
        begin_download(&mut phase);
        match &phase {
            AppUpdatePhase::Downloading(progress) => assert_eq!(progress.downloaded, 512 * 1024),
            _ => panic!("应保持下载阶段"),
        }
        assert!(apply_download_message(
            &mut phase,
            DownloadMessage::Finished(Err("连接超时".into()))
        ));
        match &phase {
            AppUpdatePhase::Failed { message, retry } => {
                assert_eq!(message, "下载更新失败：连接超时");
                assert_eq!(retry, &RetryTarget::Download);
            }
            _ => panic!("应进入失败阶段"),
        }
        assert!(!phase.busy());
        begin_download(&mut phase);
        assert!(apply_download_message(
            &mut phase,
            DownloadMessage::Finished(Ok(omp_core::app_update::DownloadOutcome {
                path: PathBuf::from("omp-update-setup.exe"),
                bytes: 2048,
            }))
        ));
        assert_eq!(
            phase,
            AppUpdatePhase::Ready(PathBuf::from("omp-update-setup.exe"))
        );
        assert!(format_download_progress(&DownloadProgressState {
            downloaded: 1024,
            total: None,
        })
        .contains("已下载"));
    }

    #[test]
    fn changelog_parses_versions_sections_and_items() {
        let raw = "## 2.18.0 - 2026-12-25\n\n### Added\n\n- 新增：会话内后台工作流进度可视化\n- 第二条\n\n### Fixed\n\n- 修复：omp 版本检查\n\n## 2.17.5 - 2026-12-20\n\n### Changed\n\n- 调整\n";
        let entries = parse_changelog(raw, 10);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].version, "2.18.0");
        assert_eq!(entries[0].date, "2026-12-25");
        assert_eq!(entries[0].sections.len(), 2);
        assert_eq!(entries[0].sections[0].title, "Added");
        assert_eq!(
            entries[0].sections[0].items,
            vec!["新增：会话内后台工作流进度可视化", "第二条"]
        );
        assert_eq!(entries[0].sections[1].title, "Fixed");
        assert_eq!(entries[1].version, "2.17.5");
        assert_eq!(parse_changelog(raw, 1).len(), 1);
        assert!(parse_changelog("plain text\n- orphan item", 10).is_empty());
    }

    #[test]
    fn about_helpers_format_versions_and_download_progress() {
        let mut status = StatusSnapshot {
            app_version: "2.17.5-test",
            omp_version: "omp/19.8.14（退出码 Some(0)）".into(),
            omp_executable: None,
            install_state: InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Current,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: PathBuf::from("data"),
            log_dir: PathBuf::from("logs"),
            architecture: "windows",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        assert_eq!(about_omp_version(&status), "19.8.14");
        status.install_state = InstallState::Missing;
        assert_eq!(about_omp_version(&status), "—");
        assert_eq!(
            download_status_tag(&DownloadProgressState {
                downloaded: 512 * 1024,
                total: Some(2 * 1024 * 1024),
            }),
            "正在下载… 25%"
        );
        assert_eq!(
            download_status_tag(&DownloadProgressState {
                downloaded: 1024,
                total: None,
            }),
            "正在下载…"
        );
    }

    #[test]
    fn telemetry_disclosure_is_complete() {
        assert_eq!(TELEMETRY_DISCLOSURE.len(), 7);
        let joined = TELEMETRY_DISCLOSURE
            .iter()
            .map(|(label, text)| format!("{label}{text}"))
            .collect::<Vec<_>>()
            .join("\n");
        for phrase in [
            "安装 ID",
            "TLS",
            "30 天",
            "180 天",
            "HTTP 状态",
            "设置 → 基础 → 匿名使用统计",
            "配置了接收端",
        ] {
            assert!(joined.contains(phrase), "遥测披露缺少：{phrase}");
        }
    }
}

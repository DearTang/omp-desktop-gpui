//! 资源占用明细面板：页脚悬停浮层与「进程性能」对话框共用。
//!
//! 口径对齐 Tauri 版 `AppPerfPanel.vue` / `useAppPerf.ts`：
//! - 主读数是整棵进程树的工作集（与任务管理器「内存」列同源），提交量单列在抬头下方；
//! - 明细分区顺序：各会话占用 → omp 共享服务（不计入上方总量）→ 按性质分解 → 占用最大的进程；
//! - 用量统一 `formatFileSize` 口径（B / KB / MB / GB 自动进位，1 位小数，整数的 `.0` 去掉）。

use std::collections::HashMap;

use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, px, tabular_digits, FontWeight, IntoElement, MyIcon, ParentElement as _, Styled as _,
};
use omp_core::catalog::SessionMeta;
use omp_core::perf::{DaemonUnit, PerfSnapshot};
use omp_core::sidebar_state::ProjectsState;

/// 会话行最多显示几条（与 Tauri `MAX_SESSION_ROWS` 一致）。
const MAX_SESSION_ROWS: usize = 10;
/// daemon 单元最多显示几条（与 Tauri `MAX_DAEMON_UNIT_ROWS` 一致）。
const MAX_DAEMON_UNIT_ROWS: usize = 8;

/// 与 Tauri `formatFileSize(bytes, digits)` 一致：`< 1024` 显示 `N B`，其余按 1024 进位。
pub fn format_file_size(bytes: u64, digits: usize) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut index = 0usize;
    loop {
        value /= 1024.0;
        if value < 1024.0 || index >= UNITS.len() - 1 {
            break;
        }
        index += 1;
    }
    format!("{value:.digits$} {}", UNITS[index])
}

/// 明细里的用量文本：去掉整数的 `.0`（「529 MB」而不是「529.0 MB」）。
pub fn format_usage(bytes: u64) -> String {
    format_file_size(bytes, 1).replace(".0 ", " ")
}

/// 页脚 CPU 文本：整数百分比；首次采样没有基线时显示「—」。
pub fn cpu_text(cpu_percent: Option<f64>) -> String {
    match cpu_percent {
        Some(value) => format!("{}%", value.round() as i64),
        None => "—".into(),
    }
}

/// 页脚内存文本：工作集，1 位小数（与 Tauri `perfMemoryText` 一致）。
pub fn memory_text(bytes: u64) -> String {
    format_file_size(bytes, 1)
}

/// daemon 单元性质 → 中文标签（对齐 Tauri `omp.perfDaemonKind`，未知回落「服务」）。
pub fn daemon_kind_label(kind: &str) -> &'static str {
    match kind {
        "lsp" => "语言服务",
        "mcp" => "MCP",
        "proc" => "共享进程",
        "external" => "会话进程",
        _ => "服务",
    }
}

/// daemon 单元的租约/空闲状态 + 工作集文本（对齐 Tauri `AppPerfPanel` 的 `detail`）。
pub fn daemon_detail(unit: &DaemonUnit) -> String {
    let lease = if unit.leases > 0 {
        format!("{} 个租约", unit.leases)
    } else if let Some(idle_ms) = unit.idle_ms {
        if unit.idle_overdue {
            "已超过 omp 空闲回收时限".to_string()
        } else {
            format!("零租约 · 空闲策略 {idle_ms}ms")
        }
    } else {
        "常驻 · 不自动回收".to_string()
    };
    if unit.working_set_bytes > 0 {
        format!("{lease} · {}", format_usage(unit.working_set_bytes))
    } else {
        lease
    }
}

/// 会话 id → 项目名 + 会话标题（含用户改名与「未命名会话 · 日期」回落，与侧栏同一份来源）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionLabel {
    pub project: String,
    pub title: String,
}

pub fn session_labels(
    sessions: &[SessionMeta],
    state: Option<&ProjectsState>,
    aliases: &HashMap<String, String>,
) -> HashMap<String, SessionLabel> {
    let mut labels: HashMap<String, SessionLabel> = sessions
        .iter()
        .map(|session| {
            let renamed = state
                .and_then(|state| state.session_names.get(&session.id))
                .map(|name| name.trim())
                .filter(|name| !name.is_empty());
            let title = renamed.unwrap_or_else(|| session.title.trim());
            let title = if title.is_empty() {
                format!(
                    "未命名会话 · {}",
                    session.timestamp.chars().take(10).collect::<String>()
                )
            } else {
                title.to_string()
            };
            let project = state
                .and_then(|state| state.projects.get(&session.cwd))
                .and_then(|meta| meta.name.as_deref())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| crate::sidebar_model::path_label(&session.cwd).to_string());
            (
                session.id.clone(),
                SessionLabel { project, title },
            )
        })
        .collect();
    // 占用快照按进程注册键（新建会话迁移前的临时 tab id）记账，别名一并映射到同一标签。
    for (temp, real) in aliases {
        if let Some(label) = labels.get(real).cloned() {
            labels.insert(temp.clone(), label);
        }
    }
    labels
}

/// 明细里的一行：左侧名称（会话行带项目前缀）、右侧用量。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfRow {
    pub project: String,
    pub name: String,
    pub size: String,
}

/// daemon 单元行：左侧「性质 · 标签 · 租约/大小」，右侧运行状态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DaemonRow {
    pub name: String,
    pub detail: String,
    pub state: String,
    pub overdue: bool,
}

/// 明细面板的纯数据模型（渲染与单测共用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfPanelModel {
    pub head: String,
    pub total: String,
    pub commit: String,
    pub sessions: Vec<PerfRow>,
    pub daemon: Vec<DaemonRow>,
    pub categories: Vec<PerfRow>,
    pub top: Vec<PerfRow>,
}

/// 由快照组装面板数据：与 Tauri `AppPerfPanel.vue` 的分区、排序、截断规则一致。
pub fn panel_model(snapshot: &PerfSnapshot, labels: &HashMap<String, SessionLabel>) -> PerfPanelModel {
    let mut sessions: Vec<_> = snapshot.sessions.iter().collect();
    sessions.sort_by(|left, right| {
        right
            .working_set_bytes
            .cmp(&left.working_set_bytes)
            .then_with(|| left.tab_id.cmp(&right.tab_id))
    });
    let sessions = sessions
        .into_iter()
        .take(MAX_SESSION_ROWS)
        .map(|session| {
            let label = labels.get(&session.tab_id);
            let title = label
                .map(|label| label.title.trim())
                .filter(|title| !title.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| session.tab_id.clone());
            PerfRow {
                project: label.map(|label| label.project.clone()).unwrap_or_default(),
                name: title,
                size: format_usage(session.working_set_bytes),
            }
        })
        .collect();
    let daemon = if snapshot.daemon.available {
        snapshot
            .daemon
            .units
            .iter()
            .take(MAX_DAEMON_UNIT_ROWS)
            .map(|unit| DaemonRow {
                name: format!("{} · {}", daemon_kind_label(&unit.kind), unit.label),
                detail: daemon_detail(unit),
                state: unit.state.clone(),
                overdue: unit.idle_overdue,
            })
            .collect()
    } else {
        Vec::new()
    };
    let categories = snapshot
        .categories
        .iter()
        .map(|category| PerfRow {
            name: format!("{}（{}）", category.name, category.process_count),
            size: format_usage(category.working_set_bytes),
            ..Default::default()
        })
        .collect();
    let top = snapshot
        .top_processes
        .iter()
        .map(|process| PerfRow {
            name: process.name.clone(),
            size: format_usage(process.working_set_bytes),
            ..Default::default()
        })
        .collect();
    PerfPanelModel {
        head: format!("资源占用 · {} 个进程", snapshot.process_count),
        total: format_usage(snapshot.working_set_bytes),
        commit: format!("提交 {}", format_usage(snapshot.commit_bytes)),
        sessions,
        daemon,
        categories,
        top,
    }
}

fn section_label(label: &'static str, p: &my_gpui_kit::Palette) -> impl IntoElement {
    div()
        .pt_1()
        .border_t_1()
        .border_color(p.border_subtle)
        .text_xs()
        .text_color(p.text_tertiary)
        .child(label)
}

fn rows_column(
    rows: Vec<PerfRow>,
    mono_name: bool,
    p: &my_gpui_kit::Palette,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children(rows.into_iter().map(move |row| {
            let PerfRow {
                project,
                name,
                size,
            } = row;
            // 会话行：项目名（三级色、最宽 96px 截断）+ 分隔点 + 会话标题（占满剩余宽度）。
            let label = div()
                .flex()
                .items_baseline()
                .gap(px(4.0))
                .flex_1()
                .min_w_0()
                .when(!project.is_empty(), |this| {
                    this.child(
                        div()
                            .flex_none()
                            .max_w(px(96.0))
                            .truncate()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(project),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("·"),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .when(mono_name, |this| this.font_family(crate::MONO_FONT_FAMILY))
                        .child(name),
                );
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .child(label)
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(p.text_primary)
                        .font_features(tabular_digits())
                        .child(size),
                )
        }))
}

fn daemon_column(rows: Vec<DaemonRow>, p: &my_gpui_kit::Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children(rows.into_iter().map(move |row| {
            let DaemonRow {
                name,
                detail,
                state,
                overdue,
            } = row;
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(div().min_w_0().child(name))
                        .child(
                            div()
                                .min_w_0()
                                .when(overdue, |this| this.text_color(p.danger))
                                .child(format!(" · {detail}")),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .font_features(tabular_digits())
                        .child(state),
                )
        }))
}

/// 渲染明细面板（悬停浮层与「进程性能」对话框共用）。
pub fn render_panel(
    snapshot: Option<&PerfSnapshot>,
    labels: &HashMap<String, SessionLabel>,
    memory_threshold_gb: i64,
    p: &my_gpui_kit::Palette,
) -> my_gpui_kit::AnyElement {
    let Some(snapshot) = snapshot else {
        return div()
            .text_xs()
            .text_color(p.text_tertiary)
            .child("等待首次性能采样…")
            .into_any_element();
    };
    let model = panel_model(snapshot, labels);
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(p.text_primary)
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(model.head),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular_digits())
                        .child(model.total),
                ),
        )
        .child(
            div()
                .font_family(crate::MONO_FONT_FAMILY)
                .text_xs()
                .text_color(p.text_tertiary)
                .font_features(tabular_digits())
                .child(model.commit),
        );
    if omp_core::auto_compact::live_limit_armed(
        Some(snapshot.working_set_bytes),
        memory_threshold_gb.max(0) as u64,
    ) {
        panel = panel.child(
            div()
                .text_xs()
                .text_color(p.warning_text)
                .child(format!(
                    "整树工作集已超过内存阈值 {memory_threshold_gb} GB：存活会话超上限时将回收最旧空闲会话"
                )),
        );
    }
    if !model.sessions.is_empty() {
        panel = panel
            .child(section_label("各会话占用", p))
            .child(rows_column(model.sessions, false, p));
    }
    if !model.daemon.is_empty() {
        panel = panel
            .child(section_label("omp 共享服务（不计入上方总量）", p))
            .child(daemon_column(model.daemon, p));
    }
    panel = panel
        .child(section_label("按性质分解", p))
        .child(rows_column(model.categories, false, p))
        .child(section_label("占用最大的进程", p))
        .child(rows_column(model.top, true, p));
    panel.into_any_element()
}

/// 页脚读数展示档位：随侧栏宽度、版本号长度与字号缩放自适应，避免挤压功能按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterReadingMode {
    /// 侧栏太窄，读数整体收起（悬停/点击入口仍在）。
    Hidden,
    /// 只显示数字（`2% 239.0 MB`）。
    Numbers,
    /// 数字 + Cpu / Odometer 图标（与 omp desktop 页脚一致）。
    NumbersWithIcons,
}

/// 页脚读数档位（对齐 Tauri `wb-perf` 的宽度分级，按 GPUI 实测尺寸换算）：
/// 12px 等宽字宽约 7.27px/字，读数数字约 63px、图标额外约 28px，
/// 4 个 32px 图标按钮 + 6 个 4px 间距 + 左右 8px 内边距 + 版本号（`v{version}`）。
pub fn footer_reading_mode(
    sidebar_width: f32,
    app_version: &str,
    font_scale: f32,
) -> FooterReadingMode {
    let scale = if font_scale.is_finite() {
        font_scale.clamp(0.5, 2.0)
    } else {
        1.0
    };
    let version_chars = format!("v{app_version}").chars().count() as f32;
    let reading_text = (version_chars * 7.27 + 63.0) * scale;
    let numbers_need = 188.0 + reading_text;
    let icons_need = 216.0 + reading_text;
    if sidebar_width >= icons_need {
        FooterReadingMode::NumbersWithIcons
    } else if sidebar_width >= numbers_need {
        FooterReadingMode::Numbers
    } else {
        FooterReadingMode::Hidden
    }
}

/// 页脚占用读数文本：`(cpu, memory)`；尚未拿到第一拍时返回 None。
pub fn footer_reading(snapshot: Option<&PerfSnapshot>) -> Option<(String, String)> {
    let snapshot = snapshot?;
    Some((
        cpu_text(snapshot.cpu_percent),
        memory_text(snapshot.working_set_bytes),
    ))
}

/// 页脚占用读数元素：Cpu / Odometer 图标 + 读数；`show_icons == false` 时只留数字。
pub fn footer_reading_element(
    snapshot: Option<&PerfSnapshot>,
    show_icons: bool,
) -> my_gpui_kit::AnyElement {
    let Some((cpu, memory)) = footer_reading(snapshot) else {
        return div().child("…").into_any_element();
    };
    let mut row = div().flex().items_center().gap(px(2.0));
    if show_icons {
        row = row.child(MyIcon::new("Cpu").size(px(crate::ui_metrics::icon::TINY)));
    }
    row = row.child(div().mr(px(2.0)).child(cpu));
    if show_icons {
        row = row.child(MyIcon::new("Odometer").size(px(crate::ui_metrics::icon::TINY)));
    }
    row.child(div().child(memory)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::perf::{DaemonUnits, PerfCategory, PerfProcess, PerfSession};

    #[test]
    fn file_size_matches_tauri_units() {
        assert_eq!(format_file_size(0, 1), "0 B");
        assert_eq!(format_file_size(1023, 1), "1023 B");
        assert_eq!(format_file_size(1024, 1), "1.0 KB");
        assert_eq!(format_file_size(1536, 1), "1.5 KB");
        assert_eq!(format_file_size(239 * 1048576, 1), "239.0 MB");
        assert_eq!(format_file_size(2_500_000_000, 1), "2.3 GB");
    }

    #[test]
    fn usage_strips_integer_decimal() {
        assert_eq!(format_usage(529 * 1048576), "529 MB");
        assert_eq!(format_usage(1536), "1.5 KB");
        assert_eq!(format_usage(0), "0 B");
    }

    #[test]
    fn footer_texts_match_tauri() {
        assert_eq!(cpu_text(Some(12.4)), "12%");
        assert_eq!(cpu_text(Some(12.5)), "13%");
        assert_eq!(cpu_text(None), "—");
        assert_eq!(memory_text(239 * 1048576), "239.0 MB");
        assert_eq!(footer_reading(None), None);
        let snapshot = PerfSnapshot {
            cpu_percent: Some(2.1),
            working_set_bytes: 239 * 1048576,
            ..Default::default()
        };
        assert_eq!(
            footer_reading(Some(&snapshot)),
            Some(("2%".into(), "239.0 MB".into()))
        );
    }

    #[test]
    fn footer_reading_mode_adapts_to_version_and_scale() {
        // 测试包版本号更长（`-test`），同一宽度下阈值更高。
        assert_eq!(
            footer_reading_mode(260.0, "2.17.5-test", 1.0),
            FooterReadingMode::Hidden
        );
        assert_eq!(
            footer_reading_mode(340.0, "2.17.5-test", 1.0),
            FooterReadingMode::Numbers
        );
        assert_eq!(
            footer_reading_mode(367.0, "2.17.5-test", 1.0),
            FooterReadingMode::NumbersWithIcons
        );
        // 正式版版本号短 5 个字符，更早露出图标。
        assert_eq!(
            footer_reading_mode(305.0, "2.17.5", 1.0),
            FooterReadingMode::Numbers
        );
        assert_eq!(
            footer_reading_mode(335.0, "2.17.5", 1.0),
            FooterReadingMode::NumbersWithIcons
        );
        // 字号放大后文字更宽，阈值随之提高。
        assert_eq!(
            footer_reading_mode(335.0, "2.17.5", 1.5),
            FooterReadingMode::Hidden
        );
    }

    #[test]
    fn panel_model_matches_tauri_sections() {
        let snapshot = PerfSnapshot {
            cpu_percent: Some(12.5),
            working_set_bytes: 420 * 1048576,
            commit_bytes: 600 * 1048576,
            process_count: 5,
            categories: vec![
                PerfCategory {
                    name: "引擎".into(),
                    process_count: 3,
                    working_set_bytes: 300 * 1048576,
                },
                PerfCategory {
                    name: "界面".into(),
                    process_count: 1,
                    working_set_bytes: 120 * 1048576,
                },
            ],
            top_processes: vec![PerfProcess {
                name: "bun.exe".into(),
                working_set_bytes: 200 * 1048576,
            }],
            sessions: vec![
                PerfSession {
                    tab_id: "tab-a".into(),
                    working_set_bytes: 100 * 1048576,
                    commit_bytes: 150 * 1048576,
                    process_count: 2,
                },
                PerfSession {
                    tab_id: "tab-b".into(),
                    working_set_bytes: 50 * 1048576,
                    commit_bytes: 60 * 1048576,
                    process_count: 1,
                },
            ],
            daemon: DaemonUnits {
                available: true,
                daemon_pid: Some(77),
                units: vec![
                    DaemonUnit {
                        id: "u1".into(),
                        kind: "mcp".into(),
                        label: "mem0".into(),
                        state: "ready".into(),
                        working_set_bytes: 32 * 1048576,
                        leases: 1,
                        ..Default::default()
                    },
                    DaemonUnit {
                        id: "u2".into(),
                        kind: "session-leases".into(),
                        label: "session leases".into(),
                        state: "ready".into(),
                        leases: 0,
                        idle_ms: Some(300000),
                        idle_overdue: true,
                        ..Default::default()
                    },
                    DaemonUnit {
                        id: "u3".into(),
                        kind: "lsp".into(),
                        label: "tsserver".into(),
                        state: "running".into(),
                        leases: 0,
                        idle_ms: None,
                        ..Default::default()
                    },
                ],
                error: None,
            },
            ..Default::default()
        };
        let labels = HashMap::from([
            (
                "tab-a".to_string(),
                SessionLabel {
                    project: "项目甲".into(),
                    title: "修复登录".into(),
                },
            ),
            (
                "tab-b".to_string(),
                SessionLabel {
                    project: String::new(),
                    title: "   ".into(),
                },
            ),
        ]);
        let model = panel_model(&snapshot, &labels);
        assert_eq!(model.head, "资源占用 · 5 个进程");
        assert_eq!(model.total, "420 MB");
        assert_eq!(model.commit, "提交 600 MB");
        assert_eq!(
            model.sessions,
            vec![
                PerfRow {
                    project: "项目甲".into(),
                    name: "修复登录".into(),
                    size: "100 MB".into()
                },
                PerfRow {
                    project: String::new(),
                    name: "tab-b".into(),
                    size: "50 MB".into()
                },
            ]
        );
        assert_eq!(
            model.daemon,
            vec![
                DaemonRow {
                    name: "MCP · mem0".into(),
                    detail: "1 个租约 · 32 MB".into(),
                    state: "ready".into(),
                    overdue: false,
                },
                DaemonRow {
                    name: "服务 · session leases".into(),
                    detail: "已超过 omp 空闲回收时限".into(),
                    state: "ready".into(),
                    overdue: true,
                },
                DaemonRow {
                    name: "语言服务 · tsserver".into(),
                    detail: "常驻 · 不自动回收".into(),
                    state: "running".into(),
                    overdue: false,
                },
            ]
        );
        assert_eq!(
            model.categories,
            vec![
                PerfRow {
                    name: "引擎（3）".into(),
                    size: "300 MB".into(),
                    ..Default::default()
                },
                PerfRow {
                    name: "界面（1）".into(),
                    size: "120 MB".into(),
                    ..Default::default()
                },
            ]
        );
        assert_eq!(
            model.top,
            vec![PerfRow {
                name: "bun.exe".into(),
                size: "200 MB".into(),
                ..Default::default()
            }]
        );
    }

    #[test]
    fn panel_model_hides_daemon_when_unavailable() {
        let snapshot = PerfSnapshot {
            daemon: DaemonUnits {
                available: false,
                error: Some("未找到 omp 可执行文件".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let model = panel_model(&snapshot, &HashMap::new());
        assert!(model.daemon.is_empty());
        assert!(model.sessions.is_empty());
    }

    #[test]
    fn session_labels_use_renamed_title_and_project_name() {
        let sessions = vec![
            SessionMeta {
                id: "s1".into(),
                title: "原标题".into(),
                cwd: "F:/work/alpha".into(),
                timestamp: "2026-12-27T10:00:00".into(),
                ..Default::default()
            },
            SessionMeta {
                id: "s2".into(),
                title: "".into(),
                cwd: "F:/work/beta".into(),
                timestamp: "2026-12-27T10:00:00".into(),
                ..Default::default()
            },
        ];
        let mut state = ProjectsState::default();
        state
            .session_names
            .insert("s1".into(), "  改过的名字  ".into());
        state.projects.insert(
            "F:/work/alpha".into(),
            omp_core::sidebar_state::ProjectMeta {
                path: "F:/work/alpha".into(),
                name: Some("项目甲".into()),
                ..Default::default()
            },
        );
        let mut aliases = HashMap::new();
        aliases.insert("gpui-new-1".to_string(), "s1".to_string());
        let labels = session_labels(&sessions, Some(&state), &aliases);
        assert_eq!(
            labels.get("s1"),
            Some(&SessionLabel {
                project: "项目甲".into(),
                title: "改过的名字".into()
            })
        );
        // 未命名的项目回落目录名。
        assert_eq!(
            labels.get("s2"),
            Some(&SessionLabel {
                project: "beta".into(),
                title: "未命名会话 · 2026-12-27".into()
            })
        );
        // 临时 tab id 经别名拿到真实会话的项目名与标题。
        assert_eq!(labels.get("gpui-new-1"), labels.get("s1"));
    }
}

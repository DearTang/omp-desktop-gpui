//! 使用统计页：概览、整年热力图、区间构成与趋势、分模型 / 供应商 / 项目明细。
//!
//! 对齐 Tauri 版 `UsagePanel.vue` / `UsageHeatmap.vue` / `UsageDonut.vue`：
//! 概览走全部历史口径；热力图按卡片宽度反推格子自绘（月份轴 / 周几 / 统计行 /
//! 少→多图例 / 逐格悬浮）；趋势图平滑折线 + 日总量线 + 逐点悬浮；双环形图带扇区
//! 悬浮；项目表带占比条与「已归档 / 含已删除会话」标签。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use chrono::Datelike;
use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, tabular_digits, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity, Window,
};
use omp_core::host::AppDirs;
use omp_core::model_catalog;
use omp_core::sidebar_state::ProjectsState;
use omp_core::turn_stats::format_token_count;
use omp_core::usage::{self as usage, UsageBucket, UsageDimension, UsagePivotRow, UsageStats};

use super::form::FormState;

/// 区间快捷项：(档位, 文案, 天数)；天数 0 表示无下界。
const SPANS: [(&str, u32); 5] = [
    ("近 1 天", 1),
    ("近 7 天", 7),
    ("近 30 天", 30),
    ("近 90 天", 90),
    ("全部", 0),
];
const CUSTOM_SPAN: usize = SPANS.len();
/// 自定义区间两个输入框的 id。
const FROM_INPUT: &str = "usage-range-from";
const TO_INPUT: &str = "usage-range-to";
/// 趋势图最多画多少条模型曲线，其余并入「其他」。
const TREND_LIMIT: usize = 8;
const MONTH_LABELS: [&str; 12] = [
    "一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月",
];
const WEEKDAY_LABELS: [(usize, &str); 3] = [(0, "周一"), (3, "周四"), (6, "周日")];

fn series_color(
    index: usize,
    _p: &my_gpui_kit::theme::Palette,
    accent_hue: f32,
) -> my_gpui_kit::Hsla {
    match index % 8 {
        0 => my_gpui_kit::oklch(0.62, 0.13, accent_hue, 1.0),
        1 => my_gpui_kit::oklch(0.62, 0.14, 150.0, 1.0),
        2 => my_gpui_kit::oklch(0.66, 0.14, 80.0, 1.0),
        3 => my_gpui_kit::oklch(0.55, 0.19, 25.0, 1.0),
        4 => my_gpui_kit::oklch(0.58, 0.16, 300.0, 1.0),
        5 => my_gpui_kit::oklch(0.60, 0.13, 230.0, 1.0),
        6 => my_gpui_kit::oklch(0.60, 0.16, 40.0, 1.0),
        _ => my_gpui_kit::oklch(0.60, 0.12, 165.0, 1.0),
    }
}

fn tokens_text(value: u64) -> String {
    format_token_count(value as i64)
}

fn percent_text(percent: f64) -> String {
    format!("{percent:.1}%")
}

fn share_percent(value: u64, sum: u64) -> f64 {
    if sum == 0 {
        0.0
    } else {
        value as f64 / sum as f64 * 100.0
    }
}

/// 区间与热力图按本地日历日计算。
fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// 解析区间：`span < CUSTOM_SPAN` 取快捷档，否则两个输入都必须是合法日期且起 ≤ 止。
fn resolve_range(
    span: usize,
    from: &str,
    to: &str,
    today: chrono::NaiveDate,
) -> Result<(String, String), String> {
    if let Some((_, days)) = SPANS.get(span) {
        let (from, to) = usage::quick_range(*days, today);
        return Ok((from, to));
    }
    let parse = |value: &str, name: &str| {
        chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
            .map_err(|_| format!("{name}日期格式应为 YYYY-MM-DD"))
    };
    let start = parse(from, "起始")?;
    let end = parse(to, "结束")?;
    if start > end {
        return Err("起始日期不能晚于结束日期".to_string());
    }
    Ok((start.to_string(), end.to_string()))
}

/// 最长聊天时长文案：`1 天`（整点不显示 0 小时）/ `1 小时 30 分钟` / `0 分钟`。
fn duration_text(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    let days = minutes / 1440;
    let hours = minutes % 1440 / 60;
    let mins = minutes % 60;
    let mut parts: Vec<String> = Vec::new();
    if days > 0 {
        parts.push(format!("{days} 天"));
    }
    if hours > 0 {
        parts.push(format!("{hours} 小时"));
    }
    if days == 0 && mins > 0 {
        parts.push(format!("{mins} 分钟"));
    }
    if parts.is_empty() {
        "0 分钟".to_string()
    } else {
        parts.join(" ")
    }
}

/// 千分位整数（消息数等，与 Tauri `formatNumber` 同口径）。
fn format_int(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 趋势悬浮标题里的中文日期：`2026-01-02` → `1月2日`。
fn day_label(date: &str) -> String {
    let Ok(parsed) = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
        return date.to_string();
    };
    format!("{}月{}日", parsed.month(), parsed.day())
}

/// 某一年整年、周一起算对齐的每日用量（年初前补零到所在周的周一）。
fn heatmap_values(buckets: &[&UsageBucket], year: i32) -> Vec<u32> {
    let Some(start) = chrono::NaiveDate::from_ymd_opt(year, 1, 1) else {
        return Vec::new();
    };
    let Some(end) = chrono::NaiveDate::from_ymd_opt(year, 12, 31) else {
        return Vec::new();
    };
    let dates = usage::day_keys(&start.to_string(), &end.to_string());
    let mut values = vec![0u32; start.weekday().num_days_from_monday() as usize];
    values.extend(
        usage::daily_totals(buckets, &dates)
            .into_iter()
            .map(|value| value.min(u32::MAX as u64) as u32),
    );
    values
}

fn heat_level(value: u32, max: u32) -> u8 {
    if value == 0 {
        return 0;
    }
    if max <= 1 {
        return 4;
    }
    (((value as f32 / max as f32) * 4.0).ceil() as u8).clamp(1, 4)
}

fn heat_color(level: u8, p: &my_gpui_kit::theme::Palette) -> my_gpui_kit::Hsla {
    if level == 0 {
        p.bg_elevated
    } else {
        my_gpui_kit::with_alpha(p.accent, 0.25 * level as f32)
    }
}

/// 按可用宽度反推热力图格子边长与列间距：宽屏上限 12px，窄屏先压格子再收间距，下限 4px。
fn heat_layout(avail: f32, cols: usize) -> (f32, f32) {
    if avail <= 0.0 || cols == 0 {
        return (12.0, 3.0);
    }
    let slack = cols as f32 * 0.5;
    let fit = |gap: f32| (avail - (cols - 1) as f32 * gap - slack) / cols as f32;
    let roomy = fit(3.0);
    if roomy >= 6.0 {
        (roomy.min(12.0), 3.0)
    } else {
        (fit(1.0).clamp(4.0, 12.0), 1.0)
    }
}

/// 坐标轴「好读」步长：1 / 2 / 5 × 10^n。
fn nice_step(raw: f32) -> f32 {
    let raw = raw.max(f32::MIN_POSITIVE);
    let base = 10f32.powf(raw.log10().floor());
    let fraction = raw / base;
    let factor = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    factor * base
}

/// ECharts 风格的 nice 轴上限与分段数：约 4 段，上限为步长整数倍。
fn nice_axis(max: f32) -> (f32, usize) {
    let max = max.max(1.0);
    let step = nice_step(max / 4.0);
    let splits = (max / step).ceil().max(1.0) as usize;
    (step * splits as f32, splits)
}

fn card(p: &my_gpui_kit::theme::Palette) -> my_gpui_kit::Div {
    div()
        .px_4()
        .py_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
}

fn tooltip_box(p: &my_gpui_kit::theme::Palette) -> my_gpui_kit::Div {
    div()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .bg(p.tooltip_bg)
        .border_1()
        .border_color(p.tooltip_border)
        .text_color(p.tooltip_fg)
        .text_size(px(11.0))
        .whitespace_nowrap()
}

fn metric(
    label: &str,
    hint: &str,
    value: String,
    p: &my_gpui_kit::theme::Palette,
) -> my_gpui_kit::Div {
    let label_row = if hint.is_empty() {
        label.to_string()
    } else {
        format!("{label} · {hint}")
    };
    div()
        .w(px(200.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(p.text_tertiary)
                .truncate()
                .child(label_row),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_family(crate::MONO_FONT_FAMILY)
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .font_features(tabular_digits())
                .text_color(p.text_primary)
                .truncate()
                .child(value),
        )
}

/// 环形图 + 中心总量 + 图例（分模型 / 分供应商共用）；悬停扇区显示浮层。
#[allow(clippy::too_many_arguments)]
fn donut(
    id: &'static str,
    rows: &[UsagePivotRow],
    center_total: u64,
    p: &my_gpui_kit::theme::Palette,
    accent_hue: f32,
    narrow: bool,
    hover: Option<&String>,
    weak: &WeakEntity<UsagePanel>,
    is_model: bool,
) -> impl IntoElement {
    if rows.is_empty() {
        return div()
            .id(id)
            .test_support()
            .py_6()
            .w_full()
            .flex()
            .justify_center()
            .text_size(px(12.0))
            .text_color(p.text_tertiary)
            .child("该时间范围内没有用量记录");
    }
    let grand: u64 = rows.iter().map(|row| row.tokens.total).sum();
    let shares: Vec<f32> = rows
        .iter()
        .map(|row| {
            if grand == 0 {
                0.0
            } else {
                (row.tokens.total as f32 / grand as f32).min(0.9999)
            }
        })
        .collect();
    let keys: Vec<String> = rows.iter().map(|row| row.key.clone()).collect();
    let colors: Vec<my_gpui_kit::Hsla> = rows
        .iter()
        .enumerate()
        .map(|(index, _)| series_color(index, p, accent_hue))
        .collect();
    let bounds_cell: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
    let accent = p.accent;
    let ring = div()
        .id(format!("{id}-ring"))
        .relative()
        .size(px(220.0))
        .flex_shrink_0()
        .on_mouse_move({
            let weak = weak.clone();
            let bounds_cell = bounds_cell.clone();
            let keys = keys.clone();
            let shares = shares.clone();
            move |event: &my_gpui_kit::MouseMoveEvent, _, cx| {
                let next = bounds_cell.get().and_then(|(ox, oy)| {
                    let dx = event.position.x.as_f32() - ox - 110.0;
                    let dy = event.position.y.as_f32() - oy - 110.0;
                    let r = (dx * dx + dy * dy).sqrt();
                    if !(68.2..=94.6).contains(&r) {
                        return None;
                    }
                    let angle = (dy.atan2(dx) + std::f32::consts::FRAC_PI_2)
                        .rem_euclid(std::f32::consts::TAU);
                    let mut acc = 0.0f32;
                    for (index, share) in shares.iter().enumerate() {
                        let sweep = share * std::f32::consts::TAU;
                        if angle >= acc && angle < acc + sweep {
                            return keys.get(index).cloned();
                        }
                        acc += sweep;
                    }
                    None
                });
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| {
                        let current = if is_model {
                            panel.model_hover.as_ref()
                        } else {
                            panel.provider_hover.as_ref()
                        };
                        if current != next.as_ref() {
                            if is_model {
                                panel.model_hover = next;
                            } else {
                                panel.provider_hover = next;
                            }
                            cx.notify();
                        }
                    });
                }
            }
        })
        .on_hover({
            let weak = weak.clone();
            move |hovered: &bool, _, cx| {
                if *hovered {
                    return;
                }
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| {
                        let cleared = if is_model {
                            panel.model_hover.take().is_some()
                        } else {
                            panel.provider_hover.take().is_some()
                        };
                        if cleared {
                            cx.notify();
                        }
                    });
                }
            }
        })
        .child(div().absolute().top_0().left_0().size_full().child(my_gpui_kit::canvas(
            |_, _, _| (),
            {
                let bounds_cell = bounds_cell.clone();
                let shares = shares.clone();
                move |bounds, (), window, _| {
                    let (ox, oy) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
                    bounds_cell.set(Some((ox, oy)));
                    let (cx0, cy0) = (ox + 110.0, oy + 110.0);
                    let radius = 81.4f32;
                    let mut start = -std::f32::consts::FRAC_PI_2;
                    for (index, share) in shares.iter().enumerate() {
                        if *share <= 0.0 {
                            continue;
                        }
                        let end = start + std::f32::consts::TAU * *share;
                        let at = |angle: f32| {
                            my_gpui_kit::point(
                                px(cx0 + radius * angle.cos()),
                                px(cy0 + radius * angle.sin()),
                            )
                        };
                        let mut path = my_gpui_kit::PathBuilder::stroke(px(26.4));
                        path.move_to(at(start));
                        path.arc_to(
                            my_gpui_kit::point(px(radius), px(radius)),
                            px(0.0),
                            *share > 0.5,
                            true,
                            at(end),
                        );
                        if let Ok(path) = path.build() {
                            window.paint_path(path, colors.get(index).copied().unwrap_or(accent));
                        }
                        start = end;
                    }
                }
            },
        )))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .font_weight(my_gpui_kit::FontWeight::BOLD)
                        .font_features(tabular_digits())
                        .text_color(p.text_primary)
                        .child(tokens_text(center_total)),
                )
                .child(div().text_size(px(10.0)).text_color(p.text_tertiary).child("tokens")),
        );
    let legend_base = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .children(rows.iter().enumerate().map(|(index, row)| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(8.0))
                        .rounded_full()
                        .bg(series_color(index, p, accent_hue)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_primary)
                                .truncate()
                                .child(row.label.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_tertiary)
                                .child(format!("{} tokens", tokens_text(row.tokens.total))),
                        ),
                )
                .child(
                    div()
                        .w(px(52.0))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(12.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_color(p.text_secondary)
                        .child(format!("{:.1}%", row.percent)),
                )
        }));
    let legend: my_gpui_kit::AnyElement = if rows.len() > 6 {
        legend_base
            .max_h(px(220.0))
            .overflow_y_scrollbar()
            .into_any_element()
    } else {
        legend_base.into_any_element()
    };
    let tooltip = hover
        .and_then(|key| rows.iter().find(|row| row.key == *key))
        .map(|row| {
            div().absolute().top(px(4.0)).left(px(4.0)).child(
                tooltip_box(p)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .whitespace_normal()
                    .child(
                        div()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(row.label.clone()),
                    )
                    .child(format!(
                        "{} tokens · {:.1}%",
                        tokens_text(row.tokens.total),
                        row.percent
                    )),
            )
        });
    let wrap = if narrow {
        div().flex().flex_col().gap_4()
    } else {
        div().flex().items_center().gap_5()
    };
    wrap.id(id)
        .test_support()
        .child(ring)
        .child(legend)
        .children(tooltip)
}

fn refreshed_text(at: Option<chrono::DateTime<chrono::Local>>) -> Option<String> {
    at.map(|at| at.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// 使用统计页：按区间查看累计用量、热力图、趋势与明细。
pub struct UsagePanel {
    dirs: AppDirs,
    stats: Option<UsageStats>,
    error: Option<String>,
    loaded: bool,
    loading: bool,
    refreshed_at: Option<chrono::DateTime<chrono::Local>>,
    /// SPANS 下标；`CUSTOM_SPAN` 为自定义区间
    span: usize,
    /// 自定义区间点击「应用」后生效的起止日期
    custom: Option<(String, String)>,
    range_error: Option<String>,
    form: FormState,
    year: Option<i32>,
    /// models.yml 的 id → alias（供应商展示名口径）
    provider_aliases: HashMap<String, String>,
    /// 已归档项目的路径键（projects.json 的 archivedAt 非空）
    archived_projects: HashSet<String>,
    /// 上次回填进日期框的文本（防重复 set_input）
    filled_range: (String, String),
    /// 热力图卡片内容区实测宽度
    heat_width: Rc<Cell<f32>>,
    /// 趋势图最近一次绘制的画布原点与宽高（x, y, width）；悬浮提示与轴刻度靠它定位。
    trend_bounds: Rc<Cell<Option<(f32, f32, f32)>>>,
    /// 热力图悬浮格：(values 索引, 日期, 当日 tokens)
    heat_hover: Option<(usize, String, u32)>,
    trend_hover: Option<usize>,
    model_hover: Option<String>,
    provider_hover: Option<String>,
    activation_observer: Option<Subscription>,
}

impl UsagePanel {
    pub fn new(dirs: &AppDirs) -> Self {
        // 默认近 7 天，与 omp desktop 一致
        Self {
            dirs: dirs.clone(),
            stats: None,
            error: None,
            loaded: false,
            loading: false,
            refreshed_at: None,
            span: 1,
            custom: None,
            range_error: None,
            form: FormState::default(),
            year: None,
            provider_aliases: HashMap::new(),
            archived_projects: HashSet::new(),
            filled_range: (String::new(), String::new()),
            heat_width: Rc::new(Cell::new(0.0)),
            trend_bounds: Rc::new(Cell::new(None)),
            heat_hover: None,
            trend_hover: None,
            model_hover: None,
            provider_hover: None,
            activation_observer: None,
        }
    }

    /// 入口信号复用「未加载」判断：超过 1 分钟视为需要重拉。
    pub fn is_loaded(&self) -> bool {
        self.loaded
            && self
                .refreshed_at
                .is_some_and(|at| chrono::Local::now() - at < chrono::Duration::seconds(60))
    }

    /// 后台线程扫描，主线程只收结果；失败时清空数据（与 Tauri `load()` 同口径）。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        cx.notify();
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let stats = usage::get_usage_stats(&dirs);
                    let providers = model_catalog::load_providers(&dirs).unwrap_or_default();
                    let projects = ProjectsState::load(&dirs).unwrap_or_default();
                    (stats, providers, projects)
                })
                .await;
            this.update(cx, |panel, cx| {
                panel.loading = false;
                panel.loaded = true;
                let (stats_result, providers, projects) = result;
                panel.provider_aliases = providers.into_iter().map(|p| (p.id, p.alias)).collect();
                panel.archived_projects = projects
                    .projects
                    .into_iter()
                    .filter(|(_, meta)| meta.archived_at.is_some())
                    .map(|(key, _)| key)
                    .collect();
                match stats_result {
                    Ok(stats) => {
                        panel.stats = Some(stats);
                        panel.error = None;
                        panel.refreshed_at = Some(chrono::Local::now());
                        panel.heat_hover = None;
                        panel.trend_hover = None;
                        panel.model_hover = None;
                        panel.provider_hover = None;
                    }
                    Err(error) => {
                        panel.stats = None;
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 当前生效的区间。
    fn range(&self, today: chrono::NaiveDate) -> Result<(String, String), String> {
        if self.span == CUSTOM_SPAN {
            self.custom.clone().ok_or_else(|| {
                self.range_error
                    .clone()
                    .unwrap_or_else(|| "请输入起止日期后点击应用".to_string())
            })
        } else {
            resolve_range(self.span, "", "", today)
        }
    }
}

impl Render for UsagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.activation_observer.is_none() {
            self.activation_observer = Some(cx.observe_window_activation(window, |panel, window, cx| {
                if window.is_window_active() && panel.loaded && !panel.loading {
                    panel.refresh(cx);
                }
            }));
        }
        let p = my_gpui_kit::palette(cx).clone();
        let accent_hue = my_gpui_kit::config(cx).theme.accent_hue;
        let weak = cx.weak_entity();
        let today = today();
        let narrow = window.viewport_size().width.as_f32() < 900.0;
        let custom = self.span == CUSTOM_SPAN;
        let range = self.range(today);

        let from_input = self.form.input(window, cx, FROM_INPUT, "", "起始 YYYY-MM-DD");
        let to_input = self.form.input(window, cx, TO_INPUT, "", "结束 YYYY-MM-DD");

        let empty: Vec<UsageBucket> = Vec::new();
        let stats = self.stats.as_ref();
        let buckets: &[UsageBucket] = stats.map(|s| s.buckets.as_slice()).unwrap_or(&empty);
        let first_date_raw = stats.map(|s| s.first_date.as_str()).unwrap_or("");
        let last_date_raw = stats.map(|s| s.last_date.as_str()).unwrap_or("");
        let first_display = if first_date_raw.is_empty() { "—" } else { first_date_raw };
        let last_display = if last_date_raw.is_empty() { "—" } else { last_date_raw };
        let scoped: Vec<&UsageBucket> = match &range {
            Ok((from, to)) => usage::filter_by_range(buckets, from, to),
            Err(_) => Vec::new(),
        };
        let all: Vec<&UsageBucket> = buckets.iter().collect();
        let mut tokens = usage::UsageTokens::default();
        for bucket in &scoped {
            tokens.add(bucket);
        }
        let mut totals_all = usage::UsageTokens::default();
        for bucket in &all {
            totals_all.add(bucket);
        }

        // 快捷档把算出的起止只读回填进日期框；自定义档保持用户输入。
        if !custom {
            let (from_text, to_text) = match &range {
                Ok((from, to)) => {
                    let from_text = if from.is_empty() {
                        first_date_raw.to_string()
                    } else {
                        from.clone()
                    };
                    if from_text.is_empty() {
                        (String::new(), String::new())
                    } else {
                        (from_text, to.clone())
                    }
                }
                Err(_) => (String::new(), String::new()),
            };
            if self.filled_range != (from_text.clone(), to_text.clone()) {
                self.form.set_input(window, cx, FROM_INPUT, &from_text);
                self.form.set_input(window, cx, TO_INPUT, &to_text);
                self.filled_range = (from_text, to_text);
            }
        }

        // ---------- 头部 ----------
        let head = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_color(p.text_tertiary)
                            .child(format!("数据范围：{first_display} ~ {last_display}")),
                    )
                    .when_some(refreshed_text(self.refreshed_at), |d, text| {
                        d.child(
                            div()
                                .text_size(px(12.0))
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_tertiary)
                                .child(format!("统计时间：{text}")),
                        )
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("usage-refresh")
                    .label(if self.loading { "刷新中…" } else { "刷新" })
                    .variant(my_gpui_kit::MyButtonVariant::Secondary)
                    .small()
                    .disabled(self.loading)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.refresh(cx));
                            }
                        }
                    }),
            );

        let mut root = div()
            .id("settings-usage-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_6()
            .child(head);

        // ---------- 错误态 / 空态 ----------
        let error_block = |error: String| {
            div()
                .id("usage-error")
                .test_support()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .p_4()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.danger)
                .bg(p.bg_surface)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(p.danger)
                                .child("用量统计失败"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_secondary)
                                .whitespace_normal()
                                .child(error),
                        ),
                )
                .child(
                    my_gpui_kit::MyButton::new("usage-error-refresh")
                        .label("刷新")
                        .variant(my_gpui_kit::MyButtonVariant::Secondary)
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.refresh(cx));
                                }
                            }
                        }),
                )
        };
        if let Some(error) = self.error.clone().filter(|_| !self.loading) {
            return root.child(error_block(error));
        }
        root = root.children(self.range_error.clone().map(|error| {
            my_gpui_kit::MyAlert::new("usage-range-error", error).tone(my_gpui_kit::MyTone::Warning)
        }));
        if stats.is_none() {
            let text = if self.loading {
                "正在统计用量…"
            } else {
                "暂无用量数据（发起一次对话后再来看）"
            };
            return root.child(my_gpui_kit::MyEmpty::new(text.to_string()));
        }
        if buckets.is_empty() {
            return root.child(my_gpui_kit::MyEmpty::new(
                "暂无用量数据（发起一次对话后再来看）".to_string(),
            ));
        }

        // ---------- 概览（全部历史口径） ----------
        let all_dates: Vec<String> = all.iter().map(|bucket| bucket.date.clone()).collect();
        let (streak_current, streak_longest) = usage::streaks_of(&all_dates, today);
        let longest_session = stats
            .map(|s| {
                s.sessions
                    .iter()
                    .map(|session| session.duration_ms)
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let peak = usage::peak_day_total(&all);
        let hit = totals_all.cache_hit_rate().map(|rate| rate * 100.0).unwrap_or(0.0);
        let primary_card = div()
            .when(narrow, |d| d.w_full())
            .when(!narrow, |d| d.w(px(300.0)).flex_shrink_0())
            .flex()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .overflow_hidden()
            .child(div().w(px(3.0)).bg(p.accent).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .px_4()
                    .py_3()
                    .child(div().text_size(px(12.0)).text_color(p.text_tertiary).child("累计 Token"))
                    .child(
                        div()
                            .text_size(px(32.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .font_weight(my_gpui_kit::FontWeight::BOLD)
                            .font_features(tabular_digits())
                            .text_color(p.text_primary)
                            .truncate()
                            .child(tokens_text(totals_all.total)),
                    )
                    .child(div().text_size(px(12.0)).text_color(p.text_tertiary).child("全部历史")),
            );
        let overview_grid = div()
            .flex_1()
            .min_w_0()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .px_4()
            .py_3()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(metric("峰值 Token", "单日最高", tokens_text(peak), &p))
            .child(metric(
                "最长聊天时长",
                "单次会话跨度",
                duration_text(longest_session),
                &p,
            ))
            .child(metric("当前连续天数", "", format!("{streak_current} 天"), &p))
            .child(metric("最长连续天数", "", format!("{streak_longest} 天"), &p))
            .child(metric("缓存命中率", "全部历史", format!("{hit:.1}%"), &p))
            .child(metric("费用", "全部历史", usage::cost_text(totals_all.cost), &p));
        let overview = if narrow {
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(primary_card)
                .child(overview_grid)
        } else {
            div()
                .flex()
                .gap_4()
                .child(primary_card)
                .child(overview_grid)
        };

        // ---------- Token 活动热力图 ----------
        let years = usage::usage_years(first_date_raw, today);
        let year_options: Vec<i32> = years.iter().rev().copied().collect();
        let year = self
            .year
            .filter(|year| years.contains(year))
            .or_else(|| years.last().copied())
            .unwrap_or_else(|| today.year());
        let jan1 = chrono::NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or(today);
        let heat_values = heatmap_values(&all, year);
        let leading = jan1.weekday().num_days_from_monday() as usize;
        let cols = usage::week_columns(&format!("{year}-01-01"), &format!("{year}-12-31")).max(1);
        let avail = self.heat_width.get() - 36.0;
        let (cell, gap) = heat_layout(avail, cols);
        let grid_w = cols as f32 * (cell + gap) - gap;
        let grid_h = 7.0 * (cell + gap) - gap;
        let heat_max = heat_values.iter().copied().max().unwrap_or(0);
        let active_dates: Vec<String> = heat_values
            .iter()
            .enumerate()
            .filter(|(index, value)| *index >= leading && **value > 0)
            .map(|(index, _)| (jan1 + chrono::Duration::days(index as i64 - leading as i64)).to_string())
            .collect();
        let (heat_current, heat_longest) = usage::streaks_of(&active_dates, today);
        let active_days = active_dates.len();
        let year_total: u64 = heat_values.iter().map(|value| *value as u64).sum();

        let year_select = year_options
            .iter()
            .fold(
                my_gpui_kit::MySelect::new("usage-year").placeholder("年份"),
                |select, item| select.option(item.to_string(), item.to_string()),
            )
            .selected(year_options.iter().position(|item| *item == year))
            .on_change({
                let weak = weak.clone();
                let year_options = year_options.clone();
                move |index, _, cx| {
                    let picked = year_options.get(index).copied();
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.year = picked;
                            panel.heat_hover = None;
                            cx.notify();
                        });
                    }
                }
            });

        let grid_bounds: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
        let heat_hover = self.heat_hover.clone();
        let grid_tooltip = heat_hover.as_ref().map(|(index, date, count)| {
            let col = index / 7;
            let row = index % 7;
            let left = (col as f32 * (cell + gap)).min((grid_w - 160.0).max(0.0)).max(0.0);
            let top = row as f32 * (cell + gap) + cell + 4.0;
            div().absolute().left(px(left)).top(px(top)).child(
                tooltip_box(&p).child(format!("{date} · {} tokens", tokens_text(*count as u64))),
            )
        });
        let grid = div()
            .id("usage-heat-grid")
            .relative()
            .w(px(grid_w))
            .h(px(grid_h))
            .aria_label(format!("Token 活动 {year}：有记录天数 {active_days}"))
            .on_mouse_move({
                let weak = weak.clone();
                let bounds_cell = grid_bounds.clone();
                let heat_values = heat_values.clone();
                move |event: &my_gpui_kit::MouseMoveEvent, _, cx| {
                    let next = bounds_cell.get().and_then(|(ox, oy)| {
                        let x = event.position.x.as_f32() - ox;
                        let y = event.position.y.as_f32() - oy;
                        if x < 0.0 || y < 0.0 {
                            return None;
                        }
                        let col = (x / (cell + gap)).floor() as isize;
                        let row = (y / (cell + gap)).floor() as isize;
                        if col < 0 || row < 0 || col >= cols as isize || row >= 7 {
                            return None;
                        }
                        let index = col * 7 + row;
                        if index < leading as isize || index >= heat_values.len() as isize {
                            return None;
                        }
                        let index = index as usize;
                        let date =
                            (jan1 + chrono::Duration::days(index as i64 - leading as i64)).to_string();
                        Some((index, date, heat_values[index]))
                    });
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            if panel.heat_hover.as_ref().map(|hover| hover.0)
                                != next.as_ref().map(|item| item.0)
                            {
                                panel.heat_hover = next;
                                cx.notify();
                            }
                        });
                    }
                }
            })
            .on_hover({
                let weak = weak.clone();
                move |hovered: &bool, _, cx| {
                    if *hovered {
                        return;
                    }
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            if panel.heat_hover.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                }
            })
            .test_support()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(my_gpui_kit::canvas(
                        |_, _, _| (),
                        {
                            let bounds_cell = grid_bounds.clone();
                            move |bounds, (), _, _| {
                                bounds_cell.set(Some((
                                    bounds.origin.x.as_f32(),
                                    bounds.origin.y.as_f32(),
                                )));
                            }
                        },
                    )),
            )
            .child(
                div().flex().gap(px(gap)).children((0..cols).map(|col| {
                    div().flex().flex_col().gap(px(gap)).children((0..7).map(|row| {
                        let index = col * 7 + row;
                        if index < heat_values.len() {
                            div()
                                .size(px(cell))
                                .rounded(px(2.0))
                                .bg(heat_color(heat_level(heat_values[index], heat_max), &p))
                        } else {
                            div().size(px(cell))
                        }
                    }))
                })),
            )
            .children(grid_tooltip);

        let month_axis = div()
            .flex()
            .gap_2()
            .child(div().w(px(28.0)).flex_shrink_0())
            .child(
                div()
                    .relative()
                    .h(px(16.0))
                    .w(px(grid_w))
                    .children((1..=12).map(|month| {
                        let first = chrono::NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(jan1);
                        let offset = (first - jan1).num_days() as usize;
                        let col = (offset + leading) / 7;
                        div()
                            .absolute()
                            .left(px(col as f32 * (cell + gap)))
                            .top_0()
                            .text_size(px(10.0))
                            .text_color(p.text_tertiary)
                            .child(MONTH_LABELS[(month - 1) as usize])
                    })),
            );
        let weekday_col = div()
            .relative()
            .w(px(28.0))
            .h(px(grid_h))
            .flex_shrink_0()
            .children(WEEKDAY_LABELS.iter().map(|(row, label)| {
                div()
                    .absolute()
                    .top(px(*row as f32 * (cell + gap)))
                    .left_0()
                    .text_size(px(10.0))
                    .text_color(p.text_tertiary)
                    .child(*label)
            }));
        let heat_stat = |label: &str, value: String| {
            div()
                .flex()
                .items_baseline()
                .gap_1()
                .child(div().text_size(px(12.0)).text_color(p.text_tertiary).child(label.to_string()))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .font_features(tabular_digits())
                        .text_color(p.text_primary)
                        .child(value),
                )
        };
        let heat_stats_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(heat_stat("区间用量：", format!("{} tokens", tokens_text(year_total))))
                    .child(heat_stat("有记录天数：", active_days.to_string()))
                    .child(heat_stat("最长连续：", format!("{heat_longest} 天")))
                    .child(heat_stat("最近连续：", format!("{heat_current} 天"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(10.0))
                    .text_color(p.text_tertiary)
                    .child("少")
                    .children(
                        (0..=4u8)
                            .map(|level| div().size(px(10.0)).rounded(px(2.0)).bg(heat_color(level, &p))),
                    )
                    .child("多"),
            );
        let heat_measure = div().w_full().h(px(1.0)).child(my_gpui_kit::canvas(
            |_, _, _| (),
            {
                let width = self.heat_width.clone();
                let weak = weak.clone();
                move |bounds, (), _, cx| {
                    let measured = bounds.size.width.as_f32();
                    if (width.get() - measured).abs() > 0.5 {
                        width.set(measured);
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    }
                }
            },
        ));
        let heat_card = card(&p)
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .child(heat_measure)
            .child(
                div().w_full().overflow_x_scrollbar().child(
                    div()
                        .w(px(28.0 + 8.0 + grid_w))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(month_axis)
                        .child(div().flex().gap_2().child(weekday_col).child(grid)),
                ),
            )
            .child(heat_stats_row);
        let heat_section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("Token 活动"),
                    )
                    .child(div().w(px(108.0)).child(year_select)),
            )
            .child(heat_card);

        // ---------- 时间范围 + Token 构成 ----------
        let span_control = my_gpui_kit::MySegmented::new(
            "usage-span",
            SPANS.iter().map(|(label, _)| *label).chain(["自定义"]),
        )
        .selected(self.span)
        .on_change({
            let weak = weak.clone();
            move |index, window, cx| {
                if let Some(panel) = weak.upgrade() {
                    panel.update(cx, |panel, cx| {
                        panel.span = index;
                        panel.range_error = None;
                        panel.trend_hover = None;
                        if index == CUSTOM_SPAN {
                            if let Some((from, to)) = panel.custom.clone() {
                                panel.form.set_input(window, cx, FROM_INPUT, &from);
                                panel.form.set_input(window, cx, TO_INPUT, &to);
                                panel.filled_range = (from, to);
                            } else {
                                panel.filled_range = (String::new(), String::new());
                            }
                        } else {
                            panel.filled_range = (String::new(), String::new());
                        }
                        cx.notify();
                    });
                }
            }
        });
        let mut range_bar = div()
            .flex()
            .items_center()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child("时间范围"),
            )
            .child(span_control)
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().w(px(120.0)).child(
                            my_gpui_kit::MyInput::new(&from_input)
                                .id(FROM_INPUT)
                                .placeholder("起始 YYYY-MM-DD")
                                .disabled(!custom),
                        ),
                    )
                    .child(div().text_size(px(12.0)).text_color(p.text_tertiary).child("至"))
                    .child(
                        div().w(px(120.0)).child(
                            my_gpui_kit::MyInput::new(&to_input)
                                .id(TO_INPUT)
                                .placeholder("结束 YYYY-MM-DD")
                                .disabled(!custom),
                        ),
                    ),
            );
        if custom {
            range_bar = range_bar.child(
                my_gpui_kit::MyButton::new("usage-range-apply")
                    .label("应用")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    let from = panel.form.input_value(cx, FROM_INPUT);
                                    let to = panel.form.input_value(cx, TO_INPUT);
                                    match resolve_range(CUSTOM_SPAN, &from, &to, today) {
                                        Ok(range) => {
                                            panel.custom = Some(range);
                                            panel.range_error = None;
                                            panel.trend_hover = None;
                                        }
                                        Err(error) => {
                                            panel.custom = None;
                                            panel.range_error = Some(error);
                                        }
                                    }
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );
        }

        let comp_sum =
            tokens.input + tokens.output + tokens.cache_read + tokens.cache_write;
        let comp_item = |label: &str,
                         value: String,
                         percent: String,
                         color: my_gpui_kit::Hsla|
         -> my_gpui_kit::Div {
            div()
                .w(px(190.0))
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.0)).rounded_full().bg(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(p.text_secondary)
                        .truncate()
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_color(p.text_primary)
                        .child(value),
                )
                .child(
                    div()
                        .w(px(48.0))
                        .text_right()
                        .text_size(px(12.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_color(p.text_tertiary)
                        .child(percent),
                )
        };
        let composition_card = card(&p)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .child(
                div()
                    .w(px(180.0))
                    .flex_shrink_0()
                    .flex()
                    .items_baseline()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .font_weight(my_gpui_kit::FontWeight::BOLD)
                            .font_features(tabular_digits())
                            .text_color(p.text_primary)
                            .child(tokens_text(tokens.total)),
                    )
                    .child(div().text_size(px(12.0)).text_color(p.text_tertiary).child("tokens")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(190.0))
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(comp_item(
                        "输入",
                        tokens_text(tokens.input),
                        percent_text(share_percent(tokens.input, comp_sum)),
                        series_color(0, &p, accent_hue),
                    ))
                    .child(comp_item(
                        "输出",
                        tokens_text(tokens.output),
                        percent_text(share_percent(tokens.output, comp_sum)),
                        series_color(1, &p, accent_hue),
                    ))
                    .child(comp_item(
                        "缓存读",
                        tokens_text(tokens.cache_read),
                        percent_text(share_percent(tokens.cache_read, comp_sum)),
                        series_color(2, &p, accent_hue),
                    ))
                    .child(comp_item(
                        "缓存写",
                        tokens_text(tokens.cache_write),
                        percent_text(share_percent(tokens.cache_write, comp_sum)),
                        series_color(3, &p, accent_hue),
                    ))
                    .child(comp_item(
                        "思维链 Token",
                        tokens_text(tokens.reasoning),
                        String::new(),
                        p.text_disabled,
                    ))
                    .child(comp_item(
                        "消息数",
                        format_int(tokens.messages),
                        String::new(),
                        p.text_disabled,
                    )),
            );
        let range_section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(card(&p).child(range_bar))
            .child(
                div()
                    .mt_2()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child("Token 构成"),
            )
            .child(composition_card)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.text_tertiary)
                    .child("按类别拆分所选区间的 token；缓存读占比高说明重复上下文被有效复用。"),
            );

        // ---------- 每日 Token 趋势 ----------
        let from_label = match &range {
            Ok((from, _)) => {
                if from.is_empty() {
                    if first_date_raw.is_empty() {
                        "—".to_string()
                    } else {
                        first_date_raw.to_string()
                    }
                } else {
                    from.clone()
                }
            }
            Err(_) => "—".to_string(),
        };
        let to_label = match &range {
            Ok((_, to)) => to.clone(),
            Err(_) => "—".to_string(),
        };
        let dates: Vec<String> = match &range {
            Ok((from, to)) => {
                let start = if from.is_empty() { first_date_raw } else { from.as_str() };
                if start.is_empty() {
                    Vec::new()
                } else {
                    usage::day_keys(start, to)
                }
            }
            Err(_) => Vec::new(),
        };
        let trend_empty = dates.is_empty() || scoped.is_empty();
        let trend_section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("每日 Token 趋势"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_color(p.text_tertiary)
                            .child(format!("{from_label} ~ {to_label}")),
                    ),
            )
            .child(if trend_empty {
                div().child(
                    my_gpui_kit::MyEmpty::new("该时间范围内没有用量记录".to_string()).compact(true),
                )
            } else {
                let series = usage::daily_model_series(&scoped, &dates, TREND_LIMIT);
                let totals = usage::daily_totals(&scoped, &dates);
                let n = dates.len();
                let raw_max = totals.iter().copied().max().unwrap_or(0) as f32;
                let (axis_max, axis_splits) = nice_axis(raw_max);
                let trend_legend = div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .text_size(px(11.0))
                    .text_color(p.text_secondary)
                    .children(series.iter().enumerate().map(|(index, (model, _))| {
                        let name = if model == usage::USAGE_OTHER_KEY {
                            "其他".to_string()
                        } else {
                            usage::model_short_name(model)
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .rounded_full()
                                    .bg(series_color(index, &p, accent_hue)),
                            )
                            .child(name)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().size(px(8.0)).rounded_full().bg(p.text_primary))
                            .child("日总量"),
                    );
                let trend_bounds = self.trend_bounds.clone();
                let trend_series: Vec<(my_gpui_kit::Hsla, Vec<f32>)> = series
                    .iter()
                    .enumerate()
                    .map(|(index, (_, values))| {
                        (
                            series_color(index, &p, accent_hue),
                            values.iter().map(|value| *value as f32).collect(),
                        )
                    })
                    .collect();
                let totals_f: Vec<f32> = totals.iter().map(|value| *value as f32).collect();
                let grid_color = p.border_subtle;
                let total_color = p.text_primary;
                let plot = div()
                    .id("usage-trend-plot")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .on_mouse_move({
                        let weak = weak.clone();
                        let bounds_cell = trend_bounds.clone();
                        move |event: &my_gpui_kit::MouseMoveEvent, _, cx| {
                            let next = bounds_cell.get().and_then(|(ox, _, width)| {
                                if width <= 0.0 || n == 0 {
                                    return None;
                                }
                                let x = event.position.x.as_f32() - ox;
                                let index = if n == 1 {
                                    0isize
                                } else {
                                    ((x / width) * (n - 1) as f32).round() as isize
                                }
                                .clamp(0, n as isize - 1) as usize;
                                Some(index)
                            });
                            if let Some(panel) = weak.upgrade() {
                                panel.update(cx, |panel, cx| {
                                    if panel.trend_hover != next {
                                        panel.trend_hover = next;
                                        cx.notify();
                                    }
                                });
                            }
                        }
                    })
                    .on_hover({
                        let weak = weak.clone();
                        move |hovered: &bool, _, cx| {
                            if *hovered {
                                return;
                            }
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        if panel.trend_hover.take().is_some() {
                                            cx.notify();
                                        }
                                    });
                                }
                            }
                        })
                        .test_support()
                        .child(div().absolute().top_0().left_0().size_full().child(my_gpui_kit::canvas(
                        |_, _, _| (),
                        {
                            let bounds_cell = trend_bounds.clone();
                            move |bounds, (), window, _| {
                                let (ox, oy) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
                                let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                                bounds_cell.set(Some((ox, oy, width)));
                                let x_at = |index: usize| {
                                    if n > 1 {
                                        width * index as f32 / (n - 1) as f32
                                    } else {
                                        width / 2.0
                                    }
                                };
                                let y_at = |value: f32| height * (1.0 - value / axis_max);
                                for k in 1..axis_splits {
                                    let y = height * (1.0 - k as f32 / axis_splits as f32);
                                    let mut line = my_gpui_kit::PathBuilder::stroke(px(1.0));
                                    line.move_to(my_gpui_kit::point(px(0.0), px(y)));
                                    line.line_to(my_gpui_kit::point(px(width), px(y)));
                                    if let Ok(path) = line.build() {
                                        window.paint_path(path, grid_color);
                                    }
                                }
                                let draw_series =
                                    |window: &mut Window, values: &[f32], color: my_gpui_kit::Hsla| {
                                        if values.is_empty() {
                                            return;
                                        }
                                        if values.len() == 1 {
                                            let (x, y) = (x_at(0), y_at(values[0]));
                                            window.paint_quad(my_gpui_kit::fill(
                                                my_gpui_kit::Bounds::new(
                                                    my_gpui_kit::point(px(x - 4.0), px(y - 4.0)),
                                                    my_gpui_kit::size(px(8.0), px(8.0)),
                                                ),
                                                color,
                                            ));
                                            return;
                                        }
                                        let points: Vec<my_gpui_kit::Point<my_gpui_kit::Pixels>> = values
                                            .iter()
                                            .enumerate()
                                            .map(|(index, value)| {
                                                my_gpui_kit::point(px(x_at(index)), px(y_at(*value)))
                                            })
                                            .collect();
                                        let mut path = my_gpui_kit::PathBuilder::stroke(px(2.0));
                                        path.move_to(points[0]);
                                        for index in 1..points.len() - 1 {
                                            let mid = my_gpui_kit::point(
                                                px((points[index].x.as_f32()
                                                    + points[index + 1].x.as_f32())
                                                    / 2.0),
                                                px((points[index].y.as_f32()
                                                    + points[index + 1].y.as_f32())
                                                    / 2.0),
                                            );
                                            path.curve_to(mid, points[index]);
                                        }
                                        path.line_to(points[points.len() - 1]);
                                        if let Ok(path) = path.build() {
                                            window.paint_path(path, color);
                                        }
                                    };
                                for (color, values) in &trend_series {
                                    draw_series(window, values, *color);
                                }
                                draw_series(window, &totals_f, total_color);
                            }
                        },
                    )));
                let trend_tooltip = self.trend_hover.filter(|index| *index < n).map(|index| {
                    let width = trend_bounds.get().map(|(_, _, width)| width).unwrap_or(0.0);
                    let x = if n > 1 {
                        width * index as f32 / (n - 1) as f32
                    } else {
                        width / 2.0
                    };
                    let left = (x + 8.0).min((width - 220.0).max(0.0)).max(0.0);
                    let mut rows: Vec<(String, u64, my_gpui_kit::Hsla)> = series
                        .iter()
                        .enumerate()
                        .filter_map(|(row_index, (model, values))| {
                            let value = values.get(index).copied().unwrap_or(0);
                            if value == 0 {
                                return None;
                            }
                            let name = if model == usage::USAGE_OTHER_KEY {
                                "其他".to_string()
                            } else {
                                usage::model_short_name(model)
                            };
                            Some((name, value, series_color(row_index, &p, accent_hue)))
                        })
                        .collect();
                    rows.sort_by(|a, b| b.1.cmp(&a.1));
                    let mut box_div = tooltip_box(&p)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .whitespace_normal()
                        .child(
                            div()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child(format!(
                                    "{} - {} tokens",
                                    day_label(&dates[index]),
                                    tokens_text(totals[index])
                                )),
                        );
                    for (name, value, color) in rows {
                        box_div = box_div.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(8.0)).rounded_full().bg(color))
                                .child(name)
                                .child(
                                    div()
                                        .font_family(crate::MONO_FONT_FAMILY)
                                        .child(format!("{} tokens", tokens_text(value))),
                                ),
                        );
                    }
                    div().absolute().left(px(left)).top(px(8.0)).child(box_div)
                });
                let y_axis = div()
                    .w(px(44.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .items_end()
                    .children((0..=axis_splits).map(|k| {
                        let value = axis_max * (axis_splits - k) as f32 / axis_splits as f32;
                        div()
                            .text_size(px(10.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_color(p.text_tertiary)
                            .child(format_token_count(value.round() as i64))
                    }));
                let plot_row = div()
                    .flex()
                    .gap_2()
                    .h(px(280.0))
                    .child(y_axis)
                    .child(plot);
                let x_labels = if n == 1 {
                    div()
                        .flex()
                        .justify_center()
                        .text_size(px(10.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_color(p.text_tertiary)
                        .child(dates[0].get(5..).unwrap_or("").to_string())
                } else {
                    let width = trend_bounds.get().map(|(_, _, width)| width).unwrap_or(0.0);
                    let fitted = if width > 0.0 {
                        ((width / 48.0).floor() as usize).clamp(2, 8)
                    } else {
                        7
                    };
                    let label_count = fitted.min(n).max(2);
                    let mut indices: Vec<usize> = (0..label_count)
                        .map(|k| k * (n - 1) / (label_count - 1))
                        .collect();
                    indices.sort_unstable();
                    indices.dedup();
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(10.0))
                        .font_family(crate::MONO_FONT_FAMILY)
                        .text_color(p.text_tertiary)
                        .children(indices.into_iter().map(|index| {
                            div().child(dates[index].get(5..).unwrap_or("").to_string())
                        }))
                };
                let x_row = div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(44.0)).flex_shrink_0())
                    .child(x_labels.flex_1().min_w_0());
                card(&p)
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(trend_legend)
                    .child(plot_row)
                    .child(x_row)
                    .children(trend_tooltip)
            });

        // ---------- 模型用量 / 供应商用量 ----------
        let model_rows = usage::fold_pivot_rows(
            usage::pivot(&scoped, UsageDimension::Model, "未知模型", None),
            5,
            "其他",
        );
        let provider_rows = usage::pivot(
            &scoped,
            UsageDimension::Provider,
            "未知供应商",
            Some(&self.provider_aliases),
        );
        let donut_section = div()
            .flex()
            .flex_wrap()
            .gap_4()
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w(px(320.0))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("模型用量"),
                    )
                    .child(card(&p).px_3().py_2().child(donut(
                        "usage-donut-model",
                        &model_rows,
                        tokens.total,
                        &p,
                        accent_hue,
                        narrow,
                        self.model_hover.as_ref(),
                        &weak,
                        true,
                    ))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(320.0))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("供应商用量"),
                    )
                    .child(card(&p).px_3().py_2().child(donut(
                        "usage-donut-provider",
                        &provider_rows,
                        tokens.total,
                        &p,
                        accent_hue,
                        narrow,
                        self.provider_hover.as_ref(),
                        &weak,
                        false,
                    ))),
            );

        // ---------- 项目用量 ----------
        let project_rows = usage::pivot(&scoped, UsageDimension::Project, "未知项目", None);
        let tag = |label: &str| {
            div()
                .flex_shrink_0()
                .px_2()
                .rounded(px(4.0))
                .bg(p.bg_elevated)
                .text_size(px(10.0))
                .text_color(p.text_tertiary)
                .child(label.to_string())
        };
        let num = |width: f32, text: String, muted: bool| {
            div()
                .w(px(width))
                .flex_shrink_0()
                .text_right()
                .text_size(px(12.0))
                .font_family(crate::MONO_FONT_FAMILY)
                .when(muted, |d| d.text_color(p.text_secondary))
                .when(!muted, |d| d.text_color(p.text_primary))
                .child(text)
        };
        let project_table = if project_rows.is_empty() {
            div()
                .py_6()
                .flex()
                .justify_center()
                .text_size(px(12.0))
                .text_color(p.text_tertiary)
                .child("该时间范围内没有用量记录")
        } else {
            let header = div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .bg(p.bg_elevated)
                .text_size(px(12.0))
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.text_tertiary)
                .child(div().flex_1().min_w_0().child("项目"))
                .child(div().w(px(90.0)).flex_shrink_0().text_right().child("总量"))
                .child(div().w(px(70.0)).flex_shrink_0().text_right().child("输入"))
                .child(div().w(px(70.0)).flex_shrink_0().text_right().child("输出"))
                .child(div().w(px(80.0)).flex_shrink_0().text_right().child("缓存读"))
                .child(div().w(px(80.0)).flex_shrink_0().text_right().child("缓存写"))
                .child(div().w(px(70.0)).flex_shrink_0().text_right().child("消息"))
                .child(div().w(px(130.0)).flex_shrink_0().child("占比"));
            div()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .overflow_hidden()
                .child(
                    div().overflow_x_scrollbar().child(
                        div()
                            .min_w(px(720.0))
                            .flex()
                            .flex_col()
                            .child(header)
                            .children(project_rows.iter().enumerate().map(|(index, row)| {
                                let archived_project = self.archived_projects.contains(&row.key);
                                div()
                                    .id(format!("usage-project-row-{index}"))
                                    .test_support()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(p.border_subtle)
                                    .hover(|style| style.bg(p.accent_subtle))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(12.0))
                                                            .text_color(p.text_primary)
                                                            .child(row.label.clone()),
                                                    )
                                                    .when(archived_project, |d| d.child(tag("已归档")))
                                                    .when(
                                                        !archived_project && row.archived,
                                                        |d| d.child(tag("含已删除会话")),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .max_w(px(320.0))
                                                    .truncate()
                                                    .text_size(px(10.0))
                                                    .font_family(crate::MONO_FONT_FAMILY)
                                                    .text_color(p.text_tertiary)
                                                    .child(row.hint.clone()),
                                            ),
                                    )
                                    .child(num(90.0, tokens_text(row.tokens.total), false))
                                    .child(num(70.0, tokens_text(row.tokens.input), true))
                                    .child(num(70.0, tokens_text(row.tokens.output), true))
                                    .child(num(80.0, tokens_text(row.tokens.cache_read), true))
                                    .child(num(80.0, tokens_text(row.tokens.cache_write), true))
                                    .child(num(70.0, format_int(row.tokens.messages), true))
                                    .child(
                                        div()
                                            .w(px(130.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .w(px(72.0))
                                                    .h(px(6.0))
                                                    .rounded(px(999.0))
                                                    .bg(p.bg_elevated)
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(px(72.0 * row.percent.clamp(2.0, 100.0) as f32 / 100.0))
                                                            .bg(p.accent),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .font_family(crate::MONO_FONT_FAMILY)
                                                    .text_color(p.text_tertiary)
                                                    .child(format!("{:.1}%", row.percent)),
                                            ),
                                    )
                            })),
                    ),
                )
        };
        let project_section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("项目用量"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_color(p.text_tertiary)
                            .child(format!("共 {} 个项目", project_rows.len())),
                    ),
            )
            .child(project_table);

        root = root
            .child(overview)
            .child(heat_section)
            .child(range_section)
            .child(trend_section)
            .child(donut_section)
            .child(project_section);
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 快捷区间与自定义区间校验() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        assert_eq!(
            resolve_range(1, "", "", today).unwrap(),
            ("2026-03-09".into(), "2026-03-15".into())
        );
        assert_eq!(resolve_range(4, "", "", today).unwrap().0, "");
        assert!(resolve_range(CUSTOM_SPAN, "2026-03-01", "2026-03-05", today).is_ok());
        assert_eq!(
            resolve_range(CUSTOM_SPAN, "2026-03-05", "2026-03-01", today).unwrap_err(),
            "起始日期不能晚于结束日期"
        );
        assert!(resolve_range(CUSTOM_SPAN, "03-01", "2026-03-05", today)
            .unwrap_err()
            .contains("YYYY-MM-DD"));
    }

    #[test]
    fn 时长文案与千分位() {
        assert_eq!(duration_text(0), "0 分钟");
        assert_eq!(duration_text(30 * 60_000), "30 分钟");
        assert_eq!(duration_text(90 * 60_000), "1 小时 30 分钟");
        assert_eq!(duration_text((24 * 60 + 5) * 60_000), "1 天");
        assert_eq!(format_int(0), "0");
        assert_eq!(format_int(1234), "1,234");
        assert_eq!(format_int(1_234_567), "1,234,567");
        assert_eq!(day_label("2026-01-02"), "1月2日");
        assert_eq!(day_label("bad"), "bad");
    }

    #[test]
    fn 热力图分级与格子布局() {
        assert_eq!(heat_level(0, 10), 0);
        assert_eq!(heat_level(1, 10), 1);
        assert_eq!(heat_level(5, 10), 2);
        assert_eq!(heat_level(8, 10), 4);
        assert_eq!(heat_level(10, 10), 4);
        assert_eq!(heat_level(1, 1), 4);
        // 宽屏：gap 3，cell 上限 12（800 时 11.65）
        let (cell, gap) = heat_layout(800.0, 53);
        assert!((cell - 11.65).abs() < 0.02, "cell={cell}");
        assert_eq!(gap, 3.0);
        // 窄屏：先压格子到 6 以下再收 gap 到 1（400 时 6.07）
        let (cell, gap) = heat_layout(400.0, 53);
        assert!((cell - 6.07).abs() < 0.02, "cell={cell}");
        assert_eq!(gap, 1.0);
        assert_eq!(heat_layout(0.0, 53), (12.0, 3.0));
    }

    #[test]
    fn 坐标轴刻度取整() {
        let (axis, splits) = nice_axis(0.0);
        assert!((axis - 1.0).abs() < 0.01 && splits == 2);
        let (axis, splits) = nice_axis(37.0);
        assert!((axis - 40.0).abs() < 0.01 && splits == 4);
        let (axis, splits) = nice_axis(1200.0);
        assert!((axis - 1500.0).abs() < 0.01 && splits == 3);
        let (axis, splits) = nice_axis(800.0);
        assert!((axis - 800.0).abs() < 0.01 && splits == 4);
    }

    #[test]
    fn 热力图整年对齐() {
        let buckets = [UsageBucket {
            date: "2026-01-01".into(),
            total: 7,
            ..UsageBucket::default()
        }];
        let refs = buckets.iter().collect::<Vec<_>>();
        // 2026-01-01 是周四：前面补 3 个零
        let values = heatmap_values(&refs, 2026);
        assert_eq!(values.len(), 3 + 365);
        assert_eq!(&values[..3], &[0, 0, 0]);
        assert_eq!(values[3], 7);
    }

    #[my_gpui_kit::test]
    fn 统计页渲染主内容与空态(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::component::Root;
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::usage::UsageSession;

        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "gpui-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let day = today().to_string();
        let stats = UsageStats {
            buckets: vec![UsageBucket {
                date: day.clone(),
                model: "deepseek-v4.1-flash".into(),
                provider: "deepseek".into(),
                project: "F:\\proj".into(),
                input: 10,
                output: 5,
                cache_read: 20,
                cache_write: 2,
                reasoning: 1,
                total: 37,
                cost: 0.5,
                messages: 3,
                archived: false,
            }],
            sessions: vec![UsageSession {
                id: "s1".into(),
                project: "F:\\proj".into(),
                date: day.clone(),
                started_at: 0,
                ended_at: 60_000,
                duration_ms: 60_000,
                total: 37,
                messages: 3,
            }],
            first_date: day.clone(),
            last_date: day,
        };
        cx.update(|app| my_gpui_kit::init(app));
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let panel = cx.new(|_| {
                    let mut panel = UsagePanel::new(&dirs);
                    panel.stats = Some(stats);
                    panel
                });
                Root::new(panel, window, cx)
            })
            .into();
        cx.update(|app| my_gpui_kit::init(app));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("settings-usage-panel").is_some());
            assert!(window.try_find("usage-heat-grid").is_some());
            assert!(window.try_find("usage-trend-plot").is_some());
            assert!(window.try_find("usage-donut-model").is_some());
            assert!(window.try_find("usage-donut-provider").is_some());
            assert!(window.try_find("usage-project-row-0").is_some());
        })
        .unwrap();

        let empty_window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let panel = cx.new(|_| UsagePanel::new(&dirs));
                Root::new(panel, window, cx)
            })
            .into();
        cx.run_until_parked();
        cx.update_window(empty_window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(empty_window, |_, window, _| {
            assert!(window.try_find("settings-usage-panel").is_some());
            assert!(window.try_find("usage-heat-grid").is_none());
        })
        .unwrap();
    }
}

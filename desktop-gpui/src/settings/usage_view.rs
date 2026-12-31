//! 使用统计页：概览、整年热力图、区间构成与趋势、分模型 / 供应商 / 项目明细。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, tabular_digits, Context, InteractiveElement as _,
    IntoElement, MyProgress, ParentElement as _, Render, SharedString, Styled as _,
    TestSupportExt as _, Window,
};
use chrono::Datelike;
use omp_core::host::AppDirs;
use omp_core::turn_stats::format_token_count;
use omp_core::usage::{self as usage, UsageBucket, UsageDimension, UsagePivotRow, UsageStats};

use super::form::FormState;

/// 区间快捷项：(档位, 文案, 天数)；天数 0 表示无下界。
const SPANS: [(&str, u32); 5] = [("1 天", 1), ("7 天", 7), ("30 天", 30), ("90 天", 90), ("全部", 0)];
const CUSTOM_SPAN: usize = SPANS.len();
/// 自定义区间两个输入框的 id。
const FROM_INPUT: &str = "usage-range-from";
const TO_INPUT: &str = "usage-range-to";
/// 趋势图最多画多少条模型曲线，其余并入「其他」。
const TREND_LIMIT: usize = 8;

const SERIES_COLORS: [u32; 7] = [0x3b82f6, 0x22c55e, 0xf59e0b, 0x8b5cf6, 0xef4444, 0x06b6d4, 0xec4899];

fn series_color(index: usize) -> my_gpui_kit::Hsla {
    my_gpui_kit::rgb(SERIES_COLORS[index % SERIES_COLORS.len()]).into()
}

fn tokens_text(value: u64) -> String {
    format_token_count(value as i64)
}

fn percent_text(percent: f64) -> String {
    format!("{percent:.1}%")
}

/// 区间与热力图按本地日历日计算。
fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// 解析区间：`span < CUSTOM_SPAN` 取快捷档，否则两个输入都必须是合法日期且起 ≤ 止。
fn resolve_range(span: usize, from: &str, to: &str, today: chrono::NaiveDate) -> Result<(String, String), String> {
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

fn duration_text(ms: i64) -> String {
    if ms <= 0 {
        return "—".to_string();
    }
    let minutes = ms / 60_000;
    let (days, hours) = (minutes / 1440, minutes % 1440 / 60);
    let rest = minutes % 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("{hours} 小时 {rest} 分钟")
    } else {
        format!("{rest} 分钟")
    }
}

/// 某一年整年、周一起算对齐的每日用量（年初前补零到所在周的周一）。
fn heatmap_values(buckets: &[&UsageBucket], year: i32) -> Vec<u32> {
    let start = chrono::NaiveDate::from_ymd_opt(year, 1, 1).expect("1 月 1 日必然合法");
    let end = chrono::NaiveDate::from_ymd_opt(year, 12, 31).expect("12 月 31 日必然合法");
    let dates = usage::day_keys(&start.to_string(), &end.to_string());
    let mut values = vec![0u32; start.weekday().num_days_from_monday() as usize];
    values.extend(usage::daily_totals(buckets, &dates).into_iter().map(|value| value.min(u32::MAX as u64) as u32));
    values
}

/// 折线图：每个序列一条曲线，纵轴上限取全部序列的最大值。
fn trend_chart(series: &[(String, Vec<u64>)], first_date: &str, last_date: &str) -> impl IntoElement {
    let series: Vec<(my_gpui_kit::Hsla, Vec<f32>)> = series
        .iter()
        .enumerate()
        .map(|(index, (_, values))| (series_color(index), values.iter().map(|value| *value as f32).collect()))
        .collect();
    let max = series
        .iter()
        .flat_map(|(_, values)| values.iter().copied())
        .fold(1.0f32, f32::max);
    div()
        .id("usage-trend")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .h(px(180.0))
                .child(my_gpui_kit::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let (left, top) = (bounds.origin.x.as_f32() + 8.0, bounds.origin.y.as_f32() + 8.0);
                        let (width, height) = (bounds.size.width.as_f32() - 16.0, bounds.size.height.as_f32() - 16.0);
                        let points = |values: &[f32]| -> Vec<my_gpui_kit::Point<_>> {
                            let step = if values.len() > 1 { width / (values.len() - 1) as f32 } else { 0.0 };
                            values
                                .iter()
                                .enumerate()
                                .map(|(index, value)| {
                                    my_gpui_kit::point(
                                        px(if values.len() > 1 { left + step * index as f32 } else { left + width / 2.0 }),
                                        px(top + height * (1.0 - value / max)),
                                    )
                                })
                                .collect()
                        };
                        let mut baseline = my_gpui_kit::PathBuilder::stroke(px(1.0));
                        baseline.move_to(my_gpui_kit::point(px(left), px(top + height)));
                        baseline.line_to(my_gpui_kit::point(px(left + width), px(top + height)));
                        let gray: my_gpui_kit::Hsla = my_gpui_kit::rgb(0x808080).into();
                        if let Ok(path) = baseline.build() {
                            window.paint_path(path, gray);
                        }
                        for (color, values) in &series {
                            let points = points(values);
                            let Some(first) = points.first().copied() else {
                                continue;
                            };
                            let mut path = my_gpui_kit::PathBuilder::stroke(px(1.5));
                            path.move_to(first);
                            for point in points.iter().skip(1) {
                                path.line_to(*point);
                            }
                            if let Ok(path) = path.build() {
                                window.paint_path(path, *color);
                            }
                        }
                    },
                )),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_xs()
                .child(format!("{} → {}", first_date, last_date))
                .child(format!("纵轴上限 {} tokens", tokens_text(max as u64))),
        )
}

/// 环形图 + 中心文字 + 图例。
fn donut(id: &'static str, rows: &[UsagePivotRow], p: my_gpui_kit::theme::Palette) -> impl IntoElement {
    let grand: u64 = rows.iter().map(|row| row.tokens.total).sum();
    let shares: Vec<(f32, my_gpui_kit::Hsla)> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let share = if grand == 0 { 0.0 } else { row.tokens.total as f32 / grand as f32 };
            // 单段占满时首尾重合画不出弧，留出一点缝隙
            (share.min(0.9999), series_color(index))
        })
        .collect();
    let total = if grand == 0 {
        "—".to_string()
    } else {
        tokens_text(grand)
    };
    div()
        .id(id)
        .test_support()
        .flex()
        .items_center()
        .gap_6()
        .child(
            div()
                .relative()
                .w(px(150.0))
                .h(px(150.0))
                .flex_shrink_0()
                .child(my_gpui_kit::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let center = my_gpui_kit::point(
                            px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0),
                            px(bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0),
                        );
                        let radius = 62.0;
                        let mut start = -std::f32::consts::FRAC_PI_2;
                        for (share, color) in &shares {
                            if *share <= 0.0 {
                                continue;
                            }
                            let end = start + std::f32::consts::TAU * *share;
                            let at = |angle: f32| {
                                my_gpui_kit::point(
                                    px(center.x.as_f32() + radius * angle.cos()),
                                    px(center.y.as_f32() + radius * angle.sin()),
                                )
                            };
                            let mut path = my_gpui_kit::PathBuilder::stroke(px(18.0));
                            path.move_to(at(start));
                            path.arc_to(
                                my_gpui_kit::point(px(radius), px(radius)),
                                px(0.0),
                                *share > 0.5,
                                true,
                                at(end),
                            );
                            if let Ok(path) = path.build() {
                                window.paint_path(path, *color);
                            }
                            start = end;
                        }
                    },
                ))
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
                        .child(div().text_lg().font_weight(my_gpui_kit::FontWeight::SEMIBOLD).font_features(tabular_digits()).child(total))
                        .child(div().text_xs().text_color(p.text_secondary).child("tokens")),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .flex_1()
                .children(rows.iter().enumerate().map(|(index, row)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(series_color(index)))
                        .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
                        .child(div().text_color(p.text_secondary).font_features(tabular_digits()).child(format!("{} · {}", tokens_text(row.tokens.total), percent_text(row.percent))))
                })),
        )
}

/// 分项目明细表（纯 div 行，列头 + 数据行）。
fn project_table(rows: &[UsagePivotRow], p: my_gpui_kit::theme::Palette) -> impl IntoElement {
    let columns: [(&str, f32); 7] = [
        ("项目", 240.0),
        ("总量", 90.0),
        ("输入", 80.0),
        ("输出", 80.0),
        ("缓存读", 80.0),
        ("缓存写", 80.0),
        ("消息", 70.0),
    ];
    let cell = |width: f32, text: String, muted: bool, right: bool| {
        div()
            .w(px(width))
            .flex_shrink_0()
            .text_sm()
            .font_features(tabular_digits())
            .when(muted, |cell| cell.text_color(p.text_secondary))
            .when(right, |cell| cell.text_right())
            .child(text)
    };
    let header = div()
        .flex()
        .gap_2()
        .text_xs()
        .text_color(p.text_secondary)
        .children(columns.iter().map(|(title, width)| cell(*width, title.to_string(), false, false)))
        .child(cell(70.0, "占比".to_string(), false, true));
    div()
        .id("usage-projects")
        .test_support()
        .flex()
        .flex_col()
        .gap_1()
        .child(header)
        .children(rows.iter().map(|row| {
            let t = &row.tokens;
            let mut name = div().w(px(240.0)).flex_shrink_0().flex().flex_col().min_w_0().child(
                div().text_sm().truncate().child(row.label.clone()),
            );
            if !row.hint.is_empty() {
                name = name.child(div().text_xs().text_color(p.text_secondary).truncate().child(row.hint.clone()));
            }
            let mut tags = String::new();
            if row.archived {
                tags.push_str("含已删除会话");
            }
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(name)
                .child(cell(90.0, tokens_text(t.total), false, true))
                .child(cell(80.0, tokens_text(t.input), true, true))
                .child(cell(80.0, tokens_text(t.output), true, true))
                .child(cell(80.0, tokens_text(t.cache_read), true, true))
                .child(cell(80.0, tokens_text(t.cache_write), true, true))
                .child(cell(70.0, t.messages.to_string(), true, true))
                .child(cell(70.0, percent_text(row.percent), false, true))
                .when(!tags.is_empty(), |line| {
                    line.child(div().text_xs().text_color(p.warning_text).child(tags))
                })
        }))
}

/// 区间构成：输入 / 输出 / 缓存读 / 缓存写 的分段进度条 + 明细。
fn composition(tokens: &usage::UsageTokens, p: my_gpui_kit::theme::Palette) -> impl IntoElement {
    let parts: [(&str, u64, my_gpui_kit::Hsla, my_gpui_kit::MyTone); 4] = [
        ("输入", tokens.input, p.info, my_gpui_kit::MyTone::Info),
        ("输出", tokens.output, p.success, my_gpui_kit::MyTone::Success),
        ("缓存读", tokens.cache_read, p.warning, my_gpui_kit::MyTone::Warning),
        ("缓存写", tokens.cache_write, p.accent, my_gpui_kit::MyTone::Accent),
    ];
    let total = tokens.total.max(1);
    let bar = parts.iter().fold(
        MyProgress::new("usage-composition", 0.0).thickness(px(10.0)),
        |bar, (_, value, _, tone)| bar.segment(*value as f32 / total as f32 * 100.0, *tone),
    );
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(bar)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_4()
                .text_sm()
                .children(parts.iter().map(|(label, value, color, _)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(*color))
                        .child(format!("{label} {} · {}", tokens_text(*value), percent_text(*value as f64 / total as f64 * 100.0)))
                }))
                .child(div().text_color(p.text_secondary).child(format!("思维链 {}（已含在输出内）", tokens_text(tokens.reasoning))))
                .child(div().text_color(p.text_secondary).child(format!("消息数 {}", tokens.messages))),
        )
}

fn section(title: &str, p: my_gpui_kit::theme::Palette) -> my_gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded(px(10.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
}

fn metric(label: &str, value: String, hint: String, p: my_gpui_kit::theme::Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(p.text_secondary).child(label.to_string()))
        .child(
            div()
                .text_base()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .font_features(tabular_digits())
                .child(value),
        )
        .when(!hint.is_empty(), |card| card.child(div().text_xs().text_color(p.text_secondary).child(hint)))
}

fn refreshed_text(at: Option<chrono::DateTime<chrono::Local>>) -> String {
    at.map(|at| at.format("%H:%M:%S").to_string()).unwrap_or_else(|| "—".to_string())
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
    /// 分项目 treemap 选中的项目 key
    selected_project: Option<String>,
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
            selected_project: None,
        }
    }

    /// 入口信号复用「未加载」判断：超过 1 分钟视为需要重拉。
    pub fn is_loaded(&self) -> bool {
        self.loaded
            && self
                .refreshed_at
                .is_some_and(|at| chrono::Local::now() - at < chrono::Duration::seconds(60))
    }

    /// 后台线程扫描，主线程只收结果；加载期间保留旧数据。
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
                .spawn(async move { usage::get_usage_stats(&dirs) })
                .await;
            this.update(cx, |panel, cx| {
                panel.loading = false;
                panel.loaded = true;
                match result {
                    Ok(stats) => {
                        panel.stats = Some(stats);
                        panel.error = None;
                        panel.refreshed_at = Some(chrono::Local::now());
                    }
                    Err(error) => panel.error = Some(error),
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
            self.custom
                .clone()
                .ok_or_else(|| self.range_error.clone().unwrap_or_else(|| "请输入起止日期后点击应用".to_string()))
        } else {
            resolve_range(self.span, "", "", today)
        }
    }
}

impl Render for UsagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx).clone();
        let weak = cx.weak_entity();
        let today = today();
        let range = self.range(today);
        let custom = self.span == CUSTOM_SPAN;
        let (from_input, to_input) = if custom {
            let from = self.form.input(window, cx, FROM_INPUT, "", "起始 YYYY-MM-DD");
            let to = self.form.input(window, cx, TO_INPUT, "", "结束 YYYY-MM-DD");
            (Some(from), Some(to))
        } else {
            (None, None)
        };

        let empty: Vec<UsageBucket> = Vec::new();
        let stats = self.stats.as_ref();
        let buckets: &[UsageBucket] = stats.map(|stats| stats.buckets.as_slice()).unwrap_or(&empty);
        let scoped: Vec<&UsageBucket> = match &range {
            Ok((from, to)) => usage::filter_by_range(buckets, from, to),
            Err(_) => Vec::new(),
        };
        let mut tokens = usage::UsageTokens::default();
        for bucket in &scoped {
            tokens.add(bucket);
        }
        let all: Vec<&UsageBucket> = buckets.iter().collect();
        let dates = range.as_ref().map(|(from, to)| usage::day_keys(from, to)).unwrap_or_default();
        let trend = usage::daily_model_series(&scoped, &dates, TREND_LIMIT);
        let first_date = stats.map(|stats| stats.first_date.as_str()).filter(|date| !date.is_empty()).unwrap_or("—");
        let last_date = stats.map(|stats| stats.last_date.as_str()).filter(|date| !date.is_empty()).unwrap_or("—");
        let years = usage::usage_years(first_date, today);
        let year_options: Vec<i32> = years.iter().rev().copied().collect();
        let year = self.year.filter(|year| years.contains(year)).or_else(|| years.last().copied());
        let heat = year.map(|year| heatmap_values(&all, year)).unwrap_or_default();
        let (current_streak, longest_streak) = usage::streaks_of(
            &scoped.iter().map(|bucket| bucket.date.clone()).collect::<Vec<_>>(),
            today,
        );
        let longest_session = stats
            .map(|stats| {
                stats
                    .sessions
                    .iter()
                    .filter(|session| {
                        range.as_ref().map_or(true, |(from, to)| {
                            (from.is_empty() || session.date >= *from) && session.date <= *to
                        })
                    })
                    .map(|session| session.duration_ms)
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let model_rows = usage::fold_pivot_rows(
            usage::pivot(&scoped, UsageDimension::Model, "未知模型"),
            5,
            "其他",
        );
        let provider_rows = usage::pivot(&scoped, UsageDimension::Provider, "未知供应商");
        let project_rows = usage::pivot(&scoped, UsageDimension::Project, "未知项目");
        let weak_select = weak.clone();
        let project_treemap = my_gpui_kit::MyTreemap::new("usage-project-treemap")
            .height(px(220.0))
            .items(project_rows.iter().enumerate().map(|(index, row)| {
                my_gpui_kit::MyTreemapItem::new(row.key.clone(), row.label.clone(), row.tokens.total as f32)
                    .detail(tokens_text(row.tokens.total))
                    .color(series_color(index))
            }))
            .selected(self.selected_project.clone().map(SharedString::from))
            .on_select(move |id, _, cx| {
                if let Some(panel) = weak_select.upgrade() {
                    panel.update(cx, |panel, cx| {
                        panel.selected_project = Some(id.to_string());
                        cx.notify();
                    });
                }
            });
        let from_label = range
            .as_ref()
            .map(|(from, _)| {
                if from.is_empty() {
                    "最早".to_string()
                } else {
                    from.clone()
                }
            })
            .unwrap_or_else(|_| "—".to_string());
        let to_label = range.as_ref().map_or("—".to_string(), |(_, to)| to.clone());

        let mut span_control = div().flex().items_center().gap_2().flex_wrap().child(
            my_gpui_kit::MySegmented::new(
                "usage-span",
                SPANS.iter().map(|(label, _)| *label).chain(["自定义"]),
            )
            .selected(self.span)
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.span = index;
                            cx.notify();
                        });
                    }
                }
            }),
        );
        if let (Some(from), Some(to)) = (from_input, to_input) {
            span_control = span_control
                .child(my_gpui_kit::MyInput::new(&from))
                .child("至")
                .child(my_gpui_kit::MyInput::new(&to))
                .child(
                    my_gpui_kit::MyButton::new("usage-range-apply")
                        .label("应用")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| {
                                let Some(panel) = weak.upgrade() else {
                                    return;
                                };
                                panel.update(cx, |panel, cx| {
                                    let from = panel.form.input_value(cx, FROM_INPUT);
                                    let to = panel.form.input_value(cx, TO_INPUT);
                                    match resolve_range(CUSTOM_SPAN, &from, &to, today) {
                                        Ok(range) => {
                                            panel.custom = Some(range);
                                            panel.range_error = None;
                                        }
                                        Err(error) => {
                                            panel.custom = None;
                                            panel.range_error = Some(error);
                                        }
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                );
        }

        let year_select = year_options.iter().fold(
            my_gpui_kit::MySelect::new("usage-year").placeholder("年份"),
            |select, year| select.option(year.to_string(), year.to_string()),
        )
            .selected(year.and_then(|year| year_options.iter().position(|item| *item == year)))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    let year = year_options.get(index).copied();
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| {
                            panel.year = year;
                            cx.notify();
                        });
                    }
                }
            });

        let mut root = div()
            .id("settings-usage-panel")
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
                    .gap_2()
                    .flex_wrap()
                    .child(div().text_sm().text_color(p.text_secondary).child(format!("数据范围 {first_date} ~ {last_date}")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!("刷新于 {}", refreshed_text(self.refreshed_at)))
                            .child(
                                my_gpui_kit::MyButton::new("usage-refresh")
                                    .label(if self.loading { "刷新中…" } else { "刷新" })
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
                            ),
                    ),
            )
            .children(self.error.clone().map(|error| {
                my_gpui_kit::MyAlert::new("usage-error", error)
                    .title("用量统计失败")
                    .tone(my_gpui_kit::MyTone::Danger)
            }))
            .children(range.as_ref().err().cloned().map(|error| {
                my_gpui_kit::MyAlert::new("usage-range-error", error).tone(my_gpui_kit::MyTone::Warning)
            }));
        if stats.is_none() {
            return root.child(my_gpui_kit::MyEmpty::new(if self.loading {
                "正在统计用量…".to_string()
            } else {
                "暂无用量数据".to_string()
            }));
        }

        root = root
            .child(
                section("概览", p)
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("{} ~ {}", from_label, to_label)))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .font_features(tabular_digits())
                            .child(format!("{} tokens", tokens_text(tokens.total))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_6()
                            .child(metric("峰值日", tokens_text(usage::peak_day_total(&scoped)), "单日最高".into(), p))
                            .child(metric("最长聊天", duration_text(longest_session), "会话跨度".into(), p))
                            .child(metric("当前连续", format!("{current_streak} 天"), "截至今天或昨天".into(), p))
                            .child(metric("最长连续", format!("{longest_streak} 天"), "区间内".into(), p))
                            .child(metric(
                                "缓存命中率",
                                tokens.cache_hit_rate().map(|rate| format!("{}%", (rate * 1000.0).round() / 10.0)).unwrap_or_else(|| "—".into()),
                                "读缓存 / (读缓存 + 输入)".into(),
                                p,
                            ))
                            .child(metric("费用", usage::cost_text(tokens.cost), "按模型单价估算".into(), p)),
                    ),
            )
            .child(
                section("每日用量", p)
                    .child(div().flex().justify_end().child(year_select))
                    .child(
                        my_gpui_kit::MyContributionGrid::new(heat)
                            .cell(10.0)
                            .accessibility_label(SharedString::from(format!("{year:?} 年每日 token 用量"))),
                    ),
            )
            .child(section("时间范围", p).child(span_control))
            .child(section("Token 构成", p).child(composition(&tokens, p)))
            .child(
                section("每日趋势", p)
                    .child(trend_chart(&trend, &from_label, &to_label))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_4()
                            .text_sm()
                            .children(trend.iter().enumerate().map(|(index, (model, values))| {
                                let total: u64 = values.iter().sum();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(series_color(index)))
                                    .child(if model == usage::USAGE_OTHER_KEY { "其他".to_string() } else { usage::model_short_name(model) })
                                    .child(div().text_color(p.text_secondary).child(tokens_text(total)))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w(px(320.0)).child(section("分模型", p).child(donut("usage-donut-model", &model_rows, p))))
                    .child(div().flex_1().min_w(px(320.0)).child(section("分供应商", p).child(donut("usage-donut-provider", &provider_rows, p)))),
            )
            .child(section("分项目", p).child(project_treemap).child(project_table(&project_rows, p)));
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 快捷区间与自定义区间校验() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        assert_eq!(resolve_range(1, "", "", today).unwrap(), ("2026-03-09".into(), "2026-03-15".into()));
        assert_eq!(resolve_range(4, "", "", today).unwrap().0, "");
        assert!(resolve_range(CUSTOM_SPAN, "2026-03-01", "2026-03-05", today).is_ok());
        assert_eq!(resolve_range(CUSTOM_SPAN, "2026-03-05", "2026-03-01", today).unwrap_err(), "起始日期不能晚于结束日期");
        assert!(resolve_range(CUSTOM_SPAN, "03-01", "2026-03-05", today).unwrap_err().contains("YYYY-MM-DD"));
    }

    #[test]
    fn 时长与热力图对齐() {
        assert_eq!(duration_text(0), "—");
        assert_eq!(duration_text(90 * 60_000), "1 小时 30 分钟");
        assert_eq!(duration_text((24 * 60 + 5) * 60_000), "1 天 0 小时");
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
}


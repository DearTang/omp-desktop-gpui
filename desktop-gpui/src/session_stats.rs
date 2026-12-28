//! 会话统计弹窗：按项目聚合用量（累计 / Token 分类账本 / 模型分布），布局对齐 Tauri SessionStatsDialog。

use my_gpui_kit::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, MyButton,
    ParentElement as _, Render, Styled as _, TestSupportExt as _, Window,
};
use omp_core::turn_stats::{format_duration_long, format_token_count};
use omp_core::usage::{UsageBucket, UsageSession};

use crate::workbench::Workbench;

/// 百分比一位小数（Tauri `toFixed(1)`），无值为「—」。
pub(crate) fn format_percent(value: Option<f64>) -> String {
    value.map_or("—".into(), |value| format!("{value:.1}%"))
}

/// 费用两位小数（Tauri `toFixed(2)`），无值为「—」。
pub(crate) fn format_cost(cost: Option<f64>) -> String {
    cost.map_or("—".into(), |cost| format!("费用 {cost:.2}"))
}

/// 用时格：`durationMs > 0` 才显示，否则「—」。
pub(crate) fn format_duration_cell(ms: Option<i64>) -> String {
    ms.filter(|ms| *ms > 0)
        .map_or("—".into(), format_duration_long)
}

pub struct SessionStats {
    workbench: Entity<Workbench>,
    summary: Option<Result<ProjectSummary, String>>,
    loading: bool,
    loaded_project: Option<String>,
    was_open: bool,
}

impl SessionStats {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            summary: None,
            loading: false,
            loaded_project: None,
            was_open: false,
        }
    }

    /// 用量扫描要读全部会话文件与账本，绝不能放在 render 里同步做（会卡死主线程数分钟）。
    fn start_refresh(&mut self, project: String, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.loaded_project = Some(project.clone());
        self.summary = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result =
                crate::workbench::blocking_task(cx, move || project_summary(&dirs, &project)).await;
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    this.summary = Some(result);
                    this.loading = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for SessionStats {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let workbench = self.workbench.read(cx);
        let open = workbench.stats_open;
        // 右键「会话统计」指定的项目优先，否则统计当前项目；副标只写项目名（Tauri projectName）。
        let project = workbench
            .stats_project
            .clone()
            .or_else(|| workbench.active_cwd.clone())
            .unwrap_or_default();
        let project_name = workbench.project_display_name(&project);
        if open && !self.was_open {
            // 每次打开重新统计；关闭态保持缓存，不触发扫描。
            self.summary = None;
            self.loaded_project = None;
        }
        self.was_open = open;
        if open
            && !self.loading
            && (self.summary.is_none() || self.loaded_project.as_deref() != Some(project.as_str()))
        {
            self.start_refresh(project.clone(), cx);
        }
        let close = self.workbench.downgrade();
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_1()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id("session-stats-project")
                    .test_support()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if project.is_empty() {
                        "当前没有打开的项目".to_string()
                    } else {
                        format!("项目：{project_name}")
                    }),
            )
            .child(match stats_view(self.summary.as_ref(), self.loading) {
                StatsView::Loading => div()
                    .id("session-stats-loading")
                    .test_support()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("正在统计…")
                    .into_any_element(),
                StatsView::Error(error) => my_gpui_kit::MyAlert::new("session-stats-error", error)
                    .tone(my_gpui_kit::MyTone::Danger)
                    .into_any_element(),
                StatsView::Empty => div()
                    .id("session-stats-empty")
                    .test_support()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("该项目还没有可统计的会话记录")
                    .into_any_element(),
                StatsView::Ready(summary) => ready_view(&summary, p),
            });
        my_gpui_kit::MyDialog::new("session-stats-dialog", "项目会话统计")
            .size(my_gpui_kit::DialogSize::Sm)
            .open(open)
            .body_max_height(520.0)
            .on_close({
                let close = close.clone();
                move |_, cx| {
                    let _ = close.update(cx, |wb, cx| wb.close_stats(cx));
                }
            })
            .footer(
                MyButton::new("session-stats-close")
                    .label("关闭")
                    .on_click(move |_, cx| {
                        let _ = close.update(cx, |wb, cx| wb.close_stats(cx));
                    }),
            )
            .child(body)
    }
}

/// 就绪态：用量汇总 → 四分类 → 模型分布（Tauri UsageSummaryRows / UsageBreakdownGrid / ModelBreakdownList）。
fn ready_view(summary: &ProjectSummary, p: my_gpui_kit::Palette) -> AnyElement {
    let tokens = |value: u64| format_token_count(value as i64);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .children(
            UsageSummary {
                total: summary.total_tokens,
                cache_hit_rate: summary.cache_hit_rate().map(|rate| rate * 100.0),
                turns: summary.turns,
                sessions: summary.sessions,
                cost: summary.has_cost().then_some(summary.total_cost),
                duration_ms: Some(summary.duration_ms),
            }
            .view("该项目全部会话", p),
        )
        .child(divider(p))
        .child(grid(
            vec![
                cell("输入", tokens(summary.input), p),
                cell("输出", tokens(summary.output), p),
                cell("缓存读", tokens(summary.cache_read), p),
                cell("缓存写", tokens(summary.cache_write), p),
            ],
        ))
        .child(divider(p))
        .child(block_head("按模型分布", "该项目全部会话", p))
        .children(model_rows(summary, p))
        .into_any_element()
}

fn block_head(title: &str, scope: &str, p: my_gpui_kit::Palette) -> AnyElement {
    div()
        .flex()
        .justify_between()
        .text_xs()
        .child(div().child(title.to_string()))
        .child(div().text_color(p.text_tertiary).child(scope.to_string()))
        .into_any_element()
}

fn cell(label: &'static str, value: String, p: my_gpui_kit::Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(p.text_tertiary).child(label))
        .child(div().text_sm().child(value))
        .into_any_element()
}

fn grid(cells: Vec<AnyElement>) -> AnyElement {
    div().grid().grid_cols(3).gap_3().w_full().children(cells).into_any_element()
}

fn divider(p: my_gpui_kit::Palette) -> AnyElement {
    div().h_px().w_full().bg(p.border_subtle).into_any_element()
}

/// 模型分布：按 tokens 降序，最多 8 行，占比取整（Tauri ModelBreakdownList 的 limit）。
fn model_rows(summary: &ProjectSummary, p: my_gpui_kit::Palette) -> Vec<AnyElement> {
    let tokens: Vec<(&str, u64)> = summary
        .models
        .iter()
        .map(|(model, tokens, _)| (model.as_str(), *tokens))
        .collect();
    let rows = model_breakdown_rows(&tokens);
    if rows.is_empty() {
        return vec![div()
            .id("session-stats-model-empty")
            .test_support()
            .text_xs()
            .text_color(p.text_tertiary)
            .child("暂无模型分布数据")
            .into_any_element()];
    }
    rows.iter()
        .map(|(model, tokens, share)| {
            div()
                .id(format!("session-stats-model-{model}"))
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .child(div().min_w_0().flex_1().truncate().child(model.to_string()))
                .child(
                    div()
                        .text_color(p.text_secondary)
                        .child(format_token_count(*tokens as i64)),
                )
                .child(
                    div()
                        .w(px(40.0))
                        .text_right()
                        .text_color(p.text_tertiary)
                        .child(format!("{share}%")),
                )
                .into_any_element()
        })
        .collect()
}

/// 项目用量汇总。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectSummary {
    pub sessions: usize,
    pub today_tokens: u64,
    pub total_tokens: u64,
    pub total_cost: f64,
    /// (模型名, tokens, 费用)，按 tokens 降序。
    pub models: Vec<(String, u64, f64)>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    /// 汇总到的 assistant 消息条数（即「回合」口径与 usage 桶一致）。
    pub turns: u64,
    /// 项目内会话墙钟时长之和（毫秒）。
    pub duration_ms: i64,
    /// 命中的用量桶数量；为 0 即空态。
    pub bucket_count: usize,
}

impl ProjectSummary {
    pub fn has_cost(&self) -> bool {
        self.total_cost > 0.0
    }

    /// 平均缓存命中率：cacheRead / (cacheRead + input)，与 Tauri SessionStatsDialog 同口径；无数据为 None。
    pub fn cache_hit_rate(&self) -> Option<f64> {
        (self.cache_read + self.input > 0).then(|| {
            self.cache_read as f64 / (self.cache_read + self.input) as f64
        })
    }

    pub fn is_empty(&self) -> bool {
        self.bucket_count == 0
    }
}

/// 弹窗可见状态：加载中 / 失败 / 空态 / 就绪。
#[derive(Clone, Debug, PartialEq)]
pub enum StatsView {
    Loading,
    Error(String),
    Empty,
    Ready(ProjectSummary),
}

/// 把扫描结果映射为界面状态；`loading` 为真或尚无结果时显示加载中。
pub fn stats_view(summary: Option<&Result<ProjectSummary, String>>, loading: bool) -> StatsView {
    if loading {
        return StatsView::Loading;
    }
    match summary {
        None => StatsView::Loading,
        Some(Err(error)) => StatsView::Error(error.clone()),
        Some(Ok(summary)) if summary.is_empty() => StatsView::Empty,
        Some(Ok(summary)) => StatsView::Ready(summary.clone()),
    }
}

/// 模型分布行（模型, tokens, 占比 %）：去掉 0 值、按 tokens 降序、最多 8 个；
/// 百分比分母是入选行之和而不是项目总量，四舍五入取整（Tauri ModelBreakdownList）。
/// 弹窗与上下文面板共用，两处口径一致。
pub fn model_breakdown_rows<'a>(models: &[(&'a str, u64)]) -> Vec<(&'a str, u64, u64)> {
    let mut rows: Vec<(&str, u64)> = models
        .iter()
        .copied()
        .filter(|(_, tokens)| *tokens > 0)
        .collect();
    rows.sort_by_key(|(_, tokens)| std::cmp::Reverse(*tokens));
    rows.truncate(8);
    let selected: u64 = rows.iter().map(|(_, tokens)| tokens).sum();
    rows.into_iter()
        .map(|(model, tokens)| {
            let percent = if selected > 0 {
                (tokens as f64 / selected as f64 * 100.0).round() as u64
            } else {
                0
            };
            (model, tokens, percent)
        })
        .collect()
}

/// 用量汇总数据（Tauri UsageSummary）：项目会话统计弹窗与上下文面板共用同一套展示，
/// 指标集合与顺序一致，只有数据来源不同（写在标题右侧的 scope 上）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UsageSummary {
    pub total: u64,
    /// 平均缓存命中率（百分比）；没有输入输出时为 None，显示「—」而不谎报 0%。
    pub cache_hit_rate: Option<f64>,
    pub turns: u64,
    pub sessions: usize,
    /// 没有成本数据时为 None，占位而不冒充「免费」。
    pub cost: Option<f64>,
    /// 用时（毫秒）；不为正时显示「—」。
    pub duration_ms: Option<i64>,
}

impl UsageSummary {
    /// 标题行 + 累计 Tokens + 5 格（命中率 / 回合 / 场次 / 费用 / 用时）。
    pub fn view(&self, scope: &str, p: my_gpui_kit::Palette) -> Vec<AnyElement> {
        vec![
            block_head("用量汇总", scope, p),
            div()
                .id("session-stats-total")
                .test_support()
                .flex()
                .justify_between()
                .text_sm()
                .child("累计 Tokens")
                .child(format_token_count(self.total as i64))
                .into_any_element(),
            grid(vec![
                cell(
                    "平均缓存命中率",
                    format_percent(self.cache_hit_rate),
                    p,
                ),
                cell("回合", self.turns.to_string(), p),
                cell("场次", self.sessions.to_string(), p),
                cell("费用", format_cost(self.cost), p),
                cell(
                    "累计用时",
                    format_duration_cell(self.duration_ms),
                    p,
                ),
            ]),
        ]
    }
}

/// 按项目路径过滤用量桶并聚合。
pub fn project_summary(
    dirs: &omp_core::host::AppDirs,
    project: &str,
) -> Result<ProjectSummary, String> {
    let stats = omp_core::usage::get_usage_stats(dirs)?;
    Ok(summarize(&stats.buckets, &stats.sessions, project))
}

/// 纯聚合：只统计 `project` 下的桶与会话。
pub fn summarize(
    buckets: &[UsageBucket],
    sessions: &[UsageSession],
    project: &str,
) -> ProjectSummary {
    let mut summary = ProjectSummary::default();
    let today = today_key();
    let mut models: std::collections::HashMap<String, (u64, f64)> =
        std::collections::HashMap::new();
    for bucket in buckets {
        if bucket.project != project {
            continue;
        }
        summary.bucket_count += 1;
        summary.total_tokens += bucket.total;
        summary.total_cost += bucket.cost;
        summary.input += bucket.input;
        summary.output += bucket.output;
        summary.cache_read += bucket.cache_read;
        summary.cache_write += bucket.cache_write;
        summary.reasoning += bucket.reasoning;
        summary.turns += bucket.messages;
        if bucket.date == today {
            summary.today_tokens += bucket.total;
        }
        let entry = models.entry(bucket.model.clone()).or_default();
        entry.0 += bucket.total;
        entry.1 += bucket.cost;
    }
    for session in sessions {
        if session.project == project {
            summary.sessions += 1;
            summary.duration_ms += session.duration_ms;
        }
    }
    summary.models = models
        .into_iter()
        .map(|(model, (tokens, cost))| (model, tokens, cost))
        .collect();
    summary
        .models
        .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    summary
}

/// 本地时区的今天（`YYYY-MM-DD`），与 usage 桶的 `date` 同口径。
fn today_key() -> String {
    use chrono::Local;
    Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(project: &str, model: &str, date: &str, total: u64, cost: f64) -> UsageBucket {
        UsageBucket {
            date: date.into(),
            model: model.into(),
            project: project.into(),
            total,
            cost,
            ..Default::default()
        }
    }

    fn session(project: &str) -> UsageSession {
        UsageSession {
            project: project.into(),
            ..Default::default()
        }
    }

    #[test]
    fn summarize_filters_by_project_and_sorts_models() {
        let buckets = vec![
            UsageBucket {
                input: 30,
                output: 50,
                cache_read: 20,
                cache_write: 5,
                reasoning: 10,
                messages: 3,
                ..bucket("p1", "a/model", &today_key(), 100, 0.1)
            },
            UsageBucket {
                input: 50,
                output: 10,
                messages: 2,
                ..bucket("p1", "b/model", "1999-01-01", 50, 0.05)
            },
            bucket("p2", "c/model", &today_key(), 999, 9.9),
        ]
        .into_iter()
        .collect::<Vec<_>>();
        let sessions = vec![
            UsageSession {
                duration_ms: 1_500,
                ..session("p1")
            },
            session("p1"),
            session("p2"),
        ];
        let summary = summarize(&buckets, &sessions, "p1");
        assert_eq!(summary.total_tokens, 150);
        assert_eq!(summary.today_tokens, 100);
        assert_eq!(summary.sessions, 2);
        assert!((summary.total_cost - 0.15).abs() < 1e-9);
        assert_eq!(summary.models[0].0, "a/model");
        assert_eq!(summary.models.len(), 2);
        assert_eq!(summary.input, 80);
        assert_eq!(summary.output, 60);
        assert_eq!(summary.cache_read, 20);
        assert_eq!(summary.cache_write, 5);
        assert_eq!(summary.reasoning, 10);
        assert_eq!(summary.turns, 5);
        assert_eq!(summary.duration_ms, 1_500);
        let shares = model_breakdown_rows(
            &summary
                .models
                .iter()
                .map(|(model, tokens, _)| (model.as_str(), *tokens))
                .collect::<Vec<_>>(),
        );
        assert_eq!(shares, vec![("a/model", 100, 67), ("b/model", 50, 33)]);
        // 命中率口径：cacheRead / (cacheRead + input)，缓存写不计入分母。
        assert!((summary.cache_hit_rate().unwrap() - 20.0 / 100.0).abs() < 1e-9);
        assert_eq!(
            format!("{:.1}%", summary.cache_hit_rate().unwrap() * 100.0),
            "20.0%"
        );
        assert_eq!(stats_view(Some(&Ok(summary)), false), {
            let ready = summarize(&buckets, &sessions, "p1");
            StatsView::Ready(ready)
        });
    }

    #[test]
    fn cache_hit_rate_without_cache_is_zero_not_none() {
        let mut summary = ProjectSummary::default();
        assert_eq!(summary.cache_hit_rate(), None);
        summary.input = 10;
        assert_eq!(summary.cache_hit_rate(), Some(0.0));
    }

    #[test]
    fn unknown_project_is_empty() {
        let buckets = vec![bucket("p1", "a/model", "2000-01-01", 1, 0.0)];
        let summary = summarize(&buckets, &[], "missing");
        assert_eq!(summary, ProjectSummary::default());
        assert!(summary.is_empty());
        assert_eq!(stats_view(Some(&Ok(summary)), false), StatsView::Empty);
    }

    #[test]
    fn stats_view_covers_loading_and_error_states() {
        assert_eq!(stats_view(None, true), StatsView::Loading);
        assert_eq!(stats_view(None, false), StatsView::Loading);
        assert_eq!(
            stats_view(Some(&Err("读取用量失败".into())), false),
            StatsView::Error("读取用量失败".into())
        );
        assert_eq!(
            stats_view(Some(&Err("读取用量失败".into())), true),
            StatsView::Loading
        );
        let ready = ProjectSummary {
            bucket_count: 1,
            total_tokens: 100,
            models: vec![("a/model".into(), 100, 0.0)],
            ..Default::default()
        };
        assert_eq!(
            stats_view(Some(&Ok(ready.clone())), false),
            StatsView::Ready(ready.clone())
        );
    }

    /// 模型分布分母是入选前 8 行之和（Tauri ModelBreakdownList），不是项目总量：
    /// 第 9 个模型被截掉后，前 8 个的占比之和仍是 100%。
    #[test]
    fn model_breakdown_denominator_is_selected_rows() {
        let models: Vec<(String, u64)> = (0..10)
            .map(|index| (format!("m{index}"), 10_u64))
            .collect();
        let rows = model_breakdown_rows(
            &models
                .iter()
                .map(|(model, tokens)| (model.as_str(), *tokens))
                .collect::<Vec<_>>(),
        );
        assert_eq!(rows.len(), 8);
        // 分母是入选 8 行之和（80）而不是全部 10 行（100）：每行 12.5% 四舍五入为 13
        //（Tauri ModelBreakdownList 逐行 Math.round，各行之和不必等于 100）。
        assert!(rows.iter().all(|(_, _, percent)| *percent == 13));
        // 0 值模型不占行；没有用量时返回空而不是 NaN。
        assert!(model_breakdown_rows(&[("a", 0), ("b", 0)]).is_empty());
        assert_eq!(
            model_breakdown_rows(&[("a", 1), ("b", 3)]),
            vec![("b", 3, 75), ("a", 1, 25)]
        );
    }
}


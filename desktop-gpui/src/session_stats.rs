//! 会话统计弹窗：按项目聚合用量（今日 / 累计 + 模型分布）。

use my_gpui_kit::{
    div, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
};
use omp_core::usage::{UsageBucket, UsageSession};

use crate::workbench::Workbench;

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
        let open = self.workbench.read(cx).stats_open;
        let workbench = self.workbench.clone();
        let project = self
            .workbench
            .read(cx)
            .active_cwd
            .clone()
            .unwrap_or_default();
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
        let summary = if open { self.summary.clone() } else { None };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_1()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if project.is_empty() {
                        "当前没有打开的项目".to_string()
                    } else {
                        format!("项目：{project}")
                    }),
            );
        match summary {
            None => {
                body = body.child(div().text_xs().text_color(p.text_tertiary).child(if open {
                    "正在统计…"
                } else {
                    ""
                }));
            }
            Some(Ok(summary)) => {
                body = body.child(
                    div()
                        .flex()
                        .gap_4()
                        .child(metric("会话数", summary.sessions.to_string(), p))
                        .child(metric("今日 tokens", summary.today_tokens.to_string(), p))
                        .child(metric("累计 tokens", summary.total_tokens.to_string(), p))
                        .child(metric("累计费用", format!("${:.4}", summary.total_cost), p)),
                );
                if summary.models.is_empty() {
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("这个项目还没有用量记录。"),
                    );
                }
                for (model, tokens, cost) in summary.models {
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().min_w_0().flex_1().truncate().child(model))
                            .child(div().text_color(p.text_secondary).child(tokens.to_string()))
                            .child(
                                div()
                                    .text_color(p.text_tertiary)
                                    .child(format!("${cost:.4}")),
                            ),
                    );
                }
            }
            Some(Err(error)) => {
                body = body.child(
                    my_gpui_kit::MyAlert::new("session-stats-error", error)
                        .tone(my_gpui_kit::MyTone::Warning),
                );
            }
        }
        my_gpui_kit::MyDialog::new("session-stats-dialog", "会话统计")
            .size(my_gpui_kit::DialogSize::Md)
            .hide_footer(true)
            .open(open)
            .body_max_height(520.0)
            .on_close({
                let workbench = workbench.clone();
                move |_, cx| {
                    workbench.update(cx, |wb, cx| {
                        wb.stats_open = false;
                        cx.notify();
                    });
                }
            })
            .child(body)
    }
}

fn metric(label: &'static str, value: String, p: my_gpui_kit::Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(p.text_tertiary).child(label))
        .child(div().text_sm().child(value))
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
        summary.total_tokens += bucket.total;
        summary.total_cost += bucket.cost;
        if bucket.date == today {
            summary.today_tokens += bucket.total;
        }
        let entry = models.entry(bucket.model.clone()).or_default();
        entry.0 += bucket.total;
        entry.1 += bucket.cost;
    }
    summary.sessions = sessions
        .iter()
        .filter(|session| session.project == project)
        .count();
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
            bucket("p1", "a/model", &today_key(), 100, 0.1),
            bucket("p1", "b/model", "1999-01-01", 50, 0.05),
            bucket("p2", "c/model", &today_key(), 999, 9.9),
        ];
        let sessions = vec![session("p1"), session("p1"), session("p2")];
        let summary = summarize(&buckets, &sessions, "p1");
        assert_eq!(summary.total_tokens, 150);
        assert_eq!(summary.today_tokens, 100);
        assert_eq!(summary.sessions, 2);
        assert!((summary.total_cost - 0.15).abs() < 1e-9);
        assert_eq!(summary.models[0].0, "a/model");
        assert_eq!(summary.models.len(), 2);
    }

    #[test]
    fn unknown_project_is_empty() {
        let buckets = vec![bucket("p1", "a/model", "2000-01-01", 1, 0.0)];
        let summary = summarize(&buckets, &[], "missing");
        assert_eq!(summary, ProjectSummary::default());
    }
}

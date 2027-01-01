use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{div, Context, Entity, IntoElement, ParentElement, Render, Styled, Window};
use my_gpui_kit::{MyDialog, MyInput, MySelect, MyTextArea};

pub const BUDGET_UNITS: [(&str, u64); 3] = [("K", 1_000), ("M", 1_000_000), ("B", 1_000_000_000)];

pub fn parse_token_budget(value: &str, unit_index: usize) -> Result<Option<u32>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let multiplier = BUDGET_UNITS
        .get(unit_index)
        .map_or(1_000, |(_, multiplier)| *multiplier);
    let amount = match value.parse::<f64>() {
        Ok(amount) if amount.is_finite() && amount > 0.0 => amount,
        _ => return Err("Token 预算必须是大于 0 的数字".into()),
    };
    let tokens = (amount * multiplier as f64).round();
    if !tokens.is_finite() || tokens > u32::MAX as f64 {
        return Err("Token 预算不能超过 4294967295".into());
    }
    if tokens < 1.0 {
        return Err("Token 预算必须是大于 0 的数字".into());
    }
    Ok(Some(tokens as u32))
}

pub fn format_token_budget_parts(tokens: u32) -> (String, usize) {
    if tokens == 0 {
        return (String::new(), 0);
    }
    let tokens64 = tokens as u64;
    for index in (0..BUDGET_UNITS.len()).rev() {
        let multiplier = BUDGET_UNITS[index].1;
        if tokens64 % multiplier == 0 {
            return ((tokens64 / multiplier).to_string(), index);
        }
    }
    let mut value = format!("{:.3}", tokens as f64 / 1000.0);
    while value.ends_with('0') {
        value.pop();
    }
    if value.ends_with('.') {
        value.pop();
    }
    (value, 0)
}

pub fn format_token_budget(tokens: Option<u32>) -> String {
    match tokens {
        Some(tokens) => {
            let (value, index) = format_token_budget_parts(tokens);
            format!("{value}{}", BUDGET_UNITS[index].0)
        }
        None => "不限".into(),
    }
}

pub struct GoalDialog {
    pub workbench: Entity<crate::workbench::Workbench>,
    pub open: bool,
    pub objective: Entity<my_gpui_kit::component::input::TextareaState>,
    pub budget_value: Entity<my_gpui_kit::component::input::InputState>,
    pub budget_unit: usize,
    pub error: Option<String>,
}

impl GoalDialog {
    pub fn new(
        workbench: Entity<crate::workbench::Workbench>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workbench,
            open: false,
            objective: _window.use_keyed_state("goal-objective", cx, |window, cx| {
                my_gpui_kit::component::input::TextareaState::new(window, cx)
            }),
            budget_value: _window.use_keyed_state("goal-budget-value", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            }),
            budget_unit: 0,
            error: None,
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, _| wb.begin_goal_edit());
        let (objective, budget) = {
            let wb = self.workbench.read(cx);
            (wb.draft_goal.clone().unwrap_or_default(), wb.goal_token_budget)
        };
        let (budget_value, budget_unit) = match budget {
            Some(tokens) => format_token_budget_parts(tokens),
            None => (String::new(), 0),
        };
        self.objective
            .update(cx, |input, cx| input.set_value(objective, window, cx));
        self.budget_value
            .update(cx, |input, cx| input.set_value(budget_value, window, cx));
        self.budget_unit = budget_unit;
        self.error = None;
        self.open = true;
        cx.notify();
    }

    pub(crate) fn commit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let objective = self.objective.read(cx).value().trim().to_owned();
        let value = self.budget_value.read(cx).value().to_string();
        let budget = match parse_token_budget(&value, self.budget_unit) {
            Ok(budget) => budget,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        if objective.is_empty() && budget.is_some() {
            self.error = Some("填写 Token 预算前需要先填写目标".into());
            cx.notify();
            return;
        }
        self.error = None;
        self.workbench.update(cx, |wb, _| {
            wb.commit_goal((!objective.is_empty()).then_some(objective), budget)
        });
        self.open = false;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, _| wb.cancel_goal_edit());
        self.error = None;
        self.open = false;
        cx.notify();
    }
}

impl Render for GoalDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let cancel = cx.weak_entity();
        let cancel_close = cx.weak_entity();
        MyDialog::new("goal-dialog", "会话目标")
            .open(self.open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("保存")
            .cancel_text("取消")
            .on_confirm(move |window, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, cx| this.commit(window, cx));
                }
            })
            .on_cancel(move |_, cx| {
                if let Some(entity) = cancel.upgrade() {
                    entity.update(cx, |this, cx| this.cancel(cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(entity) = cancel_close.upgrade() {
                    entity.update(cx, |this, cx| this.cancel(cx));
                }
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w_full()
                    .child(
                        MyTextArea::new(&self.objective)
                            .rows(4)
                            .autosize(true)
                            .min_rows(4)
                            .max_rows(8)
                            .label("目标")
                            .placeholder("留空表示不设置目标"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().child("Token 预算"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(
                                        MyInput::new(&self.budget_value)
                                            .placeholder("留空表示不限量"),
                                    ))
                                    .child(
                                        MySelect::new("goal-budget-unit")
                                            .option("K", "K")
                                            .option("M", "M")
                                            .option("B", "B")
                                            .selected(Some(self.budget_unit))
                                            .on_change({
                                                let weak = cx.weak_entity();
                                                move |index, _, cx| {
                                                    if let Some(entity) = weak.upgrade() {
                                                        entity.update(cx, |this, cx| {
                                                            this.budget_unit = index;
                                                            cx.notify();
                                                        });
                                                    }
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child("Token 预算按累计 token 用量限制目标模式；留空表示不限量，单位 K / M / B。"),
                    )
                    .when_some(self.error.clone(), |this, error| {
                        this.child(div().text_xs().text_color(p.danger_text).child(error))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GoalDialogHost {
        workbench: Entity<crate::workbench::Workbench>,
        dialog: Option<Entity<GoalDialog>>,
    }

    impl Render for GoalDialogHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let workbench = self.workbench.clone();
            let dialog = window.use_keyed_state("goal-dialog-host", cx, |window, cx| {
                GoalDialog::new(workbench.clone(), window, cx)
            });
            self.dialog = Some(dialog.clone());
            div().size_full().child(dialog)
        }
    }

    #[test]
    fn token_budget_parses_value_and_unit_to_tokens() {
        assert_eq!(parse_token_budget("", 0), Ok(None));
        assert_eq!(parse_token_budget("500", 0), Ok(Some(500_000)));
        assert_eq!(parse_token_budget("1.5", 1), Ok(Some(1_500_000)));
        assert_eq!(parse_token_budget("2", 2), Ok(Some(2_000_000_000)));
        for invalid in ["0", "-1", "NaN", "inf", "abc"] {
            assert!(parse_token_budget(invalid, 0).is_err(), "{invalid}");
        }
        assert!(parse_token_budget("0.0001", 0).is_err());
        assert!(parse_token_budget("5", 2).is_err());
    }

    #[test]
    fn token_budget_formats_largest_dividing_unit_and_menu_label() {
        assert_eq!(format_token_budget_parts(500_000), ("500".into(), 0));
        assert_eq!(format_token_budget_parts(1_500_000), ("1500".into(), 0));
        assert_eq!(format_token_budget_parts(2_000_000_000), ("2".into(), 2));
        assert_eq!(format_token_budget_parts(1_234), ("1.234".into(), 0));
        assert_eq!(format_token_budget(None), "不限");
        assert_eq!(format_token_budget(Some(500_000)), "500K");
    }

    #[my_gpui_kit::test]
    fn goal_dialog_renders_textarea_without_inner_cancel_and_commits_token_budget(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::{px, size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _};
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "goal-dialog-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let _ = crate::install_runtime(dirs.clone());
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        cx.update(|cx| my_gpui_kit::init(cx));
        let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let host_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let host_build = host_cell.clone();
        let window = cx.open_window(size(px(640.0), px(600.0)), |window, cx| {
            let workbench = cx.new(|_| crate::workbench::Workbench::new(dirs.clone(), status));
            *workbench_build.borrow_mut() = Some(workbench.clone());
            let host = cx.new(|_| GoalDialogHost { workbench, dialog: None });
            *host_build.borrow_mut() = Some(host.clone());
            my_gpui_kit::component::Root::new(host, window, cx)
        });
        let window: AnyWindowHandle = window.into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let workbench = workbench_cell.borrow().clone().unwrap();
        let host = host_cell.borrow().clone().unwrap();
        let dialog = cx.update(|cx| {
            host.read_with(cx, |this, _| this.dialog.clone().expect("goal dialog created"))
        });
        cx.update_window(window, |_, window, cx| {
            dialog.update(cx, |this, cx| this.show(window, cx));
            window.render_frame(cx);
            assert!(window.try_find("goal-dialog").is_some());
            assert!(window.try_find("dialog-cancel-goal-dialog").is_some());
            assert!(window.try_find("goal-cancel").is_none());
            dialog.update(cx, |this, cx| {
                this.objective
                    .update(cx, |input, cx| input.set_value("完成迁移", window, cx));
                this.budget_value
                    .update(cx, |input, cx| input.set_value("1.5", window, cx));
                this.budget_unit = 1;
            });
            window.click("dialog-confirm-goal-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            workbench.read_with(cx, |wb, _| {
                assert_eq!(wb.draft_goal.as_deref(), Some("完成迁移"));
                assert_eq!(wb.goal_token_budget, Some(1_500_000));
            });
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("goal-dialog").is_none());
        })
        .unwrap();

        // 目标为空但填了预算：拒绝保存并留在对话框。
        cx.update_window(window, |_, window, cx| {
            dialog.update(cx, |this, cx| {
                this.show(window, cx);
                this.objective
                    .update(cx, |input, cx| input.set_value("", window, cx));
                this.budget_value
                    .update(cx, |input, cx| input.set_value("500", window, cx));
                this.budget_unit = 0;
            });
            window.render_frame(cx);
            window.click("dialog-confirm-goal-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            dialog.read_with(cx, |this, _| {
                assert!(this.open);
                assert_eq!(this.error.as_deref(), Some("填写 Token 预算前需要先填写目标"));
            });
        });
        cx.update(|cx| {
            workbench.read_with(cx, |wb, _| {
                assert_eq!(wb.goal_token_budget, Some(1_500_000));
            });
        });

        // 预算超上限：拒绝保存并留在对话框。
        cx.update_window(window, |_, window, cx| {
            dialog.update(cx, |this, cx| {
                this.show(window, cx);
                this.budget_value
                    .update(cx, |input, cx| input.set_value("5", window, cx));
                this.budget_unit = 2;
            });
            window.render_frame(cx);
            window.click("dialog-confirm-goal-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            dialog.read_with(cx, |this, _| {
                assert!(this.open);
                assert!(this.error.is_some());
            });
        });
        cx.update(|cx| {
            workbench.read_with(cx, |wb, _| {
                assert_eq!(wb.goal_token_budget, Some(1_500_000));
            });
        });

        // 正常覆盖预算。
        cx.update_window(window, |_, window, cx| {
            dialog.update(cx, |this, cx| {
                this.show(window, cx);
                this.budget_value
                    .update(cx, |input, cx| input.set_value("500", window, cx));
                this.budget_unit = 0;
            });
            window.render_frame(cx);
            window.click("dialog-confirm-goal-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            workbench.read_with(cx, |wb, _| {
                assert_eq!(wb.goal_token_budget, Some(500_000));
            });
        });
    }
}

use my_gpui_kit::{div, Context, Entity, IntoElement, ParentElement, Render, Styled, Window};
use my_gpui_kit::{MyButton, MyDialog, MyInput};

pub fn parse_max_cost(value: &str) -> Result<Option<f64>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    match value.parse::<f64>() {
        Ok(cost) if cost.is_finite() && cost > 0.0 => Ok(Some(cost)),
        _ => Err("费用上限必须是大于 0 的有限金额".into()),
    }
}

pub struct GoalDialog {
    pub workbench: Entity<crate::workbench::Workbench>,
    pub open: bool,
    pub objective: Entity<my_gpui_kit::component::input::InputState>,
    pub max_cost: Entity<my_gpui_kit::component::input::InputState>,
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
                my_gpui_kit::component::input::InputState::new(window, cx)
            }),
            max_cost: _window.use_keyed_state("goal-max-cost", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            }),
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, _| wb.begin_goal_edit());
        let (objective, max_cost) = {
            let wb = self.workbench.read(cx);
            (
                wb.draft_goal.clone().unwrap_or_default(),
                wb.max_cost.map(|v| v.to_string()).unwrap_or_default(),
            )
        };
        self.objective
            .update(cx, |input, cx| input.set_value(objective, window, cx));
        self.max_cost
            .update(cx, |input, cx| input.set_value(max_cost, window, cx));
        self.open = true;
        cx.notify();
    }

    pub(crate) fn commit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let objective = self.objective.read(cx).value().to_string();
        let cost = self.max_cost.read(cx).value().to_string();
        let max_cost = match parse_max_cost(&cost) {
            Ok(value) => value,
            Err(error) => {
                self.workbench.update(cx, |wb, _| wb.error = Some(error));
                return;
            }
        };
        self.workbench
            .update(cx, |wb, _| wb.commit_goal(Some(objective), max_cost));
        self.open = false;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, _| wb.cancel_goal_edit());
        self.open = false;
        cx.notify();
    }
}

impl Render for GoalDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                        MyInput::new(&self.objective)
                            .label("目标")
                            .placeholder("留空表示不设置目标"),
                    )
                    .child(
                        MyInput::new(&self.max_cost)
                            .label("费用上限（美元）")
                            .placeholder("留空表示不限"),
                    )
                    .child(div().text_xs().child("费用必须是大于 0 的有限金额。"))
                    .child(MyButton::new("goal-cancel").label("取消").on_click({
                        let weak = cx.weak_entity();
                        move |_, cx| {
                            if let Some(entity) = weak.upgrade() {
                                entity.update(cx, |this, cx| this.cancel(cx));
                            }
                        }
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_cost_requires_finite_positive_values() {
        assert_eq!(parse_max_cost("  "), Ok(None));
        assert_eq!(parse_max_cost("2.5"), Ok(Some(2.5)));
        for invalid in ["0", "-1", "NaN", "inf", "abc"] {
            assert!(parse_max_cost(invalid).is_err(), "{invalid}");
        }
    }
}

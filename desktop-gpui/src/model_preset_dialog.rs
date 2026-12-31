//! 模型预设管理弹窗：保存当前模型配置为预设、删除已有预设（透传 omp `/modelpreset`）。

use my_gpui_kit::{
    div, px, prelude::FluentBuilder as _, Context, Entity, IntoElement, ParentElement, Render,
    SharedString, Styled, Window,
};
use my_gpui_kit::{MyButton, MyDialog, MyInput};

pub struct ModelPresetDialog {
    pub workbench: Entity<crate::workbench::Workbench>,
    pub open: bool,
    pub name: Entity<my_gpui_kit::component::input::InputState>,
}

impl ModelPresetDialog {
    pub fn new(
        workbench: Entity<crate::workbench::Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workbench,
            open: false,
            name: window.use_keyed_state("model-preset-name", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            }),
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.open = true;
        cx.notify();
    }

    /// 预设名校验（对齐 omp `isValidModelPresetName`：字母开头，仅字母/数字/-/_）。
    pub(crate) fn validate_name(name: &str) -> Result<(), String> {
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return Err("请输入预设名".into());
        };
        if !first.is_ascii_alphabetic() {
            return Err("预设名必须以字母开头".into());
        }
        if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
            return Err("预设名只能包含字母、数字、- 与 _".into());
        }
        Ok(())
    }

    pub(crate) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        if let Err(error) = Self::validate_name(&name) {
            my_gpui_kit::services::toast_warning(cx, error);
            return;
        }
        self.workbench
            .update(cx, |wb, cx| wb.save_model_preset(&name, cx));
        self.name
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.open = false;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }
}

impl Render for ModelPresetDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let weak = cx.weak_entity();
        let cancel = cx.weak_entity();
        let cancel_close = cx.weak_entity();
        let (presets, active) = self.workbench.read(cx).active_model_presets();
        let mut list = div().flex().flex_col().gap_1().w_full();
        if presets.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("当前没有已保存的模型预设。"),
            );
        }
        for name in presets {
            let delete_weak = cx.weak_entity();
            let is_active = active.as_deref() == Some(name.as_str());
            let label = if is_active {
                format!("{name}（当前）")
            } else {
                name.clone()
            };
            let target = name.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(p.bg_elevated)
                    .child(div().text_sm().child(SharedString::from(label)))
                    .child(
                        MyButton::new(SharedString::from(format!("preset-delete-{name}")))
                            .label("删除")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(dialog) = delete_weak.upgrade() {
                                    let target = target.clone();
                                    dialog.update(cx, |dialog, cx| {
                                        dialog.workbench.update(cx, |wb, cx| {
                                            wb.delete_model_preset(&target, cx)
                                        });
                                        cx.notify();
                                    });
                                }
                            }),
                    ),
            );
        }
        MyDialog::new("model-preset-dialog", "模型预设")
            .open(self.open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("保存")
            .cancel_text("关闭")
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
                        MyInput::new(&self.name)
                            .label("保存当前模型配置为预设")
                            .placeholder("预设名（字母开头，字母/数字/-/_）"),
                    )
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_name_validation_matches_omp_rules() {
        assert!(ModelPresetDialog::validate_name("fast").is_ok());
        assert!(ModelPresetDialog::validate_name("Deep-2_x").is_ok());
        assert!(ModelPresetDialog::validate_name("").is_err());
        assert!(ModelPresetDialog::validate_name("2fast").is_err());
        assert!(ModelPresetDialog::validate_name("bad name").is_err());
        assert!(ModelPresetDialog::validate_name("中文").is_err());
    }
}

//! 设置面板共用的输入框/文本域缓存：按 id 复用 Entity，读取时直接取当前值。

use std::collections::BTreeMap;

use my_gpui_kit::component::input::{InputState, TextareaState};
use my_gpui_kit::input_state;
use my_gpui_kit::{App, AppContext, Context, Entity, Window};

#[derive(Default)]
pub struct FormState {
    inputs: BTreeMap<String, Entity<InputState>>,
    textareas: BTreeMap<String, Entity<TextareaState>>,
}

impl FormState {
    pub fn input<T: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<T>,
        id: &str,
        value: &str,
        placeholder: &str,
    ) -> Entity<InputState> {
        if !self.inputs.contains_key(id) {
            let input = input_state::input(window, cx, value, placeholder);
            self.inputs.insert(id.to_string(), input);
        }
        self.inputs[id].clone()
    }

    pub fn textarea<T: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<T>,
        id: &str,
        value: &str,
        placeholder: &str,
    ) -> Entity<TextareaState> {
        if !self.textareas.contains_key(id) {
            let area = cx.new(|cx| TextareaState::new(window, cx));
            let _ = placeholder;
            area.update(cx, |area, cx| {
                area.set_value(value.to_string(), window, cx);
            });
            self.textareas.insert(id.to_string(), area);
        }
        self.textareas[id].clone()
    }

    /// 用新值覆盖已存在的输入框（编辑/回填场景）。
    pub fn set_input(
        &self,
        window: &mut Window,
        cx: &mut App,
        id: &str,
        value: &str,
    ) {
        if let Some(input) = self.inputs.get(id) {
            input.update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
        }
    }

    /// 用新值覆盖已存在的文本域（编辑/回填场景）。
    pub fn set_textarea(
        &self,
        window: &mut Window,
        cx: &mut App,
        id: &str,
        value: &str,
    ) {
        if let Some(area) = self.textareas.get(id) {
            area.update(cx, |area, cx| area.set_value(value.to_string(), window, cx));
        }
    }

    pub fn input_entity(&self, id: &str) -> Option<Entity<InputState>> {
        self.inputs.get(id).cloned()
    }

    pub fn textarea_entity(&self, id: &str) -> Option<Entity<TextareaState>> {
        self.textareas.get(id).cloned()
    }

    pub fn input_value(&self, cx: &App, id: &str) -> String {
        self.inputs
            .get(id)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub fn textarea_value(&self, cx: &App, id: &str) -> String {
        self.textareas
            .get(id)
            .map(|area| area.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub fn forget(&mut self, prefix: &str) {
        self.inputs.retain(|id, _| !id.starts_with(prefix));
        self.textareas.retain(|id, _| !id.starts_with(prefix));
    }
}

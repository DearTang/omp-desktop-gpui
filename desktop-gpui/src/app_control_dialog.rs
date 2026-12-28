//! 主窗动作弹窗宿主：消费 `app-control-ui-request`，按 kind 弹确认/密钥框或立即回传结果。
//! 请求队列在 `omp_core::app_control`；本模块只负责呈现与把结果经活动会话 RPC 回传。

use my_gpui_kit::component::input::InputState;
use my_gpui_kit::{div, Context, Entity, IntoElement, ParentElement, Render, Styled, Window};
use my_gpui_kit::{MyDialog, MyInput};
use omp_core::app_control::{self, AppControlUiRequest};
use serde_json::{json, Value};

use crate::settings::state::SettingsState;
use crate::workbench::Workbench;

pub struct AppControlDialog {
    pub workbench: Entity<Workbench>,
    pub settings: Entity<SettingsState>,
    pub open: bool,
    pub request: Option<AppControlUiRequest>,
    pub secret: Entity<InputState>,
    pub error: Option<String>,
}

impl AppControlDialog {
    pub fn new(
        workbench: Entity<Workbench>,
        settings: Entity<SettingsState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workbench,
            settings,
            open: false,
            request: None,
            secret: window.use_keyed_state("app-control-secret", cx, |window, cx| {
                InputState::new(window, cx).masked(true)
            }),
            error: None,
        }
    }

    /// 收到新的主窗动作请求：队列为空时立即呈现，否则等待当前弹窗结束后自动出队。
    pub fn notify_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.request.is_none() {
            self.present_front(window, cx);
        } else {
            cx.notify();
        }
    }

    fn present_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let Some(request) = app_control::ui_queue_front() else {
                self.request = None;
                self.open = false;
                self.error = None;
                cx.notify();
                return;
            };
            match request.kind.as_str() {
                "activeSessions" => {
                    let ids = request
                        .payload
                        .get("ids")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| item.as_str().map(str::to_owned))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let live = {
                        let wb = self.workbench.read(cx);
                        app_control::live_session_ids(&ids, |id| session_is_live(wb, id))
                    };
                    let value = json!({ "activeIds": live });
                    if let Err(error) = self.finish(&request, true, Some(value), cx) {
                        self.error = Some(error);
                        self.request = Some(request);
                        self.open = true;
                        cx.notify();
                        return;
                    }
                }
                "uiAction" => {
                    let action = request
                        .payload
                        .get("action")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let args = request.payload.get("args").cloned().unwrap_or_else(|| json!({}));
                    let result = crate::app_ui_actions::dispatch(
                        &action,
                        &args,
                        &self.workbench,
                        &self.settings,
                        cx,
                    );
                    let (approved, value) = match result {
                        Ok(data) => (true, Some(json!({ "data": data }))),
                        Err(error) => (false, Some(json!({ "error": error }))),
                    };
                    if let Err(error) = self.finish(&request, approved, value, cx) {
                        self.error = Some(error);
                        self.request = Some(request);
                        self.open = true;
                        cx.notify();
                        return;
                    }
                }
                _ => {
                    self.secret.update(cx, |input, cx| input.set_value(String::new(), window, cx));
                    self.error = None;
                    self.request = Some(request);
                    self.open = true;
                    cx.notify();
                    return;
                }
            }
        }
    }

    pub(crate) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.request.clone() else {
            return;
        };
        let value = if request.kind == "secret" {
            let secret = self.secret.read(cx).value().trim().to_string();
            if secret.is_empty() {
                self.error = Some("请输入密钥".into());
                cx.notify();
                return;
            }
            Some(json!({ "secret": secret }))
        } else {
            None
        };
        if let Err(error) = self.finish(&request, true, value, cx) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        self.present_front(window, cx);
    }

    pub(crate) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.request.clone() {
            app_control::dequeue_ui_request(&request.request_id);
            let params = json!({ "requestId": request.request_id });
            let _ = self
                .workbench
                .read(cx)
                .send_app_control_rpc("app_control_ui_cancel", params, "app-control-ui");
        }
        self.present_front(window, cx);
    }

    fn finish(
        &mut self,
        request: &AppControlUiRequest,
        approved: bool,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        app_control::dequeue_ui_request(&request.request_id);
        let params = json!({
            "requestId": request.request_id,
            "approved": approved,
            "value": value,
        });
        let sent = self
            .workbench
            .read(cx)
            .send_app_control_rpc("app_control_ui_resolve", params, "app-control-ui");
        if !sent {
            app_control::requeue_ui_request(request.clone());
            return Err("当前没有可用的会话连接，无法回传主窗动作结果".into());
        }
        Ok(())
    }

    fn title(&self) -> String {
        let Some(request) = &self.request else {
            return "主窗动作".into();
        };
        request
            .payload
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if request.kind == "secret" {
                    "需要输入密钥".into()
                } else {
                    "需要确认".into()
                }
            })
    }
}

fn session_is_live(workbench: &Workbench, session_id: &str) -> bool {
    let running = workbench.running.get(session_id).copied().unwrap_or(false);
    running
        || workbench.keep_alive.contains(session_id)
        || workbench.transcripts.contains_key(session_id)
}

impl Render for AppControlDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let cancel = cx.weak_entity();
        let cancel_close = cx.weak_entity();
        let is_secret = self
            .request
            .as_ref()
            .is_some_and(|request| request.kind == "secret");
        let title = self.title();
        let mut body = div().flex().flex_col().gap_3().w_full();
        if let Some(request) = &self.request {
            for key in ["description", "risk", "effect", "message"] {
                if let Some(text) = request.payload.get(key).and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        body = body.child(div().text_sm().child(text.to_string()));
                    }
                }
            }
            if let Some(args) = request.payload.get("args").filter(|args| !args.is_null()) {
                if let Ok(pretty) = serde_json::to_string_pretty(args) {
                    body = body.child(div().text_xs().child(pretty));
                }
            }
            if is_secret {
                body = body.child(MyInput::new(&self.secret).label("密钥").placeholder("输入密钥"));
            }
        }
        if let Some(error) = &self.error {
            body = body.child(div().text_xs().child(error.clone()));
        }
        MyDialog::new("app-control-dialog", title)
            .open(self.open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text(if is_secret { "提交" } else { "确认" })
            .cancel_text("取消")
            .on_confirm(move |window, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, cx| this.confirm(window, cx));
                }
            })
            .on_cancel(move |window, cx| {
                if let Some(entity) = cancel.upgrade() {
                    entity.update(cx, |this, cx| this.cancel(window, cx));
                }
            })
            .on_close(move |window, cx| {
                if let Some(entity) = cancel_close.upgrade() {
                    entity.update(cx, |this, cx| this.cancel(window, cx));
                }
            })
            .child(body)
    }
}

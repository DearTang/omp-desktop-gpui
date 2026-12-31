//! 应用控制确认弹窗：高风险动作在主窗口确认后执行并回传结果。

use std::time::{Duration, Instant};

use my_gpui_kit::{div, Context, Entity, IntoElement, ParentElement, Render, Window};
use my_gpui_kit::MyDialog;
use omp_core::control;
use omp_core::host::AppDirs;

use crate::control::ControlEnvelope;
use crate::settings::state::SettingsState;
use crate::workbench::Workbench;

pub struct AppControlDialog {
    pub workbench: Entity<Workbench>,
    pub settings: Entity<SettingsState>,
    pub pending: Option<ControlEnvelope>,
    pub capability: Option<control::Capability>,
    pub error: Option<String>,
    pending_since: Option<Instant>,
    last_permission_check: Option<Instant>,
}

impl AppControlDialog {
    pub fn new(
        workbench: Entity<Workbench>,
        settings: Entity<SettingsState>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workbench,
            settings,
            pending: None,
            capability: None,
            error: None,
            pending_since: None,
            last_permission_check: None,
        }
    }

    /// 权限判定后直接执行，或进入确认弹窗。
    pub fn submit(&mut self, envelope: ControlEnvelope, cx: &mut Context<Self>) {
        let dirs: AppDirs = self.workbench.read(cx).dirs.clone();
        let capability = match crate::control::authorize_request(&envelope.request, &dirs) {
            Ok(capability) => capability,
            Err(error) => {
                let _ = envelope.response.send(Err(error));
                return;
            }
        };
        if capability.confirmation && capability.access != control::Access::Read {
            if self.pending.is_some() {
                let _ = envelope
                    .response
                    .send(Err("已有待确认的应用控制操作，请先处理当前确认弹窗".into()));
                return;
            }
            self.pending = Some(envelope);
            self.capability = Some(capability);
            self.error = None;
            self.pending_since = Some(Instant::now());
            self.last_permission_check = Some(Instant::now());
            cx.notify();
            return;
        }
        let result = crate::control::execute_audited(
            &envelope.request,
            capability.access,
            &self.workbench,
            &self.settings,
            cx,
        );
        let _ = envelope.response.send(result);
    }

    fn clear_pending(&mut self) {
        self.pending = None;
        self.capability = None;
        self.pending_since = None;
        self.last_permission_check = None;
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(envelope) = self.pending.take() else {
            return;
        };
        self.capability = None;
        self.pending_since = None;
        self.last_permission_check = None;
        let dirs: AppDirs = self.workbench.read(cx).dirs.clone();
        // 确认瞬间重新读取权限：期间关闭控制/写入/管理员或取消会话都必须终止。
        let capability = match crate::control::authorize_request(&envelope.request, &dirs) {
            Ok(capability) => capability,
            Err(error) => {
                let _ = envelope.response.send(Err(error));
                cx.notify();
                return;
            }
        };
        let result = crate::control::execute_audited(
            &envelope.request,
            capability.access,
            &self.workbench,
            &self.settings,
            cx,
        );
        let _ = envelope.response.send(result);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(envelope) = self.pending.take() {
            let _ = envelope.response.send(Err("用户取消操作".into()));
        }
        self.clear_pending();
        cx.notify();
    }

    /// 控制循环每 30ms 调用：超时、权限关闭立即终止待确认请求。
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        let Some(envelope) = &self.pending else {
            return;
        };
        let timed_out = self
            .pending_since
            .is_some_and(|since| since.elapsed() > Duration::from_secs(120));
        let check_permission = self
            .last_permission_check
            .is_none_or(|checked| checked.elapsed() > Duration::from_millis(500));
        if !timed_out && !check_permission {
            return;
        }
        if !timed_out {
            self.last_permission_check = Some(Instant::now());
            let dirs: AppDirs = self.workbench.read(cx).dirs.clone();
            if let Err(error) = crate::control::authorize_request(&envelope.request, &dirs) {
                if let Some(envelope) = self.pending.take() {
                    let _ = envelope.response.send(Err(error));
                }
                self.clear_pending();
                cx.notify();
            }
            return;
        }
        if let Some(envelope) = self.pending.take() {
            let _ = envelope.response.send(Err("确认超时，操作已取消".into()));
        }
        self.clear_pending();
        cx.notify();
    }
}

impl Render for AppControlDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(envelope) = &self.pending else {
            return div();
        };
        let action = envelope.request.action.clone();
        let args = control::redact_value(&envelope.request.args);
        let detail = serde_json::to_string_pretty(&args).unwrap_or_default();
        let summary = self
            .capability
            .as_ref()
            .map(|item| item.summary.clone())
            .unwrap_or_default();
        let risk = self
            .capability
            .as_ref()
            .map(|item| match item.access {
                control::Access::Admin => "管理员权限",
                control::Access::Write => "写入操作",
                control::Access::Read => "只读",
            })
            .unwrap_or("写入操作");
        let entity = cx.entity().downgrade();
        let confirm = entity.clone();
        let cancel = entity.clone();
        let close = entity;
        div().child(
            MyDialog::new("app-control-dialog", "确认应用控制操作")
                .open(true)
                .size(my_gpui_kit::DialogSize::Md)
                .danger(true)
                .confirm_text("确认执行")
                .cancel_text("取消")
                .on_confirm(move |_, cx| {
                    if let Some(entity) = confirm.upgrade() {
                        entity.update(cx, |this, cx| this.confirm(cx));
                    }
                })
                .on_cancel(move |_, cx| {
                    if let Some(entity) = cancel.upgrade() {
                        entity.update(cx, |this, cx| this.cancel(cx));
                    }
                })
                .on_close(move |_, cx| {
                    if let Some(entity) = close.upgrade() {
                        entity.update(cx, |this, cx| this.cancel(cx));
                    }
                })
                .child(div().child(format!("动作：{action}")))
                .child(div().child(format!("权限：{risk}")))
                .child(div().child(format!("说明：{summary}")))
                .child(div().child("参数："))
                .child(div().child(detail)),
        )
    }
}

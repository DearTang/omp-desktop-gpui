//! 通知中心：事件分级 + Windows 系统 Toast。
//!
//! 事件分四类（完成 / 失败 / 等待确认 / 定时任务），统一生成标题与正文；
//! 窗口未激活且用户开启通知时，除提示音与窗口闪烁外，再尽力弹一条系统 Toast
//! （WinRT，AUMID 未注册时系统可能不显示，失败只记日志，不影响提示音与闪烁）。

use crate::completion_notice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    TurnCompleted,
    TurnFailed,
    WaitingApproval,
    ScheduledTask,
}

impl NotificationKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::TurnCompleted => "完成",
            Self::TurnFailed => "失败",
            Self::WaitingApproval => "等待确认",
            Self::ScheduledTask => "定时任务",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub kind: NotificationKind,
    pub title: String,
    pub body: String,
}

/// 按事件类型生成通知文案；上下文（会话标题 / 任务名）为空时用「当前会话」。
pub fn compose(kind: NotificationKind, context: &str) -> Notification {
    let context = truncate_chars(context.trim(), 60);
    let context = if context.is_empty() {
        "当前会话".to_string()
    } else {
        context
    };
    let (title, body) = match kind {
        NotificationKind::TurnCompleted => ("任务完成", format!("{context} 已完成本轮任务")),
        NotificationKind::TurnFailed => ("任务失败", format!("{context} 本轮执行失败，请查看会话")),
        NotificationKind::WaitingApproval => {
            ("等待确认", format!("{context} 有操作等待你的确认"))
        }
        NotificationKind::ScheduledTask => ("定时任务", format!("{context} 已执行")),
    };
    Notification {
        kind,
        title: title.to_string(),
        body,
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// XML 文本转义（Toast 正文由外部内容拼接，必须转义）。
pub fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 生成 ToastGeneric 通知 XML（标题 + 正文两行）。
pub fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape_xml(title),
        escape_xml(body)
    )
}

/// 弹系统 Toast；Windows 用 WinRT，其余平台或失败返回错误。
pub fn show_toast(app_id: &str, title: &str, body: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
        let xml = XmlDocument::new().map_err(|error| format!("创建通知 XML 失败：{error}"))?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, body)))
            .map_err(|error| format!("加载通知 XML 失败：{error}"))?;
        let toast = ToastNotification::CreateToastNotification(&xml)
            .map_err(|error| format!("创建 Toast 失败：{error}"))?;
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
                .map_err(|error| format!("创建 Toast 通知器失败：{error}"))?;
        notifier
            .Show(&toast)
            .map_err(|error| format!("显示 Toast 失败：{error}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app_id, title, body);
        Err("当前平台不支持系统 Toast".to_string())
    }
}

fn spawn_toast(notification: Notification) {
    std::thread::spawn(move || {
        if let Err(error) = show_toast(crate::APP_IDENTIFIER, &notification.title, &notification.body)
        {
            log::debug!("系统 Toast 未显示 kind={} error={error}", notification.kind.label());
        }
    });
}

/// 通用通知入口：开启且窗口未激活时，提示音 + 窗口闪烁 + 系统 Toast。
pub fn notify_event(
    kind: NotificationKind,
    enabled: bool,
    window_active: bool,
    context: &str,
    window: &mut my_gpui_kit::Window,
) {
    if !completion_notice::should_notify(enabled, window_active) {
        return;
    }
    completion_notice::notify_if_needed(enabled, window_active, window);
    spawn_toast(compose(kind, context));
}

/// 轮次结束通知（失败轮用失败文案）。
pub fn notify_turn_finished(
    enabled: bool,
    window_active: bool,
    failed: bool,
    context: &str,
    window: &mut my_gpui_kit::Window,
) {
    let kind = if failed {
        NotificationKind::TurnFailed
    } else {
        NotificationKind::TurnCompleted
    };
    notify_event(kind, enabled, window_active, context, window);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_grades_titles_and_truncates_context() {
        assert_eq!(compose(NotificationKind::TurnCompleted, "修复登录").title, "任务完成");
        assert_eq!(
            compose(NotificationKind::TurnCompleted, "修复登录").body,
            "修复登录 已完成本轮任务"
        );
        assert_eq!(compose(NotificationKind::TurnFailed, "").title, "任务失败");
        assert_eq!(
            compose(NotificationKind::TurnFailed, "  ").body,
            "当前会话 本轮执行失败，请查看会话"
        );
        assert_eq!(compose(NotificationKind::WaitingApproval, "a").title, "等待确认");
        assert_eq!(compose(NotificationKind::ScheduledTask, "日报").title, "定时任务");
        let long = "很".repeat(100);
        let composed = compose(NotificationKind::TurnCompleted, &long);
        assert!(composed.body.starts_with(&"很".repeat(59)));
        assert!(composed.body.contains('…'));
    }

    #[test]
    fn escape_xml_covers_markup_characters() {
        assert_eq!(
            escape_xml("a<b>&\"c\"'d'"),
            "a&lt;b&gt;&amp;&quot;c&quot;&apos;d&apos;"
        );
        assert_eq!(escape_xml("纯文本"), "纯文本");
    }

    #[test]
    fn toast_xml_contains_escaped_title_and_body() {
        let xml = toast_xml("标题<1>", "正文 & 内容");
        assert!(xml.contains("<text>标题&lt;1&gt;</text>"));
        assert!(xml.contains("<text>正文 &amp; 内容</text>"));
        assert!(xml.starts_with("<toast><visual><binding template=\"ToastGeneric\">"));
    }

    #[test]
    fn notification_kind_labels_are_distinct() {
        let labels: Vec<&str> = [
            NotificationKind::TurnCompleted,
            NotificationKind::TurnFailed,
            NotificationKind::WaitingApproval,
            NotificationKind::ScheduledTask,
        ]
        .into_iter()
        .map(NotificationKind::label)
        .collect();
        assert_eq!(labels, vec!["完成", "失败", "等待确认", "定时任务"]);
    }
}

//! 远程访问面板内容：GPUI 版尚未接通远程访问服务，这里如实说明并给出已有配置。
//!
//! Tauri 版的 relay 服务端在 `src-tauri/src/remote/`，没有迁到 `omp-core`；
//! 本面板只读它写下的配置，不假装能开关。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use omp_core::host::AppDirs;

/// 说明文档与仓库地址：配置缺失时给用户一条能自己查的路。
const DOC_URL: &str = "https://gitee.com/argustang/omp-desktop/blob/main/docs/remote-access.md";

/// 读到的远程访问配置摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteAccessInfo {
    pub relay: Option<String>,
    pub enabled: bool,
    pub port: Option<u16>,
}

pub fn render_panel(dirs: &AppDirs, cx: &App) -> impl IntoElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let info = read_info(dirs);
    div()
        .id("remote-access-panel")
        
        .w_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_1()
        .child(
            div()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.warning)
                .bg(p.warning_subtle)
                .text_xs()
                .text_color(p.warning_text)
                .whitespace_normal()
                .child("GPUI 版尚未接通远程访问服务，手机 / 浏览器远程控制暂不可用。"),
        )
        .child(
            my_gpui_kit::MyFieldRow::new("Relay 地址").child(
                div()
                    .text_xs()
                    .text_color(if info.relay.is_some() {
                        p.text_primary
                    } else {
                        p.text_tertiary
                    })
                    .child(info.relay.clone().unwrap_or_else(|| "未登记".into())),
            ),
        )
        .child(
            my_gpui_kit::MyFieldRow::new("是否启用").child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(if info.enabled { "已启用" } else { "未启用" }),
            ),
        )
        .when_some(info.port, |this, port| {
            this.child(
                my_gpui_kit::MyFieldRow::new("监听端口")
                    .child(div().text_xs().text_color(p.text_secondary).child(port.to_string())),
            )
        })
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .whitespace_normal()
                .child("以上信息读自 Tauri 版写下的远程访问配置；GPUI 版不会启动 relay，也不会覆盖它。"),
        )
        .child(
            my_gpui_kit::MyButton::new("remote-access-doc")
                .label("查看远程访问说明")
                .variant(my_gpui_kit::MyButtonVariant::Ghost)
                .on_click(|_, _| {
                    #[cfg(windows)]
                    {
                        let _ = std::process::Command::new("explorer").arg(DOC_URL).spawn();
                    }
                }),
        )
}

/// 从 Tauri 版的配置文件里读 relay 地址与启用状态。
pub fn read_info(dirs: &AppDirs) -> RemoteAccessInfo {
    let Ok(root) = dirs.omp_dir() else {
        return RemoteAccessInfo::default();
    };
    let path = root.join("ompdesktop/remote-access.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return RemoteAccessInfo::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return RemoteAccessInfo::default();
    };
    parse_info(&value)
}

/// 解析配置：字段名以 Tauri 版写下的 JSON 为准，缺失即 `None`。
pub fn parse_info(value: &serde_json::Value) -> RemoteAccessInfo {
    let relay = ["relayUrl", "relay", "relay_url", "url"]
        .iter()
        .find_map(|key| value.get(*key).and_then(|item| item.as_str()))
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let enabled = ["enabled", "active"]
        .iter()
        .find_map(|key| value.get(*key).and_then(|item| item.as_bool()))
        .unwrap_or(false);
    let port = ["port", "listenPort", "listen_port"]
        .iter()
        .find_map(|key| value.get(*key))
        .and_then(|item| match item {
            serde_json::Value::Number(number) => {
                number.as_u64().and_then(|v| u16::try_from(v).ok())
            }
            serde_json::Value::String(text) => text.trim().parse::<u16>().ok(),
            _ => None,
        });
    RemoteAccessInfo {
        relay,
        enabled,
        port,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_relay_config_shapes() {
        let info = parse_info(&serde_json::json!({
            "relayUrl": "https://relay.example.com",
            "enabled": true,
            "port": 8787
        }));
        assert_eq!(info.relay.as_deref(), Some("https://relay.example.com"));
        assert!(info.enabled);
        assert_eq!(info.port, Some(8787));
    }

    #[test]
    fn missing_config_is_all_none() {
        let info = parse_info(&serde_json::json!({}));
        assert_eq!(info, RemoteAccessInfo::default());
        let info = parse_info(&serde_json::json!({"relay": "", "port": "abc"}));
        assert_eq!(info.relay, None);
        assert_eq!(info.port, None);
    }
}

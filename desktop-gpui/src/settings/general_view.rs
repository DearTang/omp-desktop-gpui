//! 通用设置 8 页：语言、启动、运行时、网络代理、通知、快捷键、隐私、诊断。

use my_gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use crate::StatusSnapshot;

use super::model::Catalog;
use super::state::SettingsState;
use super::view::{self, field_label};

/// 通用域 8 个子页（与 settings-fields.json 的 general 域一致）。
pub const GENERAL_PAGES: [&str; 8] = [
    "general.language",
    "general.startup",
    "general.runtime",
    "general.network",
    "general.notifications",
    "general.shortcuts",
    "general.privacy",
    "general.diagnostics",
];

/// 通用域页面统一渲染入口；非通用页返回 `None`。
pub fn render_page(
    state: &SettingsState,
    page: &str,
    window: &mut Window,
    cx: &mut Context<SettingsState>,
) -> Option<AnyElement> {
    if !GENERAL_PAGES.contains(&page) {
        return None;
    }
    let p = my_gpui_kit::palette(cx);
    let catalog = Catalog::get();
    let mut content = div()
        .flex()
        .flex_col()
        .gap_3()
        .id(format!("settings-general-page-{page}"))
        .test_support();
    for (_, fields) in catalog.groups_on(page) {
        let group = fields
            .first()
            .map(|field| field.group_label.clone())
            .unwrap_or_default();
        content = content.child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(group),
        );
        for field in fields {
            content = content.child(view::render_field(state, &field.id, window, cx));
        }
    }
    match page {
        "general.language" => {
            content = content.child(note(
                "界面语言即时作用于设置导航标签；其余界面文案仍以中文为主（降级登记）。",
                p,
            ));
        }
        "general.startup" => {
            content = content.child(note(
                "开机自启写入当前用户启动项（HKCU\\...\\Run）；开发构建与构建目录里的程序不会写入，安装版启动时自动校正失效路径。",
                p,
            ));
        }
        "general.runtime" => {
            content = content.child(note(
                "空闲退出与存活会话数上限已生效；存活上限仅在整树工作集超过内存阈值（GB）时触发回收。子智能体并发上限写入 omp config.yml 的 task.maxConcurrency（引擎侧每会话一份，改后新派发即生效；workflow 并行与多会话不共享此上限）。",
                p,
            ));
        }
        "general.shortcuts" => {
            content = content.child(shortcuts_panel(state, p));
        }
        "general.privacy" => {
            content = content.child(telemetry_panel(state, p));
        }
        "general.diagnostics" => {
            content = content.child(diagnostics_panel(state, &state.status, p));
        }
        _ => {}
    }
    Some(content.into_any_element())
}

fn note(text: &str, p: my_gpui_kit::theme::Palette) -> AnyElement {
    div()
        .px_3()
        .py_2()
        .rounded(px(6.0))
        .text_xs()
        .text_color(p.text_tertiary)
        .child(text.to_string())
        .into_any_element()
}

/// 应用级快捷键只读清单：GPUI 固定注册，Tauri 录制能力未迁移。
fn shortcuts_panel(
    state: &SettingsState,
    p: my_gpui_kit::theme::Palette,
) -> AnyElement {
    let mut block = div()
        .id("settings-shortcuts-panel")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle);
    for (id, binding) in shortcut_rows(&state.values.shortcuts) {
        block = block.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .truncate()
                        .child(field_label(state, &id)),
                )
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(p.border_strong)
                        .text_xs()
                        .child(binding),
                ),
        );
    }
    block
        .child(note(
            "点击上方按键开始录制新快捷键；Esc 取消。录制结果写入设置并在全局生效。",
            p,
        ))
        .into_any_element()
}

/// 快捷键字段与当前绑定：优先取用户覆盖值，否则用默认绑定。
pub fn shortcut_rows(
    overrides: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    ["search", "newSession", "fontIncrease", "fontDecrease", "fontReset"]
        .into_iter()
        .map(|key| {
            let binding = overrides
                .get(key)
                .cloned()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| view::default_shortcut(key).to_string());
            (format!("general.shortcuts.{key}"), binding)
        })
        .collect()
}

fn telemetry_panel(state: &SettingsState, p: my_gpui_kit::theme::Palette) -> AnyElement {
    let status = omp_core::telemetry::consent_status(&state.dirs);
    div()
        .id("settings-telemetry-panel")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child("遥测状态"),
        )
        .child(
            div()
                .text_xs()
                .child(telemetry_summary(&status)),
        )
        .child(note(
            if status.configured {
                if status.mandatory {
                    "当前为测试构建强制遥测模式；事件仅包含封闭枚举、分桶与匿名指纹，上报前经字段白名单校验。"
                } else {
                    "上报仅包含封闭枚举、分桶与匿名指纹；不包含提示词、会话正文、文件路径、URL 或原始错误文本。"
                }
            } else {
                "本机未配置上传端点（configured=false），开关只记录同意状态到 telemetry-consent.json，不发送数据。"
            },
            p,
        ))
        .into_any_element()
}

/// 遥测状态摘要（供面板与单测共用）。
pub fn telemetry_summary(status: &omp_core::telemetry::TelemetryStatus) -> String {
    let mut text = format!(
        "启用：{} · 已确认：{} · 需要同意：{} · 已配置端点：{}",
        yes_no(status.enabled),
        yes_no(!status.consent_required),
        yes_no(status.consent_required),
        yes_no(status.configured)
    );
    text.push_str(&format!(" · 待发送：{}", status.pending));
    if let Some(last_sent) = status.last_sent_at {
        text.push_str(&format!(" · 最近发送：{last_sent}"));
    }
    if let Some(error) = status.last_error.as_deref().filter(|value| !value.is_empty()) {
        text.push_str(&format!(" · 最近错误：{error}"));
    }
    text
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "是"
    } else {
        "否"
    }
}

/// 诊断页运行环境行（复用 StatusSnapshot，不另起探测）。
pub fn diagnostics_lines(status: &StatusSnapshot) -> Vec<(&'static str, String)> {
    vec![
        ("应用版本", status.app_version.to_string()),
        ("omp 版本", status.omp_version.clone()),
        ("运行状态", status.health_text().to_string()),
        ("数据目录", status.data_dir.display().to_string()),
        ("日志目录", status.log_dir.display().to_string()),
    ]
}

fn diagnostics_panel(
    state: &SettingsState,
    status: &StatusSnapshot,
    p: my_gpui_kit::theme::Palette,
) -> AnyElement {
    let mut block = div()
        .id("settings-diagnostics-panel")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child("运行环境"),
        );
    for (label, value) in diagnostics_lines(status) {
        block = block.child(
            div()
                .text_xs()
                .child(format!("{label}：{value}")),
        );
    }
    if let Some(preview) = &state.gc_preview {
        block = block.child(
            div()
                .id("settings-gc-preview-result")
                .test_support()
                .text_xs()
                .text_color(p.text_secondary)
                .child(preview.clone()),
        );
    }
    block.into_any_element()
}

/// 供单测/诊断直接读取的页面列表是否包含指定页。
pub fn is_general_page(page: &str) -> bool {
    GENERAL_PAGES.contains(&page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn general_pages_match_catalog_domain() {
        let catalog = Catalog::get();
        let pages: Vec<&str> = catalog
            .domain_pages("general")
            .into_iter()
            .map(|page| page.id.as_str())
            .collect();
        assert_eq!(pages, GENERAL_PAGES.to_vec());
        assert!(is_general_page("general.language"));
        assert!(!is_general_page("appearance.theme"));
    }

    #[test]
    fn shortcut_rows_fall_back_to_defaults() {
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("search".to_string(), "Ctrl+P".to_string());
        let rows = shortcut_rows(&overrides);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], ("general.shortcuts.search".to_string(), "Ctrl+P".to_string()));
        assert_eq!(rows[1].1, "Ctrl+N");
    }

    #[test]
    fn telemetry_summary_reports_consent_flags() {
        let status = omp_core::telemetry::TelemetryStatus {
            configured: false,
            enabled: true,
            consent_required: true,
            mandatory: false,
            pending: 0,
            last_sent_at: None,
            last_error: None,
        };
        let text = telemetry_summary(&status);
        assert!(text.contains("启用：是"));
        assert!(text.contains("需要同意：是"));
        assert!(text.contains("已配置端点：否"));
    }

    #[test]
    fn diagnostics_lines_include_versions_and_dirs() {
        let status = StatusSnapshot {
            app_version: "1.2.3".into(),
            omp_version: "19.8.0".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: std::path::PathBuf::from("D:/data"),
            log_dir: std::path::PathBuf::from("D:/logs"),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let lines = diagnostics_lines(&status);
        assert!(lines.iter().any(|(label, value)| *label == "应用版本" && value == "1.2.3"));
        assert!(lines.iter().any(|(label, value)| *label == "日志目录" && value == "D:/logs"));
    }

}

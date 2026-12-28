pub mod agent_panels;
pub mod app;
pub mod app_control_dialog;
pub mod app_ui_actions;
pub mod btw_dialog;
pub mod capslock_action;
pub mod capslock_banner;
pub mod capslock_hint;
pub mod command_palette;
pub mod compact_menu;
pub mod completion_notice;
pub mod connection_banner;
pub mod dialogs;
pub mod dropdown;
pub mod events;
pub mod extension_widgets;
pub mod file_tree_panel;
pub mod flow_panel;
pub mod float_ball;
pub mod font_size;
pub mod git_dialog;
pub mod git_panel;
pub mod goal_dialog;
pub mod home_dialogs;
pub mod live_sessions;
pub mod management;
pub mod mcp_pending;
pub mod memories_panel;
pub mod oneshot;
pub mod perf_panel;
pub mod project_ops;
pub mod queue_consolidation;
pub mod queue_panel;
pub mod question_history;
pub mod session_panels;
pub mod reliability;
pub mod remote_access;
pub mod session_actor;
pub mod session_changes_pill;
pub mod session_exit_reason;
pub mod session_info_bar;
pub mod session_namer;
pub mod session_prompt;
pub mod session_side_panel;
pub mod session_stats;
pub mod svg_chart;
pub mod settings;
pub mod terminal_run;
pub mod ui_request;
pub mod sidebar_actions;
pub mod sidebar_model;
pub mod sidebar_view;
pub mod single_instance;
pub mod state;
pub mod task_hud;
pub mod terminal_dock;
pub mod terminal_emulator;
pub mod transcript_float_bar;
pub mod transcript_markdown;
pub mod transcript_status_bar;
pub mod transcript_store;
pub mod transcript_view;
pub mod ui_metrics;
pub mod welcome_state;
pub mod welcome_view;
pub mod window_host;
pub mod workbench;

pub use app::{InstallState, OmpDesktopApp, StatusSnapshot};
use omp_core::host::{AppDirs, RuntimeHost};

pub const APP_IDENTIFIER: &str = env!("OMP_APP_IDENTIFIER");
pub const APP_VERSION: &str = env!("OMP_APP_VERSION");
pub const APP_TITLE: &str = env!("OMP_APP_TITLE");

/// GPUI 的 `font_family` 只认单个真实字体名；`monospace` 在 Windows 上解析不到，
/// 数字/代码等宽文本统一落到系统自带的 Consolas。
pub const MONO_FONT_FAMILY: &str = if cfg!(windows) { "Consolas" } else { "monospace" };

pub fn install_runtime(dirs: AppDirs) {
    events::install();
    if omp_core::host::try_host().is_some() {
        return;
    }
    omp_core::app_state::initialize(&dirs);
    if omp_core::host::install(
        RuntimeHost::new(dirs.clone(), crate::events::sink())
            .with_attachments(std::sync::Arc::new(DesktopAttachments)),
    )
    .is_err()
    {
        return;
    }
    crate::settings::store::install_proxy(&dirs);
}

/// 会话启动附件：app-control 与跨会话协作扩展，经 env 把配置传给扩展。
struct DesktopAttachments;

impl omp_core::host::SessionAttachments for DesktopAttachments {
    fn attachments(
        &self,
        _tab_id: &str,
        cwd: &str,
        cross_session_depth: u32,
        disable_app_control: bool,
    ) -> Vec<(String, Vec<(String, String)>)> {
        let Some(host) = omp_core::host::try_host() else {
            return Vec::new();
        };
        let dirs = host.dirs();
        let mut result = Vec::new();
        if !disable_app_control {
            let settings = omp_core::app_control::settings_get(dirs).unwrap_or_default();
            if settings.enabled {
                if let Err(error) = omp_core::app_control::ensure_extension() {
                    log::warn!("安装主窗动作扩展失败 tab={_tab_id}: {error}");
                } else if let Ok(path) = omp_core::app_control::extension_path() {
                    let env = omp_core::app_control::attachment_env(&settings, cwd);
                    result.push((path.to_string_lossy().into_owned(), env));
                }
            }
        }
        if cross_session_depth == 0 {
            let values = crate::settings::store::load(dirs).unwrap_or_default();
            if values.cross_session {
                let projects = crate::app_ui_actions::local_project_candidates(
                    dirs,
                    Some(cwd),
                    &[],
                );
                let config = omp_core::cross_session::CrossSessionSyncConfig {
                    enabled: true,
                    default_mode: values.cross_session_mode.clone(),
                    output_language: values.output_language.clone(),
                    projects: omp_core::cross_session::collect_local_projects(
                        &projects,
                        Some(cwd),
                        &[],
                    ),
                };
                if let Err(error) = omp_core::cross_session::ensure_extension() {
                    log::warn!("安装跨会话扩展失败 tab={_tab_id}: {error}");
                } else if let Ok(path) = omp_core::cross_session::extension_path() {
                    let env = omp_core::cross_session::attachment_env(&config);
                    result.push((path.to_string_lossy().into_owned(), env));
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod runtime_install_tests {
    use super::*;

    #[test]
    fn repeated_install_keeps_original_host() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            APP_IDENTIFIER,
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        install_runtime(dirs.clone());
        let installed = omp_core::host::try_host().expect("runtime host must be installed");
        let data_dir = installed.dirs().data_dir().to_path_buf();

        install_runtime(dirs);
        install_runtime(AppDirs::new(
            "other-runtime",
            temp.path().join("other-data"),
            temp.path().join("other-config"),
            temp.path().join("other-local"),
            Some(temp.path().to_path_buf()),
        ));
        let current = omp_core::host::try_host().expect("runtime host must remain installed");
        assert!(std::ptr::eq(installed, current));
        assert_eq!(current.dirs().data_dir(), data_dir);
    }

    #[test]
    fn app_identity_matches_build_channel() {
        assert_eq!(
            APP_IDENTIFIER.ends_with(".test"),
            APP_VERSION.ends_with("-test")
        );
        if APP_IDENTIFIER.ends_with(".test") {
            assert_eq!(APP_IDENTIFIER, "com.argustang.ompdesktop.test");
            assert_eq!(APP_TITLE, "OMP Desktop Test");
        } else {
            assert_eq!(APP_IDENTIFIER, "com.argustang.ompdesktop");
            assert_eq!(APP_TITLE, "OMP Desktop");
        }
    }
}

pub mod agent_panels;
pub mod app;
pub mod btw_dialog;
pub mod command_palette;
pub mod compact_menu;
pub mod completion_notice;
pub mod dialogs;
pub mod dropdown;
pub mod events;
pub mod file_tree_panel;
pub mod git_dialog;
pub mod goal_dialog;
pub mod live_sessions;
pub mod management;
pub mod memories_panel;
pub mod oneshot;
pub mod project_ops;
pub mod question_history;
pub mod reliability;
pub mod remote_access;
pub mod session_actor;
pub mod session_info_bar;
pub mod session_prompt;
pub mod session_side_panel;
pub mod session_stats;
pub mod settings;
pub mod sidebar_actions;
pub mod sidebar_model;
pub mod sidebar_view;
pub mod state;
pub mod task_hud;
pub mod terminal_dock;
pub mod transcript_store;
pub mod transcript_view;
pub mod welcome_state;
pub mod welcome_view;
pub mod workbench;

pub use app::{InstallState, OmpDesktopApp, StatusSnapshot};
use omp_core::host::{AppDirs, RuntimeHost};

pub const APP_IDENTIFIER: &str = env!("OMP_APP_IDENTIFIER");
pub const APP_VERSION: &str = env!("OMP_APP_VERSION");
pub const APP_TITLE: &str = env!("OMP_APP_TITLE");

pub fn install_runtime(dirs: AppDirs) {
    events::install();
    if omp_core::host::try_host().is_some() {
        return;
    }
    omp_core::app_state::initialize(&dirs);
    if omp_core::host::install(RuntimeHost::new(dirs.clone(), crate::events::sink())).is_err() {
        return;
    }
    crate::settings::store::install_proxy(&dirs);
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

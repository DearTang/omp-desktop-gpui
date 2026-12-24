//! Shared ompDesktop runtime. Hosts provide paths, event delivery and optional
//! desktop attachments; this crate owns process/session state exactly once.

pub mod agent;
pub mod app_state;
pub mod app_update;
pub mod approval_overlay;
pub mod capabilities;
pub mod catalog;
pub mod context_files;
pub mod desktop_sessions;
pub mod desktop_transfer;
pub mod engine_caps;
pub mod file_storage;
pub mod host;
pub mod lock_util;
pub mod manual_qa_runtime;
pub mod model_catalog;
pub mod model_health;
pub mod omp_bin;
pub mod omp_env;
pub mod path_guard;
pub mod perf;
pub mod plan_detect;
pub mod turn_stats;
pub mod prompt_data;
pub mod prompt_index;
pub mod proxy;
pub mod pty;
pub mod remote_host;
pub mod session_files;
pub mod session_inject;
pub mod session_lean;
pub mod session_plan;
pub mod session_process;
pub mod session_run_state;
pub mod session_sync;
pub mod session_transcript;
pub mod sidebar_order;
pub mod sidebar_state;
pub mod telemetry;
pub mod tool_output;
pub mod usage;
pub mod worktree_owners;

mod telemetry_macros;

pub use host::{quiesce_all, AppDirs, Event, EventSink, RuntimeHost};
pub use regex;

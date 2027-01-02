use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug)]
pub struct AppDirs {
    identifier: String,
    data: PathBuf,
    config: PathBuf,
    local_data: PathBuf,
    log: PathBuf,
    home: Option<PathBuf>,
}

impl AppDirs {
    pub fn new(
        identifier: impl Into<String>,
        data: impl Into<PathBuf>,
        config: impl Into<PathBuf>,
        local_data: impl Into<PathBuf>,
        home: Option<PathBuf>,
    ) -> Self {
        let identifier = identifier.into();
        let local_data = local_data.into();
        Self {
            log: local_data.join("logs"),
            identifier,
            data: data.into(),
            config: config.into(),
            local_data,
            home,
        }
    }

    pub fn from_env(identifier: impl Into<String>) -> Result<Self, String> {
        Self::try_from_env(identifier).map_err(|error| format!("无法定位应用数据目录：{error}"))
    }

    pub fn try_from_env(identifier: impl Into<String>) -> std::io::Result<Self> {
        let identifier = identifier.into();
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let roaming = std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|value| value.join("AppData/Roaming")))
            .ok_or_else(|| std::io::Error::other("无法定位漫游应用数据目录"))?;
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|value| value.join("AppData/Local")))
            .ok_or_else(|| std::io::Error::other("无法定位本地应用数据目录"))?;
        Ok(Self::new(
            identifier.clone(),
            roaming.join(&identifier),
            roaming.join(&identifier),
            local.join(&identifier),
            home,
        ))
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    pub fn local_data_dir(&self) -> &Path {
        &self.local_data
    }

    pub fn log_dir(&self) -> &Path {
        &self.log
    }

    pub fn home_dir(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub fn omp_dir(&self) -> Result<PathBuf, String> {
        self.home
            .as_ref()
            .map(|home| home.join(".omp/agent"))
            .ok_or_else(|| "无法确定用户主目录".to_string())
    }

    pub fn data_file(&self, name: impl AsRef<Path>) -> PathBuf {
        self.data.join(name)
    }

    pub fn config_file(&self, name: impl AsRef<Path>) -> PathBuf {
        self.config.join(name)
    }
}

pub enum Event {
    Frame {
        tab_id: String,
        frame: String,
    },
    Log {
        tab_id: String,
        line: String,
    },
    Exit {
        tab_id: String,
        code: Option<i32>,
        detail: Option<String>,
    },
    PtyOutput {
        tab_id: String,
        data: String,
    },
    PtyExit {
        tab_id: String,
    },
    Other {
        /// 定向会话；None 表示进程级事件。
        tab_id: Option<String>,
        name: String,
        payload: serde_json::Value,
    },
}

pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: Event);
}

#[derive(Default)]
pub struct NullEvents;

impl EventSink for NullEvents {
    fn emit(&self, _event: Event) {}
}

pub struct RuntimeHost {
    dirs: AppDirs,
    events: Arc<dyn EventSink>,
    telemetry: Option<Arc<dyn crate::telemetry::TelemetrySink>>,
    attachments: Option<Arc<dyn SessionAttachments>>,
    before_session_sync: Option<Arc<dyn Fn(&AppDirs) + Send + Sync>>,
    on_tab_detached: Option<Arc<dyn Fn(&str) + Send + Sync>>,
}

pub trait SessionAttachments: Send + Sync + 'static {
    fn attachments(
        &self,
        tab_id: &str,
        cwd: &str,
        cross_session_depth: u32,
        disable_app_control: bool,
    ) -> Vec<(String, Vec<(String, String)>)>;
}

static HOST: OnceLock<RuntimeHost> = OnceLock::new();

pub fn install(host: RuntimeHost) -> Result<(), String> {
    HOST.set(host)
        .map_err(|_| "共享运行时宿主已初始化".to_string())
}

pub fn host() -> &'static RuntimeHost {
    static FALLBACK: std::sync::LazyLock<RuntimeHost> = std::sync::LazyLock::new(|| {
        log::error!("共享运行时宿主尚未初始化：回退到临时目录空宿主");
        let root = std::env::temp_dir().join("ompdesktop-uninitialized");
        RuntimeHost::new(
            AppDirs::new(
                "ompdesktop-uninitialized",
                root.join("data"),
                root.join("config"),
                root.join("local"),
                None,
            ),
            Arc::new(NullEvents),
        )
    });
    HOST.get().unwrap_or_else(|| &*FALLBACK)
}

pub fn try_host() -> Option<&'static RuntimeHost> {
    HOST.get()
}

pub fn events() -> Option<&'static dyn EventSink> {
    try_host().map(|host| host.events.as_ref())
}

pub fn telemetry() -> Option<&'static dyn crate::telemetry::TelemetrySink> {
    try_host().and_then(|host| host.telemetry.as_deref())
}

impl RuntimeHost {
    pub fn new(dirs: AppDirs, events: Arc<dyn EventSink>) -> Self {
        Self {
            dirs,
            events,
            telemetry: None,
            attachments: None,
            before_session_sync: None,
            on_tab_detached: None,
        }
    }

    pub fn dirs(&self) -> &AppDirs {
        &self.dirs
    }

    pub fn with_telemetry(mut self, telemetry: Arc<dyn crate::telemetry::TelemetrySink>) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    pub fn with_attachments(mut self, attachments: Arc<dyn SessionAttachments>) -> Self {
        self.attachments = Some(attachments);
        self
    }

    pub fn with_before_session_sync(
        mut self,
        callback: Arc<dyn Fn(&AppDirs) + Send + Sync>,
    ) -> Self {
        self.before_session_sync = Some(callback);
        self
    }

    pub fn with_tab_detached(mut self, callback: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        self.on_tab_detached = Some(callback);
        self
    }

    pub fn session_attachments(
        &self,
        tab_id: &str,
        cwd: &str,
        cross_session_depth: u32,
        disable_app_control: bool,
    ) -> Vec<(String, Vec<(String, String)>)> {
        self.attachments
            .as_ref()
            .map(|attachments| {
                attachments.attachments(tab_id, cwd, cross_session_depth, disable_app_control)
            })
            .unwrap_or_default()
    }

    pub fn before_session_sync(&self) {
        if let Some(callback) = &self.before_session_sync {
            callback(&self.dirs);
        }
    }

    pub fn detach_tab(&self, tab_id: &str) {
        if let Some(callback) = &self.on_tab_detached {
            callback(tab_id);
        }
    }
}

pub fn quiesce_all() {
    crate::agent::kill_all();
    crate::pty::kill_all();
}

pub fn emit_other(tab_id: Option<&str>, name: impl Into<String>, payload: serde_json::Value) {
    if let Some(events) = events() {
        events.emit(Event::Other {
            tab_id: tab_id.map(str::to_string),
            name: name.into(),
            payload,
        });
    }
}

pub fn emit_frame(tab_id: &str, frame: String) {
    if let Some(events) = events() {
        events.emit(Event::Frame {
            tab_id: tab_id.to_string(),
            frame,
        });
    }
}

pub fn emit_log(tab_id: &str, line: String) {
    if let Some(events) = events() {
        events.emit(Event::Log {
            tab_id: tab_id.to_string(),
            line,
        });
    }
}

pub fn emit_exit(tab_id: &str, code: Option<i32>, detail: Option<String>) {
    if let Some(events) = events() {
        events.emit(Event::Exit {
            tab_id: tab_id.to_string(),
            code,
            detail,
        });
    }
}

pub fn emit_pty_output(tab_id: &str, data: String) {
    if let Some(events) = events() {
        events.emit(Event::PtyOutput {
            tab_id: tab_id.to_string(),
            data,
        });
    }
}

pub fn emit_pty_exit(tab_id: &str) {
    if let Some(events) = events() {
        events.emit(Event::PtyExit {
            tab_id: tab_id.to_string(),
        });
    }
}

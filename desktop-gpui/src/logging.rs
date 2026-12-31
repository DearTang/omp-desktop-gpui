//! 本地日志落盘、轮转、空闲清理、panic 兜底与诊断尾读。
//!
//! 所有落盘与导出内容统一经 `omp_core::redact::scrub` 脱敏；本地日志不受遥测开关影响。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use chrono::Local;
use log::{Level, LevelFilter, Log, Metadata, Record};

const APP_LOG: &str = "app.log";
const ERROR_LOG: &str = "app-error.log";
const PANIC_LOG: &str = "panic.log";
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TAIL_BYTES: usize = 64 * 1024;
const CHANNEL_CAPACITY: usize = 2048;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

enum LogMessage {
    Line { level: Level, text: String },
    Flush(mpsc::Sender<()>),
    Cleanup(u64),
    Shutdown(mpsc::Sender<()>),
}

struct AppLogger {
    tx: SyncSender<LogMessage>,
    level: LevelFilter,
}

impl Log for AppLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = format!(
            "{} [{}] {}: {}",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            record.target(),
            record.args()
        );
        // 有界队列：日志洪峰时丢弃新行，绝不阻塞业务线程。
        let _ = self.tx.try_send(LogMessage::Line {
            level: record.level(),
            text,
        });
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<AppLogger> = OnceLock::new();
static PANIC_LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static PANIC_HOOK_INSTALLED: std::sync::Once = std::sync::Once::new();

fn parse_level(raw: Option<String>) -> LevelFilter {
    match raw.as_deref().map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("error") => LevelFilter::Error,
        Some("warn") => LevelFilter::Warn,
        Some("info") => LevelFilter::Info,
        Some("debug") => LevelFilter::Debug,
        Some("trace") => LevelFilter::Trace,
        Some("off") => LevelFilter::Off,
        _ => LevelFilter::Info,
    }
}

fn retention_days(dirs: &omp_core::host::AppDirs) -> u64 {
    let value = crate::settings::store::load(dirs)
        .map(|settings| settings.log_retention)
        .unwrap_or_else(|_| "7d".into());
    match value.as_str() {
        "3d" => 3,
        "14d" => 14,
        "30d" => 30,
        _ => 7,
    }
}

/// 进程级日志初始化；只能在生产入口调用一次，测试不调用。
pub fn init(dirs: omp_core::host::AppDirs) -> bool {
    let log_dir = dirs.log_dir().to_path_buf();
    if fs::create_dir_all(&log_dir).is_err() {
        return false;
    }
    if LOGGER.get().is_some() {
        return false;
    }
    let level = parse_level(std::env::var("OMP_LOG_LEVEL").ok());
    let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
    let logger = LOGGER.get_or_init(|| AppLogger {
        tx: tx.clone(),
        level,
    });
    if log::set_logger(logger).is_err() {
        return false;
    }
    log::set_max_level(level);
    let days = retention_days(&dirs);
    let writer = LogWriter::new(log_dir.clone());
    let _ = std::thread::Builder::new()
        .name("omp-log-writer".into())
        .spawn(move || writer.run(rx, days));
    install_panic_hook(log_dir);
    true
}

/// 请求写线程把已收日志落盘（诊断读取前的屏障），最多等待 500ms。
pub fn flush_now() {
    let Some(logger) = LOGGER.get() else { return };
    let (ack_tx, ack_rx) = mpsc::channel();
    if logger.tx.try_send(LogMessage::Flush(ack_tx)).is_ok() {
        let _ = ack_rx.recv_timeout(Duration::from_millis(500));
    }
}

/// 设置保存后立即按新保留期清理归档日志。
pub fn cleanup_now(dirs: &omp_core::host::AppDirs) {
    if let Some(logger) = LOGGER.get() {
        let _ = logger
            .tx
            .try_send(LogMessage::Cleanup(retention_days(dirs)));
    }
}

/// 退出时刷盘并停止写线程；最多等待 2 秒。
pub fn shutdown() {
    flush_now();
    let Some(logger) = LOGGER.get() else { return };
    let (ack_tx, ack_rx) = mpsc::channel();
    if logger.tx.send(LogMessage::Shutdown(ack_tx)).is_ok() {
        let _ = ack_rx.recv_timeout(Duration::from_secs(2));
    }
}

/// 读取活动日志末尾 `max_bytes` 字节（默认 64 KiB），返回已脱敏文本。
pub fn tail_logs(log_dir: &Path, max_bytes: usize) -> Option<String> {
    flush_now();
    let path = [APP_LOG, ERROR_LOG, PANIC_LOG]
        .iter()
        .map(|name| log_dir.join(name))
        .filter(|path| path.is_file())
        .max_by_key(|path| {
            fs::metadata(path)
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        })?;
    let bytes = tail_bytes(&path, max_bytes).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(omp_core::redact::scrub(&String::from_utf8_lossy(&bytes)))
}

fn tail_bytes(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes as u64);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut bytes)?;
    if start > 0 {
        if let Some(index) = bytes.iter().position(|byte| *byte == b'\n') {
            bytes.drain(..=index);
        }
    }
    Ok(bytes)
}

/// 将摘要与最近 64 KiB 日志写成单个诊断文本文件，内容全部脱敏。
pub fn write_diagnostics_report(
    log_dir: &Path,
    destination: &Path,
    summary: &str,
) -> Result<(), String> {
    let tail = tail_logs(log_dir, MAX_TAIL_BYTES).unwrap_or_else(|| "（未找到日志文件）".into());
    let text = format!(
        "{}\n\n---- 日志（最近 64 KiB）----\n{}",
        omp_core::redact::scrub(summary),
        tail
    );
    omp_core::file_storage::atomic_write(destination, text.as_bytes())
}

struct RotatingFile {
    path: PathBuf,
    file: Option<File>,
    size: u64,
}

impl RotatingFile {
    fn new(path: PathBuf) -> Self {
        let (file, size) = open_append(&path)
            .map(|file| {
                let size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
                (Some(file), size)
            })
            .unwrap_or((None, 0));
        Self { path, file, size }
    }

    fn write_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        if self.size > 0 && self.size + bytes.len() as u64 > MAX_FILE_BYTES {
            self.rotate();
        }
        // 极端情况下无法重开日志文件：丢弃该行，业务继续运行。
        if self.file.is_none() {
            self.file = open_append(&self.path).ok();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if file.write_all(bytes).is_ok() {
            self.size += bytes.len() as u64;
        }
    }

    fn rotate(&mut self) {
        self.file.take();
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let archived = PathBuf::from(format!("{}.{}", self.path.display(), stamp));
        let renamed = fs::rename(&self.path, &archived).is_ok();
        // 轮转失败（Windows 句柄被占用等）时继续写当前文件，保证日志不丢。
        if renamed {
            self.size = 0;
        }
        if let Ok(file) = open_append(&self.path) {
            if !renamed {
                self.size = file.metadata().map(|meta| meta.len()).unwrap_or(self.size);
            }
            self.file = Some(file);
        }
    }

    fn flush(&mut self) {
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
    }
}

fn open_append(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

struct LogWriter {
    dir: PathBuf,
    app: RotatingFile,
    error: RotatingFile,
}

impl LogWriter {
    fn new(dir: PathBuf) -> Self {
        Self {
            app: RotatingFile::new(dir.join(APP_LOG)),
            error: RotatingFile::new(dir.join(ERROR_LOG)),
            dir,
        }
    }

    fn run(mut self, rx: Receiver<LogMessage>, mut days: u64) {
        cleanup_logs(&self.dir, days);
        let mut last_cleanup = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(LogMessage::Line { level, text }) => {
                    let line = format!("{}\n", omp_core::redact::scrub(&text));
                    self.app.write_line(&line);
                    if level <= Level::Error {
                        self.error.write_line(&line);
                    }
                }
                Ok(LogMessage::Flush(ack)) => {
                    self.app.flush();
                    self.error.flush();
                    let _ = ack.send(());
                }
                Ok(LogMessage::Cleanup(new_days)) => {
                    days = new_days;
                    cleanup_logs(&self.dir, days);
                }
                Ok(LogMessage::Shutdown(ack)) => {
                    self.app.flush();
                    self.error.flush();
                    let _ = ack.send(());
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if last_cleanup.elapsed() >= CLEANUP_INTERVAL {
                cleanup_logs(&self.dir, days);
                last_cleanup = Instant::now();
            }
        }
    }
}

fn is_managed_archive(name: &str) -> bool {
    (name.starts_with("app.log.") || name.starts_with("app-error.log.") || name.starts_with("panic.log."))
        && name.len() > 8
}

fn archive_timestamp(name: &str, fallback: SystemTime) -> SystemTime {
    let stamp = ["app.log.", "app-error.log.", "panic.log."]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix));
    stamp
        .and_then(|value| chrono::NaiveDateTime::parse_from_str(value, "%Y%m%d-%H%M%S").ok())
        .map(|value| SystemTime::from(value.and_local_timezone(Local).earliest().unwrap_or_else(Local::now)))
        .unwrap_or(fallback)
}

/// 清理超保留期与超过 32 MiB 总上限的最旧归档；活动日志文件永不删除。
pub fn cleanup_logs(dir: &Path, retention_days: u64) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(retention_days.saturating_mul(24 * 60 * 60)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut archives: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        total += meta.len();
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_managed_archive(&name) {
            let modified = archive_timestamp(&name, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            if modified < cutoff && fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(meta.len());
                continue;
            }
            archives.push((modified, meta.len(), path));
        }
    }
    archives.sort_by_key(|(modified, _, _)| *modified);
    for (_, size, path) in archives {
        if total <= MAX_TOTAL_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

fn telemetry_location(location: &str) -> String {
    let normalized = location.replace('\\', "/");
    for prefix in ["desktop-gpui/src/", "omp-core/src/", "src/"] {
        if let Some(index) = normalized.find(prefix) {
            return normalized[index..].to_string();
        }
    }
    normalized
}

fn panic_location(info: &std::panic::PanicHookInfo<'_>) -> String {
    info.location()
        .map(|location| {
            format!(
                "{}:{}",
                location.file().replace('\\', "/"),
                location.line()
            )
        })
        .unwrap_or_else(|| "unknown".into())
}

/// panic.log 走直接追加（避免日志通道锁重入），但超过上限先归档，防止反复 panic 无限增长。
fn append_panic_log(dir: &Path, line: &str) {
    let path = dir.join(PANIC_LOG);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_FILE_BYTES) {
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let archive = dir.join(format!("{PANIC_LOG}.{stamp}"));
        let _ = fs::rename(&path, archive);
    }
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

fn install_panic_hook(log_dir: PathBuf) {
    PANIC_HOOK_INSTALLED.call_once(|| {
        let _ = PANIC_LOG_DIR.set(log_dir);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = panic_location(info);
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("非字符串 panic");
            if let Some(dir) = PANIC_LOG_DIR.get() {
                // location 也可能是依赖绝对路径（含本机用户名），与 payload 同样脱敏。
                let line = format!(
                    "{} [PANIC] {}: {}\n",
                    Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                    omp_core::redact::scrub(&location),
                    omp_core::redact::scrub(payload)
                );
                // panic.log 使用独立追加写入，不经过日志通道，避免通道锁重入。
                append_panic_log(dir, &line);
            }
            if let Some(sink) = omp_core::host::telemetry() {
                sink.record_panic(&telemetry_location(&location));
            }
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_last_bytes_and_scrubs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_LOG);
        let mut text = String::new();
        for index in 0..2000 {
            text.push_str(&format!("line {index} token=sk-abcdefghijklmnopqrstuvwxyz012345\n"));
        }
        fs::write(&path, text).unwrap();
        let tail = tail_logs(dir.path(), 1024).unwrap();
        assert!(tail.len() <= 1024);
        assert!(!tail.contains("sk-abcdefghijklmnopqrstuvwxyz012345"));
        assert!(tail.contains("<已遮罩>"));
    }

    #[test]
    fn cleanup_removes_old_archives_but_keeps_active_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(APP_LOG), b"active").unwrap();
        fs::write(dir.path().join("app.log.20200101-000000"), vec![b'x'; 1024]).unwrap();
        cleanup_logs(dir.path(), 3);
        assert!(dir.path().join(APP_LOG).is_file());
        assert!(!dir.path().join("app.log.20200101-000000").exists());
    }

    #[test]
    fn rotation_failure_or_success_keeps_log_writable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_LOG);
        let mut file = RotatingFile::new(path.clone());
        file.write_line("first\n");
        file.size = MAX_FILE_BYTES;
        file.write_line("second\n");
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("second"));
        assert!(dir.path().read_dir().unwrap().flatten().count() >= 1);
    }

    #[test]
    fn panic_log_rotates_before_it_grows_unbounded() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(PANIC_LOG),
            vec![b'x'; (MAX_FILE_BYTES + 16) as usize],
        )
        .unwrap();
        append_panic_log(dir.path(), "new panic\n");
        assert_eq!(
            fs::read_to_string(dir.path().join(PANIC_LOG)).unwrap(),
            "new panic\n"
        );
        let archives = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("panic.log.")
            })
            .count();
        assert_eq!(archives, 1, "超限的 panic.log 应归档为 panic.log.<时间戳>");
    }

    #[test]
    fn diagnostics_report_is_single_scrubbed_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(APP_LOG), "msg a@b.com 10.1.2.3\n").unwrap();
        let target = dir.path().join("diag.txt");
        write_diagnostics_report(dir.path(), &target, "summary token sk-abcdefghijklmnopqrstuvwxyz012345").unwrap();
        let report = fs::read_to_string(&target).unwrap();
        assert!(!report.contains("a@b.com"));
        assert!(!report.contains("10.1.2.3"));
        assert!(!report.contains("sk-abcdefghijklmnopqrstuvwxyz012345"));
    }
}

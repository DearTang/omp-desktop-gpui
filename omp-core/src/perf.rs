//! 当前进程树的真实 CPU / 内存采样；不依赖 GPUI 或 Tauri。

use std::collections::{HashMap, HashSet};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

#[derive(Clone, Debug, Default)]
pub struct ProcessReading {
    pub pid: u32,
    pub parent_pid: u32,
    pub cpu_ticks: u64,
    pub working_set_bytes: u64,
    pub commit_bytes: u64,
    /// 可执行文件名（如 `omp.exe`）；读不到为空。
    pub name: String,
    /// 命令行；读不到为空，归类时退回「跟随父进程」。
    pub command_line: String,
}

/// 进程性质：页脚读数按它分项。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProcessCategory {
    Ui,
    Engine,
    Mcp,
    UserTool,
    #[default]
    Other,
}

impl ProcessCategory {
    /// 分类名对齐 Tauri 版 `omp.perfCategory` 词条（界面 / 引擎 / MCP 服务 / 用户项目工具）。
    pub fn label(self) -> &'static str {
        match self {
            Self::Ui => "界面",
            Self::Engine => "引擎",
            Self::Mcp => "MCP 服务",
            Self::UserTool => "用户项目工具",
            Self::Other => "其他",
        }
    }
}

/// 一个分类的汇总。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfCategory {
    pub name: String,
    pub process_count: usize,
    pub working_set_bytes: u64,
}

/// 单个进程的内存占用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfProcess {
    pub name: String,
    pub working_set_bytes: u64,
}

/// 一个会话子树的占用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfSession {
    pub tab_id: String,
    pub working_set_bytes: u64,
    pub commit_bytes: u64,
    pub process_count: usize,
}

/// Top 进程条数上限。
const TOP_PROCESSES: usize = 8;
/// 会话条数上限。
const MAX_SESSIONS: usize = 10;
/// `omp ps` 的等待上限：daemon 查询本身是本地 IPC，超时即降级展示。
const DAEMON_TIMEOUT: Duration = Duration::from_secs(5);

/// 一个常驻 daemon 单元（`omp ps` 的 `reports[].units[]`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DaemonUnit {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub state: String,
    pub scope_kind: String,
    pub scope_name: String,
    pub pids: Vec<u32>,
    /// 由本机进程采样按 pids 聚合；读取不到的进程不计。
    pub working_set_bytes: u64,
    pub leases: u32,
    /// 仅 `policy.hold == "leases"` 时给出。
    pub idle_ms: Option<u64>,
    pub idle_at: Option<u64>,
    pub idle_overdue: bool,
}

/// daemon 单元查询结果。`available == false` 表示未查到（未安装 / 失败 / 超时），
/// `error` 写明降级原因。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DaemonUnits {
    pub available: bool,
    pub daemon_pid: Option<u32>,
    pub units: Vec<DaemonUnit>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct PerfSnapshot {
    pub cpu_percent: Option<f64>,
    pub memory_bytes: u64,
    pub working_set_bytes: u64,
    pub commit_bytes: u64,
    pub process_count: usize,
    /// 按工作集降序，空分类不列。
    pub categories: Vec<PerfCategory>,
    /// 按工作集降序，最多 [`TOP_PROCESSES`] 条。
    pub top_processes: Vec<PerfProcess>,
    /// 各会话子树占用；无会话标记时为空。
    pub sessions: Vec<PerfSession>,
    /// daemon 单元（`omp ps`）；失败时 `available == false` 且 `error` 有原因。
    pub daemon: DaemonUnits,
}

struct Baseline {
    at: Instant,
    ticks: u64,
}

static BASELINE: Mutex<Option<Baseline>> = Mutex::new(None);
/// 最近一次整树工作集读数；0 表示尚未采样。
static LAST_WORKING_SET: AtomicU64 = AtomicU64::new(0);

/// 记录整树工作集（字节），供存活上限的内存闸门读取。
pub fn record_working_set(bytes: u64) {
    LAST_WORKING_SET.store(bytes, Ordering::Relaxed);
}

/// 最近一次整树工作集读数；None 表示尚未采样。
pub fn last_working_set() -> Option<u64> {
    let bytes = LAST_WORKING_SET.load(Ordering::Relaxed);
    (bytes > 0).then_some(bytes)
}

pub fn snapshot(_dirs: &crate::host::AppDirs) -> PerfSnapshot {
    let readings = process_readings();
    let root = std::process::id();
    let pids = descendant_pids(root, &readings);
    let selected: Vec<_> = readings
        .iter()
        .filter(|reading| pids.contains(&reading.pid))
        .collect();
    let ticks = selected
        .iter()
        .map(|reading| reading.cpu_ticks)
        .sum::<u64>();
    let working_set_bytes = selected
        .iter()
        .map(|reading| reading.working_set_bytes)
        .sum();
    record_working_set(working_set_bytes);
    let commit_bytes = selected.iter().map(|reading| reading.commit_bytes).sum();
    let cpu_percent = sample_cpu(ticks);
    let categories = summarize_categories(&selected, &readings, root);
    let top_processes = top_processes(&selected);
    let session_pids = crate::agent::shared_registry().session_pids();
    let sessions = aggregate_sessions(&session_pids, &readings);
    let daemon = probe_daemon(&readings);
    PerfSnapshot {
        cpu_percent,
        memory_bytes: working_set_bytes,
        working_set_bytes,
        commit_bytes,
        process_count: selected.len(),
        categories,
        top_processes,
        sessions,
        daemon,
    }
}

/// 按会话子进程根件聚合占用：每个会话的子树取并集，按工作集降序截断。
fn aggregate_sessions(
    session_pids: &[(String, u32)],
    readings: &[ProcessReading],
) -> Vec<PerfSession> {
    let by_pid: HashMap<u32, &ProcessReading> =
        readings.iter().map(|reading| (reading.pid, reading)).collect();
    let mut per_tab: HashMap<&str, HashSet<u32>> = HashMap::new();
    for (tab_id, pid) in session_pids {
        if !by_pid.contains_key(pid) {
            continue;
        }
        per_tab
            .entry(tab_id.as_str())
            .or_default()
            .extend(descendant_pids(*pid, readings));
    }
    let mut sessions: Vec<PerfSession> = per_tab
        .into_iter()
        .map(|(tab_id, pids)| {
            let mut working_set_bytes = 0u64;
            let mut commit_bytes = 0u64;
            let mut process_count = 0usize;
            for pid in pids {
                if let Some(reading) = by_pid.get(&pid) {
                    working_set_bytes =
                        working_set_bytes.saturating_add(reading.working_set_bytes);
                    commit_bytes = commit_bytes.saturating_add(reading.commit_bytes);
                    process_count += 1;
                }
            }
            PerfSession {
                tab_id: tab_id.to_string(),
                working_set_bytes,
                commit_bytes,
                process_count,
            }
        })
        .filter(|session| session.process_count > 0)
        .collect();
    sessions.sort_by(|left, right| {
        right
            .working_set_bytes
            .cmp(&left.working_set_bytes)
            .then_with(|| left.tab_id.cmp(&right.tab_id))
    });
    sessions.truncate(MAX_SESSIONS);
    sessions
}

fn daemon_unavailable(error: impl Into<String>) -> DaemonUnits {
    DaemonUnits {
        error: Some(error.into()),
        ..Default::default()
    }
}

/// 通过真实 `omp ps --all --plain --json` 查询 daemon 单元；任何失败降级为
/// `available == false` 并保留中文原因。
pub fn probe_daemon(readings: &[ProcessReading]) -> DaemonUnits {
    let Some(executable) = crate::omp_env::resolve_omp_executable() else {
        return daemon_unavailable("未找到 omp 可执行文件，无法查询 daemon 单元");
    };
    match run_omp_ps(&executable) {
        Ok(json) => match parse_daemon_units(&json, readings, unix_ms()) {
            Ok(units) => units,
            Err(error) => daemon_unavailable(error),
        },
        Err(error) => daemon_unavailable(error),
    }
}

fn run_omp_ps(executable: &str) -> Result<String, String> {
    let mut command = Command::new(executable);
    command
        .args(["ps", "--all", "--plain", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动 omp ps 失败：{error}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            use std::io::Read;
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            use std::io::Read;
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let deadline = Instant::now() + DAEMON_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "omp ps 查询超时（{} 秒），daemon 可能未响应",
                        DAEMON_TIMEOUT.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待 omp ps 失败：{error}"));
            }
        }
    };
    let stdout_bytes = stdout_reader.join().unwrap_or_default();
    let stderr_bytes = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("omp ps 退出码 {}", status.code().unwrap_or(-1))
        } else {
            format!("omp ps 失败：{stderr}")
        });
    }
    let stdout = String::from_utf8_lossy(&stdout_bytes).to_string();
    if stdout.trim().is_empty() {
        return Err("omp ps 未返回输出（daemon 可能正在更新或未启动）".into());
    }
    Ok(stdout)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct PsUnit {
    id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    label: String,
    state: String,
    scope: PsScope,
    #[serde(default)]
    pids: Vec<u32>,
    #[serde(default)]
    leases: u32,
    policy: PsPolicy,
    #[serde(default, rename = "idleAt")]
    idle_at: Option<u64>,
}

#[derive(Deserialize)]
struct PsScope {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    dir: String,
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct PsPolicy {
    #[serde(default)]
    hold: String,
    #[serde(default, rename = "idleMs")]
    idle_ms: u64,
}

#[derive(Deserialize)]
struct PsReport {
    #[serde(default)]
    units: Vec<PsUnit>,
}

#[derive(Deserialize)]
struct PsDaemon {
    #[serde(default)]
    pid: Option<u32>,
}

#[derive(Deserialize)]
struct PsOutput {
    #[serde(default)]
    daemon: Option<PsDaemon>,
    #[serde(default)]
    reports: Vec<PsReport>,
}

/// 解析 `omp ps --plain --json` 输出；空输出或非法 JSON 均返回中文错误。
pub fn parse_daemon_units(
    json: &str,
    readings: &[ProcessReading],
    now_ms: u64,
) -> Result<DaemonUnits, String> {
    if json.trim().is_empty() {
        return Err("omp ps 未返回输出（daemon 可能正在更新或未启动）".into());
    }
    let parsed: PsOutput =
        serde_json::from_str(json).map_err(|error| format!("解析 omp ps 输出失败：{error}"))?;
    let by_pid: HashMap<u32, &ProcessReading> =
        readings.iter().map(|reading| (reading.pid, reading)).collect();
    let mut units = Vec::new();
    for report in parsed.reports {
        for unit in report.units {
            if !matches!(
                unit.state.as_str(),
                "starting" | "running" | "ready" | "restarting" | "stopping"
            ) {
                continue;
            }
            let (scope_kind, scope_name) = match unit.scope.kind.as_str() {
                "project" => ("project", unit.scope.dir),
                "session" => ("session", unit.scope.id),
                _ => ("global", String::new()),
            };
            let idle_ms = (unit.policy.hold == "leases").then_some(unit.policy.idle_ms);
            let idle_overdue = matches!((unit.leases, idle_ms, unit.idle_at), (0, Some(_), Some(at)) if now_ms > at);
            let working_set_bytes = unit
                .pids
                .iter()
                .filter_map(|pid| by_pid.get(pid))
                .map(|reading| reading.working_set_bytes)
                .sum();
            units.push(DaemonUnit {
                id: unit.id,
                kind: unit.kind,
                label: if unit.label.is_empty() {
                    unit.key
                } else {
                    unit.label
                },
                state: unit.state,
                scope_kind: scope_kind.to_string(),
                scope_name,
                pids: unit.pids,
                working_set_bytes,
                leases: unit.leases,
                idle_ms,
                idle_at: unit.idle_at,
                idle_overdue,
            });
        }
    }
    units.sort_by(|a, b| {
        b.idle_overdue
            .cmp(&a.idle_overdue)
            .then_with(|| b.leases.cmp(&a.leases))
            .then_with(|| a.label.cmp(&b.label))
    });
    Ok(DaemonUnits {
        available: true,
        daemon_pid: parsed.daemon.and_then(|daemon| daemon.pid),
        units,
        error: None,
    })
}

/// 按分类汇总工作集，按大小降序。
fn summarize_categories(
    selected: &[&ProcessReading],
    all: &[ProcessReading],
    root: u32,
) -> Vec<PerfCategory> {
    // 自根向下逐层归类：父分类必须先算出来，否则「跟随父进程」会因哈希顺序而不确定。
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for reading in all {
        children
            .entry(reading.parent_pid)
            .or_default()
            .push(reading.pid);
    }
    let by_pid: HashMap<u32, &ProcessReading> =
        all.iter().map(|reading| (reading.pid, reading)).collect();
    let mut categories: HashMap<u32, ProcessCategory> = HashMap::new();
    let mut queue = vec![(root, None)];
    while let Some((pid, inherited)) = queue.pop() {
        let Some(reading) = by_pid.get(&pid) else {
            continue;
        };
        let category = categorize(reading, inherited);
        categories.insert(pid, category);
        if let Some(next) = children.get(&pid) {
            for child in next {
                queue.push((*child, Some(category)));
            }
        }
    }
    let mut by_category: HashMap<ProcessCategory, (usize, u64)> = HashMap::new();
    for reading in selected {
        let category = categories
            .get(&reading.pid)
            .copied()
            .unwrap_or(ProcessCategory::Engine);
        let entry = by_category.entry(category).or_default();
        entry.0 += 1;
        entry.1 += reading.working_set_bytes;
    }
    let mut out: Vec<PerfCategory> = by_category
        .into_iter()
        .map(|(category, (count, bytes))| PerfCategory {
            name: category.label().to_string(),
            process_count: count,
            working_set_bytes: bytes,
        })
        .collect();
    out.sort_by(|a, b| b.working_set_bytes.cmp(&a.working_set_bytes));
    out
}

/// 归类：先按命令行判，判不出跟随父进程。
pub fn categorize(reading: &ProcessReading, parent: Option<ProcessCategory>) -> ProcessCategory {
    let command = reading.command_line.as_str();
    let name = reading.name.to_lowercase();
    if !command.is_empty() {
        if command.contains("--webview-exe-name=ompdesktop") || name.starts_with("ompdesktop") {
            return ProcessCategory::Ui;
        }
        if command.contains("pi-coding-agent")
            || command.contains("@oh-my-pi")
            || command.contains("__omp_worker")
        {
            return ProcessCategory::Engine;
        }
        if is_mcp(command, &name) {
            return ProcessCategory::Mcp;
        }
        if is_user_tool(command) {
            return ProcessCategory::UserTool;
        }
    } else if name.starts_with("ompdesktop") {
        return ProcessCategory::Ui;
    }
    parent.unwrap_or(ProcessCategory::Engine)
}

fn is_mcp(command: &str, name: &str) -> bool {
    const MARKERS: [&str; 1] = ["chrome-devtools-mcp"];
    command.contains("--mcp")
        || command.contains("serve --mcp")
        || name.contains("mcp")
        || MARKERS.iter().any(|marker| command.contains(marker))
}

fn is_user_tool(command: &str) -> bool {
    const MARKERS: [&str; 11] = [
        "tsserver",
        "typingsInstaller",
        "typescript-language-server",
        "rustc",
        "cargo",
        "vite",
        "webpack",
        "esbuild",
        "jest",
        "vitest",
        "tsc ",
    ];
    MARKERS.iter().any(|marker| command.contains(marker))
}

fn top_processes(selected: &[&ProcessReading]) -> Vec<PerfProcess> {
    let mut out: Vec<PerfProcess> = selected
        .iter()
        .map(|reading| PerfProcess {
            name: if reading.name.is_empty() {
                format!("进程 {}", reading.pid)
            } else {
                reading.name.clone()
            },
            working_set_bytes: reading.working_set_bytes,
        })
        .collect();
    out.sort_by(|a, b| b.working_set_bytes.cmp(&a.working_set_bytes));
    out.truncate(TOP_PROCESSES);
    out
}

fn sample_cpu(ticks: u64) -> Option<f64> {
    let now = Instant::now();
    let mut baseline = BASELINE.lock().unwrap_or_else(|error| error.into_inner());
    let previous = baseline.replace(Baseline { at: now, ticks });
    let previous = previous?;
    let elapsed = now.duration_since(previous.at).as_secs_f64();
    let cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1) as f64;
    let delta = ticks.saturating_sub(previous.ticks) as f64 / 10_000_000.0;
    (elapsed > 0.0).then(|| (delta / elapsed / cores * 100.0).max(0.0))
}

fn descendant_pids(root: u32, readings: &[ProcessReading]) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for reading in readings {
        children
            .entry(reading.parent_pid)
            .or_default()
            .push(reading.pid);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        if let Some(next) = children.get(&pid) {
            stack.extend(next);
        }
    }
    seen
}

#[cfg(windows)]
fn process_readings() -> Vec<ProcessReading> {
    use std::mem;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut readings = Vec::new();
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let pid = entry.th32ProcessID;
                let mut handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
                let can_read_memory = !handle.is_null();
                if handle.is_null() {
                    handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                }
                if !handle.is_null() {
                    let mut creation = mem::zeroed();
                    let mut exit = mem::zeroed();
                    let mut kernel = mem::zeroed();
                    let mut user = mem::zeroed();
                    let cpu_ticks = if GetProcessTimes(
                        handle,
                        &mut creation,
                        &mut exit,
                        &mut kernel,
                        &mut user,
                    ) != 0
                    {
                        let filetime = |value: FILETIME| {
                            ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
                        };
                        filetime(kernel) + filetime(user)
                    } else {
                        0
                    };
                    let mut working_set_bytes = 0;
                    let mut commit_bytes = 0;
                    if can_read_memory {
                        let mut counters: PROCESS_MEMORY_COUNTERS = mem::zeroed();
                        counters.cb = mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                        if GetProcessMemoryInfo(handle, &mut counters, counters.cb) != 0 {
                            working_set_bytes = counters.WorkingSetSize as u64;
                            commit_bytes = counters.PagefileUsage as u64;
                        }
                    }
                    readings.push(ProcessReading {
                        pid,
                        parent_pid: entry.th32ParentProcessID,
                        cpu_ticks,
                        working_set_bytes,
                        commit_bytes,
                        name: exe_name(&entry.szExeFile),
                        command_line: command_line(pid),
                    });
                    CloseHandle(handle);
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        readings
    }
}

#[cfg(windows)]
fn exe_name(raw: &[u16]) -> String {
    let end = raw
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end])
}

/// 读进程命令行；权限不足返回空串，归类退回「跟随父进程」。
#[cfg(windows)]
fn command_line(pid: u32) -> String {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    // NtQueryInformationProcess 未在 windows-sys 的稳定模块里导出，按需声明。
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            handle: *mut c_void,
            class: u32,
            buffer: *mut c_void,
            length: u32,
            return_length: *mut u32,
        ) -> i32;
    }
    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut needed: u32 = 0;
        let status = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
        if status != 0xC000_0004u32 as i32 || needed == 0 {
            CloseHandle(handle);
            return String::new();
        }
        let mut buffer = vec![0u8; needed as usize];
        let status = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            buffer.as_mut_ptr() as *mut c_void,
            needed,
            &mut needed,
        );
        CloseHandle(handle);
        if status != 0 {
            return String::new();
        }
        let text = &*(buffer.as_ptr() as *const UnicodeString);
        if text.buffer.is_null() {
            return String::new();
        }
        let len = text.length as usize / 2;
        String::from_utf16_lossy(std::slice::from_raw_parts(text.buffer, len))
    }
}

#[cfg(not(windows))]
fn process_readings() -> Vec<ProcessReading> {
    Vec::new()
}

/// 构造 `omp ps <stop|kill|restart> <unit-id> [--dir=<project>]` 参数。
pub fn daemon_control_args(
    action: &str,
    unit_id: &str,
    project_dir: Option<&str>,
) -> Result<Vec<String>, String> {
    if !matches!(action, "stop" | "kill" | "restart") {
        return Err(format!("不支持的后台任务操作：{action}"));
    }
    let id = unit_id.trim();
    if id.is_empty() {
        return Err("后台任务单元 id 为空".into());
    }
    let mut args = vec!["ps".to_string(), action.to_string(), id.to_string()];
    if let Some(dir) = project_dir.map(str::trim).filter(|value| !value.is_empty()) {
        args.push(format!("--dir={dir}"));
    }
    Ok(args)
}

/// 停止/终止/重启一个 daemon 单元：project scope 带 `--dir` 定位，其它 scope 直接用单元 id。
pub fn control_daemon_unit(
    action: &str,
    unit: &DaemonUnit,
) -> Result<crate::omp_env::OmpCliResult, String> {
    let dir = (unit.scope_kind == "project").then_some(unit.scope_name.as_str());
    let args = daemon_control_args(action, &unit.id, dir)?;
    crate::omp_env::omp_cli_run_sync(&args, Duration::from_secs(30), None, "后台任务控制")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendants_include_root_and_do_not_loop() {
        let readings = vec![
            ProcessReading {
                pid: 1,
                parent_pid: 0,
                ..Default::default()
            },
            ProcessReading {
                pid: 2,
                parent_pid: 1,
                ..Default::default()
            },
            ProcessReading {
                pid: 3,
                parent_pid: 2,
                ..Default::default()
            },
            ProcessReading {
                pid: 4,
                parent_pid: 4,
                ..Default::default()
            },
        ];
        let pids = descendant_pids(1, &readings);
        assert_eq!(pids, HashSet::from([1, 2, 3]));
        assert!(!pids.contains(&4));
    }

    fn reading(pid: u32, parent: u32, name: &str, command: &str, bytes: u64) -> ProcessReading {
        ProcessReading {
            pid,
            parent_pid: parent,
            working_set_bytes: bytes,
            name: name.into(),
            command_line: command.into(),
            ..Default::default()
        }
    }

    #[test]
    fn categories_cover_ui_engine_mcp_and_tools() {
        let readings = vec![
            reading(1, 0, "ompdesktop.exe", "ompdesktop.exe", 100),
            reading(2, 1, "bun.exe", "bun pi-coding-agent", 500),
            reading(3, 1, "node.exe", "node codegraph --mcp", 300),
            reading(4, 1, "node.exe", "node tsserver", 50),
            reading(5, 2, "conhost.exe", "", 10),
        ];
        let selected: Vec<&ProcessReading> = readings.iter().collect();
        let categories = summarize_categories(&selected, &readings, 1);
        let by_name = |name: &str| {
            categories
                .iter()
                .find(|item| item.name == name)
                .map(|item| (item.process_count, item.working_set_bytes))
        };
        assert_eq!(by_name("界面"), Some((1, 100)));
        assert_eq!(by_name("引擎"), Some((2, 510)));
        assert_eq!(by_name("MCP 服务"), Some((1, 300)));
        assert_eq!(by_name("用户项目工具"), Some((1, 50)));
        assert_eq!(categories[0].name, "引擎", "按工作集降序");
    }

    #[test]
    fn top_processes_are_sorted_and_capped() {
        let readings: Vec<ProcessReading> = (0..12)
            .map(|index| {
                reading(
                    index,
                    0,
                    &format!("p{index}.exe"),
                    "",
                    (index as u64 + 1) * 10,
                )
            })
            .collect();
        let selected: Vec<&ProcessReading> = readings.iter().collect();
        let top = top_processes(&selected);
        assert_eq!(top.len(), TOP_PROCESSES);
        assert_eq!(top[0].working_set_bytes, 120);
        assert!(top
            .windows(2)
            .all(|pair| pair[0].working_set_bytes >= pair[1].working_set_bytes));
    }

    #[test]
    fn empty_name_falls_back_to_pid_label() {
        let readings = vec![reading(7, 0, "", "", 1)];
        let selected: Vec<&ProcessReading> = readings.iter().collect();
        assert_eq!(top_processes(&selected)[0].name, "进程 7");
    }

    #[test]
    fn sessions_aggregate_process_subtrees_and_stay_empty_without_pids() {
        let readings = vec![
            reading(10, 0, "ompdesktop.exe", "", 100),
            reading(11, 10, "bun.exe", "", 500),
            reading(12, 11, "node.exe", "", 200),
            reading(20, 10, "bun.exe", "", 300),
            reading(21, 20, "tool.exe", "", 50),
        ];
        assert!(aggregate_sessions(&[], &readings).is_empty());
        assert!(aggregate_sessions(&[("gone".into(), 999)], &readings).is_empty());
        let pids = vec![
            ("tab-a".to_string(), 11),
            ("tab-a".to_string(), 12),
            ("tab-b".to_string(), 20),
        ];
        let sessions = aggregate_sessions(&pids, &readings);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].tab_id, "tab-a");
        assert_eq!(sessions[0].process_count, 2);
        assert_eq!(sessions[0].working_set_bytes, 700);
        assert_eq!(sessions[1].tab_id, "tab-b");
        assert_eq!(sessions[1].process_count, 2);
        assert_eq!(sessions[1].working_set_bytes, 350);
    }

    #[test]
    fn daemon_units_parse_states_scopes_and_working_set() {
        let json = r#"{
            "daemon": { "pid": 77 },
            "reports": [
                { "scope": { "kind": "project", "dir": "F:/vault" }, "units": [
                    { "id": "u1", "kind": "server", "key": "web", "label": "web",
                      "state": "ready", "scope": { "kind": "project", "dir": "F:/vault" },
                      "pids": [100, 101], "leases": 0, "idleAt": 900,
                      "policy": { "hold": "leases", "idleMs": 300000 } },
                    { "id": "u2", "kind": "agents", "key": "room", "label": "",
                      "state": "stopped", "scope": { "kind": "global" },
                      "pids": [], "leases": 2, "policy": { "hold": "persist", "idleMs": 0 } },
                    { "id": "u3", "kind": "session-leases", "key": "s1", "label": "leases",
                      "state": "running", "scope": { "kind": "session", "id": "session-1" },
                      "pids": [], "leases": 2, "policy": { "hold": "persist", "idleMs": 0 } }
                ] }
            ]
        }"#;
        let readings = vec![
            reading(100, 0, "a.exe", "", 400),
            reading(101, 100, "b.exe", "", 600),
        ];
        let units = parse_daemon_units(json, &readings, 1000).unwrap();
        assert!(units.available);
        assert_eq!(units.daemon_pid, Some(77));
        assert_eq!(units.units.len(), 2, "非活跃状态被过滤");
        assert_eq!(units.units[0].id, "u1");
        assert_eq!(units.units[0].scope_kind, "project");
        assert_eq!(units.units[0].scope_name, "F:/vault");
        assert_eq!(units.units[0].working_set_bytes, 1000);
        assert_eq!(units.units[0].idle_ms, Some(300000));
        assert!(units.units[0].idle_overdue);
        assert_eq!(units.units[1].id, "u3");
        assert_eq!(units.units[1].label, "leases");
        assert_eq!(units.units[1].scope_kind, "session");
        assert_eq!(units.units[1].scope_name, "session-1");
        assert_eq!(units.units[1].idle_ms, None);
        assert!(!units.units[1].idle_overdue);
    }

    #[test]
    fn recorded_working_set_is_read_back() {
        record_working_set(1234);
        assert_eq!(last_working_set(), Some(1234));
    }

    #[test]
    fn daemon_probe_degrades_with_reason_on_bad_output() {
        let empty = parse_daemon_units("", &[], 0).unwrap_err();
        assert!(empty.contains("未返回输出"));
        let invalid = parse_daemon_units("not json", &[], 0).unwrap_err();
        assert!(invalid.contains("解析 omp ps 输出失败"));
        let fallback = daemon_unavailable("未找到 omp 可执行文件，无法查询 daemon 单元");
        assert!(!fallback.available);
        assert!(fallback.units.is_empty());
        assert_eq!(
            fallback.error.as_deref(),
            Some("未找到 omp 可执行文件，无法查询 daemon 单元")
        );
    }

    #[test]
    fn daemon_control_args_builds_ps_commands() {
        assert_eq!(
            daemon_control_args("stop", "abc", None).unwrap(),
            vec!["ps", "stop", "abc"]
        );
        assert_eq!(
            daemon_control_args("restart", "abc", Some("F:/demo")).unwrap(),
            vec!["ps", "restart", "abc", "--dir=F:/demo"]
        );
        assert!(daemon_control_args("destroy", "abc", None).is_err());
        assert!(daemon_control_args("kill", "  ", None).is_err());
    }
}

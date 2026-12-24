//! 当前进程树的真实 CPU / 内存采样；不依赖 GPUI 或 Tauri。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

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
    pub fn label(self) -> &'static str {
        match self {
            Self::Ui => "界面",
            Self::Engine => "引擎",
            Self::Mcp => "MCP",
            Self::UserTool => "项目工具",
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
}

struct Baseline {
    at: Instant,
    ticks: u64,
}

static BASELINE: Mutex<Option<Baseline>> = Mutex::new(None);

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
    let commit_bytes = selected.iter().map(|reading| reading.commit_bytes).sum();
    let cpu_percent = sample_cpu(ticks);
    let categories = summarize_categories(&selected, &readings, root);
    let top_processes = top_processes(&selected);
    PerfSnapshot {
        cpu_percent,
        memory_bytes: working_set_bytes,
        working_set_bytes,
        commit_bytes,
        process_count: selected.len(),
        categories,
        top_processes,
        sessions: Vec::new(),
    }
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
        assert_eq!(by_name("MCP"), Some((1, 300)));
        assert_eq!(by_name("项目工具"), Some((1, 50)));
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
}

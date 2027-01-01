//! 使用统计：扫描全部会话 JSONL，按「日期 × 模型 × 供应商 × 项目」聚合 Token 用量。
//!
//! 数据源：`~/.omp/agent/sessions/<bucket>/<时间戳>_<id>.jsonl`，每行一个事件。
//! - 会话头（`{"type":"session",...,"cwd":"..."}`）给出会话 id 与项目目录；
//! - 统计只取 `message.role == "assistant"` 且带 `usage` 的行，`provider` / `model`
//!   直接取 omp 写入的字段，因此模型与供应商维度无需桌面端维护映射表；
//! - 子智能体转录写在**父会话同名目录**里（`<bucket>/<stem>/<Agent>.jsonl`），
//!   同样计入日期 / 模型 / 项目用量，但只计 token、不计对话条数，也不单独成为一条会话。
//!
//! 时区：omp 写的是 UTC 毫秒时间戳（`message.timestamp`，缺省回退 `timestamp` 的
//! ISO 串）。这里统一换算成**本地日历日**——旧实现按 UTC 日期分桶，东八区凌晨
//! 的对话会被算进前一天。
//!
//! 账本口径：会话文件被删除（回收站彻底删除 / 到期清理）时，该文件当时聚合出的
//! 桶会搬进 `.ompdesktop/usage-archive.json`，之后继续计入总量。花掉的 token
//! 不该因为清了本地会话记录而消失——provider 那头照常计费，本地统计缩水会让
//! 「费用」这一列与实际账单对不上。omp 自己删文件桌面端管不到，那部分仍会消失。
//!
//! 性能：按文件 `(mtime, size)` 缓存单文件解析结果（原始用量行），重复刷新只重读
//! 变化过的文件；命令本身走 `spawn_blocking`，不占主线程。
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Local, TimeZone};
use serde::{Deserialize, Serialize};

use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::lock_util::lock;

/// 聚合桶：日期 × 模型 × 供应商 × 项目 的用量明细（前端按区间过滤后自行透视）。
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    /// 本地时区日期 YYYY-MM-DD
    pub date: String,
    pub model: String,
    pub provider: String,
    /// 项目目录（会话头的 cwd 全路径；缺失为空串）
    pub project: String,
    /// 未命中缓存的输入 token
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// 思维链 token（已含在 output 内，单独展示）
    pub reasoning: u64,
    /// 计费口径总 token = input + output + cacheRead + cacheWrite
    pub total: u64,
    pub cost: f64,
    /// 聚合到的 assistant 消息条数
    pub messages: u64,
    /// true = 来自已删除的会话文件（账本留存）。前端只用于标注。
    #[serde(default)]
    pub archived: bool,
}

/// 会话级汇总（最长聊天时长 / 会话数用）。
#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UsageSession {
    pub id: String,
    pub project: String,
    /// 起始日（本地时区）
    pub date: String,
    /// 起止毫秒时间戳
    pub started_at: i64,
    pub ended_at: i64,
    /// 会话墙钟跨度（毫秒）
    pub duration_ms: i64,
    pub total: u64,
    pub messages: u64,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageStats {
    pub buckets: Vec<UsageBucket>,
    pub sessions: Vec<UsageSession>,
    /// 数据覆盖的日期边界（无数据时为空串）
    pub first_date: String,
    pub last_date: String,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageModelSummary {
    pub model: String,
    pub provider: String,
    pub total: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cost: f64,
    pub messages: u64,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageDaySummary {
    pub date: String,
    pub total: u64,
    pub cost: f64,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    pub total: u64,
    pub cost: f64,
    pub messages: u64,
    pub session_count: usize,
    pub first_date: String,
    pub last_date: String,
    pub models: Vec<UsageModelSummary>,
    pub days: Vec<UsageDaySummary>,
}

/// 把统计桶汇总为用量页需要的总量 / 模型 / 日期维度（确定性：模型与日期排序）。
pub fn summarize_usage(stats: &UsageStats) -> UsageSummary {
    let mut summary = UsageSummary {
        session_count: stats.sessions.len(),
        first_date: stats.first_date.clone(),
        last_date: stats.last_date.clone(),
        ..UsageSummary::default()
    };
    let mut models: BTreeMap<(String, String), UsageModelSummary> = BTreeMap::new();
    let mut days: BTreeMap<String, UsageDaySummary> = BTreeMap::new();
    for bucket in &stats.buckets {
        summary.input = summary.input.saturating_add(bucket.input);
        summary.output = summary.output.saturating_add(bucket.output);
        summary.cache_read = summary.cache_read.saturating_add(bucket.cache_read);
        summary.cache_write = summary.cache_write.saturating_add(bucket.cache_write);
        summary.reasoning = summary.reasoning.saturating_add(bucket.reasoning);
        summary.total = summary.total.saturating_add(bucket.total);
        summary.cost += bucket.cost;
        summary.messages = summary.messages.saturating_add(bucket.messages);
        let model = models
            .entry((bucket.model.clone(), bucket.provider.clone()))
            .or_insert_with(|| UsageModelSummary {
                model: bucket.model.clone(),
                provider: bucket.provider.clone(),
                ..UsageModelSummary::default()
            });
        model.total = model.total.saturating_add(bucket.total);
        model.input = model.input.saturating_add(bucket.input);
        model.output = model.output.saturating_add(bucket.output);
        model.cache_read = model.cache_read.saturating_add(bucket.cache_read);
        model.cache_write = model.cache_write.saturating_add(bucket.cache_write);
        model.cost += bucket.cost;
        model.messages = model.messages.saturating_add(bucket.messages);
        let day = days
            .entry(bucket.date.clone())
            .or_insert_with(|| UsageDaySummary {
                date: bucket.date.clone(),
                ..UsageDaySummary::default()
            });
        day.total = day.total.saturating_add(bucket.total);
        day.cost += bucket.cost;
    }
    summary.models = models.into_values().collect();
    summary.models.sort_by(|left, right| {
        right
            .total
            .cmp(&left.total)
            .then_with(|| left.model.cmp(&right.model))
            .then_with(|| left.provider.cmp(&right.provider))
    });
    summary.days = days.into_values().collect();
    summary
}

pub fn get_usage_summary(dirs: &AppDirs) -> Result<UsageSummary, String> {
    Ok(summarize_usage(&get_usage_stats(dirs)?))
}

/* ---------- JSONL 行结构（宽容解析：字段缺失即默认值） ---------- */

#[derive(serde::Deserialize, Default)]
struct CostNumbers {
    #[serde(default)]
    total: f64,
}

#[derive(serde::Deserialize, Default)]
pub struct UsageNumbers {
    #[serde(default)]
    input: u64,
    #[serde(default)]
    output: u64,
    #[serde(default, rename = "cacheRead")]
    cache_read: u64,
    #[serde(default, rename = "cacheWrite")]
    cache_write: u64,
    #[serde(default, rename = "reasoningTokens")]
    reasoning: u64,
    #[serde(default, rename = "totalTokens")]
    total_tokens: u64,
    #[serde(default)]
    cost: Option<CostNumbers>,
}

impl UsageNumbers {
    /// 计费口径总量：优先用 omp 给的 `totalTokens`，缺失时退回四项之和。
    fn total(&self) -> u64 {
        let summed = self
            .input
            .saturating_add(self.output)
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write);
        if self.total_tokens > 0 {
            self.total_tokens.max(summed)
        } else {
            summed
        }
    }
}

#[derive(serde::Deserialize, Default)]
pub struct MessageEnvelope {
    /// omp 为每条消息铸的 id。实测 assistant 行必带（92255 条 usage 行里 0 条缺失），
    /// 且跨会话副本逐字节相同 —— 这是「同一批调用是否已被计入」的唯一判据。
    #[serde(default)]
    id: String,
    /// ISO-8601（UTC）时间戳，毫秒时间戳缺失时兜底
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    message: MessagePayload,
}

#[derive(serde::Deserialize, Default)]
pub struct MessagePayload {
    #[serde(default)]
    role: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    usage: Option<UsageNumbers>,
    /// 毫秒时间戳
    #[serde(default)]
    timestamp: Option<i64>,
}

/// 会话头（`{"type":"session",...,"cwd":"..."}`）。
///
/// 不假定它在首行：omp 会在前面写入 `title` 行，且 title 行可能被就地重写，
/// 因此按 `type` 字段识别（`kind` 用于校验，避免把别的行误当表头）。
#[derive(serde::Deserialize, Default)]
struct SessionHeader {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    timestamp: String,
}

/// 该行是否可能是会话头（廉价预筛，随后用 serde 校验 `type`）
fn maybe_session_header(line: &str) -> bool {
    line.contains("\"type\"") && line.contains("\"session\"")
}

fn agent_sessions_dir(dirs: &AppDirs) -> Option<PathBuf> {
    dirs.omp_dir().ok().map(|root| root.join("sessions"))
}

/// 路径是否真在会话目录里。
///
/// `archive_subagent_usage` 由巡检线程调用，必须挡住「临时目录里的测试文件」：
/// 测试删的是 `%TEMP%` 下的假会话，不设防就会把幽灵桶写进用户真账本
/// （历史事故：账本里留着一批 `ompdesktop-usage-dup-*` 的测试路径）。
fn under_agent_sessions(path: &Path, dirs: &AppDirs) -> bool {
    let Some(root) = agent_sessions_dir(dirs) else {
        return false;
    };
    if path.starts_with(&root) {
        return true;
    }
    root.canonicalize()
        .map(|canonical| path.starts_with(canonical))
        .unwrap_or(false)
}

#[cfg(test)]
thread_local! {
    static USAGE_ROOT_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/* ---------- 时间换算 ---------- */

/// 毫秒时间戳 → 本地日历日（YYYY-MM-DD）
fn local_date(epoch_ms: i64) -> String {
    match Local.timestamp_millis_opt(epoch_ms) {
        chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => {
            dt.format("%Y-%m-%d").to_string()
        }
        chrono::LocalResult::None => String::new(),
    }
}

/// ISO-8601 串 → 毫秒时间戳
fn parse_iso_ms(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/* ---------- 会话解析 ---------- */

/// 一条被计入的 assistant 消息（去重与聚合的最小单位）。
#[derive(Serialize, Deserialize, Clone)]
struct UsageRow {
    /// omp 消息 id（去重键）。空串 = 不去重。
    id: String,
    /// 消息时刻（毫秒）。会话起止、时长与日期分桶都按它算。
    at: Option<i64>,
    /// 该条消息的用量。`date` / `model` / `provider` / `project` 已填好，`messages` 恒为 1。
    bucket: UsageBucket,
}

/// 单会话解析结果（含缓存判据）。
///
/// **存原始行而不是聚合桶**：合并时要按「消息 id 是否已在更早的文件里计过」逐行决定
/// 去留，聚合后的桶没法再拆回单条。这也是缓存能继续生效的原因——本结构是**单文件**
/// 的纯函数结果，与去重顺序无关，`(mtime, size)` 未变就能直接复用。
#[derive(Clone, Serialize, Deserialize)]
struct SessionAgg {
    rows: Vec<UsageRow>,
    /// 会话头的 id（缺失时退化成文件名 stem）
    session_id: String,
    /// 会话头的 cwd（项目维度）
    project: String,
    /// 会话头时间（毫秒）
    header_ms: Option<i64>,
    mtime_ms: u64,
    size: u64,
}

/// 解析缓存磁盘格式版本。**JSONL 解析逻辑或 `SessionAgg` 结构变更时必须递增**：
/// 旧版本缓存整代丢弃重解析，绝不半信半疑地混用旧口径。
const USAGE_CACHE_VERSION: u32 = 1;

/// 两次落盘的最小间隔。30 秒轮询下活跃会话每轮都在变，整份缓存几十 MB，
/// 每轮重写没必要；丢的只是这段时间的解析结果，下次扫描重解析即可。
const CACHE_SAVE_INTERVAL_MS: u64 = 60_000;

#[derive(Deserialize)]
struct UsageCacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, SessionAgg>,
}

/// 落盘形态：借用缓存里的条目，避免写盘时 clone 全部行。
#[derive(Serialize)]
struct UsageCacheRef<'a> {
    version: u32,
    entries: HashMap<String, &'a SessionAgg>,
}

#[derive(Default)]
struct UsageCacheState {
    entries: HashMap<PathBuf, Arc<SessionAgg>>,
    loaded: bool,
    dirty: bool,
    last_saved_ms: u64,
}

fn cache() -> &'static Mutex<UsageCacheState> {
    static CACHE: LazyLock<Mutex<UsageCacheState>> = LazyLock::new(Default::default);
    &CACHE
}

/// 解析缓存落点：与账本、会话索引同在 `~/.omp/agent/.ompdesktop/` 下。
fn usage_cache_path(dirs: &AppDirs) -> Option<PathBuf> {
    if let Some(root) = usage_cache_root_override() {
        return Some(root);
    }
    dirs.omp_dir()
        .ok()
        .map(|root| root.join(".ompdesktop/usage-cache.json"))
}

#[cfg(test)]
fn usage_cache_root_override() -> Option<PathBuf> {
    USAGE_CACHE_ROOT.with(|root| root.borrow().clone())
}

#[cfg(not(test))]
fn usage_cache_root_override() -> Option<PathBuf> {
    None
}

#[cfg(test)]
thread_local! {
    static USAGE_CACHE_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// 读盘上的解析缓存；版本不符或损坏时整份丢弃（缓存是派生数据，重解析即可）。
fn read_usage_cache(dirs: &AppDirs) -> HashMap<PathBuf, Arc<SessionAgg>> {
    let Some(path) = usage_cache_path(dirs) else {
        return HashMap::new();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return HashMap::new();
    };
    let Ok(file) = serde_json::from_str::<UsageCacheFile>(&text) else {
        return HashMap::new();
    };
    if file.version != USAGE_CACHE_VERSION {
        return HashMap::new();
    }
    file.entries
        .into_iter()
        .map(|(path, agg)| (PathBuf::from(path), Arc::new(agg)))
        .collect()
}

/// 写回解析缓存；失败不影响统计结果，保留 dirty 下次扫描重试。
fn write_usage_cache(
    dirs: &AppDirs,
    entries: &HashMap<PathBuf, Arc<SessionAgg>>,
) -> Result<(), String> {
    let Some(path) = usage_cache_path(dirs) else {
        return Ok(());
    };
    let file = UsageCacheRef {
        version: USAGE_CACHE_VERSION,
        entries: entries
            .iter()
            .map(|(path, agg)| (path.to_string_lossy().to_string(), agg.as_ref()))
            .collect(),
    };
    let text =
        serde_json::to_string(&file).map_err(|error| format!("序列化解析缓存失败：{error}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建解析缓存目录失败：{error}"))?;
    }
    atomic_write(&path, text.as_bytes())
}

/// 有变化才写盘；距上次落盘不足 `CACHE_SAVE_INTERVAL_MS` 时只保留 dirty，下次扫描再写。
fn save_usage_cache_if_due(dirs: &AppDirs, state: &mut UsageCacheState) {
    if !state.dirty {
        return;
    }
    let now = now_ms();
    if state.last_saved_ms != 0 && now.saturating_sub(state.last_saved_ms) < CACHE_SAVE_INTERVAL_MS {
        return;
    }
    match write_usage_cache(dirs, &state.entries) {
        Ok(()) => {
            state.last_saved_ms = now;
            state.dirty = false;
        }
        Err(error) => log::warn!("解析缓存写盘失败，下次扫描重试：{error}"),
    }
}

/// 账本（`usage-archive.json`）的读-改-写锁。
///
/// 账本是整份 JSON，写入路径有三处：扫描发现文件消失、文件恢复时撤账、
/// 巡检删除子智能体转录前入账。后两者跑在独立线程（`start_subagent_prune_loop`），
/// 与 30 秒一次的统计扫描并发时不加锁会互相用陈旧快照覆盖（丢账）。
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());

/* ---------- 已删除会话的用量账本 ---------- */

/// 账本落点：与会话数据同盘，不在桶里（否则下次扫描会把它当成会话文件）。
///
/// 测试可注入（见 `usage_archive_root_override`）：真实落点由 HOME 推导，
/// 而测试跑在临时目录里，若不改这里就会把测试数据写进用户真账本。
fn usage_archive_path(dirs: &AppDirs) -> Option<PathBuf> {
    if let Some(root) = usage_archive_root_override() {
        return Some(root);
    }
    dirs.omp_dir()
        .ok()
        .map(|root| root.join(".ompdesktop/usage-archive.json"))
}

/// 测试专用覆写（**线程级**，仅 `#[cfg(test)]` 编译）。
///
/// 线程级而非进程级：测试默认并行跑，进程级全局会被并行的用例互相覆盖，
/// 表现为「单跑通过、并行失败」的随机失败。
#[cfg(test)]
fn usage_archive_root_override() -> Option<PathBuf> {
    USAGE_ARCHIVE_ROOT.with(|root| root.borrow().clone())
}

#[cfg(not(test))]
fn usage_archive_root_override() -> Option<PathBuf> {
    None
}

#[cfg(test)]
thread_local! {
    static USAGE_ARCHIVE_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 账本的磁盘形态：文件路径 → 该文件最后一次解析出的用量行。
///
/// **存行而不是聚合桶**：去重是按 `message.id` 逐行判的，聚合后的桶丢掉了 id，
/// 就没法判断「这条用量是不是已被另一个会话文件计过」——那把复制会话删掉后再读，
/// 副本的用量会重新冒出来，正是本次修复要消灭的那类重复计。用路径做键而不是会话
/// id：删除时手里只有文件路径，且副本各有各的路径，按路径记才不会把两条会话混成一份。
#[derive(Serialize, Deserialize, Default)]
struct UsageArchive {
    #[serde(default)]
    by_file: HashMap<String, Vec<UsageRow>>,
}

/// 读账本。任何坏数据都退化成空账本——账本是可重算的缓存，空账本只意味着
/// 已删除那部分用量不计（与加这个功能之前一致），比让半截 JSON 一直错下去安全。
fn read_usage_archive(dirs: &AppDirs) -> UsageArchive {
    let Some(path) = usage_archive_path(dirs) else {
        return UsageArchive::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return UsageArchive::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 写账本：临时文件 + rename（同 `sessions.rs` 账本口径，强杀不留半截 JSON）。
fn write_usage_archive(dirs: &AppDirs, archive: &UsageArchive) {
    let Some(path) = usage_archive_path(dirs) else {
        return;
    };
    let Ok(text) = serde_json::to_string(archive) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let temp = path.with_extension("json.tmp");
    if fs::write(&temp, text).is_err() {
        let _ = fs::remove_file(&temp);
        return;
    }
    if fs::rename(&temp, &path).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// 把已消失的会话文件的用量搬进账本（`scan` 在遍历结束后调用）。
///
/// 只在文件**确实不见了**时入账：mtime/size 变了说明同一文件被追加或重写，
/// 走正常重解析即可，不该入账。没有用量行的文件（纯提问没回复）跳过——入一份空
/// 记录只会让账本无界增长，对统计没有任何贡献。
fn archive_missing_files(
    dirs: &AppDirs,
    present: &HashSet<PathBuf>,
    cache_guard: &mut HashMap<PathBuf, Arc<SessionAgg>>,
) {
    let missing: Vec<PathBuf> = cache_guard
        .keys()
        .filter(|path| !present.contains(*path))
        .cloned()
        .collect();
    if missing.is_empty() {
        return;
    }
    let _guard = lock(&ARCHIVE_LOCK);
    let mut archive = read_usage_archive(dirs);
    let mut archived = 0usize;
    for path in missing {
        let empty = cache_guard.get(&path).is_none_or(|agg| agg.rows.is_empty());
        // 入账后即可从解析缓存里去掉：文件已不在，留着只会让下次扫描反复判定「缺失」
        let Some(agg) = cache_guard.remove(&path) else {
            continue;
        };
        if empty {
            continue;
        }
        archive
            .by_file
            .insert(path.to_string_lossy().to_string(), agg.rows.clone());
        archived += 1;
    }
    if archived > 0 {
        write_usage_archive(dirs, &archive);
        log::info!("已删除会话的用量入账：{archived} 个文件");
    }
}

/// 账本里的文件又回来了（回收站恢复、或同路径重新生成）：撤掉对应条目，
/// 否则同一条用量会被活文件与账本各计一次。
fn unarchive_revived_files(dirs: &AppDirs, present: &HashSet<PathBuf>) {
    let _guard = lock(&ARCHIVE_LOCK);
    let mut archive = read_usage_archive(dirs);
    let before = archive.by_file.len();
    archive
        .by_file
        .retain(|path, _| !present.contains(Path::new(path)));
    if archive.by_file.len() != before {
        write_usage_archive(dirs, &archive);
    }
}

/// 子智能体转录被删除前，把它的用量搬进账本。
///
/// `scan` 只认盘上还存在的文件；巡检（`sessions::prune_subagent_sessions`）在
/// 应用启动时就先跑一轮，可能早于首次统计扫描 —— 不先入账，这批 token 会永久消失
/// （子代理转录闲置 24h 即删，且不参与任何别的累计）。
///
/// `nested` 与 `scan` 同口径：嵌套转录只计 token，不计对话条数。
#[allow(dead_code)]
pub fn archive_subagent_usage(dirs: &AppDirs, path: &Path, nested: bool) {
    if !under_agent_sessions(path, dirs) {
        return;
    }
    let mut agg = parse_session(path);
    if agg.rows.is_empty() {
        return;
    }
    if nested {
        for row in &mut agg.rows {
            row.bucket.messages = 0;
        }
    }
    let _guard = lock(&ARCHIVE_LOCK);
    let mut archive = read_usage_archive(dirs);
    // 同一路径覆盖写：扫描侧若已把这份文件记为「消失」，内容相同，不会重复计。
    archive
        .by_file
        .insert(path.to_string_lossy().to_string(), agg.rows);
    write_usage_archive(dirs, &archive);
}

/// 把账本里的行并入结果，走与活文件**完全相同**的去重规则。
///
/// 顺序固定在活文件之后：同一条消息在某个活文件里出现过，就归那个文件计
/// （项目 / 日期 / 模型都以它为准），账本只补「任何活文件里都没有」的那部分。
///
/// 只累加一次：账本那部分并入 `merged` 后，给对应的桶打上 `archived` 标记。
/// 之前同一份数据被分别累加进「带标记的归档桶」和「全局桶」两处，两份数字
/// 各自维护——将来哪一侧改了累加逻辑就会漂移。现在全局桶是唯一的事实来源，
/// 「归档」只是它身上的一个布尔标记。
fn merge_archive_into(
    merged: &mut BTreeMap<(String, String, String, String), UsageBucket>,
    seen_ids: &mut HashSet<String>,
    archive: &UsageArchive,
) {
    // 账本条目按路径排序：否则同一份数据每次刷新的合并顺序可能不同，
    // 而 BTreeMap 的插入顺序不影响键序、只影响 `archived` 标记落在哪一桶上。
    let mut files: Vec<&String> = archive.by_file.keys().collect();
    files.sort();
    for file in files {
        for row in &archive.by_file[file] {
            if !row.id.is_empty() && !seen_ids.insert(row.id.clone()) {
                continue;
            }
            let bucket = &row.bucket;
            let key = (
                bucket.date.clone(),
                bucket.model.clone(),
                bucket.provider.clone(),
                bucket.project.clone(),
            );
            // 累加进全局桶：总量、区间统计、日期边界都该包含这部分
            let entry = merged.entry(key).or_insert_with(|| UsageBucket {
                date: bucket.date.clone(),
                model: bucket.model.clone(),
                provider: bucket.provider.clone(),
                project: bucket.project.clone(),
                ..Default::default()
            });
            add_bucket(entry, bucket);
            // 标记「这个桶含已删除会话的用量」：前端据此给项目加「含已删除会话」角标。
            // 桶里可能同时含存活会话与账本两部分的用量——那也该标（含 = 「有一部分来自」）。
            entry.archived = true;
        }
    }
}

/// 把一份用量累加进目标桶。合并的两个去处（全局 / 归档）共用这一份逻辑。
fn add_bucket(target: &mut UsageBucket, source: &UsageBucket) {
    target.input = target.input.saturating_add(source.input);
    target.output = target.output.saturating_add(source.output);
    target.cache_read = target.cache_read.saturating_add(source.cache_read);
    target.cache_write = target.cache_write.saturating_add(source.cache_write);
    target.reasoning = target.reasoning.saturating_add(source.reasoning);
    target.total = target.total.saturating_add(source.total);
    target.cost += source.cost;
    target.messages += source.messages;
}

fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    Some((mtime_ms, meta.len()))
}

/// 解析单个会话文件。任何一行坏数据只跳过该行，不影响整文件。
///
/// 本函数是**单文件**的纯函数：结果与其它文件、与去重顺序无关，因此可以被
/// `(mtime, size)` 缓存安全复用。跨文件去重在 `scan` 合并时做。
fn parse_session(path: &Path) -> SessionAgg {
    let (mtime_ms, size) = file_stamp(path).unwrap_or((0, 0));
    let mut agg = SessionAgg {
        rows: Vec::new(),
        session_id: String::new(),
        project: String::new(),
        header_ms: None,
        mtime_ms,
        size,
    };
    let Ok(file) = File::open(path) else {
        return agg;
    };

    let mut header = SessionHeader::default();

    // 逐行按字节读，坏行只丢这一行：`lines()` 遇到非法 UTF-8 会 Err，
    // 而 map_while 会就此结束整个迭代，把这个会话的用量历史从第一个坏字节处整个截断。
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf).unwrap_or(0) == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf).into_owned();
        let line = line.trim_end_matches(['\n', '\r']);
        // 会话头不一定在首行（前面可能是 title 行），按 type 识别
        if header.kind.is_empty() && maybe_session_header(line) {
            if let Ok(parsed) = serde_json::from_str::<SessionHeader>(line) {
                if parsed.kind == "session" {
                    agg.header_ms = parse_iso_ms(&parsed.timestamp);
                    header = parsed;
                }
            }
        }
        // 只处理带 usage 的行：绝大多数内容行没有该字段，先做廉价子串过滤
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(envelope) = serde_json::from_str::<MessageEnvelope>(line) else {
            continue;
        };
        if envelope.message.role != "assistant" {
            continue;
        }
        let Some(usage) = envelope.message.usage.as_ref() else {
            continue;
        };
        if usage.total() == 0 {
            continue;
        }
        let (at, mut bucket) = usage_row(&envelope, usage);
        bucket.project = header.cwd.clone();
        // 只留原始行：聚合留给 `scan` 的合并阶段做（跨文件去重只能按行判定）。
        agg.rows.push(UsageRow {
            id: envelope.id,
            at,
            bucket,
        });
    }
    agg.session_id = if header.id.is_empty() {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string()
    } else {
        header.id
    };
    agg.project = header.cwd;
    agg
}

/// 一条带 `usage` 的 assistant 行 → 时间与桶（项目由调用方填）。
fn usage_row(envelope: &MessageEnvelope, usage: &UsageNumbers) -> (Option<i64>, UsageBucket) {
    let at = envelope
        .message
        .timestamp
        .or_else(|| parse_iso_ms(&envelope.timestamp));
    let name = |value: &str| {
        if value.is_empty() {
            "unknown".to_string()
        } else {
            value.to_string()
        }
    };
    (
        at,
        UsageBucket {
            date: at.map(local_date).unwrap_or_default(),
            model: name(&envelope.message.model),
            provider: name(&envelope.message.provider),
            input: usage.input,
            output: usage.output,
            cache_read: usage.cache_read,
            cache_write: usage.cache_write,
            reasoning: usage.reasoning,
            total: usage.total(),
            cost: usage.cost.as_ref().map_or(0.0, |cost| cost.total),
            messages: 1,
            archived: false,
            ..UsageBucket::default()
        },
    )
}

/// 待扫描的会话文件：顶层是父会话，父会话同名目录里的是子智能体转录。
struct ScanFile {
    path: PathBuf,
    nested: bool,
}

/// 收集会话文件（两层：`<bucket>/*.jsonl` 与 `<bucket>/<stem>/*.jsonl`）。
///
/// 排序必须是确定的：`read_dir` 不保证顺序，若按 inode / 哈希序走，哪个副本被当成
/// 「首次」会漂移，同一条用量今天算这个项目、明天算那个项目。父文件
/// `<stem>.jsonl` 的字典序在同名目录 `<stem>/...` 之前（`.` < `/`），
/// 所以嵌套转录按父会话先于子文件的顺序参与去重。
fn collect_files(root: &Path) -> Vec<ScanFile> {
    let mut files: Vec<ScanFile> = Vec::new();
    if !root.is_dir() {
        return files;
    }
    let Ok(buckets) = fs::read_dir(root) else {
        return files;
    };
    for bucket in buckets.flatten() {
        let bucket_path = bucket.path();
        if !bucket_path.is_dir() {
            continue;
        }
        let Ok(children) = fs::read_dir(&bucket_path) else {
            continue;
        };
        for child in children.flatten() {
            let path = child.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                files.push(ScanFile {
                    path,
                    nested: false,
                });
                continue;
            }
            if !path.is_dir() {
                continue;
            }
            let Ok(kids) = fs::read_dir(&path) else {
                continue;
            };
            for kid in kids.flatten() {
                let path = kid.path();
                if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                    files.push(ScanFile { path, nested: true });
                }
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// 遍历会话目录，按「日期 × 模型 × 供应商 × 项目」合并出全局桶与会话清单。
///
/// 副本去重：复制会话（桌面端 `copy_session`）与 fork / `--resume`（omp）都会把同一批
/// assistant 消息写进新文件，`message.id` 与整行字节都相同。只按文件聚合等于把同一次
/// 真实调用记两遍（实测本机 91,087 行 usage 里 18,755 行是跨文件重复，总量虚高 35%）。
/// 这里按文件名序遍历（文件名前缀是创建时刻，字典序即时间序），同一 message id 只认
/// **第一个**文件里的那行，后续副本里重复出现的行整行跳过。
///
/// 子智能体转录（`<bucket>/<stem>/<Agent>.jsonl`）同样参与去重并计入 token 桶，
/// 但 `messages` 记 0（对话条数仍按父会话的 assistant 行算），也不单独产出会话条目；
/// 其 token 累加到父会话条目的 `total` 上，这样「会话数」不会被每个子代理撑爆。
///
/// 缓存仍然有效：`parse_session` 是单文件纯函数，去重在合并阶段按行做，所以
/// `(mtime, size)` 未变的文件直接复用缓存的行列表即可。
///
/// 账本里并入的用量（来自已删除的会话）并进全局桶，并在受影响的桶上打
/// `archived` 标记——前端据此标注「含已删除会话」，不再单独维护第二份数字。
fn scan(dirs: &AppDirs, root: &Path) -> (Vec<UsageBucket>, Vec<UsageSession>) {
    let files = collect_files(root);
    // 用集合判存在：缓存里上万条路径逐个和 4 万文件线性比会导致启动扫描卡住数分钟。
    let present: HashSet<PathBuf> = files.iter().map(|file| file.path.clone()).collect();

    let mut merged: BTreeMap<(String, String, String, String), UsageBucket> = BTreeMap::new();
    let mut sessions: Vec<UsageSession> = Vec::new();
    // 已计入过的 assistant 消息 id（跨文件）。空 id 不去重：omp 若哪天不写 id，
    // 退化成旧行为（重复计数）也比漏计一整批真实用量安全。
    let mut seen_ids: HashSet<String> = HashSet::new();
    // 子智能体转录 token 按父会话目录暂存，父文件处理完后再折进它的会话条目
    let mut child_tokens: HashMap<PathBuf, u64> = HashMap::new();
    let mut session_of_dir: HashMap<PathBuf, usize> = HashMap::new();
    let mut cache_guard = lock(cache());
    if !cache_guard.loaded {
        cache_guard.entries = read_usage_cache(dirs);
        cache_guard.loaded = true;
    }
    let mut cache_dirty = false;
    // 账本里活过来的文件先撤账：恢复的会话由正常路径计，不能与账本各计一次
    unarchive_revived_files(dirs, &present);
    for ScanFile { path, nested } in &files {
        let stamp = file_stamp(path).unwrap_or((0, 0));
        let cached = cache_guard
            .entries
            .get(path)
            .filter(|entry| (entry.mtime_ms, entry.size) == stamp)
            .cloned();
        let agg: Arc<SessionAgg> = cached.unwrap_or_else(|| {
            cache_dirty = true;
            let parsed = Arc::new(parse_session(path));
            cache_guard.entries.insert(path.clone(), parsed.clone());
            parsed
        });

        // 逐行决定去留，再合并进全局桶。缓存条目用 Arc 共享，命中时只加引用计数，
        // 遍历引用即可——不再 clone 整份行列表（30 秒轮询的常态路径）。
        let mut started_at = agg.header_ms;
        let mut ended_at = agg.header_ms;
        let mut total: u64 = 0;
        let mut messages: u64 = 0;
        for row in &agg.rows {
            if !row.id.is_empty() && !seen_ids.insert(row.id.clone()) {
                continue;
            }
            if let Some(at) = row.at {
                started_at = Some(started_at.map_or(at, |current| current.min(at)));
                ended_at = Some(ended_at.map_or(at, |current| current.max(at)));
            }
            let bucket = &row.bucket;
            let key = (
                bucket.date.clone(),
                bucket.model.clone(),
                bucket.provider.clone(),
                bucket.project.clone(),
            );
            let entry = merged.entry(key).or_insert_with(|| UsageBucket {
                date: bucket.date.clone(),
                model: bucket.model.clone(),
                provider: bucket.provider.clone(),
                project: bucket.project.clone(),
                ..Default::default()
            });
            add_bucket(entry, bucket);
            // 子智能体转录只贡献 token：`messages` 是「对话条数」，子代理回合
            // 会把次数撑到与用户实际提问无关的量级。
            let bucket_messages = if *nested { 0 } else { bucket.messages };
            if *nested {
                entry.messages = entry.messages.saturating_sub(bucket.messages);
            }
            total = total.saturating_add(bucket.total);
            messages = messages.saturating_add(bucket_messages);
        }
        if *nested {
            if total > 0 {
                if let Some(dir) = path.parent() {
                    *child_tokens.entry(dir.to_path_buf()).or_default() += total;
                }
            }
            continue;
        }
        // 整份文件都是别人历史的副本：不产出会话条目（侧栏把它折叠成一条，
        // 统计也不该把它算成一场独立的对话）
        if messages == 0 {
            continue;
        }
        let from = started_at.unwrap_or(0);
        let to = ended_at.unwrap_or(from);
        sessions.push(UsageSession {
            id: agg.session_id.clone(),
            project: agg.project.clone(),
            date: local_date(from),
            started_at: from,
            ended_at: to,
            duration_ms: to.saturating_sub(from),
            total,
            messages,
        });
        session_of_dir.insert(path.with_extension(""), sessions.len() - 1);
    }
    // 子智能体的 token 折进父会话（会话列表里只有父会话一条，总量含子代理）
    for (dir, extra) in child_tokens {
        if let Some(index) = session_of_dir.get(&dir) {
            sessions[*index].total = sessions[*index].total.saturating_add(extra);
        }
    }
    // 已消失的会话文件：把用量搬进账本后再清缓存（顺序不能反，反了就没有可入账的数据）
    let before = cache_guard.entries.len();
    archive_missing_files(dirs, &present, &mut cache_guard.entries);
    cache_dirty |= cache_guard.entries.len() != before;
    // 账本（已删除会话留下的用量）按同一套去重规则并入全局桶，
    // 并给受影响的桶打上 `archived` 标记（前端据此标注「含已删除会话」）
    let archive = read_usage_archive(dirs);
    merge_archive_into(&mut merged, &mut seen_ids, &archive);
    let before = cache_guard.entries.len();
    cache_guard.entries.retain(|path, _| path.exists());
    cache_dirty |= cache_guard.entries.len() != before;
    cache_guard.dirty |= cache_dirty;
    save_usage_cache_if_due(dirs, &mut cache_guard);
    drop(cache_guard);

    (merged.into_values().collect(), sessions)
}

pub fn get_usage_stats(dirs: &AppDirs) -> Result<UsageStats, String> {
    get_usage_stats_impl(dirs)
}

fn get_usage_stats_impl(dirs: &AppDirs) -> Result<UsageStats, String> {
    let root = agent_sessions_dir(dirs).ok_or("无法定位用户主目录")?;
    let (buckets, mut sessions) = scan(dirs, &root);
    sessions.sort_by_key(|session| std::cmp::Reverse(session.started_at));
    // 日期边界取全局桶：账本那部分已并入其中
    let first_date = buckets
        .iter()
        .map(|bucket| bucket.date.clone())
        .min()
        .unwrap_or_default();
    let last_date = buckets
        .iter()
        .map(|bucket| bucket.date.clone())
        .max()
        .unwrap_or_default();
    Ok(UsageStats {
        buckets,
        sessions,
        first_date,
        last_date,
    })
}

/// 区间内一组桶的累计用量。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageTokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    pub total: u64,
    pub cost: f64,
    pub messages: u64,
}

impl UsageTokens {
    pub fn add(&mut self, bucket: &UsageBucket) {
        self.input = self.input.saturating_add(bucket.input);
        self.output = self.output.saturating_add(bucket.output);
        self.cache_read = self.cache_read.saturating_add(bucket.cache_read);
        self.cache_write = self.cache_write.saturating_add(bucket.cache_write);
        self.reasoning = self.reasoning.saturating_add(bucket.reasoning);
        self.total = self.total.saturating_add(bucket.total);
        self.cost += bucket.cost;
        self.messages = self.messages.saturating_add(bucket.messages);
    }

    /// 缓存命中率 = 读缓存 / (读缓存 + 未命中输入)；没有输入时为 None。
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let denom = self.cache_read + self.input;
        (denom > 0).then(|| self.cache_read as f64 / denom as f64)
    }
}

/// 单会话账本：只读这一份会话文件累计的用量（上下文面板「本会话」口径）。
///
/// 引擎的 `get_session_stats` 在压缩后会缩水，而 provider 照常计费，所以「本会话」的
/// 总量、命中率、用时都看文件账本。用时是各轮「末次回答 − 提问」之和，不含两轮
/// 之间人想问题的时间；文件里没有时间戳时为 0。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionLedger {
    pub tokens: UsageTokens,
    pub elapsed_ms: i64,
    /// (模型, 用量)，按 total 降序、同名按字典序。
    pub by_model: Vec<(String, UsageTokens)>,
}

/// 一轮的用时：起止都有才计时，倒退的时钟按 0 算。
fn turn_ms(start: Option<i64>, end: Option<i64>) -> i64 {
    match (start, end) {
        (Some(start), Some(end)) => (end - start).max(0),
        _ => 0,
    }
}

/// 已读前缀指纹长度：omp 会就地重写首行 title，长度变化无法判断是否重写，
/// 用已读前缀哈希兜底。
const PREFIX_FINGERPRINT_BYTES: usize = 4096;

fn prefix_fingerprint(file: &mut File, take: usize) -> Option<u64> {
    use std::hash::Hasher as _;
    use std::io::Read as _;
    if file.seek(SeekFrom::Start(0)).is_err() {
        return None;
    }
    let mut buf = vec![0u8; take.min(PREFIX_FINGERPRINT_BYTES)];
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return None,
        }
    }
    buf.truncate(filled);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&buf, &mut hasher);
    Some(hasher.finish())
}

#[derive(Default)]
struct LedgerCacheEntry {
    offset: u64,
    len: u64,
    modified: Option<SystemTime>,
    prefix_hash: Option<u64>,
    ledger: SessionLedger,
    by_model: HashMap<String, UsageTokens>,
    closed_elapsed_ms: i64,
    turn_start: Option<i64>,
    last_answer: Option<i64>,
}

impl LedgerCacheEntry {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn apply_line(&mut self, line: &str) {
        // 只有带 usage 的回答行与提问行需要解析，其余行先做廉价子串过滤
        if !line.contains("\"usage\"") && !line.contains("\"role\"") {
            return;
        }
        let Ok(envelope) = serde_json::from_str::<MessageEnvelope>(line.trim()) else {
            return;
        };
        if envelope.message.role == "user" {
            self.closed_elapsed_ms += turn_ms(self.turn_start, self.last_answer);
            self.turn_start = envelope.message.timestamp;
            self.last_answer = None;
            return;
        }
        if envelope.message.role != "assistant" {
            return;
        }
        let Some(usage) = envelope.message.usage.as_ref() else {
            return;
        };
        if usage.total() == 0 {
            return;
        }
        let (at, bucket) = usage_row(&envelope, usage);
        self.last_answer = at.or(self.last_answer);
        self.ledger.tokens.add(&bucket);
        self.by_model
            .entry(bucket.model.clone())
            .or_default()
            .add(&bucket);
    }

    fn sync_view(&mut self) {
        self.ledger.elapsed_ms =
            self.closed_elapsed_ms + turn_ms(self.turn_start, self.last_answer);
        self.ledger.by_model = self.by_model.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        self.ledger.by_model.sort_by(|a, b| {
            b.1.total
                .cmp(&a.1.total)
                .then_with(|| a.0.cmp(&b.0))
        });
    }

    fn read_new_lines(&mut self, file: &mut File) {
        let mut reader = BufReader::new(file);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let read = match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            if !buf.ends_with(b"\n") {
                // 文件正在写入半行：留到下次刷新再解析，避免把截断 JSON 当坏行跳过。
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            self.apply_line(&line);
            self.offset += read as u64;
        }
    }
}

static LEDGER_CACHE: LazyLock<Mutex<HashMap<PathBuf, LedgerCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 读一份会话文件的账本；按文件长度增量读取新增行，文件打不开时为空账本。
pub fn session_ledger(path: &Path) -> SessionLedger {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return SessionLedger::default(),
    };
    let (len, modified) = match file.metadata() {
        Ok(meta) => (meta.len(), meta.modified().ok()),
        Err(_) => return SessionLedger::default(),
    };
    let mut cache = lock(&LEDGER_CACHE);
    if cache.len() > 64 && !cache.contains_key(path) {
        cache.clear();
    }
    let entry = cache.entry(path.to_path_buf()).or_default();
    let fingerprint_len = entry.offset.min(PREFIX_FINGERPRINT_BYTES as u64) as usize;
    let prefix_rewritten = entry.offset > 0
        && fingerprint_len > 0
        && prefix_fingerprint(&mut file, fingerprint_len)
            .zip(entry.prefix_hash)
            .is_some_and(|(current, stored)| current != stored);
    let rewritten = len < entry.offset
        || (len == entry.offset && len == entry.len && modified != entry.modified)
        || prefix_rewritten;
    if rewritten {
        entry.reset();
    }
    if len > entry.offset {
        if file.seek(SeekFrom::Start(entry.offset)).is_err() {
            entry.reset();
        } else {
            entry.read_new_lines(&mut file);
        }
    }
    entry.len = len;
    entry.modified = modified;
    let fingerprint_len = entry.offset.min(PREFIX_FINGERPRINT_BYTES as u64) as usize;
    entry.prefix_hash = if fingerprint_len > 0 {
        prefix_fingerprint(&mut file, fingerprint_len)
    } else {
        None
    };
    entry.sync_view();
    entry.ledger.clone()
}

/// 透视行：某一维度取值的用量与占比。
#[derive(Clone, Debug, PartialEq)]
pub struct UsagePivotRow {
    pub key: String,
    pub label: String,
    pub hint: String,
    pub tokens: UsageTokens,
    /// 占总量百分比（0..=100）
    pub percent: f64,
    /// 含已删除会话的用量
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageDimension {
    Model,
    ModelProvider,
    Provider,
    Project,
}

/// 折叠行（「其他」）的 key，视图据此识别。
pub const USAGE_OTHER_KEY: &str = "__other__";

fn parse_date(value: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

/// `from` 为空串表示无下界。
pub fn filter_by_range<'a>(
    buckets: &'a [UsageBucket],
    from: &str,
    to: &str,
) -> Vec<&'a UsageBucket> {
    buckets
        .iter()
        .filter(|bucket| from.is_empty() || bucket.date.as_str() >= from)
        .filter(|bucket| bucket.date.as_str() <= to)
        .collect()
}

/// 最近 `days` 天（含今天）；`days == 0` 表示无下界。
pub fn quick_range(days: u32, today: chrono::NaiveDate) -> (String, String) {
    let from = if days <= 1 {
        today
    } else {
        today - chrono::Duration::days(days as i64 - 1)
    };
    (if days == 0 { String::new() } else { from.to_string() }, today.to_string())
}

/// `[from, to]` 内每一天的日期键；区间非法时为空。
pub fn day_keys(from: &str, to: &str) -> Vec<String> {
    let (Some(from), Some(to)) = (parse_date(from), parse_date(to)) else {
        return Vec::new();
    };
    let mut keys = Vec::with_capacity((to - from).num_days().clamp(0, 4000) as usize + 1);
    let mut cursor = from;
    while cursor <= to {
        keys.push(cursor.to_string());
        cursor += chrono::Duration::days(1);
    }
    keys
}

fn label_or(value: &str, unknown: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        unknown.to_string()
    } else {
        trimmed.to_string()
    }
}

/// 供应商 id → 品牌名（omp 内置 / 派生 provider；品牌专有名词不翻译）。
///
/// 与 Tauri 版 `provider-name.ts` 同口径：预设表（`OMP_PROVIDER_PRESETS` 的
/// id→name）与内置品牌表合并，key 全小写，精确匹配后按最长前缀归属。
const BRAND_NAMES: [(&str, &str); 30] = [
    ("zhipu", "智谱 GLM"),
    ("zcode-plan", "ZCode 套餐通道（GLM）"),
    ("minimax-code-proxy", "MiniMax Code（自建登录通道）"),
    ("deepseek", "DeepSeek"),
    ("moonshot", "Kimi（月之暗面）"),
    ("dashscope", "阿里云百炼（通义千问）"),
    ("siliconflow", "硅基流动 SiliconFlow"),
    ("openrouter", "OpenRouter"),
    ("anthropic", "Anthropic Claude"),
    ("openai", "OpenAI"),
    ("gemini", "Google Gemini"),
    ("xai", "xAI Grok"),
    ("groq", "Groq"),
    ("ollama", "Ollama（本地）"),
    ("local", "OpenAI 兼容网关（自建）"),
    ("zhipu-coding-plan", "智谱 GLM Coding Plan"),
    ("zhipu-anthropic", "智谱 GLM"),
    ("anthropic-oauth", "Anthropic Claude"),
    ("openai-codex", "OpenAI Codex"),
    ("openai-responses", "OpenAI"),
    ("google-vertex", "Google Vertex AI"),
    ("amazon-bedrock", "Amazon Bedrock"),
    ("github-copilot", "GitHub Copilot"),
    ("opencode-zen", "OpenCode Zen"),
    ("azure-openai", "Azure OpenAI"),
    ("kimi", "Kimi（月之暗面）"),
    ("qwen", "阿里云百炼（通义千问）"),
    ("minimax", "MiniMax"),
    ("minimax-code", "MiniMax Code"),
    ("stepfun", "StepFun"),
];

fn brand_name_exact(lower: &str) -> Option<&'static str> {
    BRAND_NAMES
        .iter()
        .find(|(id, _)| *id == lower)
        .map(|(_, name)| *name)
}

/// 品牌名：精确匹配 → 最长前缀归属（`deepseek-v3` → `DeepSeek`）；认不出来返回空串。
pub fn provider_brand_name(provider: &str) -> &'static str {
    let id = provider.trim();
    if id.is_empty() || id.eq_ignore_ascii_case("unknown") {
        return "";
    }
    let lower = id.to_ascii_lowercase();
    if let Some(name) = brand_name_exact(&lower) {
        return name;
    }
    let mut best: Option<(&str, &str)> = None;
    for (key, name) in BRAND_NAMES {
        if lower.len() > key.len()
            && lower.starts_with(key)
            && best.is_none_or(|(best_key, _)| key.len() > best_key.len())
        {
            best = Some((key, name));
        }
    }
    best.map(|(_, name)| name).unwrap_or("")
}

/// 供应商展示名（全应用唯一口径）：alias（≠id）→ 品牌名 → 用户自有原样 id → 最长前缀品牌名 → 原样 id。
///
/// 两条细则（Tauri 版同口径）：alias 与 id 相同 = 没起别名（Rust 落盘时空 alias 会补成 id）；
/// 用户自己的供应商（在 aliases 里）没起别名时原样显示 id，不按前缀猜成别家。
pub fn provider_display_name(provider: &str, aliases: &HashMap<String, String>) -> String {
    let id = provider.trim();
    if id.is_empty() || id.eq_ignore_ascii_case("unknown") {
        return String::new();
    }
    if let Some(alias) = aliases.get(id) {
        let alias = alias.trim();
        if !alias.is_empty() && alias != id {
            return alias.to_string();
        }
    }
    let lower = id.to_ascii_lowercase();
    if let Some(name) = brand_name_exact(&lower) {
        return name.to_string();
    }
    if aliases.contains_key(id) {
        return id.to_string();
    }
    let brand = provider_brand_name(id);
    if brand.is_empty() {
        id.to_string()
    } else {
        brand.to_string()
    }
}

/// 按维度透视，按总量降序。
pub fn pivot(
    buckets: &[&UsageBucket],
    dim: UsageDimension,
    unknown: &str,
    aliases: Option<&HashMap<String, String>>,
) -> Vec<UsagePivotRow> {
    let empty_aliases: HashMap<String, String> = HashMap::new();
    let aliases = aliases.unwrap_or(&empty_aliases);
    let mut groups: BTreeMap<String, UsagePivotRow> = BTreeMap::new();
    for bucket in buckets {
        let (key, label, hint) = match dim {
            UsageDimension::Model => {
                (bucket.model.clone(), label_or(&bucket.model, unknown), String::new())
            }
            UsageDimension::ModelProvider => (
                format!("{}\u{1}{}", bucket.model, bucket.provider),
                label_or(&bucket.model, unknown),
                bucket.provider.trim().to_string(),
            ),
            UsageDimension::Provider => {
                let name = provider_display_name(&bucket.provider, aliases);
                let label = if name.is_empty() { unknown.to_string() } else { name };
                (bucket.provider.clone(), label, String::new())
            }
            UsageDimension::Project => (
                bucket.project.clone(),
                label_or(&project_label(&bucket.project), unknown),
                bucket.project.trim().to_string(),
            ),
        };
        let row = groups.entry(key.clone()).or_insert_with(|| UsagePivotRow {
            key,
            label,
            hint,
            tokens: UsageTokens::default(),
            percent: 0.0,
            archived: false,
        });
        row.tokens.add(bucket);
        row.archived |= bucket.archived;
    }
    let mut rows: Vec<UsagePivotRow> = groups.into_values().collect();
    finish_pivot(&mut rows);
    sort_pivot(&mut rows);
    rows
}

fn sort_pivot(rows: &mut [UsagePivotRow]) {
    rows.sort_by(|a, b| b.tokens.total.cmp(&a.tokens.total).then_with(|| a.key.cmp(&b.key)));
}

fn finish_pivot(rows: &mut [UsagePivotRow]) {
    let grand: u64 = rows.iter().map(|row| row.tokens.total).sum();
    for row in rows.iter_mut() {
        row.percent = if grand == 0 {
            0.0
        } else {
            row.tokens.total as f64 / grand as f64 * 100.0
        };
    }
}

/// 超过 `limit + 1` 行时把尾部折成一行「其他」（`limit + 1` 行原样展示，不折）。
pub fn fold_pivot_rows(
    mut rows: Vec<UsagePivotRow>,
    limit: usize,
    other_label: &str,
) -> Vec<UsagePivotRow> {
    if rows.len() <= limit + 1 {
        return rows;
    }
    let mut other = UsagePivotRow {
        key: USAGE_OTHER_KEY.to_string(),
        label: other_label.to_string(),
        hint: String::new(),
        tokens: UsageTokens::default(),
        percent: 0.0,
        archived: false,
    };
    for row in rows.drain(limit..) {
        other.tokens.total += row.tokens.total;
        other.tokens.input += row.tokens.input;
        other.tokens.output += row.tokens.output;
        other.tokens.cache_read += row.tokens.cache_read;
        other.tokens.cache_write += row.tokens.cache_write;
        other.tokens.reasoning += row.tokens.reasoning;
        other.tokens.cost += row.tokens.cost;
        other.tokens.messages += row.tokens.messages;
        other.archived |= row.archived;
    }
    rows.push(other);
    finish_pivot(&mut rows);
    rows
}

/// 每个 `dates` 元素对应的当日总量。
pub fn daily_totals(buckets: &[&UsageBucket], dates: &[String]) -> Vec<u64> {
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(dates.len());
    for (position, date) in dates.iter().enumerate() {
        index.insert(date.as_str(), position);
    }
    let mut totals = vec![0u64; dates.len()];
    for bucket in buckets {
        if let Some(position) = index.get(bucket.date.as_str()) {
            totals[*position] += bucket.total;
        }
    }
    totals
}

/// 按模型拆的每日序列：区间内总量前 `limit` 的模型各一条，其余并入 `USAGE_OTHER_KEY`。
pub fn daily_model_series(
    buckets: &[&UsageBucket],
    dates: &[String],
    limit: usize,
) -> Vec<(String, Vec<u64>)> {
    let mut rank: BTreeMap<String, u64> = BTreeMap::new();
    for bucket in buckets {
        *rank.entry(bucket.model.clone()).or_default() += bucket.total;
    }
    let mut ranked: Vec<(String, u64)> = rank.into_iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    let top: HashSet<&str> = ranked.iter().take(limit).map(|(model, _)| model.as_str()).collect();
    let mut keys: Vec<String> = ranked
        .iter()
        .take(limit)
        .map(|(model, _)| model.clone())
        .collect();
    if ranked.len() > limit {
        keys.push(USAGE_OTHER_KEY.to_string());
    }
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(keys.len());
    for (position, key) in keys.iter().enumerate() {
        index.insert(key.as_str(), position);
    }
    let mut series = vec![vec![0u64; dates.len()]; keys.len()];
    let date_index: HashMap<&str, usize> =
        dates.iter().enumerate().map(|(position, date)| (date.as_str(), position)).collect();
    for bucket in buckets {
        let Some(date) = date_index.get(bucket.date.as_str()) else {
            continue;
        };
        let key = if top.contains(bucket.model.as_str()) {
            bucket.model.as_str()
        } else {
            USAGE_OTHER_KEY
        };
        if let Some(row) = index.get(key) {
            series[*row][*date] += bucket.total;
        }
    }
    keys.into_iter().zip(series).collect()
}

/// 单日用量峰值。
pub fn peak_day_total(buckets: &[&UsageBucket]) -> u64 {
    let mut days: BTreeMap<&str, u64> = BTreeMap::new();
    for bucket in buckets {
        *days.entry(bucket.date.as_str()).or_default() += bucket.total;
    }
    days.into_values().max().unwrap_or(0)
}

/// 有用量的日期（去重）→（当前连续天数, 最长连续天数）；当前连续以今天或昨天为结尾。
pub fn streaks_of(dates: &[String], today: chrono::NaiveDate) -> (usize, usize) {
    let mut days: Vec<chrono::NaiveDate> = dates.iter().filter_map(|date| parse_date(date)).collect();
    days.sort_unstable();
    days.dedup();
    let mut current = 0;
    let mut longest = 0;
    let mut run = 0;
    let mut previous: Option<chrono::NaiveDate> = None;
    for day in days {
        run = if previous == Some(day - chrono::Duration::days(1)) { run + 1 } else { 1 };
        longest = longest.max(run);
        previous = Some(day);
        let tail = today == day || today - chrono::Duration::days(1) == day;
        if tail {
            current = run;
        }
    }
    (current, longest)
}

/// 项目目录名（路径末段）。
pub fn project_label(project: &str) -> String {
    project
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_string()
}

/// 模型 id 最后一个 `/` 之后的部分。
pub fn model_short_name(model: &str) -> String {
    let trimmed = model.trim();
    match trimmed.rsplit_once('/') {
        Some((_, short)) if !short.is_empty() => short.to_string(),
        _ => trimmed.to_string(),
    }
}

/// 热力图可选年份：首个有数据年份到今年（至少今年）。
pub fn usage_years(first_date: &str, today: chrono::NaiveDate) -> Vec<i32> {
    let from = parse_date(first_date).map_or(today.year(), |date| date.year());
    (from.min(today.year())..=today.year()).collect()
}

/// 周一起算的整年网格列数（两端补齐整周）。
pub fn week_columns(start: &str, end: &str) -> usize {
    let (Some(start), Some(end)) = (parse_date(start), parse_date(end)) else {
        return 0;
    };
    if end < start {
        return 0;
    }
    let monday = |date: chrono::NaiveDate| date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64);
    let days = (monday(end) - monday(start)).num_days() + 1;
    ((days + 6) / 7) as usize
}

/// 费用文案：无费用显示 `—`，不足 1 美元保留 4 位小数。
pub fn cost_text(cost: f64) -> String {
    if !cost.is_finite() || cost <= 0.0 {
        "—".to_string()
    } else if cost < 1.0 {
        format!("${cost:.4}")
    } else {
        format!("${cost:.2}")
    }
}

/// 扫描全部会话文件；调用方应放到后台线程，避免阻塞 UI。

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 串行闸门：下面几个用例共用**进程级**解析缓存 `cache()`，
    /// 并行跑时互相把对方的临时目录判成「消失的文件」并入账
    /// （表现为单跑通过、并行失败的随机数）。
    ///
    /// 用一把测试专用锁把它们串起来：先拿到锁再进用例，全程持有到用例结束。
    static SERIAL: Mutex<()> = Mutex::new(());

    /// 账本隔离：把落点改到本次测试自己的临时目录，并清空进程级解析缓存。
    ///
    /// 两件事都必须做：
    /// 1. 不改落点，测试里「删除会话」会把临时目录的消失文件写进
    ///    `~/.omp/agent/.ompdesktop/usage-archive.json`——用户真账本被污染，
    ///    下次真实统计会把这些幽灵桶算进去（已经踩过一次）。
    /// 2. 不清缓存，前一个测试删掉的临时目录会留在 `cache()` 里，本测试的
    ///    `scan` 把它们判定成「消失的文件」并入账，于是别处的用例数据渗进来
    ///    （实测 `副本里的重复消息不重复计入` 因此多出 10 token）。
    fn isolate_usage_archive(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ompdesktop-usage-archive-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建账本隔离目录");
        let path = dir.join("usage-archive.json");
        USAGE_ARCHIVE_ROOT.with(|root| *root.borrow_mut() = Some(path.clone()));
        USAGE_CACHE_ROOT.with(|root| *root.borrow_mut() = Some(dir.join("usage-cache.json")));
        reset_usage_cache();
        path
    }

    fn restore_usage_archive_root() {
        USAGE_ARCHIVE_ROOT.with(|root| *root.borrow_mut() = None);
        USAGE_CACHE_ROOT.with(|root| *root.borrow_mut() = None);
    }

    fn reset_usage_cache() {
        *lock(cache()) = UsageCacheState::default();
    }

    fn test_dirs() -> AppDirs {
        AppDirs::new(
            "test",
            ".",
            ".",
            ".",
            Some(std::env::temp_dir().join(".omp-test-home")),
        )
    }

    #[test]
    fn summarize_usage_aggregates_models_and_days() {
        let stats = UsageStats {
            buckets: vec![
                UsageBucket {
                    date: "2026-09-17".into(),
                    model: "glm-5.1".into(),
                    provider: "zhipu".into(),
                    input: 10,
                    output: 20,
                    total: 30,
                    cost: 0.5,
                    messages: 2,
                    ..Default::default()
                },
                UsageBucket {
                    date: "2026-09-17".into(),
                    model: "claude-opus-4".into(),
                    provider: "anthropic".into(),
                    input: 100,
                    output: 50,
                    total: 150,
                    cost: 1.5,
                    messages: 1,
                    ..Default::default()
                },
                UsageBucket {
                    date: "2026-09-18".into(),
                    model: "glm-5.1".into(),
                    provider: "zhipu".into(),
                    input: 5,
                    output: 5,
                    total: 10,
                    cost: 0.25,
                    messages: 1,
                    ..Default::default()
                },
            ],
            sessions: vec![UsageSession::default(), UsageSession::default()],
            first_date: "2026-09-17".into(),
            last_date: "2026-09-18".into(),
        };
        let summary = summarize_usage(&stats);
        assert_eq!(summary.total, 190);
        assert_eq!(summary.messages, 4);
        assert_eq!(summary.session_count, 2);
        assert_eq!(summary.models.len(), 2);
        assert_eq!(summary.models[0].model, "claude-opus-4");
        assert_eq!(summary.models[0].total, 150);
        assert_eq!(summary.models[1].model, "glm-5.1");
        assert_eq!(summary.models[1].total, 40);
        assert_eq!(summary.days.len(), 2);
        assert_eq!(summary.days[0].date, "2026-09-17");
        assert_eq!(summary.days[0].total, 180);
        assert_eq!(summary.days[1].total, 10);
        assert!((summary.cost - 2.25).abs() < 1e-9);
    }

    #[test]
    fn 总量优先取_totaltokens_缺失时求和() {
        let summed = UsageNumbers {
            input: 10,
            output: 20,
            cache_read: 30,
            ..Default::default()
        };
        assert_eq!(summed.total(), 60);

        let explicit = UsageNumbers {
            input: 10,
            output: 20,
            cache_read: 30,
            total_tokens: 999,
            ..Default::default()
        };
        assert_eq!(explicit.total(), 999);
    }

    #[test]
    fn 单会话账本按轮累计用时并按模型分组() {
        let dir = std::env::temp_dir().join(format!("ompdesktop-ledger-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时目录");
        let path = dir.join("session.jsonl");
        let row = |role: &str, model: &str, at: i64, usage: &str| {
            format!(r#"{{"id":"{role}-{at}","message":{{"role":"{role}","model":"{model}","timestamp":{at}{usage}}}}}"#)
        };
        fs::write(
            &path,
            [
                r#"{"type":"session","id":"s1","cwd":"/p"}"#.to_string(),
                row("user", "", 1_000, ""),
                row("assistant", "glm", 4_000, r#","usage":{"input":10,"output":5,"cacheRead":30,"totalTokens":45}"#),
                row("assistant", "glm", 6_000, r#","usage":{"input":1,"output":1,"totalTokens":2}"#),
                // 两轮之间人想问题的 94 秒不算用时
                row("user", "", 100_000, ""),
                row("assistant", "kimi", 103_000, r#","usage":{"input":5,"output":5,"totalTokens":10}"#),
                r#"{"type":"title","title":"x"}"#.to_string(),
            ]
            .join("\n"),
        )
        .expect("写会话文件");
        let ledger = session_ledger(&path);
        assert_eq!(ledger.tokens.total, 57);
        assert_eq!(ledger.tokens.messages, 3);
        assert_eq!(ledger.tokens.cache_hit_rate(), Some(30.0 / 46.0));
        assert_eq!(ledger.elapsed_ms, 8_000);
        let models: Vec<(&str, u64)> = ledger
            .by_model
            .iter()
            .map(|(model, tokens)| (model.as_str(), tokens.total))
            .collect();
        assert_eq!(models, [("glm", 47), ("kimi", 10)]);
        assert_eq!(session_ledger(&dir.join("missing.jsonl")), SessionLedger::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 单会话账本增量读取追加行且忽略半行() {
        let dir = std::env::temp_dir().join(format!(
            "ompdesktop-ledger-incremental-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时目录");
        let path = dir.join("session.jsonl");
        let row = |role: &str, at: i64, usage: &str| {
            format!(
                r#"{{"id":"{role}-{at}","message":{{"role":"{role}","model":"glm","timestamp":{at}{usage}}}}}"#
            )
        };
        let header = r#"{"type":"session","id":"s1","cwd":"/p"}"#;
        fs::write(
            &path,
            [
                header.to_string(),
                row("user", 1_000, ""),
                row("assistant", 4_000, r#","usage":{"input":10,"output":5,"totalTokens":15}"#),
            ]
            .join("\n")
                + "\n",
        )
        .expect("写初始文件");
        let first = session_ledger(&path);
        assert_eq!((first.tokens.total, first.tokens.messages), (15, 1));
        assert_eq!(first.elapsed_ms, 3_000);

        let second_line = row(
            "assistant",
            5_000,
            r#","usage":{"input":1,"output":2,"cacheRead":3,"cacheWrite":4}"#,
        );
        let (head, tail) = second_line.split_at(second_line.len() / 2);
        use std::io::Write as _;
        let mut append = fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("打开追加");
        append.write_all(head.as_bytes()).unwrap();
        drop(append);
        // 半行不解析也不推进偏移；补写完整后必须从半行起点重读。
        assert_eq!(session_ledger(&path).tokens.total, 15, "半行未完成不解析");
        let mut append = fs::OpenOptions::new().append(true).open(&path).unwrap();
        append.write_all(format!("{tail}\n").as_bytes()).unwrap();
        drop(append);
        let third = session_ledger(&path);
        assert_eq!(third.tokens.total, 25, "补齐后只增量解析新增行");
        assert_eq!(third.tokens.messages, 2);
        assert_eq!(third.tokens.output, 7);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 首行重写变长后账本重新读取而非错位增量() {
        let dir = std::env::temp_dir().join(format!(
            "ompdesktop-ledger-prefix-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时目录");
        let path = dir.join("session.jsonl");
        let row = |role: &str, at: i64, usage: &str| {
            format!(
                r#"{{"id":"{role}-{at}","message":{{"role":"{role}","model":"glm","timestamp":{at}{usage}}}}}"#
            )
        };
        let header = r#"{"type":"session","id":"s1","cwd":"/p"}"#;
        let assistant = row(
            "assistant",
            4_000,
            r#","usage":{"input":10,"output":5,"totalTokens":15}"#,
        );
        fs::write(
            &path,
            [header.to_string(), row("user", 1_000, ""), assistant.clone()].join("\n") + "\n",
        )
        .unwrap();
        assert_eq!(session_ledger(&path).tokens.total, 15);

        // 首行 title 变长地就地重写，同时追加一轮；从旧偏移续读会错位。
        let longer_header =
            r#"{"type":"session","id":"s1","cwd":"/p","title":"一个明显更长的标题用于改变首行长度"}"#;
        let extra = row(
            "assistant",
            6_000,
            r#","usage":{"input":1,"output":9,"totalTokens":10}"#,
        );
        fs::write(
            &path,
            [
                longer_header.to_string(),
                row("user", 1_000, ""),
                assistant,
                extra,
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let ledger = session_ledger(&path);
        assert_eq!(ledger.tokens.total, 25);
        assert_eq!(ledger.tokens.messages, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 本地日期换算与_iso_解析() {
        let ms = parse_iso_ms("2026-09-17T02:03:59.084Z").expect("可解析 ISO");
        let date = local_date(ms);
        // 具体日期随运行机器时区变化，这里只校验形状
        assert_eq!(date.len(), 10);
        assert_eq!(&date[4..5], "-");
        assert!(parse_iso_ms("not-a-date").is_none());
    }

    #[test]
    fn 解析会话文件聚合到日期模型供应商项目() {
        let dir = std::env::temp_dir().join(format!("ompdesktop-usage-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("sample.jsonl");
        // 首行是与真实会话一致的 title 行：会话头在第 2 行，用于守护「按 type 识别表头」
        let lines = [
            r#"{"type":"title","v":1,"title":"打招呼","source":"user","pad":"   "}"#,
            r#"{"type":"session","version":1,"id":"sess-1","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
            r#"{"type":"message","timestamp":"2026-09-17T02:00:01.000Z","message":{"role":"user","content":"hi"}}"#,
            r#"{"type":"message","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu-coding-plan","usage":{"input":10,"output":5,"cacheRead":90,"cacheWrite":0,"totalTokens":105,"reasoningTokens":2,"cost":{"total":0.5}}}}"#,
            r#"{"type":"message","timestamp":"2026-09-17T02:00:09.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu-coding-plan","usage":{"input":4,"output":6,"cacheRead":0,"cacheWrite":8,"totalTokens":18,"reasoningTokens":1,"cost":{"total":0.25}}}}"#,
        ];
        fs::write(&file, lines.join("\n")).expect("写测试会话");

        let agg = parse_session(&file);
        assert_eq!(agg.rows.len(), 2, "只收带 usage 的 assistant 行");
        assert_eq!(agg.session_id, "sess-1", "会话头不在首行时也要能取到 id");
        assert_eq!(agg.project, "F:\\proj");
        // 每条行都带全部分桶维度，合并阶段才按 (日期,模型,供应商,项目) 收敛
        let sum = |pick: fn(&UsageBucket) -> u64| {
            agg.rows.iter().map(|row| pick(&row.bucket)).sum::<u64>()
        };
        assert_eq!(sum(|b| b.input), 14);
        assert_eq!(sum(|b| b.output), 11);
        assert_eq!(sum(|b| b.cache_read), 90);
        assert_eq!(sum(|b| b.cache_write), 8);
        assert_eq!(sum(|b| b.reasoning), 3);
        assert_eq!(sum(|b| b.total), 123);
        assert!(
            (agg.rows.iter().map(|row| row.bucket.cost).sum::<f64>() - 0.75).abs() < f64::EPSILON
        );
        // 起点取会话头时间（02:00:00），终点取最后一条用量消息（02:00:09）
        let header = agg.header_ms.expect("会话头时间可解析");
        let last = agg.rows[1].at.expect("末行时间可解析");
        assert_eq!(
            local_date(header),
            local_date(parse_iso_ms("2026-09-17T02:00:00.000Z").unwrap())
        );
        assert_eq!(last - header, 9_000);

        let _ = fs::remove_dir_all(&dir);
    }

    /// 同一批 assistant 消息被复制 / fork 进第二个会话文件时只计一次。
    ///
    /// 真实触发路径两条，产物同形（同 id、整行字节相同）：
    /// - 桌面端「复制会话」（`copy_session_at`：新 id、无父链接）；
    /// - omp fork / `--resume`（新 id + `parentSession`）。
    /// 修复前按文件聚合，两条路径都把同一次调用记两遍。
    #[test]
    fn 副本里的重复消息不重复计入() {
        let dir = std::env::temp_dir().join(format!("ompdesktop-usage-dup-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("dup");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        // 原会话：两条 assistant 消息（id 分别为 a1 / a2）
        let original = bucket.join("2026-09-17T02-00-00-000Z_src.jsonl");
        fs::write(
            &original,
            concat!(
                r#"{"type":"session","version":3,"id":"src","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
                "\n",
                r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"cacheRead":90,"totalTokens":105}}}"#,
                "\n",
                r#"{"type":"message","id":"a2","timestamp":"2026-09-17T02:00:09.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":4,"output":6,"cacheRead":0,"totalTokens":18}}}"#,
                "\n",
            ),
        )
        .expect("写原会话");
        // 副本：整段历史照抄（复制会话与 fork 都逐字节复制），只有会话头换了 id
        let copy = bucket.join("2026-09-17T03-00-00-000Z_dup.jsonl");
        fs::write(
            &copy,
            concat!(
                r#"{"type":"session","version":3,"id":"dup","timestamp":"2026-09-17T03:00:00.000Z","cwd":"F:\\proj"}"#,
                "\n",
                r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"cacheRead":90,"totalTokens":105}}}"#,
                "\n",
                r#"{"type":"message","id":"a2","timestamp":"2026-09-17T02:00:09.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":4,"output":6,"cacheRead":0,"totalTokens":18}}}"#,
                "\n",
            ),
        )
        .expect("写副本");

        let (buckets, sessions) = scan(&test_dirs(), &dir);
        assert_eq!(buckets.len(), 1, "同一批消息只应落一个桶");
        assert_eq!(buckets[0].total, 123, "副本里的 a1 / a2 不得再计一遍");
        assert_eq!(buckets[0].messages, 2);
        // 完全重复的副本不产出会话条目：侧栏把它折叠成一条，统计也不该算两场对话
        assert_eq!(
            sessions.len(),
            1,
            "完全重复的副本不应占用会话条目：{:?}",
            sessions
        );
        assert_eq!(sessions[0].id, "src", "保留首次出现的那个文件");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 副本先共享前缀、之后各自往下走：只去重重叠部分，新增的用量照常计入。
    #[test]
    fn 副本的新增部分照常计入() {
        let dir =
            std::env::temp_dir().join(format!("ompdesktop-usage-dup2-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("dup2");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let shared = r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#;
        let original = bucket.join("2026-09-17T02-00-00-000Z_src.jsonl");
        fs::write(
            &original,
            format!(
                "{}\n{}\n",
                r#"{"type":"session","version":3,"id":"src","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
                shared,
            ),
        )
        .expect("写原会话");
        // 副本在同一批历史之后又追加了自己的回合（fork 后继续对话的常态）
        let copy = bucket.join("2026-09-17T03-00-00-000Z_dup.jsonl");
        fs::write(
            &copy,
            format!(
                "{}\n{}\n{}\n",
                r#"{"type":"session","version":3,"id":"dup","timestamp":"2026-09-17T03:00:00.000Z","cwd":"F:\\proj"}"#,
                shared,
                r#"{"type":"message","id":"a9","timestamp":"2026-09-17T03:00:30.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":7,"output":3,"totalTokens":10}}}"#,
            ),
        )
        .expect("写副本");

        let (buckets, sessions) = scan(&test_dirs(), &dir);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 25, "15（共享）+ 10（副本新增）");
        assert_eq!(buckets[0].messages, 2);
        assert_eq!(sessions.len(), 2, "两条会话都有自有用量");
        assert_eq!(sessions.iter().map(|s| s.total).sum::<u64>(), 25);

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 去重结果必须与文件顺序无关地稳定：同样的目录再扫一遍得到同样的数。
    /// （缓存命中会跳过解析，若把去重表状态漏掉就会得到不同的结果。）
    #[test]
    fn 重复扫描结果稳定() {
        let dir =
            std::env::temp_dir().join(format!("ompdesktop-usage-stable-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("stable");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let shared = r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#;
        for name in [
            "2026-09-17T02-00-00-000Z_src.jsonl",
            "2026-09-17T03-00-00-000Z_dup.jsonl",
        ] {
            fs::write(
                bucket.join(name),
                format!(
                    "{}\n{}\n",
                    format!(
                        r#"{{"type":"session","version":3,"id":"{}","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}}"#,
                        if name.contains("src") { "src" } else { "dup" }
                    ),
                    shared,
                ),
            )
            .expect("写会话");
        }

        let (first_buckets, _) = scan(&test_dirs(), &dir);
        let (second_buckets, second_sessions) = scan(&test_dirs(), &dir);
        assert_eq!(first_buckets.len(), 1);
        assert_eq!(first_buckets[0].total, 15, "共享消息只计一次");
        assert_eq!(second_buckets.len(), first_buckets.len());
        assert_eq!(second_buckets[0].total, first_buckets[0].total);
        assert_eq!(second_sessions.len(), 1, "第二次扫描仍是 1 条会话");
        assert_eq!(second_sessions[0].id, "src");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 会话文件被删掉后，它的用量必须留在统计里（账本口径）。
    ///
    /// 修复前 `scan` 只认盘上还在的文件，回收站一清「累计 Token」就少一块，
    /// 与 provider 实际计费对不上。现在删除时把该文件的行搬进账本，之后继续计入。
    #[test]
    fn 删除会话后用量仍计入总量() {
        let dir = std::env::temp_dir().join(format!("ompdesktop-usage-del-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("del");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let keep = bucket.join("2026-09-17T02-00-00-000Z_keep.jsonl");
        let doomed = bucket.join("2026-09-17T03-00-00-000Z_doomed.jsonl");
        let line = |id: &str, at: &str, total: u64| {
            format!(
                r#"{{"type":"message","id":"{id}","timestamp":"{at}","message":{{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{{"input":10,"output":5,"totalTokens":{total}}}}}}}"#
            )
        };
        fs::write(&keep, format!(
            "{}\n{}\n",
            r#"{"type":"session","version":3,"id":"keep","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
            line("k1", "2026-09-17T02:00:02.000Z", 100),
        ))
        .expect("写留存会话");
        fs::write(&doomed, format!(
            "{}\n{}\n",
            r#"{"type":"session","version":3,"id":"doomed","timestamp":"2026-09-17T03:00:00.000Z","cwd":"F:\\proj"}"#,
            line("d1", "2026-09-17T03:00:02.000Z", 50),
        ))
        .expect("写待删会话");

        // 删除前：两条会话各自计入，桶上还没有「含已删除会话」标记
        let (before, before_sessions) = scan(&test_dirs(), &dir);
        assert_eq!(before.iter().map(|b| b.total).sum::<u64>(), 150);
        assert_eq!(before_sessions.len(), 2);
        assert!(
            before.iter().all(|b| !b.archived),
            "还没有删除，不该有归档标记"
        );

        fs::remove_file(&doomed).expect("删掉一条会话");

        // 删除后：账本接住那 50 token，总量不变，会话条目只剩存活的那条
        let (after, after_sessions) = scan(&test_dirs(), &dir);
        assert_eq!(
            after.iter().map(|b| b.total).sum::<u64>(),
            150,
            "删除不能让总量缩水"
        );
        assert_eq!(after_sessions.len(), 1, "已删除的会话不再占会话条目");
        assert_eq!(after_sessions[0].id, "keep");
        // 全局桶是唯一的事实来源：「含已删除会话」只是它身上的一个标记，
        // 前端据此给项目加角标——不再单独下发第二份归档数字。
        assert_eq!(after.len(), 1, "存活与账本落在同一个 key 上");
        assert!(after[0].archived, "桶上要带归档标记，前端据此标注");
        // 逐项断言（不只 total）：两条记录落在同一个 key 上，
        // input 10 + 10、output 5 + 5、total 100 + 50、消息 1 + 1。
        assert_eq!(after[0].input, 20, "input 要含账本那份");
        assert_eq!(after[0].output, 10, "output 要含账本那份");
        assert_eq!(after[0].total, 150);
        assert_eq!(after[0].messages, 2, "消息条数要含账本那条");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 删掉的会话与存活会话共享历史时，账本不得把那部分重复吐出来。
    ///
    /// 真实路径：复制会话后删掉**原会话**（或反过来）——副本还在，共享的
    /// 那段历史已由存活文件计过，账本只该补「存活文件里再也没有」的行。
    #[test]
    fn 账本不重复吐出任存活文件已计过的用量() {
        let dir =
            std::env::temp_dir().join(format!("ompdesktop-usage-del2-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("del2");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let shared = r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#;
        let keep = bucket.join("2026-09-17T02-00-00-000Z_keep.jsonl");
        let doomed = bucket.join("2026-09-17T03-00-00-000Z_doomed.jsonl");
        fs::write(&keep, format!(
            "{}\n{}\n",
            r#"{"type":"session","version":3,"id":"keep","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
            shared,
        ))
        .expect("写留存会话");
        // 待删会话带着同一条 a1，外加自己的 a2
        fs::write(&doomed, format!(
            "{}\n{}\n{}\n",
            r#"{"type":"session","version":3,"id":"doomed","timestamp":"2026-09-17T03:00:00.000Z","cwd":"F:\\proj"}"#,
            shared,
            r#"{"type":"message","id":"a2","timestamp":"2026-09-17T03:00:30.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":7,"output":3,"totalTokens":10}}}"#,
        ))
        .expect("写待删会话");

        // 先扫一次：账本入账靠的是「缓存里有这个文件、下次扫描时它不见了」，
        // 从没被扫描过的文件删掉后无从入账（与真实时序一致：删之前它早被统计过）。
        let _ = scan(&test_dirs(), &dir);
        fs::remove_file(&doomed).expect("删掉副本的原会话");
        let (buckets, sessions) = scan(&test_dirs(), &dir);
        // 15（存活文件）+ 10（账本里独有）= 25，共享的 a1 不被吐第二遍
        assert_eq!(buckets.iter().map(|b| b.total).sum::<u64>(), 25);
        assert_eq!(sessions.len(), 1);
        // 账本只补独有部分：那 10 token 已并进全局桶，桶上带归档标记
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 25);
        assert!(buckets[0].archived, "含账本那部分的桶要带归档标记");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 子智能体转录（父会话同名目录里的 jsonl）计入 token 桶与父会话总量，
    /// 但不新增会话条目、也不计入对话条数。
    #[test]
    fn 子智能体转录计入用量但不新增会话() {
        let dir =
            std::env::temp_dir().join(format!("ompdesktop-usage-child-{}", std::process::id()));
        // 与其它用例共用进程级解析缓存：串行跑，否则互相入账
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("child");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let parent = bucket.join("2026-09-17T02-00-00-000Z_src.jsonl");
        fs::write(
            &parent,
            format!(
                "{}\n{}\n",
                r#"{"type":"session","version":3,"id":"src","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
                r#"{"type":"message","id":"p1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#,
            ),
        )
        .expect("写父会话");
        // 同名目录就是子智能体转录的落点（omp 19.x 布局）
        let child_dir = bucket.join("2026-09-17T02-00-00-000Z_src");
        fs::create_dir_all(&child_dir).expect("建子代理目录");
        fs::write(
            child_dir.join("Architecture.jsonl"),
            format!(
                "{}\n{}\n",
                r#"{"type":"session","version":3,"id":"child","timestamp":"2026-09-17T02:00:05.000Z","cwd":"F:\\proj","parentSession":"C:\\sessions\\src.jsonl"}"#,
                r#"{"type":"message","id":"c1","timestamp":"2026-09-17T02:00:09.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":7,"output":3,"totalTokens":10}}}"#,
            ),
        )
        .expect("写子智能体转录");
        // 同一目录里的产物文件（没有 usage 行）不得影响结果
        fs::write(child_dir.join("changes.jsonl"), "{}\n").expect("写变更日志");

        let (buckets, sessions) = scan(&test_dirs(), &dir);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 25, "父 15 + 子代理 10");
        assert_eq!(buckets[0].messages, 1, "对话条数只数父会话");
        assert_eq!(sessions.len(), 1, "子代理不产出独立会话");
        assert_eq!(sessions[0].total, 25, "父会话总量要含子代理");
        assert_eq!(sessions[0].messages, 1);

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 巡检删除子智能体转录前必须先入账：应用启动时巡检先于首次统计扫描，
    /// 直接删掉的那批 token 会永久消失（子代理转录闲置 24h 即删）。
    #[test]
    fn 子智能体转录清理前先入账() {
        let home =
            std::env::temp_dir().join(format!("ompdesktop-usage-prune-{}", std::process::id()));
        let _serial = SERIAL.lock().expect("串行闸门");
        let dir = home.join(".omp/agent/sessions");
        let dirs = AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        let archive_path = isolate_usage_archive("prune");
        let bucket = dir.join("--demo--");
        let child_dir = bucket.join("2026-09-17T02-00-00-000Z_src");
        fs::create_dir_all(&child_dir).expect("建子代理目录");
        let child = child_dir.join("Architecture.jsonl");
        fs::write(
            &child,
            format!(
                "{}\n{}\n",
                r#"{"type":"session","version":3,"id":"child","timestamp":"2026-09-17T02:00:05.000Z","cwd":"F:\\proj"}"#,
                r#"{"type":"message","id":"c1","timestamp":"2026-09-17T02:00:09.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":7,"output":3,"totalTokens":10}}}"#,
            ),
        )
        .expect("写子智能体转录");

        // 巡检顺序：先入账，再删文件；此后才轮到统计扫描
        USAGE_ROOT_OVERRIDE.with(|root| *root.borrow_mut() = Some(dir.clone()));
        archive_subagent_usage(&dirs, &child, true);
        USAGE_ROOT_OVERRIDE.with(|root| *root.borrow_mut() = None);
        fs::remove_file(&child).expect("删除子智能体转录");

        let (buckets, sessions) = scan(&dirs, &dir);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 10);
        assert_eq!(buckets[0].messages, 0, "子代理不算对话条数");
        assert!(buckets[0].archived, "入账的桶要带归档标记");
        assert!(sessions.is_empty(), "已删除的子代理不产出会话");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 解析缓存落盘：清空内存（模拟重启）后从磁盘复用，不重新解析也不重写。
    #[test]
    fn 解析缓存落盘并在重启后复用() {
        let dir =
            std::env::temp_dir().join(format!("ompdesktop-usage-cache-{}", std::process::id()));
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("cache");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let file = bucket.join("2026-09-17T02-00-00-000Z_src.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"type":"session","version":3,"id":"src","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
                "\n",
                r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#,
                "\n",
            ),
        )
        .expect("写会话");

        let (first_buckets, first_sessions) = scan(&test_dirs(), &dir);
        assert_eq!(first_buckets.len(), 1);
        assert_eq!(first_buckets[0].total, 15);
        assert_eq!(first_sessions.len(), 1);

        // 落盘往返：条目、行数与会话头信息都在
        let cached = read_usage_cache(&test_dirs());
        let agg = cached.get(&file).expect("缓存应含该会话文件");
        assert_eq!(agg.rows.len(), 1);
        assert_eq!(agg.session_id, "src");
        assert_eq!(agg.project, "F:\\proj");

        // 模拟重启：只清内存，磁盘缓存保留
        reset_usage_cache();
        let (second_buckets, second_sessions) = scan(&test_dirs(), &dir);
        assert_eq!(second_buckets.len(), 1);
        assert_eq!(second_buckets[0].total, 15);
        assert_eq!(second_sessions.len(), 1);
        assert_eq!(second_sessions[0].id, "src");
        // 全部命中磁盘缓存：没有重新解析，也就没有再次写盘
        assert_eq!(lock(cache()).last_saved_ms, 0, "命中缓存不应触发写盘");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }

    /// 损坏或旧版本的缓存整份丢弃，退回重解析并重写当前版本。
    #[test]
    fn 损坏或旧版本的解析缓存退化为重解析() {
        let dir = std::env::temp_dir().join(format!(
            "ompdesktop-usage-cache-bad-{}",
            std::process::id()
        ));
        let _serial = SERIAL.lock().expect("串行闸门");
        let archive_path = isolate_usage_archive("cache-bad");
        let bucket = dir.join("--demo--");
        let _ = fs::create_dir_all(&bucket);
        let file = bucket.join("2026-09-17T02-00-00-000Z_src.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"type":"session","version":3,"id":"src","timestamp":"2026-09-17T02:00:00.000Z","cwd":"F:\\proj"}"#,
                "\n",
                r#"{"type":"message","id":"a1","timestamp":"2026-09-17T02:00:02.000Z","message":{"role":"assistant","model":"glm-5.1","provider":"zhipu","usage":{"input":10,"output":5,"totalTokens":15}}}"#,
                "\n",
            ),
        )
        .expect("写会话");
        let cache_path = usage_cache_path(&test_dirs()).expect("缓存路径");

        // 损坏 JSON
        fs::write(&cache_path, "{broken").expect("写坏缓存");
        reset_usage_cache();
        let (buckets, _) = scan(&test_dirs(), &dir);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 15);
        assert_eq!(read_usage_cache(&test_dirs()).len(), 1, "损坏缓存应被重写");

        // 旧版本
        fs::write(&cache_path, r#"{"version":0,"entries":{}}"#).expect("写旧版本缓存");
        reset_usage_cache();
        let (buckets, _) = scan(&test_dirs(), &dir);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].total, 15);
        assert_eq!(read_usage_cache(&test_dirs()).len(), 1, "旧版本缓存应被重写");

        restore_usage_archive_root();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive_path);
    }
}

#[cfg(test)]
mod calc_tests {
    use super::*;

    fn bucket(date: &str, model: &str, provider: &str, project: &str, total: u64) -> UsageBucket {
        UsageBucket {
            date: date.to_string(),
            model: model.to_string(),
            provider: provider.to_string(),
            project: project.to_string(),
            total,
            ..UsageBucket::default()
        }
    }

    #[test]
    fn 区间过滤与快捷区间() {
        let buckets = vec![
            bucket("2026-01-01", "a", "p", "/x", 1),
            bucket("2026-01-05", "a", "p", "/x", 2),
            bucket("2026-01-09", "a", "p", "/x", 4),
        ];
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 9).unwrap();
        let (from, to) = quick_range(7, today);
        assert_eq!((from.as_str(), to.as_str()), ("2026-01-03", "2026-01-09"));
        let scoped = filter_by_range(&buckets, &from, &to);
        assert_eq!(scoped.iter().map(|b| b.total).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(filter_by_range(&buckets, "", "2026-01-05").len(), 2);
        assert_eq!(quick_range(0, today).0, "");
        assert_eq!(quick_range(1, today), ("2026-01-09".into(), "2026-01-09".into()));
        assert_eq!(day_keys("2026-01-08", "2026-01-09").len(), 2);
        assert!(day_keys("2026-01-09", "2026-01-08").is_empty());
        assert_eq!(day_keys("bad", "2026-01-08").len(), 0);
    }

    #[test]
    fn 透视降序占比与折叠() {
        let buckets = vec![
            bucket("2026-01-01", "a", "p", "F:\\proj", 5),
            bucket("2026-01-01", "b", "q", "F:\\proj", 3),
            bucket("2026-01-02", "a", "p", "F:\\proj", 2),
            bucket("2026-01-02", "", "", "", 0),
        ];
        let scoped = filter_by_range(&buckets, "", "2026-12-31");
        let models = pivot(&scoped, UsageDimension::Model, "未知模型", None);
        assert_eq!(models.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(), ["a", "b", "未知模型"]);
        assert_eq!((models[0].tokens.total, models[0].percent), (7, 70.0));
        let providers = pivot(&scoped, UsageDimension::Provider, "未知供应商", None);
        assert_eq!(providers[0].label, "p");
        let projects = pivot(&scoped, UsageDimension::Project, "未知项目", None);
        assert_eq!(projects[0].label, "proj");
        assert_eq!(projects[0].hint, "F:\\proj");
        // 3 行（limit + 1）不折叠；4 行才把尾部折成「其他」。
        let folded = fold_pivot_rows(models.clone(), 2, "其他");
        assert_eq!(folded.len(), 3);
        assert_eq!((folded[2].key.as_str(), folded[2].label.as_str()), ("", "未知模型"));
        let mut four = models;
        four.push(UsagePivotRow {
            key: "z".into(),
            label: "z".into(),
            hint: String::new(),
            tokens: UsageTokens { total: 1, ..UsageTokens::default() },
            percent: 0.0,
            archived: false,
        });
        let folded = fold_pivot_rows(four, 2, "其他");
        assert_eq!(folded.len(), 3);
        assert_eq!((folded[2].key.as_str(), folded[2].tokens.total), (USAGE_OTHER_KEY, 1));
        let split = pivot(&scoped, UsageDimension::ModelProvider, "?", None);
        assert_eq!((split[0].label.as_str(), split[0].hint.as_str()), ("a", "p"));
        assert_eq!(split.iter().map(|row| row.tokens.total).collect::<Vec<_>>(), [7, 3, 0]);
    }

    #[test]
    fn 供应商展示名口径() {
        let aliases = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let empty = HashMap::new();
        // alias 优先（用户起的名字）
        assert_eq!(
            provider_display_name("minimax-wu", &aliases(&[("minimax-wu", "minimax-code-wu")])),
            "minimax-code-wu"
        );
        // alias == id 视为未起别名，内置供应商走品牌名
        assert_eq!(
            provider_display_name("openRouter", &aliases(&[("openRouter", "openRouter")])),
            "OpenRouter"
        );
        // 用户自有供应商没起别名：原样显示 id，不按前缀猜成别家
        assert_eq!(
            provider_display_name("zhipu-wu", &aliases(&[("zhipu-wu", "zhipu-wu")])),
            "zhipu-wu"
        );
        assert_eq!(provider_display_name("my-openai-proxy", &empty), "my-openai-proxy");
        // 内置 id 大小写不统一，忽略大小写匹配
        assert_eq!(provider_display_name("zhipu-coding-plan", &empty), "智谱 GLM Coding Plan");
        assert_eq!(provider_display_name("zhipu", &empty), "智谱 GLM");
        // 前缀归属取最长前缀（minimax-code 不被 minimax 抢走）
        assert_eq!(provider_display_name("deepseek-v3", &empty), "DeepSeek");
        assert_eq!(provider_display_name("minimax-code-x", &empty), "MiniMax Code");
        // 认不出来原样返回；空 / unknown 为空串（pivot 回落 unknown 文案）
        assert_eq!(provider_display_name("wu-gateway", &empty), "wu-gateway");
        assert_eq!(provider_display_name("", &empty), "");
        assert_eq!(provider_display_name("unknown", &empty), "");
        assert_eq!(provider_display_name("UNKNOWN", &empty), "");
        // pivot 的供应商维度用别名，空回落 unknown
        let buckets = vec![
            bucket("2026-01-01", "a", "minimax-wu", "F:\\proj", 5),
            bucket("2026-01-01", "b", "", "F:\\proj", 1),
        ];
        let scoped = filter_by_range(&buckets, "", "2026-12-31");
        let alias_map = aliases(&[("minimax-wu", "minimax-code-wu")]);
        let rows = pivot(&scoped, UsageDimension::Provider, "未知供应商", Some(&alias_map));
        assert_eq!(
            rows.iter().map(|row| (row.label.as_str(), row.key.as_str())).collect::<Vec<_>>(),
            [("minimax-code-wu", "minimax-wu"), ("未知供应商", "")]
        );
    }

    #[test]
    fn 每日序列与峰值连续天数() {
        let dates = day_keys("2026-01-01", "2026-01-05");
        let buckets = vec![
            bucket("2026-01-01", "a", "p", "/x", 1),
            bucket("2026-01-02", "b", "p", "/x", 2),
            bucket("2026-01-02", "c", "p", "/x", 3),
            bucket("2026-01-04", "a", "p", "/x", 4),
        ];
        let scoped = filter_by_range(&buckets, "2026-01-01", "2026-01-05");
        assert_eq!(daily_totals(&scoped, &dates), [1, 5, 0, 4, 0]);
        assert_eq!(peak_day_total(&scoped), 5);
        let series = daily_model_series(&scoped, &dates, 2);
        assert_eq!(series.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["a", "c", USAGE_OTHER_KEY]);
        assert_eq!(series[2].1, [0, 2, 0, 0, 0]);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 4).unwrap();
        assert_eq!(streaks_of(&["2026-01-01".into(), "2026-01-02".into(), "2026-01-04".into()], today), (1, 2));
        assert_eq!(streaks_of(&["2026-01-03".into()], today), (1, 1));
        assert_eq!(streaks_of(&["2026-01-02".into()], today), (0, 1));
    }

    #[test]
    fn 命中率年份列数与文案() {
        let mut tokens = UsageTokens::default();
        tokens.cache_read = 3;
        tokens.input = 1;
        assert_eq!(tokens.cache_hit_rate(), Some(0.75));
        assert_eq!(UsageTokens::default().cache_hit_rate(), None);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        assert_eq!(usage_years("2024-05-01", today), [2024, 2025, 2026]);
        assert_eq!(usage_years("", today), [2026]);
        assert_eq!(usage_years("2030-01-01", today), [2026]);
        assert_eq!(week_columns("2026-01-01", "2026-12-31"), 53);
        assert_eq!(week_columns("2027-01-01", "2027-12-31"), 53);
        assert_eq!(week_columns("2026-01-01", "2026-01-04"), 1);
        assert_eq!(week_columns("2026-01-05", "2026-01-01"), 0);
        assert_eq!(cost_text(0.0), "—");
        assert_eq!(cost_text(0.5), "$0.5000");
        assert_eq!(cost_text(12.345), "$12.35");
        assert_eq!(project_label("C:\\work\\app\\"), "app");
        assert_eq!(model_short_name("zhipu/glm-5.1"), "glm-5.1");
    }
}

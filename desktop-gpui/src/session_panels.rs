//! 会话上下文/能力两类 Popover 的内容函数与数据：纯展示组件，状态与动作由 Workbench 提供。

use gpui::{prelude::FluentBuilder as _, Hsla};
use my_gpui_kit::{
    div, AnyElement, App, Entity, InteractiveElement as _, IntoElement, MyButton,
    ParentElement as _, Styled as _, WeakEntity, Window,
};
use omp_core::session_transcript::Transcript;
use omp_core::turn_stats::{
    average_tokens_per_second, compute_turn_summaries, format_token_count, format_tokens_per_second,
    last_request_speed,
};
use omp_core::usage::UsageTokens;
use serde_json::Value;

use crate::session_stats::{format_percent, model_breakdown_rows, UsageSummary};

use crate::workbench::Workbench;

/// 上下文容量条的一段：`ratio` 是占上下文窗口的比例（条宽），`share` 是占已用 token 的百分比。
#[derive(Clone, Debug, PartialEq)]
pub struct ContextSegment {
    pub label: String,
    pub tokens: u64,
    pub ratio: f32,
    pub share: f64,
    pub color: SegmentColor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SegmentColor {
    Accent,
    Warning,
    Info,
    Success,
    Prompt,
    Neutral,
}

impl SegmentColor {
    fn paint(self, p: my_gpui_kit::Palette) -> Hsla {
        match self {
            SegmentColor::Accent => p.accent,
            SegmentColor::Warning => p.warning,
            SegmentColor::Info => p.info,
            SegmentColor::Success => p.success,
            // Tauri 的 --ctx-prompt（oklch(0.7 0.15 300)）：系统提示词专用紫。
            SegmentColor::Prompt => gpui::hsla(0.833, 0.25, 0.65, 1.0),
            SegmentColor::Neutral => p.text_tertiary,
        }
    }
}

/// 上下文六段中五段的来源：`get_state` 快照的 systemPrompt（系统提示词 / 技能块 / 其他段）与
/// dumpTools（系统工具 / MCP 工具）；消息段取「已用 − 五段之和」的差额，与 Tauri applyContextSources 同口径。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextSources {
    pub system_prompt: u64,
    pub system_tools: u64,
    pub mcp_tools: u64,
    pub skills: u64,
    pub other: u64,
    /// get_state 是否上报了 autoCompactionEnabled；false 时面板提示「改动可能不生效」。
    pub compaction_reported: bool,
    pub auto_compaction: Option<bool>,
}

impl ContextSources {
    /// 解析 get_state 载荷；既无 systemPrompt 也无 dumpTools 时返回 None。
    pub fn parse(payload: &Value) -> Option<Self> {
        let parts = string_list(payload.get("systemPrompt"));
        let tools = payload.get("dumpTools").and_then(Value::as_array);
        if parts.is_empty() && tools.is_none() {
            return None;
        }
        let mut sources = Self {
            compaction_reported: payload.get("autoCompactionEnabled").and_then(Value::as_bool).is_some(),
            auto_compaction: payload.get("autoCompactionEnabled").and_then(Value::as_bool),
            ..Self::default()
        };
        if let Some((head, rest)) = parts.split_first() {
            let block = skills_block(head);
            sources.skills = block.map_or(0, |block| estimate_tokens(block));
            sources.system_prompt = estimate_tokens(&block.map_or_else(
                || head.clone(),
                |block| head.replace(block, ""),
            ));
            sources.other = estimate_tokens(&rest.join("\n"));
        }
        for tool in tools.into_iter().flatten() {
            let text = |key: &str| tool.get(key).and_then(Value::as_str).unwrap_or("");
            let tokens = estimate_tokens(text("name"))
                + estimate_tokens(text("description"))
                + estimate_tokens(&stringify_args(tool.get("parameters")));
            if text("name").starts_with("mcp__") {
                sources.mcp_tools += tokens;
            } else {
                sources.system_tools += tokens;
            }
        }
        Some(sources)
    }

    /// 六段固定顺序（含 0 项），合计恰等于 `used`；`used` 为 0 时返回空。
    pub fn segments(&self, used: u64, window: u64) -> Vec<ContextSegment> {
        if used == 0 {
            return Vec::new();
        }
        let fixed =
            self.system_tools + self.mcp_tools + self.skills + self.system_prompt + self.other;
        let row = |tokens: u64, label: &str, color: SegmentColor| ContextSegment {
            label: label.to_string(),
            tokens,
            ratio: if window > 0 {
                (tokens as f32 / window as f32).min(1.0)
            } else {
                0.0
            },
            share: tokens as f64 / used as f64 * 100.0,
            color,
        };
        [
            row(used.saturating_sub(fixed), "消息", SegmentColor::Accent),
            row(self.system_tools, "系统工具", SegmentColor::Warning),
            row(self.mcp_tools, "MCP 工具", SegmentColor::Info),
            row(self.skills, "技能", SegmentColor::Success),
            row(self.system_prompt, "系统提示词", SegmentColor::Prompt),
            row(self.other, "其他", SegmentColor::Neutral),
        ]
        .to_vec()
    }
}

/// `get_session_stats` 快照；上下文三项可缺失。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SessionStatsSnapshot {
    pub input: u64,
    pub output: u64,
    pub reasoning: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total: u64,
    pub tool_calls: u64,
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub context_percent: Option<f64>,
}

impl SessionStatsSnapshot {
    /// 缓存命中率（0~1）：cacheRead / (cacheRead + input)，与 Tauri cacheHitRateOf 同口径。
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let denom = self.cache_read + self.input;
        (denom > 0).then(|| self.cache_read as f64 / denom as f64)
    }
}

/// 解析 get_session_stats 载荷（tokens / toolCalls / contextUsage）；不是对象时返回 None。
pub fn parse_session_stats(payload: &Value) -> Option<SessionStatsSnapshot> {
    if !payload.is_object() {
        return None;
    }
    let tokens = payload.get("tokens").filter(|value| value.is_object());
    let count = |value: Option<&Value>| value.and_then(Value::as_f64).map(|v| v.max(0.0) as u64);
    let usage = payload.get("contextUsage").filter(|value| value.is_object());
    let usage_value = |key: &str| usage.and_then(|usage| usage.get(key)).and_then(Value::as_f64);
    let token_count = |key: &str| count(tokens.and_then(|tokens| tokens.get(key))).unwrap_or(0);
    Some(SessionStatsSnapshot {
        input: token_count("input"),
        output: token_count("output"),
        reasoning: token_count("reasoning"),
        cache_read: token_count("cacheRead"),
        cache_write: token_count("cacheWrite"),
        total: token_count("total"),
        tool_calls: count(payload.get("toolCalls")).unwrap_or(0),
        context_tokens: usage_value("tokens").map(|value| value.max(0.0) as u64),
        context_window: usage_value("contextWindow").map(|value| value.max(0.0) as u64),
        context_percent: usage_value("percent"),
    })
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// omp 模板固定用 `<skills>…</skills>` 包裹技能区块；取第一处匹配。
fn skills_block(head: &str) -> Option<&str> {
    let start = head.find("<skills>")?;
    let end = head[start..].find("</skills>")? + "</skills>".len();
    Some(&head[start..start + end])
}

fn stringify_args(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(value) => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

fn is_cjk(code: u32) -> bool {
    matches!(code, 0x2e80..=0x2eff
        | 0x3000..=0x303f
        | 0x3040..=0x30ff
        | 0x3400..=0x4dbf
        | 0x4e00..=0x9fff
        | 0xf900..=0xfaff
        | 0xff00..=0xffef
        | 0x20000..=0x3ffff)
}

/// token 数粗估：CJK 约 1 token/字，其余按 4 字符/token；只用于上下文明细占比，不能计费。
pub fn estimate_tokens(text: &str) -> u64 {
    let (mut cjk, mut rest) = (0u64, 0u64);
    for ch in text.chars() {
        if is_cjk(ch as u32) {
            cjk += 1;
        } else {
            rest += 1;
        }
    }
    cjk + rest.div_ceil(4)
}

/// 上下文面板数据：全部来自引擎真实上报（`Transcript::context_*` / `messages[*].usage`），
/// 不再用字符数估算。缺失的项保持 `None`，由面板显示真实降级。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextSummary {
    pub segments: Vec<ContextSegment>,
    /// 引擎上报的当前上下文占用（`context_tokens`，或由 `context_percent * context_window` 反推）。
    pub tokens: Option<u64>,
    pub window: Option<u64>,
    pub percent: Option<f64>,
    /// 本会话助手消息上报的 usage 之和（真实用量账本口径）。
    pub session_tokens: u64,
    /// 本会话助手输出 token 之和（平均速度口径）。
    pub session_output_tokens: u64,
    pub session_turns: usize,
    /// 最后一次请求的平均输出速度（tok/s）。
    pub speed: Option<f64>,
    /// 本会话平均速度：累计输出 token / 已完成轮次耗时。
    pub average_speed: Option<f64>,
    pub history_retained: Option<u32>,
    pub history_total: Option<u32>,
}

impl ContextSummary {
    pub fn history_truncated(&self) -> Option<(u32, u32)> {
        match (self.history_retained, self.history_total) {
            (Some(retained), Some(total)) if retained < total => Some((retained, total)),
            _ => None,
        }
    }
}

/// 引擎上下文分类用量（`get_context_breakdown` 回包）：按 `/context` 分类的真实 token。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextBreakdown {
    pub context_window: u64,
    pub used_tokens: u64,
    pub free_tokens: u64,
    pub threshold_tokens: Option<u64>,
    pub categories: Vec<ContextCategory>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContextCategory {
    pub id: String,
    pub label: String,
    pub tokens: u64,
}

impl ContextBreakdown {
    /// 解析 `get_context_breakdown` 回包；缺 `categories` 视为无效（老版本或错误回包）。
    pub fn parse(payload: &Value) -> Option<Self> {
        let categories = payload.get("categories")?.as_array()?;
        Some(Self {
            context_window: payload
                .get("contextWindow")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            used_tokens: payload
                .get("usedTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            free_tokens: payload
                .get("freeTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            threshold_tokens: payload.get("thresholdTokens").and_then(Value::as_u64),
            categories: categories
                .iter()
                .filter_map(|category| {
                    let label = category.get("label").and_then(Value::as_str)?;
                    Some(ContextCategory {
                        id: category
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        label: label.to_string(),
                        tokens: category
                            .get("tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    })
                })
                .collect(),
        })
    }
}

/// 当前上下文占用 token：只用引擎上报值；`context_percent` 与 `context_window` 都齐时按其反推。
pub fn context_tokens(transcript: &Transcript) -> Option<u64> {
    transcript.context_tokens.or_else(|| {
        let percent = transcript.context_percent?;
        let window = transcript.context_window.filter(|window| *window > 0)?;
        (percent.is_finite() && percent > 0.0)
            .then(|| ((percent / 100.0) * window as f64).round() as u64)
    })
}

pub fn context_percent(transcript: &Transcript) -> Option<f64> {
    transcript.context_percent.or_else(|| {
        let tokens = transcript.context_tokens?;
        let window = transcript.context_window.filter(|window| *window > 0)?;
        Some(tokens as f64 / window as f64 * 100.0)
    })
}

/// 按真实数据生成上下文条：只有引擎上报了上下文占用才产出条目，否则返回空（面板显示「暂无用量数据」）。
pub fn context_segments(transcript: &Transcript) -> Vec<ContextSegment> {
    let Some(tokens) = context_tokens(transcript) else {
        return Vec::new();
    };
    let ratio = match transcript.context_window {
        Some(window) if window > 0 => (tokens as f32 / window as f32).clamp(0.0, 1.0),
        _ => 0.0,
    };
    vec![ContextSegment {
        label: "当前上下文".to_string(),
        tokens,
        ratio,
        share: 100.0,
        color: SegmentColor::Accent,
    }]
}

/// 汇总上下文面板所需全部真实数据；没有上报时保持 `None` 而非填假值。
pub fn context_summary(transcript: &Transcript, now_ms: i64) -> ContextSummary {
    let segments = context_segments(transcript);
    let tokens = context_tokens(transcript);
    let percent = context_percent(transcript);
    let turns = compute_turn_summaries(&transcript.messages, 0, false);
    let mut session_tokens = 0u64;
    let mut session_output_tokens = 0u64;
    let mut session_generation_ms = 0u64;
    let mut session_generation_tokens = 0u64;
    let mut session_ms = 0u64;
    for turn in &turns {
        if let Some(used) = turn.tokens.filter(|used| *used > 0) {
            session_tokens += used as u64;
        }
        if let Some(used) = turn.output_tokens.filter(|used| *used > 0) {
            session_output_tokens += used as u64;
            if turn.output_duration_ms > 0 {
                session_generation_tokens += used as u64;
            }
        }
        if turn.output_duration_ms > 0 {
            session_generation_ms += turn.output_duration_ms as u64;
        }
        if turn.duration_ms > 0 {
            session_ms += turn.duration_ms as u64;
        }
    }
    // 生成口径的分子分母必须成对：只有既报 token 又报生成耗时的轮才计入速度。
    let (speed_tokens, speed_ms) = if session_generation_ms > 0 && session_generation_tokens > 0 {
        (session_generation_tokens, session_generation_ms)
    } else {
        (session_output_tokens, session_ms)
    };
    let average_speed = (speed_tokens > 0 && speed_ms > 0).then(|| {
        average_tokens_per_second(speed_tokens as i64, speed_ms as i64)
    });
    let speed = last_request_speed(
        &transcript.messages,
        transcript.live_output_tokens,
        now_ms,
    );
    ContextSummary {
        segments,
        tokens,
        window: transcript.context_window.filter(|window| *window > 0),
        percent,
        session_tokens,
        session_output_tokens,
        session_turns: turns.len(),
        speed,
        average_speed,
        history_retained: transcript.history_retained,
        history_total: transcript.history_total,
    }
}

/// MCP 配置级启停开关：写回对应层级的 mcp.json，下一次建立会话生效。
#[derive(Clone, Debug, PartialEq)]
pub struct McpToggle {
    pub name: String,
    pub scope: String,
    pub cwd: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityRow {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub used: bool,
    pub disabled_reason: Option<String>,
    pub command: Option<String>,
    pub toggle: Option<McpToggle>,
}

/// 能力面板分区数据；`notices` 记录清单加载失败等真实降级原因。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CapabilityPanelData {
    pub flags: Vec<CapabilityRow>,
    pub skills: Vec<CapabilityRow>,
    pub mcp: Vec<CapabilityRow>,
    pub extensions: Vec<CapabilityRow>,
    pub notices: Vec<String>,
}

/// 技能是否在本会话被显式调用：`/skill:<name>`（边界匹配）或读取 `<name>/SKILL.md`。
pub fn skill_used_in(transcript: &Transcript, name: &str) -> bool {
    let command = format!("/skill:{name}");
    for message in &transcript.messages {
        let args_text = message
            .tool_args
            .as_ref()
            .map(|value| value.to_string())
            .unwrap_or_default();
        let text = format!("{}\n{args_text}", message.text);
        let mut from = 0;
        while let Some(offset) = text[from..].find(&command) {
            let end = from + offset + command.len();
            let boundary = text[end..]
                .chars()
                .next()
                .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-'));
            if boundary {
                return true;
            }
            from = end;
        }
        if message.tool_name.as_deref() == Some("read") && sk_md_matches(&args_text, name) {
            return true;
        }
    }
    false
}

fn sk_md_matches(args: &str, name: &str) -> bool {
    let normalized = args.replace('\\', "/").to_ascii_lowercase();
    // JSON 参数里路径是转义后的双反斜杠，替换后会出现连续斜杠，先折叠再做边界匹配。
    let collapsed = format!(
        "/{}",
        normalized
            .split('/')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/")
    );
    collapsed.contains(&format!("/{}/skill.md", name.to_ascii_lowercase()))
}

/// 本会话对某个 MCP 服务的调用次数：顶层 `mcp__<server>__*` 工具名或 `xd://mcp__<server>` 设备引用。
pub fn mcp_call_count(transcript: &Transcript, name: &str) -> usize {
    let prefix = format!("mcp__{name}");
    let device = format!("xd://mcp__{name}");
    let mut count = 0;
    for message in &transcript.messages {
        if let Some(tool) = message.tool_name.as_deref() {
            if tool == prefix
                || tool
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| rest.starts_with("__"))
            {
                count += 1;
                continue;
            }
        }
        if message.text.contains(&device)
            || message
                .tool_args
                .as_ref()
                .is_some_and(|args| args.to_string().contains(&device))
        {
            count += 1;
        }
    }
    count
}

/// 汇总能力面板：引擎开关 + 技能清单 + MCP 配置/会话用量 + 扩展挂件。
pub fn capability_panel_data(
    dirs: &omp_core::AppDirs,
    cwd: Option<&str>,
    transcript: Option<&Transcript>,
    widgets: &[(String, Vec<String>)],
) -> CapabilityPanelData {
    let mut data = CapabilityPanelData::default();
    for (flag, label) in [
        ("--add-dir", "附加工作区目录"),
        ("--rpc-ui", "扩展 UI 协议"),
        ("--lean", "精简模式"),
        ("--fork", "会话分叉"),
    ] {
        let supported = omp_core::engine_caps::supports_flag(flag);
        data.flags.push(CapabilityRow {
            id: format!("flag:{flag}"),
            name: label.to_string(),
            detail: flag.to_string(),
            used: supported,
            disabled_reason: (!supported).then(|| "当前 omp 版本不支持该开关".to_string()),
            command: Some(format!("omp {flag}")),
            toggle: None,
        });
    }
    let empty = Transcript::default();
    let transcript = transcript.unwrap_or(&empty);

    match omp_core::skill_market::list_skills(dirs, cwd) {
        Ok(skills) => {
            for skill in skills {
                let used = skill_used_in(transcript, &skill.name);
                data.skills.push(CapabilityRow {
                    id: format!("skill:{}", skill.name),
                    name: skill.name.clone(),
                    detail: if skill.description.is_empty() {
                        format!("技能 · {}", skill.source)
                    } else {
                        skill.description.clone()
                    },
                    used,
                    disabled_reason: None,
                    command: Some(format!("/skill:{}", skill.name)),
                    toggle: None,
                });
            }
        }
        Err(error) => data.notices.push(format!("技能清单加载失败：{error}")),
    }

    match omp_core::mcp_config::list_servers(dirs, cwd) {
        Ok(servers) => {
            for server in servers {
                let calls = mcp_call_count(transcript, &server.name);
                let scope_label = if server.source == "project" {
                    "项目级"
                } else {
                    "用户级"
                };
                let detail = format!(
                    "{} · {scope_label} · 本会话调用 {calls} 次",
                    server.endpoint_label()
                );
                data.mcp.push(CapabilityRow {
                    id: format!("mcp:{}", server.name),
                    name: server.name.clone(),
                    detail,
                    used: calls > 0,
                    disabled_reason: (!server.enabled).then(|| "配置中已禁用（下次会话生效）".to_string()),
                    command: None,
                    toggle: Some(McpToggle {
                        name: server.name.clone(),
                        scope: server.source.clone(),
                        cwd: cwd.map(str::to_string),
                        enabled: server.enabled,
                    }),
                });
            }
        }
        Err(error) => data.notices.push(format!("MCP 配置加载失败：{error}")),
    }

    for (key, lines) in widgets {
        data.extensions.push(CapabilityRow {
            id: format!("ext:{key}"),
            name: key.clone(),
            detail: if lines.is_empty() {
                "扩展挂件".to_string()
            } else {
                lines.join(" · ")
            },
            // 挂件是当前会话进程上报的活跃挂件，默认「只看已用」时也要展示。
            used: true,
            disabled_reason: None,
            command: None,
            toggle: None,
        });
    }
    data
}

/// 扩展 `setWidget` 挂件的行文本；兼容 widgetLines / lines / widgetContent。
pub fn widget_lines(widget: &serde_json::Value) -> Vec<String> {
    let array = widget
        .get("widgetLines")
        .or_else(|| widget.get("lines"))
        .and_then(|v| v.as_array());
    if let Some(array) = array {
        return array
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect();
    }
    match widget.get("widgetContent").and_then(|v| v.as_str()) {
        Some(content) => content.lines().map(str::to_string).collect(),
        None => Vec::new(),
    }
}

pub fn widget_key(widget: &serde_json::Value) -> String {
    widget
        .get("widgetKey")
        .or_else(|| widget.get("key"))
        .and_then(|v| v.as_str())
        .unwrap_or("扩展挂件")
        .to_string()
}

/// 容量行「used/window (x.x%)」，窗口未知（≤0）时只给「—」（Tauri 容量行，`toFixed(1)`）。
fn capacity_line(used: u64, window: Option<u64>, percent: Option<f64>) -> String {
    window
        .filter(|window| *window > 0)
        .map_or("—".into(), |window| {
            format!(
                "{}/{} ({})",
                format_token_count(used as i64),
                format_token_count(window as i64),
                format_percent(percent)
            )
        })
}

/// 输出速度「平均 X tok/s ｜ 实时 Y tok/s」（Tauri tokensPerSecondAvgShort / NowShort）。
fn speed_line(summary: &ContextSummary) -> String {
    [
        summary.average_speed.filter(|speed| *speed > 0.0).map(|speed| ("平均", speed)),
        summary.speed.filter(|speed| *speed > 0.0).map(|speed| ("实时", speed)),
    ]
    .into_iter()
    .flatten()
    .map(|(label, speed)| format!("{label} {} tok/s", format_tokens_per_second(speed)))
    .collect::<Vec<_>>()
    .join(" ｜ ")
}

/// 四分类格：输入 / 输出 / 缓存读 / 缓存写（Tauri UsageBreakdownGrid）。
fn breakdown_cells(tokens: &UsageTokens) -> [(&'static str, u64); 4] {
    [
        ("输入", tokens.input),
        ("输出", tokens.output),
        ("缓存读", tokens.cache_read),
        ("缓存写", tokens.cache_write),
    ]
}

/// 模型分布（Tauri ModelBreakdownList）：与项目会话统计弹窗同一口径，见 `model_breakdown_rows`。
fn model_breakdown(by_model: &[(String, UsageTokens)]) -> Vec<(&str, u64, u64)> {
    let tokens: Vec<(&str, u64)> = by_model
        .iter()
        .map(|(model, tokens)| (model.as_str(), tokens.total))
        .collect();
    model_breakdown_rows(&tokens)
}

/// 清空上下文需要 omp ≥ 19.4.1（Tauri OMP_CLEAR_CONTEXT_MIN_VERSION）；
/// 版本号解析不出来按不支持处理，宁可隐藏按钮也不发一个必然失败的 RPC。
pub fn clear_context_version_ok(omp_version: &str) -> bool {
    omp_core::omp_env::version_tuple(omp_version).is_some_and(|v| v >= (19, 4, 1))
}

/// 人格稀释提醒（Tauri personaDilutionHint）：占用 ≥ 60% 才提示。
fn persona_dilution_hint(persona: &str, percent: Option<f64>) -> Option<String> {
    let percent = percent.filter(|percent| *percent >= 60.0)?;
    (!persona.is_empty()).then(|| {
        format!(
            "「{persona}」人格已随上下文压缩被稀释（占用 {}%）：消息历史越厚，模型对它的遵循越弱。可用交接摘要开新会话，让新会话以满权重重新带上它。",
            percent.round() as u64
        )
    })
}

/// 上下文 Popover 内容（Tauri ContextPanel）：容量行 + 六段条 → 输出速度 → 用量汇总 →
/// 四分类 / 模型分布 → 工具调用 → 治理（引擎自动压缩 / 清空 / 压缩 / 交接）。
pub fn context_popover_content(
    weak: WeakEntity<Workbench>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let Some(workbench) = weak.upgrade() else {
        return div().into_any_element();
    };
    let wb = workbench.read(cx);
    let empty = Transcript::default();
    let transcript = wb
        .active_id
        .as_ref()
        .and_then(|id| wb.transcripts.get(id))
        .unwrap_or(&empty);
    let stats = wb.session_stats;
    let used = context_tokens(transcript)
        .or(stats.and_then(|stats| stats.context_tokens))
        .unwrap_or(0);
    let window = transcript
        .context_window
        .or(stats.and_then(|stats| stats.context_window))
        .filter(|window| *window > 0);
    // 引擎给了正的百分比就以它为准，否则按 used/window 算；都封顶 100。
    let percent = context_percent(transcript)
        .or(stats.and_then(|stats| stats.context_percent))
        .filter(|percent| *percent > 0.0)
        .map_or_else(
            || window.map(|window| used as f64 / window as f64 * 100.0),
            |percent| Some(percent),
        )
        .map(|percent| percent.min(100.0));
    let sources = wb.context_sources.as_ref();
    // 分类明细的空态：一点占用都没拿到就只提示「模型上下文窗口未知」（Tauri usedTokens > 0）。
    let has_breakdown = used > 0;
    let segments = sources.map_or_else(
        || context_segments(transcript),
        |sources| sources.segments(used, window.unwrap_or(0)),
    );
    let summary = context_summary(transcript, crate::workbench::now_unix_ms());
    let ledger = wb.session_ledger.as_ref();
    let ledger_tokens = ledger.filter(|ledger| ledger.tokens.total > 0);
    // 本会话账本优先（压缩后 get_session_stats 会缩水）；没有账本才退回引擎快照。
    let hit_rate = match ledger {
        Some(ledger) => ledger.tokens.cache_hit_rate(),
        None => stats.as_ref().and_then(SessionStatsSnapshot::cache_hit_rate),
    }
    .map(|rate| rate * 100.0);
    let count = |tokens: u64| format_token_count(tokens as i64);
    let speed = speed_line(&summary);

    let mut panel = div().flex().flex_col().gap_2().p_3().w_full().child(popover_row(
        "上下文容量",
        capacity_line(used, window, percent),
        p,
    ));
    panel = panel.child(
        div()
            .flex()
            .w_full()
            .h_2()
            .rounded_full()
            .overflow_hidden()
            .bg(p.bg_elevated)
            .children(segments.iter().map(|segment| {
                div()
                    .flex_shrink_0()
                    .w(gpui::relative(segment.ratio))
                    .bg(segment.color.paint(p))
            })),
    );
    if has_breakdown {
        panel = panel.children(segments.iter().map(|segment| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size_2().rounded_full().bg(segment.color.paint(p)))
                        .child(div().text_color(p.text_secondary).child(segment.label.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_color(p.text_secondary).child(count(segment.tokens)))
                        .child(div().text_color(p.text_tertiary).child(format!("{:.1}%", segment.share))),
                )
        }))
        // 分类明细本来就是估算值，拿到就提示口径（Tauri contextEstimateHint）。
        .child(
            div()
                .text_color(p.text_tertiary)
                .child("分类按系统提示词与工具定义估算，消息取实际占用差额"),
        );
    } else {
        panel = panel
            .child(div().text_color(p.text_tertiary).child("模型上下文窗口未知"));
    }
    if let Some(breakdown) = wb
        .context_breakdown
        .as_ref()
        .filter(|breakdown| !breakdown.categories.is_empty())
    {
        let total = breakdown.used_tokens.max(1);
        panel = panel
            .child(popover_divider(p))
            .child(popover_head("引擎上下文分类", "get_context_breakdown", p));
        for category in &breakdown.categories {
            let share = category.tokens as f64 / total as f64 * 100.0;
            panel = panel.child(popover_row(
                &category.label,
                format!("{} · {:.1}%", count(category.tokens), share),
                p,
            ));
        }
    }
    if !speed.is_empty() {
        panel = panel
            .child(popover_divider(p))
            .child(popover_row("输出速度", speed, p));
    }
    // 用量汇总与项目会话统计弹窗共用同一套行（Tauri UsageSummaryRows）。
    panel = panel.child(popover_divider(p)).children(
        UsageSummary {
            total: ledger.map_or(0, |ledger| ledger.tokens.total),
            cache_hit_rate: hit_rate,
            turns: ledger.map_or(0, |ledger| ledger.tokens.messages),
            sessions: usize::from(ledger.is_some()),
            cost: None,
            duration_ms: ledger.map(|ledger| ledger.elapsed_ms),
        }
        .view("本会话", p),
    );
    if let Some(ledger) = ledger_tokens {
        panel = panel
            .child(popover_divider(p))
            .child(popover_grid(
                breakdown_cells(&ledger.tokens)
                    .iter()
                    .map(|(label, tokens)| cell(label, count(*tokens), p))
                    .collect(),
            ));
        let models = model_breakdown(&ledger.by_model);
        if !models.is_empty() {
            panel = panel
                .child(popover_divider(p))
                .child(popover_head("按模型分布", "本会话", p))
                .children(models.iter().map(|(model, total, percent)| {
                    popover_row(model, format!("{} · {}%", count(*total), percent), p)
                }));
        }
    }
    if let Some(stats) = stats {
        panel = panel.child(popover_row("工具调用", stats.tool_calls.to_string(), p));
    }
    // 上下文治理只对本机会话可写，远端以服务器配置为准（Tauri readOnly）。
    if wb.active_id.is_some() && !wb.is_remote_active() {
        let weak_toggle = weak.clone();
        panel = panel
            .child(popover_divider(p))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child("引擎自动压缩")
                            .child(
                                my_gpui_kit::MyTooltip::new(
                                    "context-auto-compaction-tip",
                                    "上下文接近上限时由 omp 引擎自行压缩（等价 omp 的 compaction.enabled）。默认开启；关掉只影响本会话，桌面端的「空闲时自动压缩」不受影响。",
                                )
                                .child(div().text_color(p.text_tertiary).child("(?)")),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyToggle::new("context-auto-compaction")
                            .checked(wb.auto_compaction)
                            .size(my_gpui_kit::ControlSize::Small)
                            .on_change(move |checked, _, cx| {
                                if let Some(wb) = weak_toggle.upgrade() {
                                    wb.update(cx, |wb, cx| wb.set_auto_compaction(checked, cx));
                                }
                            }),
                    ),
            );
        let persona = wb.persona_label();
        if let Some(hint) = persona_dilution_hint(&persona, percent) {
            // 提示里直接给一条出路：交接摘要开新会话，让新会话以满权重重新带上人格。
            let weak_hint = weak.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_color(p.warning_text).child(hint))
                    .child(
                        MyButton::new("context-handoff-hint")
                            .label("交接摘要")
                            .small()
                            .outline()
                            .tooltip("把本会话总结为交接文档并就地压缩")
                            .on_click(move |_, cx| {
                                if let Some(wb) = weak_hint.upgrade() {
                                    wb.update(cx, |wb, cx| wb.run_slash_command("/handoff", cx));
                                }
                            }),
                    ),
            );
        }
        let (weak_clear, weak_compact, weak_handoff) = (weak.clone(), weak.clone(), weak.clone());
        let mut actions = div().flex().flex_wrap().gap_2();
        if wb.clear_context_supported() {
            actions = actions.child(
                MyButton::new("context-clear")
                    .label("清空上下文")
                    .tooltip("保留会话身份与转录，让后续请求从空上下文开始（需要 omp 19.4.1+）")
                    .on_click(move |_, cx| {
                        if let Some(wb) = weak_clear.upgrade() {
                            wb.update(cx, |wb, cx| wb.request_clear_context(cx));
                        }
                    }),
            );
        }
        panel = panel.child(
            actions
                .child(
                    MyButton::new("context-compact")
                        .label("压缩上下文")
                        .tooltip("压缩历史消息，释放上下文窗口")
                        .on_click(move |_, cx| {
                            if let Some(wb) = weak_compact.upgrade() {
                                wb.update(cx, |wb, cx| wb.run_slash_command("/compact", cx));
                            }
                        }),
                )
                .child(
                    MyButton::new("context-handoff")
                        .label("交接摘要")
                        .tooltip("把本会话总结为交接文档并就地压缩")
                        .on_click(move |_, cx| {
                            if let Some(wb) = weak_handoff.upgrade() {
                                wb.update(cx, |wb, cx| wb.run_slash_command("/handoff", cx));
                            }
                        }),
                ),
        );
    }
    panel.into_any_element()
}

fn popover_row(label: &str, value: String, p: my_gpui_kit::Palette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().text_color(p.text_secondary).child(label.to_string()))
        .child(div().child(value))
        .into_any_element()
}

fn popover_head(title: &str, scope: &str, p: my_gpui_kit::Palette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(div().text_color(p.text_secondary).child(title.to_string()))
        .child(div().text_color(p.text_tertiary).child(scope.to_string()))
        .into_any_element()
}

fn popover_grid(cells: Vec<AnyElement>) -> AnyElement {
    div()
        .grid()
        .grid_cols(3)
        .gap_3()
        .w_full()
        .children(cells)
        .into_any_element()
}

fn popover_divider(p: my_gpui_kit::Palette) -> AnyElement {
    div().h_px().w_full().bg(p.border_subtle).into_any_element()
}

fn cell(label: &'static str, value: String, p: my_gpui_kit::Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(p.text_tertiary).child(label))
        .child(div().child(value))
        .into_any_element()
}

/// 能力 Popover 内容（Tauri CapabilityPanel）：范围切换 → 引擎开关 → 技能 → MCP → 扩展挂件。
pub fn capability_popover_content(
    weak: WeakEntity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let Some(workbench) = weak.upgrade() else {
        return div().into_any_element();
    };
    let (data, only_used, statuses, widgets) = {
        let wb = workbench.read(cx);
        let transcript = wb.active_id.as_ref().and_then(|id| wb.transcripts.get(id));
        let cards: Vec<(String, Vec<String>)> = wb
            .active_id
            .as_deref()
            .and_then(|id| wb.extension_widgets.get(id))
            .into_iter()
            .flatten()
            .map(|widget| (widget_key(widget), widget_lines(widget)))
            .collect();
        let statuses: Vec<Value> = wb
            .active_id
            .as_deref()
            .and_then(|id| wb.extension_statuses.get(id))
            .cloned()
            .unwrap_or_default();
        let widgets: Vec<Value> = wb
            .active_id
            .as_deref()
            .and_then(|id| wb.extension_widgets.get(id))
            .cloned()
            .unwrap_or_default();
        (
            capability_panel_data(&wb.dirs, wb.active_cwd.as_deref(), transcript, &cards),
            !wb.capability_all,
            statuses,
            widgets,
        )
    };
    let weak_scope = weak.clone();
    let extension_cards =
        crate::extension_widgets::render_extension_cards(&statuses, &widgets, window, cx);
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_color(p.text_tertiary).child(if only_used {
                    "只看本会话用到的"
                } else {
                    "显示全部能力"
                }))
                .child(
                    MyButton::new("capability-scope")
                        .label(if only_used { "显示全部" } else { "只看已用" })
                        .on_click(move |_, cx| {
                            if let Some(wb) = weak_scope.upgrade() {
                                wb.update(cx, |wb, cx| {
                                    wb.capability_all = !wb.capability_all;
                                    cx.notify();
                                });
                            }
                        }),
                ),
        );
    panel = panel
        .child(section("引擎开关", "当前 omp 版本没有任何可用开关", &data.flags, &weak, only_used, p))
        .child(section("技能", "没有扫描到技能", &data.skills, &weak, only_used, p))
        .child(section("MCP 服务器", "本会话没有加载到 MCP 工具", &data.mcp, &weak, only_used, p))
        .child(section("扩展挂件", "没有扩展上报状态", &data.extensions, &weak, only_used, p))
        .child(extension_cards);
    for notice in &data.notices {
        panel = panel.child(div().text_color(p.warning_text).child(notice.clone()));
    }
    panel.into_any_element()
}

fn capability_row_view(
    weak: &WeakEntity<Workbench>,
    row: &CapabilityRow,
    only_used: bool,
    p: my_gpui_kit::Palette,
) -> AnyElement {
    let detail = row.disabled_reason.clone().unwrap_or_else(|| row.detail.clone());
    let run = row.command.clone();
    let weak_run = weak.clone();
    let toggle = row.toggle.clone();
    let weak_toggle = weak.clone();
    div()
        .id(format!("capability-row-{}", row.id))
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(row.name.clone())
                        .when(row.used && only_used, |this| {
                            this.child(div().text_color(p.success_text).child("使用中"))
                        }),
                )
                .child(
                    div()
                        .text_color(p.text_tertiary)
                        .child(detail),
                ),
        )
        .when_some(run, |this, command| {
            this.child(
                MyButton::new(format!("capability-run-{}", row.id))
                    .label("运行")
                    .on_click(move |_, cx| {
                        if let Some(wb) = weak_run.upgrade() {
                            wb.update(cx, |wb, cx| {
                                wb.copy_capability_command(command.clone(), cx)
                            });
                        }
                    }),
            )
        })
        .when_some(toggle, |this, toggle| {
            let label = if toggle.enabled { "禁用" } else { "启用" };
            this.child(
                MyButton::new(format!("capability-mcp-toggle-{}", toggle.name))
                    .label(label)
                    .on_click(move |_, cx| {
                        if let Some(wb) = weak_toggle.upgrade() {
                            let next = !toggle.enabled;
                            let name = toggle.name.clone();
                            let scope = toggle.scope.clone();
                            let cwd = toggle.cwd.clone();
                            wb.update(cx, |wb, cx| {
                                wb.toggle_mcp_server(&name, &scope, cwd.as_deref(), next, cx)
                            });
                        }
                    }),
            )
        })
        .into_any_element()
}

fn section(
    title: &str,
    hint: &str,
    rows: &[CapabilityRow],
    weak: &WeakEntity<Workbench>,
    only_used: bool,
    p: my_gpui_kit::Palette,
) -> AnyElement {
    let visible: Vec<&CapabilityRow> = rows
        .iter()
        .filter(|row| !only_used || row.used)
        .collect();
    let mut block = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(p.text_secondary).child(title.to_string()))
                .child(div().text_color(p.text_tertiary).child(format!("{} 项", visible.len()))),
        );
    if visible.is_empty() {
        block = block.child(div().text_color(p.text_tertiary).child(hint.to_string()));
    }
    for row in visible {
        block = block.child(capability_row_view(weak, row, only_used, p));
    }
    block.into_any_element()
}

/// 供面板外的入口调用：把命令写入输入框并聚焦。
pub fn fill_command(workbench: &Entity<Workbench>, command: String, cx: &mut App) {
    workbench.update(cx, |wb, cx| wb.copy_capability_command(command, cx));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_stats::{format_cost, format_duration_cell};
    use omp_core::host::AppDirs;

    /// 清空上下文的版本门控与 Tauri OMP_CLEAR_CONTEXT_MIN_VERSION 一致：探测串带前后缀也能解析。
    #[test]
    fn clear_context_version_gate_matches_tauri() {
        assert!(clear_context_version_ok("omp/19.4.1（退出码 Some(0)）"));
        assert!(clear_context_version_ok("omp/19.8.11"));
        assert!(!clear_context_version_ok("omp/19.4.0"));
        assert!(!clear_context_version_ok("omp/19.3.9"));
        assert!(!clear_context_version_ok("test"));
        assert!(!clear_context_version_ok(""));
    }

    fn tokens(input: u64, output: u64, cache_read: u64, cache_write: u64) -> UsageTokens {
        UsageTokens {
            input,
            output,
            cache_read,
            cache_write,
            total: input + output + cache_read + cache_write,
            ..Default::default()
        }
    }

    #[test]
    fn context_breakdown_parses_categories_and_rejects_missing_list() {
        let breakdown = ContextBreakdown::parse(&serde_json::json!({
            "contextWindow": 200000,
            "usedTokens": 50000,
            "freeTokens": 150000,
            "thresholdTokens": 160000,
            "categories": [
                {"id": "systemPrompt", "label": "系统提示词", "tokens": 12000},
                {"id": "messages", "label": "消息", "tokens": 38000}
            ]
        }))
        .expect("完整回包应可解析");
        assert_eq!(breakdown.context_window, 200000);
        assert_eq!(breakdown.used_tokens, 50000);
        assert_eq!(breakdown.free_tokens, 150000);
        assert_eq!(breakdown.threshold_tokens, Some(160000));
        assert_eq!(breakdown.categories.len(), 2);
        assert_eq!(breakdown.categories[0].id, "systemPrompt");
        assert_eq!(breakdown.categories[0].label, "系统提示词");
        assert_eq!(breakdown.categories[1].tokens, 38000);
        assert!(ContextBreakdown::parse(&serde_json::json!({"contextWindow": 1})).is_none());
    }

    #[test]
    fn hit_rate_and_cost_format_match_tauri() {
        // cacheRead / (cacheRead + input)，分母不含 cacheWrite；一位小数。
        let rate = tokens(300, 0, 100, 900).cache_hit_rate();
        assert_eq!(format_percent(rate.map(|rate| rate * 100.0)), "25.0%");
        assert_eq!(format_percent(Some(100.0 / 3.0)), "33.3%");
        assert_eq!(format_percent(None), "—");
        assert_eq!(format_cost(Some(0.5)), "费用 0.50");
        assert_eq!(format_cost(None), "—");
    }

    #[test]
    fn duration_cell_and_speed_line_match_tauri() {
        assert_eq!(format_duration_cell(None), "—");
        assert_eq!(format_duration_cell(Some(0)), "—");
        assert_eq!(format_duration_cell(Some(1500)), "1秒");
        let mut summary = ContextSummary::default();
        assert_eq!(speed_line(&summary), "");
        summary.average_speed = Some(40.0);
        assert_eq!(speed_line(&summary), "平均 40 tok/s");
        summary.speed = Some(54.0);
        assert_eq!(speed_line(&summary), "平均 40 tok/s ｜ 实时 54 tok/s");
    }

    #[test]
    fn breakdown_cells_and_model_breakdown_match_tauri() {
        let cells = breakdown_cells(&tokens(1, 2, 3, 4));
        assert_eq!(cells, [("输入", 1), ("输出", 2), ("缓存读", 3), ("缓存写", 4)]);
        assert!(model_breakdown(&[]).is_empty());
        let models: Vec<(String, UsageTokens)> = (0..10)
            .map(|index| (format!("m{index}"), tokens(index * 10, 0, 0, 0)))
            .collect();
        // m0 为 0 值被过滤；按 total 降序取前 8；分母 = 入选之和 440 → 整数百分比。
        let rows = model_breakdown(&models);
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[0], ("m9", 90, 20));
        assert_eq!(rows[7], ("m2", 20, 5));
        assert_eq!(rows.iter().map(|(_, total, _)| total).sum::<u64>(), 440);
    }

    #[test]
    fn capacity_line_persona_hint_and_parse_session_stats() {
        assert_eq!(capacity_line(12_000, Some(80_000), Some(15.0)), "12K/80K (15.0%)");
        assert_eq!(capacity_line(0, None, None), "—");
        assert_eq!(capacity_line(0, Some(0), Some(0.0)), "—");
        assert!(persona_dilution_hint("架构师", Some(59.9)).is_none());
        assert!(persona_dilution_hint("", Some(60.0)).is_none());
        assert!(persona_dilution_hint("架构师", Some(61.4)).unwrap().starts_with("「架构师」人格已随上下文压缩被稀释（占用 61%）"));
        let stats = parse_session_stats(&serde_json::json!({
            "tokens": { "total": 1000, "input": 600, "output": 100, "cacheRead": 300, "cacheWrite": 50 },
            "contextUsage": { "tokens": 12000, "contextWindow": 80000, "percent": 15 },
            "toolCalls": 7,
        }));
        let stats = stats.expect("stats");
        assert_eq!((stats.context_tokens, stats.context_window, stats.context_percent), (Some(12000), Some(80000), Some(15.0)));
        assert_eq!(stats.tool_calls, 7);
        assert_eq!(format_percent(stats.cache_hit_rate().map(|rate| rate * 100.0)), "33.3%");
    }
    use omp_core::session_transcript::TranscriptMessage;

    fn temp_dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(root),
        );
        (temp, dirs)
    }

    fn message(id: &str, role: &str, text: &str, created_at: i64, usage: Option<i64>) -> TranscriptMessage {
        TranscriptMessage {
            id: id.into(),
            role: role.into(),
            text: text.into(),
            created_at,
            usage,
            output_usage: usage.map(|used| used / 10),
            ..Default::default()
        }
    }

    #[test]
    fn context_segments_missing_real_data_degrades_to_empty() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![
            message("u1", "user", "很长的一段消息内容，用于确认不再使用字符估算".repeat(20).as_str(), 0, None),
            message("a1", "assistant", "很长的回复内容".repeat(30).as_str(), 100, None),
        ];
        assert!(context_segments(&transcript).is_empty());
        let summary = context_summary(&transcript, 0);
        assert_eq!(summary.tokens, None);
        assert_eq!(summary.window, None);
        assert_eq!(summary.percent, None);
        assert_eq!(summary.session_tokens, 0);
    }

    #[test]
    fn context_segments_use_real_engine_tokens() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![
            message("u1", "user", "问题", 1_000, None),
            message("a1", "assistant", "回答", 2_000, Some(400)),
        ];
        transcript.context_tokens = Some(12_000);
        transcript.context_window = Some(80_000);
        transcript.messages[1].duration_ms = Some(1_000);
        let segments = context_segments(&transcript);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].tokens, 12_000);
        assert!((segments[0].ratio - 0.15).abs() < 1e-6);
        let summary = context_summary(&transcript, 0);
        assert_eq!(summary.session_tokens, 400);
        assert_eq!(summary.session_output_tokens, 40);
        assert_eq!(summary.session_turns, 1);
        assert_eq!(summary.speed, Some(40.0), "实时速度取最后一次请求的平均速度");
        assert_eq!(summary.percent, Some(15.0));
        assert_eq!(summary.average_speed, Some(40.0));
        let segments = context_segments(&transcript);
        assert_eq!((segments[0].tokens, segments[0].ratio), (12000, 0.15));
    }

    #[test]
    fn context_tokens_can_derive_from_percent_and_window() {
        let mut transcript = Transcript::default();
        transcript.context_percent = Some(25.0);
        transcript.context_window = Some(40_000);
        assert_eq!(context_tokens(&transcript), Some(10_000));
        transcript.context_window = None;
        assert_eq!(context_tokens(&transcript), None);
    }

    #[test]
    fn capability_panel_lists_skills_mcp_and_widgets() {
        let (_temp, dirs) = temp_dirs();
        let user_skills = dirs.omp_dir().unwrap().join("skills").join("demo-skill");
        std::fs::create_dir_all(&user_skills).unwrap();
        std::fs::write(
            user_skills.join("SKILL.md"),
            "---\nname: demo-skill\ndescription: 演示技能\n---\n正文\n",
        )
        .unwrap();
        let mcp_path = dirs.omp_dir().unwrap().join("mcp.json");
        std::fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
        std::fs::write(
            &mcp_path,
            r#"{"mcpServers":{"db":{"command":"node","args":["srv.js"]},"off":{"command":"x","enabled":false}}}"#,
        )
        .unwrap();
        let mut transcript = Transcript::default();
        transcript.messages = vec![
            message("u1", "user", "调用 /skill:demo-skill 以及 /skill:demo-skill-other", 0, None),
            TranscriptMessage {
                id: "t1".into(),
                role: "tool".into(),
                tool_name: Some("mcp__db__query".into()),
                text: "ok".into(),
                created_at: 2,
                ..Default::default()
            },
        ];
        let widgets = vec![("进度".to_string(), vec!["1/2".to_string()])];
        let data = capability_panel_data(&dirs, None, Some(&transcript), &widgets);
        let skill = data.skills.iter().find(|row| row.name == "demo-skill").unwrap();
        assert!(skill.used);
        assert_eq!(skill.command.as_deref(), Some("/skill:demo-skill"));
        let db = data.mcp.iter().find(|row| row.name == "db").unwrap();
        assert!(db.used);
        assert!(db.detail.contains("本会话调用 1 次"));
        let toggle = db.toggle.as_ref().unwrap();
        assert!(toggle.enabled);
        assert_eq!(toggle.scope, "user");
        let off = data.mcp.iter().find(|row| row.name == "off").unwrap();
        assert!(!off.used);
        assert!(off.disabled_reason.as_deref().unwrap().contains("已禁用"));
        assert_eq!(off.toggle.as_ref().unwrap().enabled, false);
        assert_eq!(data.extensions.len(), 1);
        assert_eq!(data.extensions[0].name, "进度");
        assert!(data.notices.is_empty());

        // 配置级启停：写回 mcp.json 后重新列出应反映新状态。
        omp_core::mcp_config::set_server_enabled(&dirs, None, "user", "off", true).unwrap();
        let refreshed = capability_panel_data(&dirs, None, Some(&transcript), &widgets);
        let off = refreshed.mcp.iter().find(|row| row.name == "off").unwrap();
        assert_eq!(off.toggle.as_ref().unwrap().enabled, true);
        assert!(off.disabled_reason.is_none());
    }

    #[test]
    fn skill_usage_requires_name_boundary() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![message("u1", "user", "/skill:other", 0, None)];
        assert!(!skill_used_in(&transcript, "demo"));
        transcript.messages.push(TranscriptMessage {
            id: "t1".into(),
            role: "tool".into(),
            tool_name: Some("read".into()),
            tool_args: Some(serde_json::json!({"path": "F:\\skills\\demo\\SKILL.md"})),
            created_at: 1,
            ..Default::default()
        });
        assert!(skill_used_in(&transcript, "demo"));
    }
}

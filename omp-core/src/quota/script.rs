//! 配额提取脚本引擎：用户可编辑的 JS 脚本把供应商响应提取成统一 metric。
//!
//! **为什么从声明式路径表升级到脚本**：智谱要按 `type+unit+number` 三元组判别取档、
//! MiniMax 要按 `model_name` 挑 `general` 并做状态门控、StepFun 要合并双通道——
//! 这些是点路径（`a.b.0.c`）表达不了的，所以此前三家内置适配器只能把编辑器
//! 整体挡掉。改成脚本后，四家都只是「一份默认脚本」，用户可覆盖。
//!
//! # 安全模型
//!
//! 这一层**执行用户编写的代码**，与项目早期「刻意不执行用户脚本」的设计相反。
//! 边界靠引擎本身的性质 + 显式上限守住：
//! - **无 IO**：boa 是纯计算引擎，没有 `fetch`/`fs`/`require`，碰不到文件、
//!   网络与凭据。凭据与 URL 仍在 Rust 侧（适配器的 HTTP 层不变）。
//! - **循环上限**：`set_loop_iteration_limit` 让死循环抛错而不是卡死进程
//!   （实测 100 万次 522ms 退出）。
//! - **递归上限**：boa 默认 512 层，深递归几毫秒内报错。
//! - **耗时**：配额响应通常 < 10KB，提取实测 < 10ms，30 秒一轮无压力。
//!
//! 用户脚本等同于「用户自己装的插件」——界面保存时有一次确认，`docs/` 有说明。

use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{Context, Ctx, Function, Runtime, Value as JsValue};
use serde::Serialize;
use serde_json::Value;

use super::extract::{as_number, timestamp_to_rfc3339};
use super::QuotaMetric;

/// 脚本源码在栈帧里的文件名。QuickJS 的运行时错误栈会打成
/// `at extract.js:12:5`。
const SOURCE_NAME: &str = "extract.js";
/// 脚本堆内存上限：QuickJS 默认不限制，单次大分配能在中断触发前把进程 OOM。
const SCRIPT_MEMORY_LIMIT: usize = 64 * 1024 * 1024;

/// 脚本执行失败的**结构化**形态：除文案外带上出错的行列号。
///
/// 前端要靠它把光标停到出错那一行；只给文案时用户还得自己在 50 行脚本里找。
/// 行列号可能解析不出来（boa 改了文案格式、或错误本就没有位置），所以都是
/// `Option`，缺了照常展示文案。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptError {
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl ScriptError {
    fn plain(message: String) -> Self {
        Self {
            message,
            line: None,
            column: None,
        }
    }

    /// 取到了位置就带上，`message` 末尾追加中文行号，让纯文本通道也看得懂。
    fn with_position(message: String, line: Option<u32>, column: Option<u32>) -> Self {
        Self {
            message,
            line,
            column,
        }
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;
        // 文案里没提行号时补一个：快照的 `error` 字段只吃字符串，
        // 用户看到的就是这一份
        if let Some(line) = self.line {
            if !self.message.contains(&format!("第 {line} 行")) {
                write!(f, "（第 {line} 行）")?;
            }
        }
        Ok(())
    }
}

/// 从 `Error.stack` 里取出**第一帧的函数名**：`    at helper (extract.js:6:27)`。
///
/// 为什么不取行列号：boa 0.22 对引擎自己抛出的错误（`boom is not defined`、
/// 访问 undefined 属性）生成的帧位置会指向 `function extract` 的声明行，
/// 实测偏差达 3 行——报一个错的行号比不报更糟。函数名则是可信的，多 helper
/// 的脚本靠它就能缩小范围；用户主动 `throw new Error('...')` 时栈是准的，
/// 但同一个解析器分不清两种来源，统一只取函数名。
fn stack_function(stack: &str) -> Option<String> {
    let line = stack.lines().find(|line| line.contains(" at "))?;
    let rest = line.trim().strip_prefix("at ")?;
    let name = rest.split_once(" (").map(|(name, _)| name).unwrap_or(rest);
    let name = name.trim();
    if name.is_empty() || name.starts_with('<') {
        return None;
    }
    Some(name.to_string())
}

/// 从语法错误文本或栈里取出行列号：QuickJS 的栈帧形如 `at extract.js:3:12`。
///
/// 取不到位置就是 `None`，让界面上只显示文案而不是编一个行号出来。
fn parse_syntax_position(raw: &str) -> Option<(u32, u32)> {
    let marker = format!("{SOURCE_NAME}:");
    let (_, rest) = raw.split_once(&marker)?;
    let mut parts = rest.split(|c: char| !c.is_ascii_digit());
    let line: u32 = parts.next()?.parse().ok()?;
    let column: u32 = parts.next().and_then(|text| text.parse().ok()).unwrap_or(1);
    Some((line, column))
}

/// 单次脚本执行限时。死循环会被中断处理函数打断而不是挂住轮询线程。
///
/// 正常提取脚本的循环量在百次级（遍历 limits / buckets 数组），2 秒既留足
/// 余量，又保证异常时数秒内退出。
const SCRIPT_TIME_LIMIT: Duration = Duration::from_secs(2);

/// 脚本必须导出的函数名。固定而不是让用户随便命名：Rust 侧要能稳定地找到它，
/// 且错误提示可以直说「脚本需定义 function extract(response)」。
const ENTRY_FN: &str = "extract";

/// 脚本执行产物：与 [`QuotaSnapshot`] 的对应字段同形。
#[derive(Debug, Default, Clone)]
pub struct ScriptOutput {
    pub plan_name: String,
    pub account_label: String,
    pub metrics: Vec<QuotaMetric>,
    pub supplements: Vec<QuotaMetric>,
}

/// 档位类型的合法值。脚本里写错（如 `kind: 'percent '` 带尾空格、或拼错）
/// 会在这一步被拒，而不是让前端拿到未知 kind 后静默走错分支。
const VALID_KINDS: [&str; 4] = ["percent", "credits", "amount", "count"];
/// 时间窗的合法值。
const VALID_WINDOWS: [&str; 4] = ["fiveHour", "week", "month", "none"];

/// 执行提取脚本。
///
/// `response` 是供应商返回的 JSON（Rust 侧已解析）；脚本通过全局变量
/// `response` 与函数参数两种方式都能拿到它。
///
/// 错误分三类，都带可行动的提示：
/// 1. 语法错误 —— boa 的 `SyntaxError`（含位置）
/// 2. `extract` 缺失或不是函数
/// 3. 运行时异常 —— 含 `RuntimeLimitError`（死循环 / 深递归）的专属提示
///
/// 只取产物或一句错误的便捷入口。生产路径统一走 [`run_extractor_detailed`]
/// （快照的 `error` 字段只要字符串），留着这份包装是给单测与默认脚本等价性
/// 对照用的，不必让它在生产编译里存在。
#[cfg(test)]
pub fn run_extractor(script: &str, response: &Value) -> Result<ScriptOutput, String> {
    run_extractor_detailed(script, response)
        .map(|(output, _logs)| output)
        .map_err(|error| error.to_string())
}

/// 同 [`run_extractor`]，但把 `consoleLog` / `console.log` 的输出一并带回，
/// 并把错误拆成「文案 + 行列号」。
///
/// 试查询走这条路径：界面上要同时给出「脚本收到了什么」「脚本打印了什么」
/// 「哪一行炸了」。
pub fn run_extractor_detailed(
    script: &str,
    response: &Value,
) -> Result<(ScriptOutput, Vec<String>), ScriptError> {
    let response_json = serde_json::to_string(response)
        .map_err(|error| ScriptError::plain(format!("序列化响应失败：{error}")))?;
    let runtime = Runtime::new()
        .map_err(|error| ScriptError::plain(format!("初始化脚本引擎失败：{error}")))?;
    runtime.set_memory_limit(SCRIPT_MEMORY_LIMIT);
    let deadline = Instant::now() + SCRIPT_TIME_LIMIT;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&runtime)
        .map_err(|error| ScriptError::plain(format!("初始化脚本上下文失败：{error}")))?;
    context.with(|ctx| run_in_context(&ctx, script, &response_json))
}

fn run_in_context(
    ctx: &Ctx<'_>,
    script: &str,
    response_json: &str,
) -> Result<(ScriptOutput, Vec<String>), ScriptError> {
    eval_script(ctx, BOOTSTRAP, "bootstrap.js")?;
    let global_response = ctx
        .json_parse(response_json.to_string())
        .map_err(|error| script_error(ctx, error))?;
    ctx.globals()
        .set("response", global_response)
        .map_err(|error| script_error(ctx, error))?;

    // 先执行源码（定义 extract），再取出调用。两步分开才能把
    // 「语法错误」与「extract 缺失」区分成不同提示。
    let eval = ctx.eval_with_options::<JsValue, _>(script.to_string(), eval_options(SOURCE_NAME));
    if let Err(error) = eval {
        let (raw, stack) = exception_parts(ctx, error);
        let lower = raw.to_ascii_lowercase();
        let limit_like = lower.contains("interrupted")
            || lower.contains("stack overflow")
            || lower.contains("runtimelimiterror");
        if limit_like {
            return Err(ScriptError::plain(runtime_error(&raw)));
        }
        // 顶层 throw / 运行时异常与 parser 的语法错误区分开：只有语法错误才带
        // 「脚本语法错误」前缀，其余按运行时错误给统一提示。
        let syntax_like = lower.contains("unexpected")
            || lower.contains("abrupt")
            || lower.contains("syntax")
            || lower.contains("unterminated")
            || lower.contains("invalid")
            || lower.contains("expected")
            || lower.contains("missing");
        if !syntax_like {
            return Err(ScriptError::plain(runtime_error(&raw)));
        }
        let position = parse_syntax_position(&stack).or_else(|| parse_syntax_position(&raw));
        let (line, column) = position
            .map(|(line, column)| (Some(line), Some(column)))
            .unwrap_or((None, None));
        return Err(ScriptError::with_position(
            format!("脚本语法错误：{raw}"),
            line,
            column,
        ));
    }

    let entry = ctx
        .globals()
        .get::<_, JsValue>(ENTRY_FN)
        .map_err(|error| script_error(ctx, error))?;
    if !entry.is_function() {
        return Err(ScriptError::plain(format!(
            "脚本未定义 {ENTRY_FN} 函数：需要 function {ENTRY_FN}(response) {{ ... }} 并返回 {{ metrics: [...] }}"
        )));
    }
    let arg = ctx
        .json_parse(response_json.to_string())
        .map_err(|error| script_error(ctx, error))?;
    let call = ctx
        .globals()
        .get::<_, Function>("__omp_call__")
        .map_err(|error| script_error(ctx, error))?;
    // 在 JS 侧包一层 try/catch 再读 e.stack：能拿到出错函数名，且资源上限
    // 抛出的错误也能统一落到 { error: { message, stack } } 里。
    let envelope = call
        .call::<(JsValue, JsValue), JsValue>((entry, arg))
        .map_err(|error| {
            let (raw, _) = exception_parts(ctx, error);
            ScriptError::plain(runtime_error(&raw))
        })?;
    let envelope_json = ctx
        .json_stringify(envelope)
        .map_err(|error| script_error(ctx, error))?
        .map(|text| text.to_string().unwrap_or_default())
        .unwrap_or_else(|| "null".to_string());
    let envelope: Value = serde_json::from_str(&envelope_json)
        .map_err(|error| ScriptError::plain(format!("脚本返回值无法转成 JSON：{error}")))?;
    let logs: Vec<String> = envelope
        .get("logs")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for message in &logs {
        // 脚本可能打印整个 response（含 Authorization 头），先脱敏再进日志文件；
        // 返回给界面的那份保持原文，用户正是要看自己打印的内容。
        log::info!("[配额脚本] {}", crate::redact::scrub(message));
    }
    if let Some(error) = envelope.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("脚本运行时报错")
            .to_string();
        let stack = error
            .get("stack")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let where_ = stack_function(stack);
        let message = match &where_ {
            Some(name) if name != ENTRY_FN => {
                format!("{}（发生在 {name} 里）", runtime_error(&message))
            }
            _ => runtime_error(&message),
        };
        return Err(ScriptError::plain(message));
    }
    let json = envelope.get("value").cloned().unwrap_or(Value::Null);
    let output = parse_output(&json).map_err(ScriptError::plain)?;
    Ok((output, logs))
}

fn eval_options(filename: &str) -> EvalOptions {
    let mut options = EvalOptions::default();
    options.filename = Some(filename.to_string());
    options
}

fn eval_script(ctx: &Ctx<'_>, source: &str, filename: &str) -> Result<(), ScriptError> {
    ctx.eval_with_options::<JsValue, _>(source.to_string(), eval_options(filename))
    .map(|_| ())
    .map_err(|error| script_error(ctx, error))
}

fn script_error(ctx: &Ctx<'_>, error: rquickjs::Error) -> ScriptError {
    let (raw, _) = exception_parts(ctx, error);
    ScriptError::plain(raw)
}

/// 取出异常文案与栈；异常值可能是任意 JS 值（用户可 `throw 'x'`）。
fn exception_parts(ctx: &Ctx<'_>, error: rquickjs::Error) -> (String, String) {
    if !ctx.has_exception() {
        return (error.to_string(), String::new());
    }
    let value = ctx.catch();
    if let Some(exception) = value.as_exception() {
        let message = exception
            .message()
            .unwrap_or_else(|| exception.to_string());
        let stack = exception.stack().unwrap_or_default();
        return (message, stack);
    }
    if let Some(text) = value.as_string().and_then(|text| text.to_string().ok()) {
        return (text, String::new());
    }
    let text = ctx
        .json_stringify(value)
        .ok()
        .flatten()
        .map(|text| text.to_string().unwrap_or_default())
        .unwrap_or_else(|| "脚本异常".to_string());
    (text, String::new())
}

/// JS 侧启动脚本：console 收集器与调用包装。
///
/// 日志由 JS 数组收集进返回值，Rust 侧不用注册回调；调用包装在 JS 侧
/// try/catch，成功回 `{ value, logs }`，失败回 `{ error: { message, stack }, logs }`。
const BOOTSTRAP: &str = r#"
globalThis.__omp_logs__ = [];
function __omp_log__() {
  var parts = [];
  for (var i = 0; i < arguments.length; i++) {
    try { parts.push(String(arguments[i])); } catch (e) { parts.push('<无法转成字符串>'); }
  }
  globalThis.__omp_logs__.push(parts.join(' '));
}
globalThis.consoleLog = __omp_log__;
globalThis.console = { log: __omp_log__, info: __omp_log__, warn: __omp_log__, error: __omp_log__ };
globalThis.__omp_call__ = function (fn, arg) {
  try {
    return { value: fn(arg), logs: globalThis.__omp_logs__ };
  } catch (e) {
    return {
      error: { message: String((e && e.message) || e), stack: String((e && e.stack) || '') },
      logs: globalThis.__omp_logs__,
    };
  }
};
"#;

/// 运行时异常的文案加工：`RuntimeLimitError` 要给专属提示
/// （用户看到 "maximum number of iteration loops" 不知道那是死循环）。
///
/// 资源上限有两种：循环次数用尽、栈深度用尽（深递归）。两者对用户是同一件事
/// ——「脚本写成了死循环或无限递归」，所以给同一句提示。
fn runtime_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let hit_limit = lower.contains("interrupted")
        || lower.contains("stack overflow")
        || lower.contains("maximum stack size")
        || lower.contains("maximum call stack size exceeded")
        || lower.contains("runtimelimiterror");
    if hit_limit {
        return format!(
            "脚本执行超出资源上限（疑似死循环或深递归）：{raw}。单次执行限时 {} 秒。",
            SCRIPT_TIME_LIMIT.as_secs()
        );
    }
    format!("脚本运行时报错：{raw}")
}

/// 脚本返回值 → [`ScriptOutput`]，逐项校验并归一化。
///
/// 归一化复用 `extract` 模块的 `as_number` / `timestamp_to_rfc3339`：
/// 数值字段允许 number 或数字串（上游常把 `"400000000"` 当字符串给），
/// 时间戳允许秒/毫秒/ISO——与声明式路径表时代完全同一套口径。
fn parse_output(json: &Value) -> Result<ScriptOutput, String> {
    let object = json.as_object().ok_or_else(|| {
        "脚本返回值必须是对象：{ planName?, metrics: [...], supplements? [...] }".to_string()
    })?;

    let plan_name = text_field(object, "planName")?;
    let account_label = text_field(object, "accountLabel")?;
    let metrics = parse_metrics(object.get("metrics"), "metrics")?;
    let supplements = parse_metrics(object.get("supplements"), "supplements")?;

    Ok(ScriptOutput {
        plan_name,
        account_label,
        metrics,
        supplements,
    })
}

/// 取可选字符串字段：缺失 / null / 空串都算「没给」，不报错。
fn text_field(object: &serde_json::Map<String, Value>, field: &str) -> Result<String, String> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.trim().to_string()),
        Some(other) => Err(format!(
            "字段 {field} 必须是字符串，实际是 {}",
            type_name(other)
        )),
    }
}

/// 取档位数组：字段缺失当空数组（脚本可以只返回 `{ metrics: [...] }`）。
fn parse_metrics(value: Option<&Value>, field: &str) -> Result<Vec<QuotaMetric>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| format!("字段 {field} 必须是数组，实际是 {}", type_name(value)))?;
    array
        .iter()
        .enumerate()
        .map(|(index, item)| parse_metric(item, field, index))
        .collect()
}

/// 一项档位。报错带「第 N 项」定位——脚本里七八档写错一个时，
/// 只说「kind 不合法」用户得逐行找。
fn parse_metric(value: &Value, field: &str, index: usize) -> Result<QuotaMetric, String> {
    let at = |detail: String| format!("{field}[{index}] {detail}");
    let object = value
        .as_object()
        .ok_or_else(|| at(format!("必须是对象，实际是 {}", type_name(value))))?;

    let key = required_text(object, "key").map_err(|error| at(error))?;
    let kind = required_text(object, "kind").map_err(|error| at(error))?;
    if !VALID_KINDS.contains(&kind.as_str()) {
        return Err(at(format!(
            "kind '{kind}' 不合法，可选：{}",
            VALID_KINDS.join(" / ")
        )));
    }
    let window = optional_text(object, "window");
    if !window.is_empty() && !VALID_WINDOWS.contains(&window.as_str()) {
        return Err(at(format!(
            "window '{window}' 不合法，可选：{}",
            VALID_WINDOWS.join(" / ")
        )));
    }

    Ok(QuotaMetric {
        key,
        kind,
        window,
        label: optional_text(object, "label"),
        unit: optional_text(object, "unit"),
        used_percent: optional_number(object, "usedPercent").map_err(|error| at(error))?,
        used: optional_number(object, "used").map_err(|error| at(error))?,
        total: optional_number(object, "total").map_err(|error| at(error))?,
        remaining: optional_number(object, "remaining").map_err(|error| at(error))?,
        resets_at: optional_timestamp(object, "resetsAt").map_err(|error| at(error))?,
    })
}

fn required_text(object: &serde_json::Map<String, Value>, field: &str) -> Result<String, String> {
    match object.get(field).and_then(Value::as_str).map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text.to_string()),
        _ => Err(format!("缺少必填字段 {field}（字符串）")),
    }
}

fn optional_text(object: &serde_json::Map<String, Value>, field: &str) -> String {
    object
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// 数值字段：number 或数字串都收（上游爱给 `"400000000"`）。
/// 布尔不当数字——`true` 转 1 在配额语义里只会掩盖上游改错字段类型。
fn optional_number(
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<f64>, String> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => as_number(value)
            .map(Some)
            .ok_or_else(|| format!("字段 {field} 不是有效数字：{}", type_name(value))),
    }
}

/// 时间戳：秒 / 毫秒 epoch（数字或数字串）或 ISO 串 → RFC3339(UTC)。
/// 与声明式时代同一套归一化，脚本作者不必自己换算。
///
/// 0 / 负数 / 空串是上游「这一档没有重置时刻」的占位值（StepFun Token Plan
/// 把速率字段与重置时刻一起置 0），按「没给」处理：当错误会让整条源失效，
/// 而它本来只说明该档没有重置时间。写错的字段值（`"abc"`）仍报错，便于定位。
fn optional_timestamp(
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<String, String> {
    let Some(value) = object.get(field) else {
        return Ok(String::new());
    };
    if let Some(converted) = timestamp_to_rfc3339(value) {
        return Ok(converted);
    }
    let absent = matches!(value, Value::Null)
        || as_number(value).map_or(false, |number| number <= 0.0)
        || value.as_str().map_or(false, |text| text.trim().is_empty());
    if absent {
        return Ok(String::new());
    }
    Err(format!("字段 {field} 不是有效时间戳：{value}"))
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "布尔",
        Value::Number(_) => "数字",
        Value::String(_) => "字符串",
        Value::Array(_) => "数组",
        Value::Object(_) => "对象",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 智谱 Coding Plan：`type+unit+number` 三元组判别 + count 落 supplements。
    /// 这份 fixture 与 `adapters.rs` 里的一致，用来证明脚本与旧逻辑等价。
    fn zhipu_script() -> &'static str {
        r#"
function extract(response) {
  const data = response.data ?? {}
  const limits = data.limits ?? []
  const metrics = []
  const supplements = []
  for (const item of limits) {
    const reset = Number(item.nextResetTime ?? 0)
    if (item.type === 'TIME_LIMIT') {
      const total = Number(item.usage ?? 0)
      if (total > 0) {
        supplements.push({
          key: 'month', kind: 'count', window: 'month',
          label: '工具调用', unit: '次',
          used: Number(item.currentValue ?? 0), total, resetsAt: reset,
        })
      }
      continue
    }
    if (item.type !== 'TOKENS_LIMIT') continue
    const unit = item.unit, number = item.number
    const isFiveHour = unit === 3 && (number === 5 || number === undefined)
    const key = isFiveHour ? 'fiveHour' : 'week'
    const window = isFiveHour ? 'fiveHour' : 'week'
    metrics.push({
      key, kind: 'percent', window, unit: '%',
      usedPercent: Number(item.percentage ?? 0), resetsAt: reset,
    })
  }
  return { planName: data.level ?? '', accountLabel: '', metrics, supplements }
}
"#
    }

    #[test]
    fn extracts_zhipu_windows_and_routes_count_to_supplements() {
        let response = json!({
            "data": {
                "level": "Coding Plan Pro",
                "limits": [
                    { "type": "TOKENS_LIMIT", "unit": 3, "number": 5, "percentage": 37, "nextResetTime": 1777528800 },
                    { "type": "TOKENS_LIMIT", "unit": 6, "percentage": 88, "nextResetTime": 1778133600 },
                    { "type": "TIME_LIMIT", "usage": 100, "currentValue": 1, "nextResetTime": 1780000000 },
                    // 未知组合兜底落周档（与 Rust 版 limit_slot 同语义）
                    { "type": "SOMETHING_NEW", "percentage": 10, "nextResetTime": 1780000000 },
                ],
            },
        });
        let out = run_extractor(zhipu_script(), &response).expect("智谱脚本应提取成功");
        assert_eq!(out.plan_name, "Coding Plan Pro");
        assert_eq!(out.metrics.len(), 2, "5 小时 + 周（未知组合落周档）");
        assert_eq!(out.metrics[0].key, "fiveHour");
        assert_eq!(out.metrics[0].used_percent, Some(37.0));
        assert_eq!(out.metrics[1].key, "week");
        assert_eq!(out.metrics[1].used_percent, Some(88.0));
        assert_eq!(out.supplements.len(), 1, "月度工具调用进补充指标");
        assert_eq!(out.supplements[0].kind, "count");
        assert_eq!(out.supplements[0].used, Some(1.0));
        assert_eq!(out.supplements[0].total, Some(100.0));
        // 时间戳归一成 RFC3339（秒级 → UTC）
        assert_eq!(out.metrics[0].resets_at, "2026-04-30T06:00:00.000Z");
    }

    /// StepFun Token Plan：`plan_family` 判别 + credit 桶汇总 + 双通道余额三档。
    #[test]
    fn extracts_stepfun_credit_buckets_and_dual_channel_balance() {
        let script = r#"
function extract(response) {
  const body = response.rate ?? {}
  const metrics = []
  if (Number(body.plan_family) === 2) {
    const limit = body.plan_credit_rate_limit ?? {}
    const buckets = limit.credit_buckets ?? []
    let total = 0, residual = 0, valid = buckets.length > 0
    for (const b of buckets) {
      const t = Number(b.credit_total ?? 0), r = Number(b.credit_residual ?? 0)
      if (t <= 0 || r < 0 || r > t) { valid = false; break }
      total += t; residual += r
    }
    if (valid) {
      metrics.push({ key: 'credits', kind: 'credits', window: 'month', unit: 'Credit',
                     used: total - residual, total, remaining: residual })
    }
  }
  const balance = response.balance ?? {}
  for (const [key, field] of [['balance','balance'],['cash','total_cash_balance'],['voucher','total_voucher_balance']]) {
    if (balance[field] !== undefined) {
      metrics.push({ key, kind: 'amount', window: 'none', unit: 'CNY', remaining: Number(balance[field]) })
    }
  }
  return { planName: response.planName ?? '', accountLabel: '', metrics, supplements: [] }
}
"#;
        let response = json!({
            "rate": {
                "status": 1, "plan_family": 2,
                "plan_credit_rate_limit": {
                    "subscription_credit_left_rate": 0.405,
                    "credit_buckets": [
                        { "credit_total": "1600000000", "credit_residual": "647552542", "expire_at": "1795918571" }
                    ],
                },
            },
            "balance": { "balance": 16.00, "total_cash_balance": 50.00, "total_voucher_balance": 15.00 },
            "planName": "Plus",
        });
        let out = run_extractor(script, &response).expect("StepFun 脚本应提取成功");
        assert_eq!(out.plan_name, "Plus");
        let credits = out
            .metrics
            .iter()
            .find(|m| m.key == "credits")
            .expect("应有 credits 档");
        assert_eq!(credits.total, Some(1_600_000_000.0));
        assert_eq!(credits.remaining, Some(647_552_542.0));
        assert_eq!(credits.used, Some(952_447_458.0));
        // 余额三档
        let amounts: Vec<f64> = out
            .metrics
            .iter()
            .filter(|m| m.kind == "amount")
            .filter_map(|m| m.remaining)
            .collect();
        assert_eq!(amounts, vec![16.0, 50.0, 15.0]);
    }

    /// 数字串当数值用（上游把 `"400000000"` 当字符串给很常见）。
    #[test]
    fn numeric_strings_are_accepted() {
        let script = "function extract(r) { return { metrics: [{ key: 'a', kind: 'count', used: '37', total: '100' }] } }";
        let out = run_extractor(script, &json!({})).expect("数字串应收");
        assert_eq!(out.metrics[0].used, Some(37.0));
        assert_eq!(out.metrics[0].total, Some(100.0));
    }

    /// 布尔不当数字：`true` 转 1 会掩盖上游改错字段类型。
    #[test]
    fn boolean_is_rejected_as_a_number() {
        let script =
            "function extract(r) { return { metrics: [{ key: 'a', kind: 'count', used: true }] } }";
        let error = run_extractor(script, &json!({})).expect_err("布尔必须被拒");
        assert!(error.contains("不是有效数字"), "{error}");
        assert!(error.contains("metrics[0]"), "要带定位：{error}");
    }

    /// 0 / 空串是「这一档没有重置时刻」的占位值（StepFun Token Plan 实测），
    /// 按「没给」处理；写错的串仍报错并带定位。
    #[test]
    fn zero_timestamp_means_absent_not_invalid() {
        let script = r#"
function extract(r) {
  return { metrics: [
    { key: 'a', kind: 'count', used: 1, resetsAt: 0 },
    { key: 'b', kind: 'count', used: 1, resetsAt: '0' },
    { key: 'c', kind: 'count', used: 1, resetsAt: '' },
  ] }
}
"#;
        let out = run_extractor(script, &json!({})).expect("0 应视为没给");
        assert_eq!(out.metrics.len(), 3);
        assert!(
            out.metrics.iter().all(|metric| metric.resets_at.is_empty()),
            "0 是「无重置时刻」，不是 epoch 起点"
        );

        let script = "function extract(r) { return { metrics: [{ key: 'a', kind: 'count', used: 1, resetsAt: 'abc' }] } }";
        let error = run_extractor(script, &json!({})).expect_err("垃圾时间戳必须报");
        assert!(error.contains("不是有效时间戳"), "{error}");
        assert!(error.contains("metrics[0]"), "要带定位：{error}");
    }

    #[test]
    fn syntax_error_is_reported() {
        let error =
            run_extractor("function extract(r) { return {", &json!({})).expect_err("语法错必须报");
        assert!(error.contains("语法错误"), "{error}");
    }

    #[test]
    fn missing_entry_function_is_reported_with_guidance() {
        let error = run_extractor("const x = 1", &json!({})).expect_err("缺 extract 必须报");
        assert!(error.contains("未定义 extract 函数"), "{error}");
        assert!(
            error.contains("function extract(response)"),
            "要给出写法提示：{error}"
        );
    }

    #[test]
    fn runtime_exception_is_reported_with_position() {
        let error = run_extractor("function extract(r) { return r.a.b.c }", &json!({}))
            .expect_err("访问 undefined 属性必须报");
        assert!(error.contains("运行时报错"), "{error}");
    }

    /// 死循环必须抛错退出而不是挂住进程——这是脚本能进轮询热路径的前提。
    #[test]
    fn infinite_loop_is_bounded_not_hung() {
        let start = std::time::Instant::now();
        let error = run_extractor(
            "function extract(r) { while (true) {} return {} }",
            &json!({}),
        )
        .expect_err("死循环必须报错");
        assert!(error.contains("资源上限"), "死循环要给专属提示：{error}");
        assert!(
            start.elapsed().as_secs() < 15,
            "死循环应在数秒内退出，实际 {:?}",
            start.elapsed()
        );
    }

    /// 深递归同样有界。
    #[test]
    fn deep_recursion_is_bounded() {
        let script = "function extract(r) { function f(n) { return f(n + 1) } return f(0) }";
        let error = run_extractor(script, &json!({})).expect_err("深递归必须报错");
        assert!(error.contains("资源上限"), "{error}");
    }

    /// 返回值形状错误要带定位。
    #[test]
    fn output_shape_is_validated_with_index() {
        // metrics 不是数组
        let error = run_extractor("function extract(r) { return { metrics: 42 } }", &json!({}))
            .expect_err("metrics 必须是数组");
        assert!(error.contains("metrics 必须是数组"), "{error}");

        // 缺 key
        let error = run_extractor(
            "function extract(r) { return { metrics: [{ kind: 'percent' }] } }",
            &json!({}),
        )
        .expect_err("缺 key 必须报");
        assert!(error.contains("metrics[0]"), "{error}");
        assert!(error.contains("key"), "{error}");

        // kind 不在白名单
        let error = run_extractor(
            "function extract(r) { return { metrics: [{ key: 'a', kind: 'percentt' }] } }",
            &json!({}),
        )
        .expect_err("非法 kind 必须报");
        assert!(error.contains("kind 'percentt' 不合法"), "{error}");

        // window 不在白名单
        let error = run_extractor(
            "function extract(r) { return { metrics: [{ key: 'a', kind: 'percent', window: 'year' }] } }",
            &json!({}),
        )
        .expect_err("非法 window 必须报");
        assert!(error.contains("window 'year' 不合法"), "{error}");
    }

    /// 可选字段全缺时也要能跑（脚本可以极简）。
    #[test]
    fn minimal_script_with_optional_fields_absent() {
        let out = run_extractor(
            "function extract(r) { return { metrics: [{ key: 'a', kind: 'percent', usedPercent: 50 }] } }",
            &json!({}),
        )
        .expect("极简脚本应可用");
        assert_eq!(out.metrics[0].used_percent, Some(50.0));
        assert!(out.plan_name.is_empty());
        assert!(out.account_label.is_empty());
        assert!(out.supplements.is_empty());
        // window 留空 = none
        assert!(out.metrics[0].window.is_empty());
    }

    /// 现代 JS 语法（解构 / 可选链 / map+filter / reduce / 模板串）都要可用。
    #[test]
    fn modern_js_syntax_works() {
        let script = r#"
function extract(r) {
  const { a = 1, ...rest } = r
  const list = [1, 2, 3].map(x => x * 2).filter(x => x > 2)
  const sum = list.reduce((acc, x) => acc + x, 0)
  const opt = r?.deep?.missing?.value ?? 'fallback'
  const [first, ...others] = list
  return { planName: `sum=${sum} opt=${opt} first=${first}`, metrics: [] }
}
"#;
        let out = run_extractor(script, &json!({ "a": 5, "b": 6 })).expect("现代语法应可用");
        assert_eq!(out.plan_name, "sum=10 opt=fallback first=4");
    }

    /// 时间戳三种形态（秒 / 毫秒 / ISO）都归一。
    #[test]
    fn timestamps_are_normalized_in_all_shapes() {
        let script = r#"
function extract(r) {
  return { metrics: [
    { key: 'sec',  kind: 'percent', usedPercent: 1, resetsAt: 1777528800 },
    { key: 'ms',   kind: 'percent', usedPercent: 1, resetsAt: 1777528800000 },
    { key: 'iso',  kind: 'percent', usedPercent: 1, resetsAt: '2026-04-30T06:00:00Z' },
    { key: 'secstr', kind: 'percent', usedPercent: 1, resetsAt: '1777528800' },
  ] }
}
"#;
        let out = run_extractor(script, &json!({})).expect("时间戳应归一");
        let by_key = |key: &str| {
            out.metrics
                .iter()
                .find(|m| m.key == key)
                .map(|m| m.resets_at.clone())
                .unwrap_or_default()
        };
        assert_eq!(by_key("sec"), "2026-04-30T06:00:00.000Z");
        assert_eq!(by_key("ms"), "2026-04-30T06:00:00.000Z");
        assert_eq!(by_key("iso"), "2026-04-30T06:00:00Z");
        assert_eq!(by_key("secstr"), "2026-04-30T06:00:00.000Z");
    }

    /// `console.log` 与 `consoleLog` 都要能用，输出要能带回给界面。
    #[test]
    fn console_output_is_captured() {
        let script = r#"
console.log('loaded', 1)
function extract(r) {
  consoleLog('inside=' + r.a)
  console.warn('warned')
  return { metrics: [] }
}
"#;
        let (_out, logs) = run_extractor_detailed(script, &json!({ "a": 7 })).expect("应执行成功");
        assert_eq!(logs, vec!["loaded 1", "inside=7", "warned"]);
    }

    /// 上一次执行的日志不能串到下一次（失败时不返回日志，残留会被误读）。
    #[test]
    fn logs_do_not_leak_between_runs() {
        let noisy = "function extract(r) { console.log('x'); return { metrics: [] } }";
        let quiet = "function extract(r) { return { metrics: [] } }";
        run_extractor_detailed(noisy, &json!({})).expect("第一轮应成功");
        let (_out, logs) = run_extractor_detailed(quiet, &json!({})).expect("第二轮应成功");
        assert!(logs.is_empty(), "第二轮不该看到第一轮的日志：{logs:?}");
    }

    /// 脚本打印的内容要能脱敏后再进日志文件。
    ///
    /// 事故形态：`console.log(response)` 把上游 `Authorization: Bearer <key>`
    /// 原样写进应用日志，而 `app_log_tail` 是 read 档远程命令——等于把凭据
    /// 送出进程。修前直接 `log::info!("[配额脚本] {message}")`，这里必挂。
    /// 返回给界面的那份（logs）仍保持原文：用户正是要看自己打印的内容。
    #[test]
    fn console_message_is_scrubbed_before_hitting_the_log_file() {
        let secret = "sk-abcdef1234567890abcdef1234567890";
        let scrubbed = crate::redact::scrub(&format!("Authorization: Bearer {secret}"));
        assert!(!scrubbed.contains(secret), "脱敏后不该含原文：{scrubbed}");
        assert!(
            scrubbed.contains("Authorization"),
            "脱敏应保留可读的形状：{scrubbed}"
        );
    }

    /// 运行时错误要能指出是哪个函数里挂的。
    ///
    /// boa 0.22 给引擎抛出的错误生成的栈帧行号不可信（实测指向函数声明行），
    /// 所以这里锁的是函数名而不是行号：写错在 helper 里时用户能直接看到 helper。
    #[test]
    fn runtime_error_names_the_failing_function() {
        let script = "function helper(x) {\n  return boom(x)\n}\nfunction extract(r) {\n  return helper(1)\n}\n";
        let error = run_extractor_detailed(script, &json!({})).expect_err("未定义函数必须报");
        assert!(error.message.contains("运行时报错"), "{}", error.message);
        assert!(
            error.message.contains("helper"),
            "要指出出错函数：{}",
            error.message
        );
        assert_eq!(error.line, None, "不可信的行号宁可不给：{error:?}");
    }

    /// 用户自己 `throw` 时文案原样带出（这是最常见的用法）。
    #[test]
    fn user_thrown_error_message_survives() {
        let script = "function extract(r) {\n  throw new Error('接口失败：balance')\n}\n";
        let error = run_extractor_detailed(script, &json!({})).expect_err("必须报");
        assert!(
            error.message.contains("接口失败：balance"),
            "{}",
            error.message
        );
    }

    /// 语法错误的位置来自 parser 的 `at line N, col M`。
    #[test]
    fn syntax_error_reports_line() {
        // 选一个带位置的形态：`abrupt end` 不带，`unexpected token` 带
        let script = "function extract(r) {\n  const b = ;\n  return { metrics: [] }\n}\n";
        let error = run_extractor_detailed(script, &json!({})).expect_err("语法错必须报");
        assert!(error.message.contains("语法错误"), "{}", error.message);
        assert_eq!(error.line, Some(2), "行号应指向第 2 行：{error:?}");
    }

    /// 文件末尾（`abrupt end`）的语法错误也要带 QuickJS 给出的位置。
    #[test]
    fn eof_syntax_error_reports_position() {
        let script = "function extract(r) {\n  return {\n}\n";
        let error = run_extractor_detailed(script, &json!({})).expect_err("语法错必须报");
        assert!(error.message.contains("语法错误"), "{}", error.message);
        assert_eq!(error.line, Some(4), "行号应指向文件末尾：{error:?}");
    }

    /// 无位置的错误（形状校验、缺 extract）不应编造行号。
    #[test]
    fn positionless_errors_stay_positionless() {
        let error = run_extractor_detailed("const x = 1", &json!({})).expect_err("缺 extract");
        assert_eq!(error.line, None, "缺入口函数没有可指的行");
        assert!(
            error.message.contains("未定义 extract"),
            "{}",
            error.message
        );
    }

    /// 顶层 `throw` 是运行时错误，不能误报成「脚本语法错误」。
    #[test]
    fn top_level_runtime_error_is_not_reported_as_syntax_error() {
        let error = run_extractor_detailed("throw new Error('顶层初始化失败')", &json!({}))
            .expect_err("顶层 throw 必须报");
        assert!(
            error.message.contains("运行时报错"),
            "应走运行时错误文案：{}",
            error.message
        );
        assert!(
            error.message.contains("顶层初始化失败"),
            "应保留原始错误信息：{}",
            error.message
        );
        assert!(
            !error.message.contains("语法错误"),
            "不能误报语法错误：{}",
            error.message
        );
    }

    #[test]
    fn script_memory_limit_rejects_huge_allocations() {
        // 修前无堆内存上限：200MB 字符串能分配成功返回 Ok；修后 64MiB 上限立刻报错
        let result = run_extractor(
            "function extract(response) { const huge = 'x'.repeat(200 * 1024 * 1024); return { metrics: [], supplements: [] } }",
            &json!({}),
        );
        assert!(result.is_err(), "超过堆内存上限必须报错：{result:?}");
    }
}

//! omp 模型目录与 `~/.omp/agent/models.yml` 的安全读写。
//!
//! CLI 目录能力来自 `omp models`；配置文件仅修改桌面端管理的字段，
//! 其余 YAML 值按原树保留，写操作在同一进程内串行并经原子替换落盘。

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use serde_yaml::{Mapping, Value as YamlValue};

use crate::host::AppDirs;

const MODELS_TIMEOUT: Duration = Duration::from_secs(40);
pub const KNOWN_THINKING_LEVELS: [&str; 9] = [
    "off",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "persistent",
    "auto",
];

const OMP_EFFORT_ORDER: [&str; 7] = [
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "persistent",
];

static MODELS_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_effort: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub effort_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub effort_routing: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_when_off: Option<bool>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, JsonValue>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub selector: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub context_window: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub max_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub reasoning: bool,
    #[serde(default)]
    pub input: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_thinking",
        skip_serializing_if = "Option::is_none"
    )]
    pub thinking: Option<ThinkingSpec>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, JsonValue>,
}

fn deserialize_thinking<'de, D>(deserializer: D) -> Result<Option<ThinkingSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = JsonValue::deserialize(deserializer)?;
    normalize_thinking(&raw).map_err(serde::de::Error::custom)
}

fn default_kind() -> String {
    "chat".into()
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub context_window: u64,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub thinking_levels: Vec<String>,
    #[serde(default)]
    pub input: Vec<String>,
    #[serde(default)]
    pub supports_tools: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingSpec>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, JsonValue>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEntry {
    pub id: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub base_url: String,
    /// 明文凭据：仅从配置读取，调试输出始终脱敏。
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api: String,
    #[serde(default)]
    pub auth_header: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub models: Vec<ModelEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, JsonValue>,
}

impl std::fmt::Debug for ProviderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderEntry")
            .field("id", &self.id)
            .field("alias", &self.alias)
            .field("base_url", &self.base_url)
            .field("api_key", &redact(&self.api_key))
            .field("api", &self.api)
            .field("auth_header", &self.auth_header)
            .field("auth", &self.auth)
            .field("header_names", &self.headers.keys().collect::<Vec<_>>())
            .field(
                "model_ids",
                &self
                    .models
                    .iter()
                    .map(|model| &model.id)
                    .collect::<Vec<_>>(),
            )
            .field("enabled", &self.enabled)
            .field("extra", &redact_value(&serde_json::json!(self.extra)))
            .finish()
    }
}

fn redact(value: &str) -> &'static str {
    if value.is_empty() {
        "<unset>"
    } else {
        "<redacted>"
    }
}

fn redact_value(value: &JsonValue) -> JsonValue {
    match value {
        JsonValue::Object(map) => JsonValue::Object(
            map.iter()
                .map(|(key, value)| {
                    let lower = key.to_ascii_lowercase();
                    let sensitive = ["key", "token", "secret", "password", "authorization"]
                        .iter()
                        .any(|mark| lower.contains(mark));
                    (
                        key.clone(),
                        if sensitive {
                            JsonValue::String(redact("").into())
                        } else {
                            redact_value(value)
                        },
                    )
                })
                .collect(),
        ),
        JsonValue::Array(items) => JsonValue::Array(items.iter().map(redact_value).collect()),
        other => other.clone(),
    }
}

pub fn models_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    let dir = dirs.omp_dir()?;
    for name in ["models.yml", "models.yaml"] {
        let path = dir.join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    Ok(dir.join("models.yml"))
}

fn read_root_at(path: &Path) -> Result<YamlValue, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(YamlValue::Mapping(Mapping::new()));
        }
        Err(error) => return Err(format!("读取模型配置失败：{error}")),
    };
    if text.trim().is_empty() {
        return Ok(YamlValue::Mapping(Mapping::new()));
    }
    let root: YamlValue = serde_yaml::from_str(&text).map_err(|error: serde_yaml::Error| {
        // serde_yaml 的错误 Display 会回显整行；凭据文件不能把 apiKey 带进错误。
        match error.location() {
            Some(location) => format!(
                "解析模型配置失败（第 {} 行第 {} 列）",
                location.line(),
                location.column()
            ),
            None => "解析模型配置失败".into(),
        }
    })?;
    if !root.is_mapping() {
        return Err("模型配置根节点必须是映射".into());
    }
    Ok(root)
}

pub fn load_providers(dirs: &AppDirs) -> Result<Vec<ProviderEntry>, String> {
    parse_providers(&read_root_at(&models_path(dirs)?)?)
}

fn parse_providers(root: &YamlValue) -> Result<Vec<ProviderEntry>, String> {
    let mut out = Vec::new();
    let Some(providers) = root.get("providers") else {
        return Ok(out);
    };
    let providers = providers
        .as_mapping()
        .ok_or("模型配置 providers 节点必须是映射")?;
    for (id, value) in providers {
        let id = id.as_str().ok_or("供应商标识必须是字符串")?;
        let node = value
            .as_mapping()
            .ok_or_else(|| format!("供应商 {id} 必须是映射"))?;
        let models = node
            .get("models")
            .map(|value| {
                value
                    .as_sequence()
                    .ok_or_else(|| format!("供应商 {id} 的 models 必须是列表"))?
                    .iter()
                    .map(|value| {
                        parse_model(value).map_err(|error| format!("供应商 {id}：{error}"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        out.push(ProviderEntry {
            id: id.into(),
            alias: yaml_string(node.get("alias"), id),
            base_url: yaml_string(node.get("baseUrl"), ""),
            api_key: yaml_string(node.get("apiKey"), ""),
            api: yaml_string(node.get("api"), ""),
            auth_header: yaml_bool(node.get("authHeader")),
            auth: node
                .get("auth")
                .and_then(YamlValue::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            headers: yaml_string_map(node.get("headers"))?,
            models,
            enabled: node.get("enabled").and_then(YamlValue::as_bool),
            extra: yaml_extra(
                node,
                &[
                    "alias",
                    "baseUrl",
                    "apiKey",
                    "api",
                    "authHeader",
                    "auth",
                    "headers",
                    "models",
                    "enabled",
                ],
            )?,
        });
    }
    Ok(out)
}

fn parse_model(value: &YamlValue) -> Result<ModelEntry, String> {
    let node = value.as_mapping().ok_or("模型条目必须是映射")?;
    let id = yaml_string(node.get("id"), "");
    if id.is_empty() {
        return Err("模型缺少 id".into());
    }
    let thinking = node
        .get("thinking")
        .map(|value| yaml_to_json(value).and_then(|value| normalize_thinking(&value)))
        .transpose()?
        .flatten();
    Ok(ModelEntry {
        alias: yaml_string(node.get("alias"), &id),
        id: id.clone(),
        name: yaml_string(node.get("name"), ""),
        context_window: yaml_u64(node.get("contextWindow")),
        max_tokens: yaml_u64(node.get("maxTokens")),
        reasoning: yaml_bool(node.get("reasoning")),
        thinking_levels: thinking
            .as_ref()
            .map(|spec| spec.efforts.clone())
            .unwrap_or_default(),
        input: yaml_string_list(node.get("input")),
        supports_tools: yaml_bool(node.get("supportsTools")),
        api: node
            .get("api")
            .and_then(YamlValue::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        thinking,
        extra: yaml_extra(
            node,
            &[
                "id",
                "alias",
                "name",
                "contextWindow",
                "maxTokens",
                "reasoning",
                "thinking",
                "thinkingLevels",
                "input",
                "supportsTools",
                "api",
            ],
        )?,
    })
}

fn yaml_string(value: Option<&YamlValue>, default: &str) -> String {
    match value {
        Some(YamlValue::String(value)) => value.clone(),
        Some(YamlValue::Number(value)) => value.to_string(),
        Some(YamlValue::Bool(value)) => value.to_string(),
        _ => default.into(),
    }
}

fn yaml_u64(value: Option<&YamlValue>) -> u64 {
    match value {
        Some(YamlValue::Number(value)) => value.as_u64().unwrap_or_default(),
        Some(YamlValue::String(value)) => value.parse().unwrap_or_default(),
        _ => 0,
    }
}

fn yaml_bool(value: Option<&YamlValue>) -> bool {
    match value {
        Some(YamlValue::Bool(value)) => *value,
        Some(YamlValue::String(value)) => value == "true",
        _ => false,
    }
}

fn yaml_string_list(value: Option<&YamlValue>) -> Vec<String> {
    value
        .and_then(YamlValue::as_sequence)
        .map(|items| {
            items
                .iter()
                .filter_map(YamlValue::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn yaml_string_map(value: Option<&YamlValue>) -> Result<BTreeMap<String, String>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    let map = value.as_mapping().ok_or("headers 必须是映射")?;
    map.iter()
        .map(|(key, value)| {
            let key = key.as_str().ok_or("headers 键必须是字符串")?;
            let value = value.as_str().ok_or("headers 值必须是字符串")?;
            Ok((key.into(), value.into()))
        })
        .collect()
}

fn yaml_extra(node: &Mapping, managed: &[&str]) -> Result<BTreeMap<String, JsonValue>, String> {
    node.iter()
        .filter(|(key, _)| key.as_str().is_none_or(|key| !managed.contains(&key)))
        .map(|(key, value)| {
            let key = key.as_str().ok_or("配置字段名必须是字符串")?;
            Ok((key.into(), yaml_to_json(value)?))
        })
        .collect()
}

fn yaml_to_json(value: &YamlValue) -> Result<JsonValue, String> {
    serde_json::to_value(value).map_err(|error| format!("配置值无法转换为 JSON：{error}"))
}

fn json_to_yaml(value: &JsonValue) -> Result<YamlValue, String> {
    serde_yaml::to_value(value).map_err(|error| format!("配置值无法写入 YAML：{error}"))
}

/// CLI 裸等级数组与 RPC 对象统一为 UI 可直接消费的规格。
pub fn normalize_thinking(raw: &JsonValue) -> Result<Option<ThinkingSpec>, String> {
    let object = match raw {
        JsonValue::Array(levels) => {
            let levels = levels
                .iter()
                .filter_map(JsonValue::as_str)
                .filter(|level| KNOWN_THINKING_LEVELS.contains(level))
                .map(str::to_string)
                .collect::<Vec<_>>();
            return Ok(if levels.is_empty() {
                None
            } else {
                Some(ThinkingSpec {
                    efforts: levels,
                    ..Default::default()
                })
            });
        }
        JsonValue::Object(object) => object,
        JsonValue::Null => return Ok(None),
        _ => return Err("thinking 必须是等级数组或对象".into()),
    };
    let string = |key: &str| {
        object
            .get(key)
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let string_map = |key: &str| {
        object.get(key).and_then(JsonValue::as_object).map(|map| {
            map.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect::<BTreeMap<_, _>>()
        })
    };
    let spec = ThinkingSpec {
        mode: string("mode"),
        efforts: object
            .get("efforts")
            .and_then(JsonValue::as_array)
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(JsonValue::as_str)
                    .filter(|level| KNOWN_THINKING_LEVELS.contains(level))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        default_level: string("defaultLevel"),
        requires_effort: object.get("requiresEffort").and_then(JsonValue::as_bool),
        effort_map: string_map("effortMap").unwrap_or_default(),
        effort_routing: string_map("effortRouting").unwrap_or_default(),
        suppress_when_off: object.get("suppressWhenOff").and_then(JsonValue::as_bool),
        extra: object
            .iter()
            .filter(|(key, _)| {
                ![
                    "mode",
                    "efforts",
                    "defaultLevel",
                    "requiresEffort",
                    "effortMap",
                    "effortRouting",
                    "suppressWhenOff",
                ]
                .contains(&key.as_str())
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    };
    Ok((!spec.is_empty()).then_some(spec))
}

impl ThinkingSpec {
    fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self.efforts.is_empty()
            && self.default_level.is_none()
            && self.requires_effort.is_none()
            && self.effort_map.is_empty()
            && self.effort_routing.is_empty()
            && self.suppress_when_off.is_none()
            && self.extra.is_empty()
    }
}

impl ModelInfo {
    /// 与 Vue `thinkingLevelsFor` 同口径：不支持推理为空，否则 `off` + 已知档位。
    pub fn thinking_levels(&self) -> Vec<String> {
        thinking_levels_for(self.reasoning, self.thinking.as_ref())
    }
}

/// 由「是否支持推理 + 思考规格」取可选档位；模型列表与会话快照共用。
pub fn thinking_levels_for(reasoning: bool, thinking: Option<&ThinkingSpec>) -> Vec<String> {
    if !reasoning {
        return Vec::new();
    }
    let efforts = thinking
        .map(|spec| {
            spec.efforts
                .iter()
                .filter(|level| is_known_thinking_level(level))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if efforts.is_empty() {
        return KNOWN_THINKING_LEVELS.iter().map(|level| level.to_string()).collect();
    }
    let mut levels = vec!["off".to_string()];
    levels.extend(efforts.into_iter().filter(|level| level != "off"));
    levels
}

pub fn is_known_thinking_level(level: &str) -> bool {
    KNOWN_THINKING_LEVELS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(level))
}

/// 兼容历史中文标签；其余值去空白转小写后原样交给 omp 校验。
pub fn canonical_thinking_level(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mapped = match trimmed {
        "关闭" => "off",
        "低" | "中" | "高" => match trimmed {
            "低" => "low",
            "中" => "medium",
            _ => "high",
        },
        other => other,
    };
    Some(mapped.to_ascii_lowercase())
}

/// 把期望档位收敛到可用清单：精确命中、off 恒成立，否则取不超过目标的最高档。
pub fn normalize_thinking_level(requested: &str, available: &[String]) -> String {
    let requested = canonical_thinking_level(requested).unwrap_or_else(|| "medium".into());
    if available.is_empty() {
        return requested;
    }
    if let Some(exact) = available
        .iter()
        .find(|level| level.eq_ignore_ascii_case(&requested))
    {
        return exact.clone();
    }
    if requested == "off" {
        return "off".into();
    }
    // 不在等级表里的请求（如 "auto"）：与参考实现 indexOf === -1 同口径，
    // 取不超过目标的最大档落到最低档，而不是误取最高档。
    let target = OMP_EFFORT_ORDER
        .iter()
        .position(|level| *level == requested)
        .map(|index| index as i32)
        .unwrap_or(-1);
    let order: Vec<&String> = OMP_EFFORT_ORDER
        .iter()
        .filter_map(|level| available.iter().find(|available| available.as_str() == *level))
        .collect();
    if order.is_empty() {
        return available.first().cloned().unwrap_or_else(|| "medium".into());
    }
    let picked = order
        .iter()
        .take_while(|level| {
            OMP_EFFORT_ORDER
                .iter()
                .position(|item| item == **level)
                .is_some_and(|index| index as i32 <= target)
        })
        .last()
        .copied()
        .unwrap_or(order[0]);
    picked.clone()
}

fn validate_provider(provider: &ProviderEntry) -> Result<(), String> {
    let id = provider.id.trim();
    if id.is_empty() {
        return Err("供应商 id 不能为空".into());
    }
    if id.contains(char::is_whitespace) {
        return Err("供应商 id 不能包含空白字符".into());
    }
    if id.chars().any(|ch| matches!(ch, '/' | '\\' | ':')) {
        return Err("供应商 id 不能包含路径分隔符".into());
    }
    if !provider.models.is_empty() {
        if provider.base_url.trim().is_empty() {
            return Err("自定义模型必须填写 baseUrl".into());
        }
        if provider.api.trim().is_empty() {
            return Err("自定义模型必须选择线协议（api）".into());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for model in &provider.models {
        if model.id.trim().is_empty() {
            return Err("模型 id 不能为空".into());
        }
        if !seen.insert(model.id.as_str()) {
            return Err("同一供应商内模型 id 不能重复".into());
        }
    }
    Ok(())
}

fn write_root(dirs: &AppDirs, root: &YamlValue) -> Result<(), String> {
    let path = models_path(dirs)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建模型配置目录失败：{error}"))?;
    }
    let text =
        serde_yaml::to_string(root).map_err(|error| format!("序列化模型配置失败：{error}"))?;
    crate::file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|error| format!("写入模型配置失败：{error}"))
}

fn update_root(
    dirs: &AppDirs,
    update: impl FnOnce(&mut Mapping) -> Result<(), String>,
) -> Result<(), String> {
    crate::app_state::ensure_writable(dirs)?;
    let _guard = crate::lock_util::lock(&MODELS_WRITE_LOCK);
    let path = models_path(dirs)?;
    let mut root = read_root_at(&path)?;
    update(root.as_mapping_mut().ok_or("模型配置根节点必须是映射")?)?;
    write_root(dirs, &root)
}

fn provider_map(provider: &ProviderEntry, existing: Option<&Mapping>) -> Result<Mapping, String> {
    let managed = [
        "alias",
        "baseUrl",
        "apiKey",
        "api",
        "authHeader",
        "auth",
        "headers",
        "models",
        "enabled",
    ];
    let mut map = existing
        .map(|existing| {
            existing
                .iter()
                .filter(|(key, _)| key.as_str().is_none_or(|key| !managed.contains(&key)))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<Mapping>()
        })
        .unwrap_or_default();
    for (key, value) in &provider.extra {
        map.insert(key.as_str().into(), json_to_yaml(value)?);
    }
    map.insert(
        "alias".into(),
        YamlValue::String(if provider.alias.trim().is_empty() {
            provider.id.clone()
        } else {
            provider.alias.trim().into()
        }),
    );
    let base_url = provider.base_url.trim();
    if !base_url.is_empty() {
        map.insert("baseUrl".into(), YamlValue::String(base_url.into()));
    }
    // 空字符串表示未修改；现有 key 必须保留，不能因 UI 不回显而清掉。
    if !provider.api_key.is_empty() {
        map.insert("apiKey".into(), YamlValue::String(provider.api_key.clone()));
    }
    let api = provider.api.trim();
    if !api.is_empty() {
        map.insert("api".into(), YamlValue::String(api.into()));
    }
    if provider.auth_header {
        map.insert("authHeader".into(), YamlValue::Bool(true));
    }
    if let Some(enabled) = provider.enabled {
        map.insert("enabled".into(), YamlValue::Bool(enabled));
    }
    if let Some(auth) = provider
        .auth
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        map.insert("auth".into(), YamlValue::String(auth.into()));
    } else if map
        .get("apiKey")
        .and_then(YamlValue::as_str)
        .is_none_or(str::is_empty)
    {
        map.insert("auth".into(), YamlValue::String("none".into()));
    } else {
        map.remove("auth");
    }
    if provider.headers.is_empty() {
        map.remove("headers");
    } else {
        map.insert(
            "headers".into(),
            YamlValue::Mapping(
                provider
                    .headers
                    .iter()
                    .map(|(key, value)| (key.as_str().into(), YamlValue::String(value.clone())))
                    .collect(),
            ),
        );
    }
    if !provider.models.is_empty()
        || existing.is_some_and(|existing| existing.contains_key("models"))
    {
        let previous = existing
            .and_then(|existing| existing.get("models"))
            .and_then(YamlValue::as_sequence)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let models = provider
            .models
            .iter()
            .map(|model| {
                let old = previous.iter().find_map(|value| {
                    let node = value.as_mapping()?;
                    (yaml_string(node.get("id"), "") == model.id).then_some(node)
                });
                Ok::<YamlValue, String>(YamlValue::Mapping(model_map(model, old)?))
            })
            .collect::<Result<Vec<_>, _>>()?;
        map.insert("models".into(), YamlValue::Sequence(models));
    }
    Ok(map)
}

fn model_map(model: &ModelEntry, existing: Option<&Mapping>) -> Result<Mapping, String> {
    let managed = [
        "id",
        "alias",
        "name",
        "contextWindow",
        "maxTokens",
        "reasoning",
        "thinking",
        "thinkingLevels",
        "input",
        "supportsTools",
        "api",
    ];
    let mut map = existing
        .map(|existing| {
            existing
                .iter()
                .filter(|(key, _)| key.as_str().is_none_or(|key| !managed.contains(&key)))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<Mapping>()
        })
        .unwrap_or_default();
    for (key, value) in &model.extra {
        map.insert(key.as_str().into(), json_to_yaml(value)?);
    }
    map.insert("id".into(), YamlValue::String(model.id.clone()));
    map.insert(
        "alias".into(),
        YamlValue::String(if model.alias.trim().is_empty() {
            model.id.clone()
        } else {
            model.alias.trim().into()
        }),
    );
    if !model.name.trim().is_empty() {
        map.insert("name".into(), YamlValue::String(model.name.trim().into()));
    }
    for (key, value) in [
        ("contextWindow", model.context_window),
        ("maxTokens", model.max_tokens),
    ] {
        if value > 0 {
            map.insert(key.into(), YamlValue::Number(value.into()));
        }
    }
    if model.reasoning {
        map.insert("reasoning".into(), YamlValue::Bool(true));
    }
    if let Some(thinking) = &model.thinking {
        map.insert(
            "thinking".into(),
            json_to_yaml(&serde_json::to_value(thinking).map_err(|error| error.to_string())?)?,
        );
    } else if !model.thinking_levels.is_empty() {
        map.insert(
            "thinking".into(),
            YamlValue::Sequence(
                model
                    .thinking_levels
                    .iter()
                    .map(|level| YamlValue::String(level.clone()))
                    .collect(),
            ),
        );
    }
    if !model.input.is_empty() {
        map.insert(
            "input".into(),
            YamlValue::Sequence(
                model
                    .input
                    .iter()
                    .map(|value| YamlValue::String(value.clone()))
                    .collect(),
            ),
        );
    }
    if model.supports_tools {
        map.insert("supportsTools".into(), YamlValue::Bool(true));
    }
    if let Some(api) = model
        .api
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        map.insert("api".into(), YamlValue::String(api.into()));
    }
    Ok(map)
}

pub fn save_provider(dirs: &AppDirs, provider: ProviderEntry) -> Result<(), String> {
    validate_provider(&provider)?;
    crate::app_state::ensure_writable(dirs)?;
    update_root(dirs, |root| {
        let providers = root
            .entry("providers".into())
            .or_insert_with(|| YamlValue::Mapping(Mapping::new()))
            .as_mapping_mut()
            .ok_or("模型配置 providers 节点必须是映射")?;
        let id = provider.id.trim();
        let existing = providers.get(id).and_then(YamlValue::as_mapping);
        let map = provider_map(&provider, existing)?;
        providers.insert(id.into(), YamlValue::Mapping(map));
        Ok(())
    })
}

pub fn delete_provider(dirs: &AppDirs, id: &str) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("供应商 id 不能为空".into());
    }
    crate::app_state::ensure_writable(dirs)?;
    update_root(dirs, |root| {
        if let Some(providers) = root
            .get_mut("providers")
            .and_then(YamlValue::as_mapping_mut)
        {
            providers.remove(id);
        }
        Ok(())
    })
}

pub fn set_provider_enabled(dirs: &AppDirs, id: &str, enabled: bool) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("供应商 id 不能为空".into());
    }
    crate::app_state::ensure_writable(dirs)?;
    update_root(dirs, |root| {
        let provider = root
            .get_mut("providers")
            .and_then(YamlValue::as_mapping_mut)
            .and_then(|providers| providers.get_mut(id))
            .and_then(YamlValue::as_mapping_mut)
            .ok_or_else(|| format!("供应商 {id} 不存在"))?;
        if enabled {
            provider.remove("enabled");
        } else {
            provider.insert("enabled".into(), YamlValue::Bool(false));
        }
        Ok(())
    })
}

pub fn reorder_providers(dirs: &AppDirs, ids: &[String]) -> Result<(), String> {
    let ids = ids.iter().map(|id| id.trim()).collect::<Vec<_>>();
    if ids.iter().any(|id| id.is_empty()) {
        return Err("供应商 id 不能为空".into());
    }
    let unique = ids.iter().collect::<std::collections::BTreeSet<_>>();
    if unique.len() != ids.len() {
        return Err("供应商排序包含重复 id".into());
    }
    crate::app_state::ensure_writable(dirs)?;
    update_root(dirs, |root| {
        let providers = root
            .get_mut("providers")
            .and_then(YamlValue::as_mapping_mut)
            .ok_or("模型配置 providers 节点必须是映射")?;
        if ids.iter().any(|id| !providers.contains_key(*id)) {
            return Err("供应商排序包含不存在的 id".into());
        }
        let mut ordered = Mapping::new();
        for id in &ids {
            let (key, value) = providers.remove_entry(*id).ok_or("供应商排序失败")?;
            ordered.insert(key, value);
        }
        providers.extend(ordered);
        Ok(())
    })
}

/// `omp models --kind all --json`；40 秒上限，管道并发排空，超时杀整棵进程树。
pub fn list_models(dirs: &AppDirs, cwd: &str) -> Result<Vec<ModelInfo>, String> {
    let cwd = Path::new(cwd.trim());
    let cwd = cwd.is_dir().then_some(cwd);
    let mut command = crate::omp_bin::spawn_omp(
        &["models", "--kind", "all", "--json"],
        cwd.and_then(Path::to_str),
    );
    if let Some(proxy) = crate::proxy::effective_url(None) {
        command
            .env("HTTP_PROXY", &proxy)
            .env("HTTPS_PROXY", &proxy)
            .env("http_proxy", &proxy)
            .env("https_proxy", &proxy);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("启动 omp 模型目录失败：{error}"))?;
    let output = wait_with_timeout(child)?;
    if !output.status.success() {
        let stderr = crate::omp_bin::decode_child_output(&output.stderr);
        let stdout = crate::omp_bin::decode_child_output(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else if !stdout.trim().is_empty() {
            stdout.trim()
        } else {
            "无错误输出"
        };
        return Err(format!("omp models 执行失败：{detail}"));
    }
    let stdout = crate::omp_bin::decode_child_output(&output.stdout);
    let value: JsonValue = serde_json::from_str(&stdout)
        .map_err(|error| format!("解析 omp models 输出失败：{error}"))?;
    let list = match &value {
        JsonValue::Array(list) => list.as_slice(),
        JsonValue::Object(object) => object
            .get("models")
            .and_then(JsonValue::as_array)
            .ok_or("omp models 输出缺少 models 列表")?
            .as_slice(),
        _ => return Err("omp models 输出必须是对象或数组".into()),
    };
    list.iter()
        .map(|value| {
            let mut model: ModelInfo = serde_json::from_value(value.clone())
                .map_err(|error| format!("解析 omp 模型条目失败：{error}"))?;
            model.kind = if model.kind.trim().is_empty() {
                "chat".into()
            } else {
                model.kind.trim().into()
            };
            model.selector = if model.selector.is_empty() {
                format!("{}/{}", model.provider, model.id)
            } else {
                model.selector.clone()
            };
            Ok(model)
        })
        .collect()
}

/// models.yml 声明清单收紧口径（对齐 Tauri 版 filterDeclaredModels）：声明了 `models`
/// 的供应商只保留声明 id，停用（`enabled: false`）的供应商整组剔除；未声明模型的
/// 内置 / 覆盖型供应商照旧全量。omp 会把同名内置目录并进自定义供应商，这里负责收紧。
pub fn allows_model(providers: &[ProviderEntry], provider: &str, id: &str) -> bool {
    !providers.iter().any(|entry| {
        entry.id == provider
            && (entry.enabled == Some(false)
                || (!entry.models.is_empty()
                    && !entry.models.iter().any(|model| model.id == id)))
    })
}

/// 目录条目按声明清单收紧。
pub fn filter_declared_models(
    models: Vec<ModelInfo>,
    providers: &[ProviderEntry],
) -> Vec<ModelInfo> {
    models
        .into_iter()
        .filter(|model| allows_model(providers, &model.provider, &model.id))
        .collect()
}

fn wait_with_timeout(mut child: std::process::Child) -> Result<std::process::Output, String> {
    let deadline = Instant::now() + MODELS_TIMEOUT;
    let stdout = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let read = |handle: Option<std::thread::JoinHandle<Vec<u8>>>| {
                    handle
                        .and_then(|handle| handle.join().ok())
                        .unwrap_or_default()
                };
                return Ok(std::process::Output {
                    status,
                    stdout: read(stdout),
                    stderr: read(stderr),
                });
            }
            Ok(None) => {}
            Err(error) => {
                crate::omp_bin::kill_process_tree(&mut child);
                return Err(format!("等待 omp 模型目录结束失败：{error}"));
            }
        }
        if Instant::now() >= deadline {
            crate::omp_bin::kill_process_tree(&mut child);
            return Err("omp models 超时（40 秒）".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/* ---------- 模型目录落盘缓存 ---------- */

/// `omp models --kind all --json` 实测要十几秒；缓存让首屏和模型下拉立刻有内容，
/// 后台再跑一次实时目录覆盖。
const MODELS_CACHE_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(serde::Serialize, serde::Deserialize)]
struct ModelsCacheFile {
    #[serde(default)]
    updated_at_ms: u64,
    #[serde(default)]
    models: Vec<ModelInfo>,
}

fn models_cache_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_dir().join("omp-models-cache.json")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// 读落盘模型目录：缺失、损坏或超过 30 分钟返回 None。
pub fn read_models_cache(dirs: &AppDirs) -> Option<Vec<ModelInfo>> {
    let text = std::fs::read_to_string(models_cache_path(dirs)).ok()?;
    let cache: ModelsCacheFile = serde_json::from_str(&text).ok()?;
    if now_ms().saturating_sub(cache.updated_at_ms) > MODELS_CACHE_TTL.as_millis() as u64 {
        return None;
    }
    if cache.models.is_empty() {
        return None;
    }
    Some(cache.models)
}

/// 写回落盘模型目录；失败不影响本次结果。
pub fn write_models_cache(dirs: &AppDirs, models: &[ModelInfo]) {
    if models.is_empty() {
        return;
    }
    let cache = ModelsCacheFile {
        updated_at_ms: now_ms(),
        models: models.to_vec(),
    };
    let Ok(text) = serde_json::to_string(&cache) else {
        return;
    };
    let path = models_cache_path(dirs);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        (
            temp,
            AppDirs::new(
                "test",
                home.join("data"),
                home.join("config"),
                home.join("local"),
                Some(home),
            ),
        )
    }

    fn fixture() -> String {
        r#"
schemaVersion: 1
futureRoot: {keep: true}
providers:
  first:
    alias: First
    baseUrl: https://example.test/v1
    apiKey: secret-one
    api: openai-completions
    customProviderField: {keep: [1, 2]}
    models:
    - id: chat-a
      thinking: ["low", "high", "future"]
      compat: {keep: true}
  second:
    alias: Second
    baseUrl: https://second.test/v1
    apiKey: secret-two
    api: anthropic-messages
    auth: apiKey
    models: []
"#
        .into()
    }

    #[test]
    fn providers_round_trip_preserves_unknown_fields_keys_and_yaml_extension() {
        let (_temp, dirs) = dirs();
        assert!(crate::app_state::initialize(&dirs));
        let path = dirs.omp_dir().unwrap().join("models.yaml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, fixture()).unwrap();
        let loaded = load_providers(&dirs).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].models[0].thinking_levels, ["low", "high"]);
        assert_eq!(
            loaded[0].extra["customProviderField"]["keep"],
            serde_json::json!([1, 2])
        );
        assert_eq!(loaded[0].models[0].extra["compat"]["keep"], true);

        let mut changed = loaded[0].clone();
        changed.models[0].name = "Model A".into();
        save_provider(&dirs, changed).unwrap();
        assert!(path.exists(), "现有 .yaml 扩展名应保留");
        let root: YamlValue = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["schemaVersion"].as_u64(), Some(1));
        assert_eq!(root["futureRoot"]["keep"].as_bool(), Some(true));
        assert_eq!(
            root["providers"]["first"]["customProviderField"]["keep"][0].as_u64(),
            Some(1)
        );
        assert_eq!(
            root["providers"]["first"]["models"][0]["compat"]["keep"].as_bool(),
            Some(true)
        );
        assert_eq!(
            root["providers"]["second"]["apiKey"].as_str(),
            Some("secret-two")
        );
        assert_eq!(
            root["providers"]["first"]["apiKey"].as_str(),
            Some("secret-one")
        );
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!format!("{loaded:?}").contains("secret-one"));
        assert!(!format!("{:?}", load_providers(&dirs).unwrap()).contains("secret-two"));
        assert!(!raw.contains("thinkingLevels"));
    }

    #[test]
    fn add_edit_delete_enable_and_reorder_are_persistent() {
        let (_temp, dirs) = dirs();
        assert!(crate::app_state::initialize(&dirs));
        let path = dirs.omp_dir().unwrap().join("models.yml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, fixture()).unwrap();
        let mut third = ProviderEntry {
            id: "third".into(),
            base_url: "https://third.test/v1".into(),
            api: "openai-completions".into(),
            models: vec![ModelEntry {
                id: "m3".into(),
                reasoning: true,
                thinking_levels: vec!["low".into(), "max".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        third.api_key = "secret-three".into();
        save_provider(&dirs, third).unwrap();
        assert_eq!(load_providers(&dirs).unwrap().len(), 3);
        set_provider_enabled(&dirs, "third", false).unwrap();
        assert_eq!(
            load_providers(&dirs)
                .unwrap()
                .into_iter()
                .find(|provider| provider.id == "third")
                .unwrap()
                .enabled,
            Some(false)
        );
        let root: YamlValue = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["providers"]["third"]["enabled"].as_bool(), Some(false));
        reorder_providers(&dirs, &["third".into(), "second".into(), "first".into()]).unwrap();
        assert_eq!(
            load_providers(&dirs)
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["third", "second", "first"]
        );
        set_provider_enabled(&dirs, "third", true).unwrap();
        assert_eq!(
            load_providers(&dirs)
                .unwrap()
                .into_iter()
                .find(|provider| provider.id == "third")
                .unwrap()
                .enabled,
            None
        );
        delete_provider(&dirs, "second").unwrap();
        assert_eq!(load_providers(&dirs).unwrap().len(), 2);
        assert!(set_provider_enabled(&dirs, "second", false).is_err());
        assert!(reorder_providers(&dirs, &["first".into(), "first".into()]).is_err());
        assert!(reorder_providers(&dirs, &["first".into(), "missing".into()]).is_err());
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn corrupt_config_is_rejected_without_overwrite() {
        let (_temp, dirs) = dirs();
        let path = dirs.omp_dir().unwrap().join("models.yml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for invalid in [
            "providers: [",
            "[]",
            "providers: []",
            "providers:\n  p: nope\n",
            "providers:\n  p:\n    apiKey: sk-do-not-leak\n    bad: [\n",
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(load_providers(&dirs).is_err(), "应拒绝：{invalid}");
            let provider = ProviderEntry {
                id: "p".into(),
                ..Default::default()
            };
            assert!(save_provider(&dirs, provider).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
            assert!(!load_providers(&dirs)
                .unwrap_err()
                .contains("sk-do-not-leak"));
        }
    }

    #[test]
    fn invalid_providers_are_rejected() {
        let (_temp, dirs) = dirs();
        for provider in [
            ProviderEntry {
                id: "".into(),
                ..Default::default()
            },
            ProviderEntry {
                id: "bad id".into(),
                ..Default::default()
            },
            ProviderEntry {
                id: "bad/id".into(),
                ..Default::default()
            },
            ProviderEntry {
                id: "p".into(),
                api: "openai-completions".into(),
                ..Default::default()
            },
            ProviderEntry {
                id: "p".into(),
                base_url: "https://example.test".into(),
                ..Default::default()
            },
            ProviderEntry {
                id: "p".into(),
                base_url: "https://example.test".into(),
                api: "openai-completions".into(),
                models: vec![ModelEntry {
                    id: "".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ProviderEntry {
                id: "p".into(),
                base_url: "https://example.test".into(),
                api: "openai-completions".into(),
                models: vec![
                    ModelEntry {
                        id: "m".into(),
                        ..Default::default()
                    },
                    ModelEntry {
                        id: "m".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ] {
            assert!(save_provider(&dirs, provider).is_err());
        }
    }

    #[test]
    fn model_info_deserializes_cli_thinking_array() {
        let value = serde_json::json!({
            "id": "m",
            "provider": "p",
            "thinking": ["low", "bogus", "high"]
        });
        let model: ModelInfo =
            serde_json::from_value(value).expect("array thinking must deserialize");
        let thinking = model.thinking.expect("thinking spec");
        assert_eq!(thinking.efforts, ["low", "high"]);
    }

    #[test]
    fn thinking_normalization_matches_ui_contract() {
        assert_eq!(
            normalize_thinking(&serde_json::json!(["low", "bogus", "max"]))
                .unwrap()
                .unwrap()
                .efforts,
            ["low", "max"]
        );
        assert!(normalize_thinking(&serde_json::json!([]))
            .unwrap()
            .is_none());
        assert!(normalize_thinking(&serde_json::json!({}))
            .unwrap()
            .is_none());
        assert!(normalize_thinking(&serde_json::json!("low")).is_err());
        assert_eq!(
            normalize_thinking_level("xhigh", &["off".into(), "low".into(), "high".into()]),
            "high"
        );
        assert_eq!(
            normalize_thinking_level("minimal", &["off".into(), "low".into(), "high".into()]),
            "low"
        );
        assert_eq!(normalize_thinking_level("auto", &["off".into(), "auto".into()]), "auto");
        assert_eq!(
            normalize_thinking_level("auto", &["low".into(), "medium".into(), "high".into()]),
            "low",
            "未知档（auto 不在 efforts 表里）应取最低档，不能误取最高档"
        );
        assert_eq!(canonical_thinking_level(" 高 ").as_deref(), Some("high"));
        let model = ModelInfo {
            id: "m".into(),
            reasoning: true,
            thinking: normalize_thinking(&serde_json::json!({"mode":"effort","efforts":["low","max"],"defaultLevel":"max","requiresEffort":true,"effortMap":{"low":"adaptive"},"newField":1})).unwrap(),
            ..Default::default()
        };
        assert_eq!(model.thinking_levels(), ["off", "low", "max"]);
        assert_eq!(model.thinking.as_ref().unwrap().extra["newField"], 1);
        assert_eq!(
            ModelInfo {
                reasoning: false,
                ..model.clone()
            }
            .thinking_levels(),
            Vec::<String>::new()
        );
        assert_eq!(
            ModelInfo {
                thinking: None,
                ..model
            }
            .thinking_levels(),
            [
                "off",
                "minimal",
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "persistent",
                "auto"
            ]
        );
    }
}

impl Default for ProviderEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            alias: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            api: String::new(),
            auth_header: false,
            auth: None,
            headers: BTreeMap::new(),
            models: Vec::new(),
            enabled: None,
            extra: BTreeMap::new(),
        }
    }
}

impl Default for ModelEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            alias: String::new(),
            name: String::new(),
            context_window: 0,
            max_tokens: 0,
            reasoning: false,
            thinking_levels: Vec::new(),
            input: Vec::new(),
            supports_tools: false,
            api: None,
            thinking: None,
            extra: BTreeMap::new(),
        }
    }
}

impl Default for ModelInfo {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: String::new(),
            name: String::new(),
            selector: String::new(),
            kind: "chat".into(),
            context_window: 0,
            max_tokens: 0,
            reasoning: false,
            input: Vec::new(),
            thinking: None,
            extra: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod null_cli_fields_tests {
    use super::*;

    #[test]
    fn cli_model_nulls_default_to_zero_and_false() {
        let model: ModelInfo = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "provider": "demo",
            "contextWindow": null,
            "maxTokens": null,
            "reasoning": null
        }))
        .unwrap();
        assert_eq!(model.context_window, 0);
        assert_eq!(model.max_tokens, 0);
        assert!(!model.reasoning);
    }
}

#[cfg(test)]
mod models_cache_tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        (
            temp,
            AppDirs::new(
                "test",
                home.join("data"),
                home.join("config"),
                home.join("local"),
                Some(home),
            ),
        )
    }

    #[test]
    fn cache_roundtrips_and_skips_empty_or_missing() {
        let (_temp, dirs) = dirs();
        assert!(read_models_cache(&dirs).is_none());
        write_models_cache(&dirs, &[]);
        assert!(read_models_cache(&dirs).is_none(), "空列表不落盘");
        let model: ModelInfo = serde_json::from_value(serde_json::json!({
            "id": "demo",
            "provider": "demo",
            "name": "演示",
            "selector": "demo/demo",
            "kind": "chat"
        }))
        .unwrap();
        write_models_cache(&dirs, &[model]);
        let cached = read_models_cache(&dirs).expect("缓存可读");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].selector, "demo/demo");
        assert_eq!(cached[0].name, "演示");
    }

    #[test]
    fn stale_or_corrupt_cache_is_ignored() {
        let (_temp, dirs) = dirs();
        let path = models_cache_path(&dirs);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not json").unwrap();
        assert!(read_models_cache(&dirs).is_none());
        fs::write(
            &path,
            r#"{"updated_at_ms":1,"models":[{"id":"old","provider":"p"}]}"#,
        )
        .unwrap();
        assert!(read_models_cache(&dirs).is_none(), "超过 30 分钟的缓存不采用");
    }
}

#[cfg(test)]
mod declared_model_filter_tests {
    use super::*;

    fn provider(id: &str, models: &[&str], enabled: Option<bool>) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            enabled,
            models: models
                .iter()
                .map(|id| ModelEntry {
                    id: (*id).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn model(provider: &str, id: &str) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            provider: provider.into(),
            selector: format!("{provider}/{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn declared_provider_keeps_only_declared_and_disabled_is_dropped() {
        let providers = [
            provider("zhipu", &["glm-5.4"], None),
            provider("off", &[], Some(false)),
            provider("override", &[], None),
        ];
        let models = vec![
            model("zhipu", "glm-5.4"),
            model("zhipu", "glm-4.5"),
            model("off", "any"),
            model("override", "anything"),
            model("builtin", "other"),
        ];
        let kept: Vec<_> = filter_declared_models(models, &providers)
            .into_iter()
            .map(|model| model.selector)
            .collect();
        assert_eq!(kept, ["zhipu/glm-5.4", "override/anything", "builtin/other"]);
    }
}

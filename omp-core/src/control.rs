//! 应用自有控制接口：能力目录、权限判定、审计、服务发现与模型提示。
//! 界面与模型共用这里的能力定义；具体执行由宿主 `ControlHost` 提供。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::app_control::{self, AppControlSettings, AuditEntry};
use crate::file_storage;
use crate::host::AppDirs;

pub const PROTOCOL_VERSION: u32 = 1;
pub const SERVICE_FILE: &str = "app-control-service.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
    Admin,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
            Access::Admin => "admin",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSpec {
    pub name: String,
    pub kind: String,
    pub required: bool,
    pub description: String,
    #[serde(default)]
    pub sensitive: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub name: String,
    pub summary: String,
    pub access: Access,
    pub confirmation: bool,
    pub available: bool,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
    #[serde(default)]
    pub params: Vec<ParamSpec>,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub example: Value,
    /// sync：同步返回；job：先返回作业号，再通过 control.jobs.* 查询。
    #[serde(default = "default_execution")]
    pub execution: String,
}

fn default_execution() -> String {
    "sync".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub protocol_version: u32,
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

/// 完整能力目录：保留既有 48 个主窗动作，并补充模型、定时任务、流程和发现能力。
/// 唯一数据源为仓库 `docs/app-control/capabilities.json`，由门禁校验并由界面/模型共用。
pub fn capabilities() -> Vec<Capability> {
    match serde_json::from_str(include_str!("../../docs/app-control/capabilities.json")) {
        Ok(list) => list,
        Err(error) => {
            log::error!("应用控制能力目录 JSON 无效：{error}");
            Vec::new()
        }
    }
}

pub fn capability(name: &str) -> Option<Capability> {
    capabilities().into_iter().find(|item| item.name == name)
}

/// 模型调用前权限判定；关闭控制、只读模式与管理员门槛都在这里生效。
pub fn authorize(action: &str, settings: &AppControlSettings) -> Result<Capability, String> {
    let item = capability(action).ok_or_else(|| format!("未知能力：{action}"))?;
    if !settings.enabled {
        return Err("应用控制已关闭".into());
    }
    if !item.available {
        return Err(format!("能力暂不可用：{action}"));
    }
    match item.access {
        Access::Read => {}
        Access::Write if !settings.write_enabled => return Err("应用控制只读模式，禁止写入".into()),
        Access::Write => {}
        Access::Admin if !settings.write_enabled => {
            return Err("应用控制只读模式，禁止写入".into())
        }
        Access::Admin if !settings.admin_enabled => {
            return Err("应用控制未开启管理员权限，禁止高风险操作".into())
        }
        Access::Admin => {}
    }
    Ok(item)
}

pub fn redact_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let lower = key.to_ascii_lowercase();
                    let secret = [
                        "apikey",
                        "api_key",
                        "api-key",
                        "token",
                        "secret",
                        "password",
                        "authorization",
                        "credential",
                        "bearer",
                    ]
                    .iter()
                    .any(|needle| lower.contains(needle));
                    (key.clone(), if secret { json!("[REDACTED]") } else { redact_value(value) })
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        other => other.clone(),
    }
}

pub fn record_audit(
    dirs: &AppDirs,
    tab_id: &str,
    action: &str,
    access: Access,
    args: &Value,
    outcome: &str,
    error: Option<&str>,
    duration_ms: u64,
) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default();
    let entry = AuditEntry {
        ts,
        tab_id: tab_id.into(),
        action: action.into(),
        risk: access.as_str().into(),
        outcome: outcome.into(),
        error: error.map(str::to_owned),
        args: Some(redact_value(args)),
        duration_ms: Some(duration_ms),
    };
    if let Err(err) = app_control::append_audit(dirs, entry) {
        log::warn!("写入应用控制审计失败 action={action}: {err}");
    }
}

pub fn service_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file(SERVICE_FILE)
}

pub fn write_service(dirs: &AppDirs, info: &ServiceInfo) -> Result<(), String> {
    let path = service_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建控制服务目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(info).map_err(|e| format!("序列化控制服务失败：{e}"))?;
    file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|e| format!("写入控制服务失败：{e}"))?;
    Ok(())
}

pub fn read_service(dirs: &AppDirs) -> Result<ServiceInfo, String> {
    let text = std::fs::read_to_string(service_path(dirs))
        .map_err(|_| "未找到运行中的应用控制服务，请先启动 OMP Desktop".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("解析控制服务文件失败：{e}"))
}

pub fn remove_service(dirs: &AppDirs) {
    let _ = std::fs::remove_file(service_path(dirs));
}

/// 发现文件里的 pid 是否仍在运行：崩溃/强杀残留的服务文件不能阻止冷启动。
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        if pid == 0 {
            return false;
        }
        // SAFETY: handle 只在本函数内查询并关闭，不共享不保留。
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return GetLastError() != ERROR_INVALID_PARAMETER;
            }
            let mut code = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == 259
        }
    }
    #[cfg(not(windows))]
    {
        pid != 0 && std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn capabilities_json() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": capabilities(),
    })
}

pub fn capabilities_markdown() -> String {
    let mut out = String::from("# GPUI 应用控制能力目录\n\n> 与 `omp-core/src/control.rs` 的 `capabilities()` 保持同步，由 `scripts/check-app-control.mjs` 校验。\n\n| 能力 | 权限 | 需确认 | 状态 | 说明 |\n|---|---|---|---|---|\n");
    for item in capabilities() {
        let status = if item.available { "可用" } else { "不可用" };
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} |\n",
            item.name,
            item.access.as_str(),
            if item.confirmation { "是" } else { "否" },
            status,
            item.summary
        ));
    }
    out
}

pub fn skill_markdown() -> String {
    let mut out = String::from(
        "---\nname: omp-desktop-control\ndescription: 通过本机应用控制接口操作 OMP Desktop 的模型、外观、定时任务和流程库。\n---\n\n# OMP Desktop 控制\n\n需要操作桌面应用能力时，先读取能力目录，再调用主程序隐藏子命令 `control --action <能力> --args '<JSON参数>'`。不要直接编辑配置文件，不要读取或输出密钥。\n\n- 先执行 `control --action control.capabilities` 确认能力和可用状态。\n- 写入成功以命令返回结果为准；需要确认的操作会弹出桌面确认框，用户拒绝时停止重试。\n- `admin` 能力默认关闭，仅用户可在界面开启；普通模型不得修改控制权限或清理审计。\n- 批量操作前逐项校验；失败时报告真实错误，不伪造成功。\n\n## 能力\n\n",
    );
    for item in capabilities() {
        if item.available {
            out.push_str(&format!(
                "- `{}`（{}）：{}\n",
                item.name,
                item.access.as_str(),
                item.summary
            ));
        }
    }
    out
}

/// 把模型技能文档写入 omp 技能目录，返回路径；内容未变不重写，避免每次启动都落一次盘。
pub fn install_skill(dirs: &AppDirs) -> Result<PathBuf, String> {
    let root = dirs.omp_dir()?.join("skills").join("omp-desktop-control");
    let path = root.join("SKILL.md");
    let content = skill_markdown();
    if std::fs::read_to_string(&path).ok().as_deref() == Some(content.as_str()) {
        return Ok(path);
    }
    std::fs::create_dir_all(&root).map_err(|e| format!("创建控制技能目录失败：{e}"))?;
    std::fs::write(&path, content).map_err(|e| format!("写入控制技能失败：{e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_ui_actions::APP_UI_ACTIONS;

    #[test]
    fn 默认权限拒绝管理员但允许只读() {
        let settings = AppControlSettings::default();
        assert!(authorize("settings.get", &settings).is_ok());
        assert!(authorize("settings.patch", &settings).is_ok());
        assert!(authorize("models.providers.delete", &settings).is_err());
    }

    #[test]
    fn 关闭与只读设置生效() {
        let mut settings = AppControlSettings::default();
        settings.enabled = false;
        assert!(authorize("settings.get", &settings).is_err());
        settings.enabled = true;
        settings.write_enabled = false;
        assert!(authorize("settings.patch", &settings).is_err());
        settings.admin_enabled = true;
        assert!(
            authorize("flows.run_entry", &settings).is_err(),
            "只读模式也必须拒绝 admin 能力"
        );
    }

    #[test]
    fn 目录保留全部既有动作并补充新能力() {
        let caps = capabilities();
        for action in APP_UI_ACTIONS {
            assert!(caps.iter().any(|item| item.name == action), "缺少 {action}");
        }
        assert!(caps.iter().any(|item| item.name == "models.providers.save"));
        assert!(caps.iter().any(|item| item.name == "schedules.save"));
        assert!(caps.iter().any(|item| item.name == "flows.save"));
    }

    #[test]
    fn 审计参数脱敏() {
        let value = json!({"apiKey": "sk-secret", "nested": {"token": "abc"}, "name": "ok"});
        assert_eq!(
            redact_value(&value),
            json!({"apiKey": "[REDACTED]", "nested": {"token": "[REDACTED]"}, "name": "ok"})
        );
    }

    #[test]
    fn 高风险动作必须确认且受管理员门槛限制() {
        let item = capability("flows.run_entry").unwrap();
        assert_eq!(item.access, Access::Admin);
        assert!(item.confirmation);
        assert_eq!(capability("settings.get").unwrap().access, Access::Read);
        assert_eq!(capability("settings.patch").unwrap().access, Access::Write);
        assert!(!capability("settings.patch").unwrap().confirmation);
        assert!(capability("sessions.queue.clear").unwrap().confirmation);
        let mut settings = AppControlSettings::default();
        assert!(authorize("flows.run_entry", &settings).is_err());
        settings.admin_enabled = true;
        assert!(authorize("flows.run_entry", &settings).is_ok());
    }

    #[test]
    fn 能力文档覆盖全部目录且技能提示正确命令() {
        let markdown = capabilities_markdown();
        for item in capabilities() {
            assert!(markdown.contains(&format!("`{}`", item.name)), "缺少 {}", item.name);
        }
        let skill = skill_markdown();
        assert!(skill.contains("control --action <能力> --args '<JSON参数>'"));
        assert!(!skill.contains("control call"));
    }

    #[test]
    fn 新能力元数据完整且全部可检索() {
        let expected = [
            "control.capabilities",
            "control.status",
            "control.audit.list",
            "control.jobs.list",
            "control.jobs.get",
            "control.jobs.cancel",
            "control.batch",
            "control.trash.list",
            "control.trash.restore",
            "control.trash.purge",
            "models.providers.list",
            "models.providers.get",
            "models.providers.save",
            "models.providers.delete",
            "models.providers.set_enabled",
            "models.providers.reorder",
            "schedules.list",
            "schedules.save",
            "schedules.delete",
            "schedules.set_enabled",
            "schedules.run",
            "idle_tasks.save",
            "idle_tasks.delete",
            "idle_tasks.run",
            "flows.list",
            "flows.save",
            "flows.delete",
        ];
        let caps = capabilities();
        for name in expected {
            let item = caps
                .iter()
                .find(|item| item.name == name)
                .unwrap_or_else(|| panic!("缺少能力 {name}"));
            assert!(!item.summary.trim().is_empty(), "{name} 缺少说明");
            assert!(!item.result.trim().is_empty(), "{name} 缺少返回说明");
            assert!(item.example.is_object(), "{name} 示例必须是对象");
            assert!(
                item.execution == "sync" || item.execution == "job",
                "{name} 执行方式非法"
            );
            if item.available {
                assert!(item.unavailable_reason.is_none(), "{name} 可用但带不可用原因");
            }
            let mut names = std::collections::BTreeSet::new();
            for param in &item.params {
                assert!(names.insert(param.name.clone()), "{name} 参数重复：{}", param.name);
                assert!(!param.description.trim().is_empty(), "{name} 参数缺少说明");
            }
            if matches!(name, "models.providers.save" | "schedules.save" | "flows.save") {
                assert!(!item.params.is_empty(), "{name} 缺少参数声明");
            }
        }
        let mut all = std::collections::BTreeSet::new();
        for item in &caps {
            assert!(all.insert(item.name.clone()), "能力重复：{}", item.name);
            assert!(!item.summary.trim().is_empty(), "{} 缺少说明", item.name);
            assert!(!item.result.trim().is_empty(), "{} 缺少返回说明", item.name);
            assert!(
                item.execution == "sync" || item.execution == "job",
                "{} 执行方式非法",
                item.name
            );
        }
    }

    #[test]
    fn 发现文件与技能文件可读写() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let info = ServiceInfo {
            protocol_version: PROTOCOL_VERSION,
            port: 43210,
            token: "token".into(),
            pid: 7,
        };
        write_service(&dirs, &info).unwrap();
        assert_eq!(read_service(&dirs).unwrap().port, 43210);
        let path = install_skill(&dirs).unwrap();
        assert!(path.ends_with("skills/omp-desktop-control/SKILL.md"));
        assert!(std::fs::read_to_string(path).unwrap().contains("omp-desktop-control"));
    }

    #[test]
    fn pid_alive_checks_current_and_dead_pids() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
    }
}

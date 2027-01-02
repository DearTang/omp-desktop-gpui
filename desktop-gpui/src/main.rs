#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

use my_gpui_kit::{
    px, AppContext as _, TaskExt as _, WindowBackgroundAppearance, WindowDecorations,
};

/// 主窗口初始尺寸（对齐 Tauri 版 `MAIN_WINDOW_WIDTH` / `MAIN_WINDOW_HEIGHT`）。
const MAIN_WINDOW_WIDTH: f32 = 1300.0;
const MAIN_WINDOW_HEIGHT: f32 = 800.0;

struct WriterRelease(omp_core::host::AppDirs);

impl Drop for WriterRelease {
    fn drop(&mut self) {
        omp_core::app_state::release_writer(&self.0);
    }
}

fn set_secret_path(root: &mut serde_json::Value, path: &str, secret: String) -> Result<(), String> {
    let parts: Vec<&str> = path.split('.').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        return Err("密钥路径不能为空".into());
    }
    if !root.is_object() {
        *root = serde_json::json!({});
    }
    let mut current = root;
    for part in &parts[..parts.len() - 1] {
        if !current.get(*part).is_some_and(serde_json::Value::is_object) {
            current[*part] = serde_json::json!({});
        }
        let Some(next) = current.get_mut(*part) else {
            return Err(format!("密钥路径无法写入：{part}"));
        };
        current = next;
    }
    current[parts[parts.len() - 1]] = serde_json::Value::String(secret);
    Ok(())
}

fn read_stdin_line() -> Result<String, String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|error| format!("读取标准输入失败：{error}"))?;
    let value = line.trim_end_matches(['\r', '\n']).to_string();
    if value.is_empty() {
        return Err("标准输入未提供密钥".into());
    }
    Ok(value)
}

fn call_with_cold_start(
    dirs: &omp_core::host::AppDirs,
    request: omp_core::control_http::CallRequest,
    auto_start: bool,
    timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    match omp_core::control_http::call_remote(dirs, request.clone()) {
        Ok(result) => Ok(result),
        Err(first) => {
            if !auto_start {
                return Err(first);
            }
            // 服务文件还在但 pid 已死（崩溃/强杀残留）：清掉发现文件后冷启动，
            // 否则会一直报连接失败直到手动删除文件。
            if let Ok(info) = omp_core::control::read_service(dirs) {
                if omp_core::control::pid_alive(info.pid) {
                    return Err(first);
                }
                omp_core::control::remove_service(dirs);
            }
            let executable = std::env::current_exe()
                .map_err(|error| format!("无法定位应用可执行文件：{error}"))?;
            std::process::Command::new(executable)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|error| format!("冷启动应用失败：{error}"))?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
            loop {
                if std::time::Instant::now() > deadline {
                    return Err(format!("等待应用启动超时（{timeout_secs}s）：{first}"));
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                let health = omp_core::control_http::CallRequest {
                    action: "control.status".into(),
                    args: serde_json::json!({}),
                    tab_id: None,
                    version: omp_core::control::PROTOCOL_VERSION,
                };
                if omp_core::control_http::call_remote(dirs, health).is_ok() {
                    break;
                }
            }
            omp_core::control_http::call_remote(dirs, request)
        }
    }
}

fn wait_for_job(
    dirs: &omp_core::host::AppDirs,
    initial: serde_json::Value,
    auto_start: bool,
    timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    let Some(job_id) = initial.get("jobId").and_then(serde_json::Value::as_str) else {
        return Ok(initial);
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    loop {
        let request = omp_core::control_http::CallRequest {
            action: "control.jobs.get".into(),
            args: serde_json::json!({ "id": job_id }),
            tab_id: None,
            version: omp_core::control::PROTOCOL_VERSION,
        };
        let job = call_with_cold_start(dirs, request, auto_start, 20)?;
        match job.get("status").and_then(serde_json::Value::as_str) {
            Some("succeeded") => return Ok(job),
            Some("failed") | Some("cancelled") => {
                let error = job
                    .get("error")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("作业失败");
                return Err(error.to_string());
            }
            _ => {}
        }
        if std::time::Instant::now() > deadline {
            return Err(format!("等待作业 {job_id} 超时（{timeout_secs}s）"));
        }
        // 轮询读动作也会写审计；1 秒间隔避免把审计文件刷爆。
        std::thread::sleep(std::time::Duration::from_millis(1000));
    }
}

/// MCP stdio 入口：`control mcp [--no-start]`，按行收发 JSON-RPC，转发到运行中的桌面实例。
fn run_control_mcp(extra: &[String]) -> i32 {
    use std::io::{BufRead as _, Write as _};
    let auto_start = !extra.iter().any(|arg| arg == "--no-start");
    let dirs = match omp_core::host::AppDirs::from_env(desktop_gpui::APP_IDENTIFIER) {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<serde_json::Value>(trimmed) {
            Ok(request) => omp_core::control_mcp::handle_request(
                &request,
                desktop_gpui::APP_VERSION,
                &mut |action, args| {
                    let tab_id = args
                        .get("tabId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    let request = omp_core::control_http::CallRequest {
                        action: action.to_string(),
                        args,
                        tab_id,
                        version: omp_core::control::PROTOCOL_VERSION,
                    };
                    call_with_cold_start(&dirs, request, auto_start, 20)
                },
            ),
            Err(error) => Some(omp_core::control_mcp::parse_error_response(&format!(
                "解析 JSON-RPC 失败：{error}"
            ))),
        };
        if let Some(response) = response {
            if writeln!(stdout, "{response}").is_err() || stdout.flush().is_err() {
                break;
            }
        }
    }
    0
}

fn run_control_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("control") {
        return None;
    }
    if args.get(1).map(String::as_str) == Some("mcp") {
        return Some(run_control_mcp(&args[2..]));
    }
    let mut action = String::new();
    let mut payload = serde_json::json!({});
    let mut tab_id = None;
    let mut secrets: Vec<String> = Vec::new();
    let mut wait = false;
    let mut auto_start = true;
    let mut timeout_secs: u64 = 120;
    let mut index = 1;
    let mut job_command: Option<String> = None;
    let mut job_id: Option<String> = None;
    while index < args.len() {
        match args[index].as_str() {
            "--action" | "-a" => {
                index += 1;
                action = args.get(index).cloned().unwrap_or_default();
            }
            "--args" | "-d" => {
                index += 1;
                let raw = args.get(index).cloned().unwrap_or_default();
                let parsed = if raw == "-" {
                    let mut text = String::new();
                    if let Err(error) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text) {
                        println!("{}", serde_json::json!({"ok": false, "error": format!("读取标准输入失败：{error}")}));
                        return Some(2);
                    }
                    serde_json::from_str(&text)
                } else {
                    serde_json::from_str(&raw)
                };
                match parsed {
                    Ok(value) => payload = value,
                    Err(error) => {
                        println!("{}", serde_json::json!({"ok": false, "error": format!("参数不是合法 JSON：{error}")}));
                        return Some(2);
                    }
                }
            }
            "--stdin-secret" => {
                index += 1;
                let path = args.get(index).cloned().unwrap_or_default();
                if path.trim().is_empty() {
                    println!("{}", serde_json::json!({"ok": false, "error": "缺少密钥字段路径"}));
                    return Some(2);
                }
                secrets.push(path);
            }
            "--tab-id" => {
                index += 1;
                tab_id = args.get(index).cloned().filter(|value| !value.is_empty());
            }
            "--wait" => wait = true,
            "--no-start" => auto_start = false,
            "--timeout" => {
                index += 1;
                timeout_secs = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(120);
            }
            "--help" | "-h" => {
                println!("用法：control --action <动作> [--args '<JSON>'|--args -] [--tab-id <会话ID>] [--stdin-secret <字段路径>]... [--wait] [--timeout 秒] [--no-start]");
                println!("      control jobs list|get <作业ID>|cancel <作业ID>");
                println!("      control mcp [--no-start]   # MCP stdio 服务：把能力目录暴露为 omp_* 工具");
                println!("示例：control --action control.capabilities");
                println!("示例：echo sk-xxx | control --action models.providers.save --args '{{\"provider\":{{\"id\":\"openai\",\"apiKey\":\"\"}}}}' --stdin-secret provider.apiKey");
                return Some(0);
            }
            other if other == "jobs" && action.is_empty() && job_command.is_none() => {
                index += 1;
                job_command = args.get(index).cloned();
                if job_command.as_deref() == Some("get") || job_command.as_deref() == Some("cancel") {
                    index += 1;
                    job_id = args.get(index).cloned();
                }
            }
            other if action.is_empty() && !other.starts_with('-') => action = other.to_string(),
            other => {
                println!("{}", serde_json::json!({"ok": false, "error": format!("未知参数：{other}")}));
                return Some(2);
            }
        }
        index += 1;
    }
    if let Some(sub) = job_command {
        match sub.as_str() {
            "list" => action = "control.jobs.list".into(),
            "get" => {
                let Some(id) = job_id else {
                    println!("{}", serde_json::json!({"ok": false, "error": "缺少作业 ID"}));
                    return Some(2);
                };
                action = "control.jobs.get".into();
                payload = serde_json::json!({ "id": id });
            }
            "cancel" => {
                let Some(id) = job_id else {
                    println!("{}", serde_json::json!({"ok": false, "error": "缺少作业 ID"}));
                    return Some(2);
                };
                action = "control.jobs.cancel".into();
                payload = serde_json::json!({ "id": id });
            }
            other => {
                println!("{}", serde_json::json!({"ok": false, "error": format!("未知作业子命令：{other}")}));
                return Some(2);
            }
        }
    }
    if action.trim().is_empty() {
        println!("{}", serde_json::json!({"ok": false, "error": "缺少 --action"}));
        return Some(2);
    }
    for path in &secrets {
        let secret = match read_stdin_line() {
            Ok(secret) => secret,
            Err(error) => {
                println!("{}", serde_json::json!({"ok": false, "error": error}));
                return Some(2);
            }
        };
        if let Err(error) = set_secret_path(&mut payload, path, secret) {
            println!("{}", serde_json::json!({"ok": false, "error": error}));
            return Some(2);
        }
    }
    let dirs = match omp_core::host::AppDirs::from_env(desktop_gpui::APP_IDENTIFIER) {
        Ok(dirs) => dirs,
        Err(error) => {
            println!("{}", serde_json::json!({"ok": false, "error": error}));
            return Some(2);
        }
    };
    let request = omp_core::control_http::CallRequest {
        action,
        args: payload,
        tab_id,
        version: omp_core::control::PROTOCOL_VERSION,
    };
    let result = call_with_cold_start(&dirs, request, auto_start, 20);
    let result = match result {
        Ok(value) if wait => wait_for_job(&dirs, value, auto_start, timeout_secs),
        other => other,
    };
    let code = match result {
        Ok(result) => {
            println!("{}", serde_json::json!({"ok": true, "result": result}));
            0
        }
        Err(error) => {
            println!("{}", serde_json::json!({"ok": false, "error": error}));
            1
        }
    };
    Some(code)
}

#[cfg(windows)]
fn suppress_child_error_dialogs() {
    // 系统内存耗尽时 git/omp 等子进程加载失败会弹 0xc0000142/0xc000012d 模态框并挂起；
    // 设置进程错误模式（子进程继承）让加载失败静默以退出码返回，不再冻结界面。
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(
            windows_sys::Win32::System::Diagnostics::Debug::SEM_FAILCRITICALERRORS
                | windows_sys::Win32::System::Diagnostics::Debug::SEM_NOGPFAULTERRORBOX
                | windows_sys::Win32::System::Diagnostics::Debug::SEM_NOOPENFILEERRORBOX,
        );
    }
}

#[cfg(not(windows))]
fn suppress_child_error_dialogs() {}

fn main() {
    #[cfg(not(windows))]
    {
        eprintln!("当前平台不支持：OMP Desktop GPUI 仅支持 Windows（x86_64-pc-windows-msvc）");
        std::process::exit(1);
    }
    suppress_child_error_dialogs();
    if let Some(code) = run_control_cli() {
        std::process::exit(code);
    }
    // 单实例：已有实例在运行时唤起其主窗口后直接退出，避免第二个进程进入只读模式。
    let Some(_instance_guard) = desktop_gpui::single_instance::acquire() else {
        return;
    };
    let dirs = match omp_core::host::AppDirs::from_env(desktop_gpui::APP_IDENTIFIER) {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("启动失败：{error}");
            std::process::exit(1);
        }
    };
    // 日志必须先于 install_runtime：否则启动链里的同步/代理/桥接日志在 logger 安装前全部丢失。
    let log_t0 = std::time::Instant::now();
    desktop_gpui::logging::init(dirs.clone());
    log::info!("启动计时：logging::init {}ms", log_t0.elapsed().as_millis());
    let runtime_t0 = std::time::Instant::now();
    desktop_gpui::install_runtime(dirs.clone());
    log::info!("启动计时：install_runtime {}ms", runtime_t0.elapsed().as_millis());
    let prewarm_t0 = std::time::Instant::now();
    omp_core::engine_caps::prewarm();
    log::info!("启动计时：engine_caps::prewarm {}ms", prewarm_t0.elapsed().as_millis());
    let _writer_release = WriterRelease(dirs);

    my_gpui_kit::application().run(|cx| {
        let init_t0 = std::time::Instant::now();
        my_gpui_kit::init(cx);
        // 右上角卡片避开 44px 标题栏（最小化/最大化/关闭按钮），落在标题栏下方。
        my_gpui_kit::services::set_overlay_inset(cx, 44.0 + 12.0, 16.0);
        // MyUI `FileTree` 与 kit 内置 lucide `list-tree` 同一几何，对齐 ompDesktop 侧栏/副窗图标。
        my_gpui_kit::icons::register_icon(cx, "FileTree", "icons/list-tree.svg");
        desktop_gpui::file_dialog_backend::install(cx);
        // Idle carets must not keep the native window painting twice a second.
        my_gpui_kit::base::Theme::global_mut(cx).cursor_blink =
            my_gpui_kit::base::input::CursorBlink::steady();
        log::info!("启动计时：kit init+icons+dialog {}ms", init_t0.elapsed().as_millis());
        let probe_t0 = std::time::Instant::now();
        let status = desktop_gpui::state::StatusSnapshot::probe_fast();
        log::info!("启动计时：probe_fast {}ms", probe_t0.elapsed().as_millis());
        let geometry = my_gpui_shell::WindowGeometryStore::new(
            omp_core::host::host().dirs().data_file("gpui-windows.json"),
        );
        let fallback = my_gpui_kit::Bounds::centered(
            None,
            my_gpui_kit::size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT)),
            cx,
        );
        let mut bounds = geometry.restore_bounds(cx, "main", fallback, px(80.0));
        // 对齐 Tauri 版：屏幕放不下初始尺寸时直接最大化铺满（已保存的最大化态保持不动）。
        let display_too_small = cx
            .primary_display()
            .or_else(|| cx.displays().into_iter().next())
            .is_some_and(|display| {
                let visible = display.visible_bounds();
                visible.size.width < px(MAIN_WINDOW_WIDTH)
                    || visible.size.height < px(MAIN_WINDOW_HEIGHT)
            });
        if display_too_small {
            if let my_gpui_kit::WindowBounds::Windowed(window_bounds) = bounds {
                bounds = my_gpui_kit::WindowBounds::Maximized(window_bounds);
            }
        }
        let options = my_gpui_kit::WindowOptions {
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_bounds: Some(bounds),
            window_background: WindowBackgroundAppearance::Opaque,
            // 对齐 Tauri 版 tauri.conf.json 的 minWidth / minHeight。
            window_min_size: Some(my_gpui_kit::size(px(960.0), px(600.0))),
            app_id: Some(desktop_gpui::APP_IDENTIFIER.to_string()),
            ..Default::default()
        };
        let window_t0 = std::time::Instant::now();
        let window = my_gpui_kit::open_window(options, cx, |window, cx| {
            // 标题在首帧前就设置好：单实例唤起按标题查找主窗口时不必等定时器。
            window.set_window_title(desktop_gpui::APP_TITLE);
            // 对齐 Tauri 版主窗口关闭语义：关闭只隐藏到托盘，托盘「退出」才结束进程。
            window.on_window_should_close(cx, |window, _cx| {
                !desktop_gpui::window_host::hide_to_tray(window)
            });
            let app_t0 = std::time::Instant::now();
            let view = cx.new(|cx| desktop_gpui::OmpDesktopApp::new(window, cx, status));
            log::info!("启动计时：OmpDesktopApp::new {}ms", app_t0.elapsed().as_millis());
            let main = window.window_handle();
            let tray_t0 = std::time::Instant::now();
            view.update(cx, |app, cx| {
                app.observe_geometry(window, cx);
                app.install_tray(main.into(), cx);
            });
            log::info!("启动计时：observe_geometry+install_tray {}ms", tray_t0.elapsed().as_millis());
            // 窗口先出来，再在后台补一次完整版本探测（`omp --version` ~1s）：
            // 延后 3s 避开首帧、预热会话和 `omp --help` 的冷启动高峰；
            // 落盘缓存未过期时快路径已写入内存缓存，这里直接复用、不起子进程。
            let refresh_view = view.clone();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(3000))
                    .await;
                let probe_t0 = std::time::Instant::now();
                let status = cx
                    .background_executor()
                    .spawn(async move { desktop_gpui::StatusSnapshot::probe() })
                    .await;
                log::info!("启动计时：后台 probe {}ms", probe_t0.elapsed().as_millis());
                let _ = refresh_view.update(cx, |app, cx| app.apply_status(status, cx));
            })
            .detach();
            view
        });
        log::info!("启动计时：open_window 返回 {}ms", window_t0.elapsed().as_millis());
        window.detach_and_log_err(cx);
    });
    if let Some(sink) = omp_core::host::telemetry() {
        sink.shutdown();
    }
    desktop_gpui::logging::shutdown();
}


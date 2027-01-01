use std::path::{Path, PathBuf};

include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/build_env.rs"));

/// 应用版本唯一来源是 desktop-gpui/Cargo.toml 的 package.version。
fn app_version(repo_root: &Path) -> String {
    let manifest = repo_root.join("desktop-gpui/Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap_or_default();
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package {
            if let Some(value) = line
                .strip_prefix("version = \"")
                .and_then(|value| value.strip_suffix('"'))
            {
                return value.to_string();
            }
        }
    }
    env!("CARGO_PKG_VERSION").to_string()
}

fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    for key in TELEMETRY_KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }
    println!("cargo:rerun-if-env-changed=OMP_BUILD_CHANNEL");
    println!("cargo:rerun-if-env-changed=BUILD_ID");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let local_file = repo_root.join(TELEMETRY_LOCAL_FILE);
    // 无论文件初始是否存在都注册监控：之后新建本地文件才能触发重跑 build.rs。
    println!("cargo:rerun-if-changed={}", local_file.display());
    let local = match std::fs::read_to_string(&local_file) {
        Ok(text) => parse_env_file(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("failed to read {}: {error}", local_file.display()),
    };
    let settings = telemetry_settings(&local);
    let value = |key: &str| {
        settings
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let ca_value = value("OMP_TELEMETRY_CA_PATH");
    let ca_path = (!ca_value.trim().is_empty()).then(|| {
        let path = PathBuf::from(ca_value.trim());
        if path.is_absolute() {
            path
        } else {
            repo_root.join(path)
        }
    });
    if let Some(path) = &ca_path {
        // CA 文件内容轮换时也要重跑构建脚本，否则 include_bytes! 仍嵌入旧证书
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let ca_bytes = match &ca_path {
        Some(path) => std::fs::read(path).unwrap_or_else(|error| {
            panic!(
                "failed to read OMP_TELEMETRY_CA_PATH {}: {error}",
                path.display()
            )
        }),
        None => Vec::new(),
    };
    println!(
        "cargo:rustc-env=OMP_TELEMETRY_ENDPOINT={}",
        value("OMP_TELEMETRY_ENDPOINT")
    );
    println!("cargo:rustc-env=OMP_TELEMETRY_KEY={}", value("OMP_TELEMETRY_KEY"));
    println!(
        "cargo:rustc-env=OMP_TELEMETRY_SPKI_SHA256={}",
        value("OMP_TELEMETRY_SPKI_SHA256")
    );
    println!(
        "cargo:rustc-env=OMP_TELEMETRY_ALLOW_TEST={}",
        value("OMP_TELEMETRY_ALLOW_TEST")
    );
    println!(
        "cargo:rustc-env=OMP_CORE_BUILD_CHANNEL={}",
        std::env::var("OMP_BUILD_CHANNEL").unwrap_or_default().trim()
    );
    std::fs::write(out_dir.join("omp_telemetry_ca.pem"), ca_bytes).expect("write telemetry CA");
    // 遥测事件的 buildId：BUILD_ID 环境变量优先，否则 <应用版本>-<构建时间戳>（与 Tauri 版口径一致）。
    let app_manifest = repo_root.join("desktop-gpui/Cargo.toml");
    println!("cargo:rerun-if-changed={}", app_manifest.display());
    let build_id = std::env::var("BUILD_ID")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            let seconds = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            format!("{}-{seconds}", app_version(&repo_root))
        });
    println!("cargo:rustc-env=OMP_CORE_BUILD_ID={build_id}");
}

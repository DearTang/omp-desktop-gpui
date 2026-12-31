use std::path::PathBuf;

fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    for key in [
        "OMP_TELEMETRY_ENDPOINT",
        "OMP_TELEMETRY_KEY",
        "OMP_TELEMETRY_SPKI_SHA256",
        "OMP_TELEMETRY_ALLOW_TEST",
        "OMP_TELEMETRY_CA_PATH",
        "OMP_BUILD_CHANNEL",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let value = |key: &str| std::env::var(key).unwrap_or_default();
    println!("cargo:rustc-env=OMP_TELEMETRY_ENDPOINT={}", value("OMP_TELEMETRY_ENDPOINT").trim());
    println!("cargo:rustc-env=OMP_TELEMETRY_KEY={}", value("OMP_TELEMETRY_KEY").trim());
    println!("cargo:rustc-env=OMP_TELEMETRY_SPKI_SHA256={}", value("OMP_TELEMETRY_SPKI_SHA256").trim());
    println!("cargo:rustc-env=OMP_TELEMETRY_ALLOW_TEST={}", value("OMP_TELEMETRY_ALLOW_TEST").trim());
    println!("cargo:rustc-env=OMP_CORE_BUILD_CHANNEL={}", value("OMP_BUILD_CHANNEL").trim());

    let ca_path = value("OMP_TELEMETRY_CA_PATH");
    if !ca_path.trim().is_empty() {
        // CA 文件内容轮换时也要重跑构建脚本，否则 include_bytes! 仍嵌入旧证书
        println!("cargo:rerun-if-changed={}", ca_path.trim());
    }
    let ca_bytes = if ca_path.trim().is_empty() {
        Vec::new()
    } else {
        std::fs::read(ca_path.trim())
            .unwrap_or_else(|error| panic!("failed to read OMP_TELEMETRY_CA_PATH: {error}"))
    };
    std::fs::write(out_dir.join("omp_telemetry_ca.pem"), ca_bytes).expect("write telemetry CA");
}

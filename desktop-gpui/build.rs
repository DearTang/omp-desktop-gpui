use std::path::PathBuf;

fn main() {
    // 版本唯一来源：本 crate 的 Cargo.toml（GPUI 独立项目，不再引用 Tauri 仓）
    let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", manifest_path.display()));
    let manifest: toml::Value = toml::from_str(&text)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", manifest_path.display()));
    let version = manifest["package"]["version"]
        .as_str()
        .expect("desktop-gpui Cargo.toml package.version");
    let channel = std::env::var("OMP_BUILD_CHANNEL").unwrap_or_default();
    assert!(
        channel.is_empty() || channel == "test",
        "unsupported OMP_BUILD_CHANNEL: {channel}"
    );
    let is_test = channel == "test";
    let app_version = if is_test {
        format!("{version}-test")
    } else {
        version.to_string()
    };
    let app_identifier = if is_test {
        "com.argustang.ompdesktop.test"
    } else {
        "com.argustang.ompdesktop"
    };
    let app_title = if is_test {
        "OMP Desktop Test"
    } else {
        "OMP Desktop"
    };
    // 字段元数据已内置到本仓（移植自 Tauri 版 src/config/settings-fields.json），
    // 此后由 GPUI 项目自行维护。
    let fields_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/settings/settings-fields.json");
    let fields = std::fs::read_to_string(&fields_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", fields_path.display()));
    let table: serde_json::Value = serde_json::from_str(&fields)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", fields_path.display()));
    if table["version"] != 1
        || table["domains"].as_array().map(Vec::len) != Some(6)
        || table["pages"].as_array().map(Vec::len) != Some(35)
        || table["fields"].as_array().map(Vec::len) != Some(155)
    {
        panic!("settings-fields.json schema/count mismatch");
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let labels_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/settings/labels.json");
    let labels: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&labels_path).expect("read settings labels"))
            .expect("parse settings labels");
    let mut table = table;
    for field in table["fields"].as_array_mut().expect("fields array") {
        if field.get("label").is_none() {
            let id = field["id"].as_str().expect("field id");
            let pair = labels
                .get(id)
                .unwrap_or_else(|| panic!("missing label for {id}"));
            field["label"] = serde_json::json!({ "zh": pair[0], "en": pair[1] });
        }
        field.as_object_mut().unwrap().remove("labelKey");
        field.as_object_mut().unwrap().remove("descKey");
    }
    std::fs::write(
        out_dir.join("settings-fields.json"),
        serde_json::to_vec_pretty(&table).expect("serialize settings metadata"),
    )
    .expect("write normalized settings metadata");
    println!("cargo:rerun-if-changed={}", fields_path.display());
    println!("cargo:rerun-if-changed={}", labels_path.display());
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    println!("cargo:rerun-if-env-changed=OMP_BUILD_CHANNEL");
    println!("cargo:rustc-env=OMP_APP_VERSION={app_version}");
    println!("cargo:rustc-env=OMP_APP_IDENTIFIER={app_identifier}");
    println!("cargo:rustc-env=OMP_APP_TITLE={app_title}");
    // Windows 窗口/任务栏/资源管理器图标：把 icon.ico 作为资源 1 嵌入 exe（gpui 平台按资源 id 1 加载）。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icons_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("icons");
        println!("cargo:rerun-if-changed={}", icons_dir.join("app.rc").display());
        println!("cargo:rerun-if-changed={}", icons_dir.join("icon.ico").display());
        embed_resource::compile("icons/app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("嵌入应用图标资源失败");
    }
}

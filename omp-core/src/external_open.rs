//! 外部打开统一收口：URL 校验（仅 http/https）与系统默认程序打开。
//! UI 与扩展宿主一律走这里，避免各处重复 spawn、缺校验或吞掉失败。

use std::path::Path;

/// 校验外部链接：仅接受 http/https，拒绝控制字符、空白与空主机。
/// 允许 localhost 与私网地址（本地开发预览需要）。
pub fn validate_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err("链接为空".into());
    }
    if url.len() > 4096 {
        return Err("链接过长".into());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("链接包含非法字符".into());
    }
    let lower = url.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return Err("仅支持 http/https 链接".into());
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return Err("链接缺少主机".into());
    }
    Ok(url.to_string())
}

fn spawn_target(target: &str, select: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("explorer");
        if select {
            command.arg(format!("/select,{target}"));
        } else {
            command.arg(target);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (target, select);
        Err("当前平台不支持：仅支持 Windows".into())
    }
}

/// 用系统默认浏览器打开 http/https 链接；成功返回规范化后的 URL 供调用方回执。
pub fn open_url(raw: &str) -> Result<String, String> {
    let url = validate_url(raw)?;
    spawn_target(&url, false).map_err(|error| format!("打开链接失败：{error}"))?;
    Ok(url)
}

/// 用系统默认程序打开本地路径（目录、文件、html、图片等）。
pub fn open_path(path: &Path) -> Result<(), String> {
    spawn_target(&path.to_string_lossy(), false).map_err(|error| format!("打开失败：{error}"))
}

/// 在系统文件管理器中定位并选中路径。
pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    spawn_target(&path.to_string_lossy(), true)
        .map_err(|error| format!("打开文件管理器失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_url_accepts_http_https_and_localhost() {
        assert_eq!(
            validate_url(" https://example.com/a?b=1 ").unwrap(),
            "https://example.com/a?b=1"
        );
        assert_eq!(
            validate_url("http://localhost:5173/").unwrap(),
            "http://localhost:5173/"
        );
        assert_eq!(
            validate_url("HTTP://127.0.0.1:8080").unwrap(),
            "HTTP://127.0.0.1:8080"
        );
    }

    #[test]
    fn validate_url_rejects_unsafe_or_malformed() {
        for bad in [
            "",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "ftp://example.com",
            "https://",
            "http:///path",
            "https://example.com/a b",
            "https://example.com/\nnext",
            "explorer.exe",
        ] {
            assert!(validate_url(bad).is_err(), "应拒绝：{bad}");
        }
    }

    #[test]
    fn open_url_rejects_before_spawning() {
        assert!(open_url("file:///C:/x").is_err());
        assert!(open_url("").is_err());
    }
}

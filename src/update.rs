//! 版本更新：查询 Gitee 最新 Release，下载 Windows 安装包并静默安装。
//! 更新源默认指向 Gitee 国内镜像，可用环境变量 `STARS_TERMAI_UPDATE_URL` 临时覆盖。

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// Gitee Release 列表 API（Gitee v5 不提供 /releases/latest，需要拉取列表后本地挑选最新版）。
pub const DEFAULT_RELEASE_API_URL: &str =
    "https://gitee.com/api/v5/repos/s-Ruthless/stars-term-ai/releases";

/// 下载安装包大小上限（512 MB），避免异常响应耗尽内存。
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;

/// 可安装的新版本信息。
#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub checksum_url: Option<String>,
    /// Release 更新说明（Markdown / 纯文本，在更新弹窗中展示）。
    pub notes: String,
}

/// 当前生效的更新源地址（环境变量优先）。
pub fn release_api_url() -> Result<String, String> {
    let from_env = std::env::var("STARS_TERMAI_UPDATE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let url = from_env.unwrap_or_else(|| DEFAULT_RELEASE_API_URL.trim().to_string());
    if url.is_empty() {
        Err("尚未配置更新源，发布版本后可在 src/update.rs 填写 Release API 地址".to_string())
    } else {
        Ok(url)
    }
}

/// 是否已经配置了更新源。
pub fn is_configured() -> bool {
    release_api_url().is_ok()
}

fn tls_config() -> ureq::tls::TlsConfig {
    let provider = ureq::tls::TlsProvider::NativeTls;
    let root_certs = ureq::tls::RootCerts::PlatformVerifier;
    ureq::tls::TlsConfig::builder()
        .provider(provider)
        .root_certs(root_certs)
        .build()
}

/// 查询最新版本：`Ok(Some(info))` 表示有新版本及可下载安装包，`Ok(None)` 表示已是最新。
pub fn check_latest() -> Result<Option<UpdateInfo>, String> {
    let url = release_api_url()?;
    let mut response = ureq::get(&url)
        .config()
        .http_status_as_error(false)
        .tls_config(tls_config())
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()
        .map_err(|e| format!("网络请求失败：{e}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取响应失败：{e}"))?;
    if status == 404 {
        return Err("未找到公开的发布仓库或 Release".to_string());
    }
    if !(200..300).contains(&status) {
        return Err(format!("更新服务返回 HTTP {status}"));
    }
    parse_releases(&body, env!("CARGO_PKG_VERSION"))
}

fn asset_url(asset: &serde_json::Value) -> Option<String> {
    asset
        .get("browser_download_url")
        .or_else(|| asset.get("download_url"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_releases(body: &str, current: &str) -> Result<Option<UpdateInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("响应解析失败：{e}"))?;
    let Some(items) = value.as_array() else {
        return parse_release(body, current);
    };
    let mut releases: Vec<(String, &serde_json::Value)> = items
        .iter()
        .filter_map(|item| {
            let tag = item
                .get("tag_name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().trim_start_matches(['v', 'V']).to_string())
                .filter(|s| !s.is_empty())?;
            Some((tag, item))
        })
        .collect();
    releases.sort_by(|a, b| compare_versions(&b.0, &a.0));
    let Some((tag, _)) = releases.first() else {
        return Ok(None);
    };
    if !is_newer(tag, current) {
        return Ok(None);
    }
    let mut release = releases[0].1.clone();
    if let Some(obj) = release.as_object_mut() {
        obj.insert(
            "tag_name".to_string(),
            serde_json::Value::String(tag.clone()),
        );
    }
    let serialized =
        serde_json::to_string(&release).map_err(|e| format!("发布信息序列化失败：{e}"))?;
    parse_release(&serialized, current)
}

fn parse_release(body: &str, current: &str) -> Result<Option<UpdateInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("响应解析失败：{e}"))?;
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "发布信息中缺少版本号".to_string())?;
    if !is_newer(&tag, current) {
        return Ok(None);
    }
    let assets = value
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let Some(installer) = assets.iter().find(|asset| {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        lower.starts_with("stars-termai-setup-") && lower.ends_with(".exe")
    }) else {
        return Err(format!(
            "发现新版本 v{tag}，但 Release 中没有可用的 Windows 安装包"
        ));
    };
    let asset_name = installer
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Stars-TermAI-Setup.exe")
        .to_string();
    let download_url = asset_url(installer).ok_or_else(|| "更新安装包缺少下载地址".to_string())?;
    let checksum_name = format!("{asset_name}.sha256");
    let checksum_url = assets
        .iter()
        .find(|asset| {
            asset
                .get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.eq_ignore_ascii_case(&checksum_name))
                .unwrap_or(false)
        })
        .and_then(asset_url);
    let notes = value
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(Some(UpdateInfo {
        version: tag,
        asset_name,
        download_url,
        checksum_url,
        notes,
    }))
}

fn fetch_bytes(url: &str, limit: u64, timeout_secs: u64) -> Result<Vec<u8>, String> {
    let mut response = ureq::get(url)
        .config()
        .http_status_as_error(false)
        .tls_config(tls_config())
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .build()
        .call()
        .map_err(|e| format!("网络请求失败：{e}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("下载返回 HTTP {status}"));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| format!("下载失败：{e}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// 下载更新安装包到 `%APPDATA%\StarsTermAI\updates\`，并校验 SHA256（如果 Release 提供了校验文件）。
pub fn download_installer(info: &UpdateInfo) -> Result<PathBuf, String> {
    let dir = dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("StarsTermAI")
        .join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let bytes = fetch_bytes(&info.download_url, MAX_INSTALLER_BYTES, 600)?;
    if let Some(checksum_url) = &info.checksum_url {
        let checksum_bytes = fetch_bytes(checksum_url, 64 * 1024, 15)?;
        let checksum_text = String::from_utf8_lossy(&checksum_bytes);
        let expected = checksum_text
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let actual = sha256_hex(&bytes);
        if expected.len() != 64 || actual != expected {
            return Err("更新安装包 SHA256 校验失败，已取消安装".to_string());
        }
    }
    let dest = dir.join(&info.asset_name);
    let temp = dest.with_extension("part");
    std::fs::write(&temp, &bytes).map_err(|e| format!("写入更新安装包失败：{e}"))?;
    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    std::fs::rename(&temp, &dest).map_err(|e| format!("保存更新安装包失败：{e}"))?;
    Ok(dest)
}

/// 以静默模式启动 Inno Setup 安装包：显示安装进度窗口但不显示向导页面、无需用户点击；安装完成后安装器会自动重新启动新版程序。
pub fn launch_installer(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动更新安装包失败：{e}"))
}

fn parse_version(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|segment| {
            segment
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let a = parse_version(a);
    let b = parse_version(b);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

/// 判断 `latest` 是否比 `current` 新（逐段比较数字，缺失段按 0 处理）。
pub fn is_newer(latest: &str, current: &str) -> bool {
    compare_versions(latest, current) == std::cmp::Ordering::Greater
}

#[cfg(test)]
mod tests {
    use super::{is_newer, parse_release, parse_releases};

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
    }

    #[test]
    fn parses_release_installer_and_checksum_assets() {
        let body = r#"{
            "tag_name": "v1.2.0",
            "body": "更新说明",
            "assets": [
                {"name": "Stars-TermAI-Setup-1.2.0.exe.sha256", "browser_download_url": "https://example.com/a.sha256"},
                {"name": "Stars-TermAI-Setup-1.2.0.exe", "browser_download_url": "https://example.com/a.exe"}
            ]
        }"#;
        let info = parse_release(body, "1.0.0").unwrap().unwrap();
        assert_eq!(info.version, "1.2.0");
        assert_eq!(info.asset_name, "Stars-TermAI-Setup-1.2.0.exe");
        assert_eq!(info.download_url, "https://example.com/a.exe");
        assert_eq!(
            info.checksum_url.as_deref(),
            Some("https://example.com/a.sha256")
        );
        assert_eq!(info.notes, "更新说明");
        assert!(parse_release(body, "1.2.0").unwrap().is_none());
    }

    #[test]
    fn picks_highest_version_from_gitee_release_list() {
        let body = r#"[
            {
                "tag_name": "v1.1.0",
                "body": "旧版本说明",
                "assets": [
                    {"name": "Stars-TermAI-Setup-1.1.0.exe", "browser_download_url": "https://example.com/1.1.exe"}
                ]
            },
            {
                "tag_name": "v1.10.0",
                "body": "最新版本说明",
                "assets": [
                    {"name": "Stars-TermAI-Setup-1.10.0.exe", "browser_download_url": "https://example.com/1.10.exe"}
                ]
            }
        ]"#;
        let info = parse_releases(body, "1.0.0").unwrap().unwrap();
        assert_eq!(info.version, "1.10.0");
        assert_eq!(info.notes, "最新版本说明");
        assert!(parse_releases("[]", "1.0.0").unwrap().is_none());
        assert!(parse_releases(body, "1.10.0").unwrap().is_none());
    }
}

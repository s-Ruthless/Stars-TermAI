//! 版本更新检查：查询 Gitee 上发布的最新 Release，并与当前程序版本比较。
//!
//! 发布仓库尚未确定时保持为空：此时视为未配置更新源（不发起网络请求）。
//! 发布后把 Gitee 公开仓库的最新 Release API 填到 [`DEFAULT_RELEASE_API_URL`] 即可，
//! 也可用环境变量 `STARS_TERMAI_UPDATE_URL` 临时覆盖（无需重新编译）。

use std::time::Duration;

/// Gitee 最新 Release API（公开仓库无需 token）。例：
/// `https://gitee.com/api/v5/repos/<owner>/<repo>/releases/latest`
pub const DEFAULT_RELEASE_API_URL: &str = "";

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

/// 查询最新版本：`Ok(Some(v))` 表示有新版本，`Ok(None)` 表示已是最新，`Err` 为检查失败原因。
pub fn check_latest() -> Result<Option<String>, String> {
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
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("响应解析失败：{e}"))?;
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "发布信息中缺少版本号".to_string())?;
    if is_newer(&tag, env!("CARGO_PKG_VERSION")) {
        Ok(Some(tag))
    } else {
        Ok(None)
    }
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

/// 判断 `latest` 是否比 `current` 新（逐段比较数字，缺失段按 0 处理）。
pub fn is_newer(latest: &str, current: &str) -> bool {
    let a = parse_version(latest);
    let b = parse_version(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::is_newer;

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
}

//! 配置备份：把主机分组、连接、AI 配置与全部设置导出为带格式标识的 JSON，
//! 并在导入时完成校验、预览摘要、合并/覆盖导入与导入前自动备份。
//!
//! 安全约定：
//! - 默认导出不包含任何密码或 API Key；
//! - 勾选「包含凭据」时，凭据仍先用 Windows DPAPI（当前用户作用域）加密再写入备份，
//!   备份文件里不存在明文秘密；换用户/换机器导入时无法解密，会跳过并给出警告。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{self, AiConfig, SavedSession, SavedWorkspace, Settings};
use crate::model::{Host, HostGroup, HostStatus};
use crate::time_util::now_local_parts;

pub const BACKUP_FORMAT: &str = "stars-termai-config";
pub const BACKUP_FORMAT_VERSION: u32 = 1;

const MAX_GROUPS: usize = 500;
const MAX_HOSTS: usize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportMode {
    /// 合并导入：按「分组名 + 地址 + 端口 + 用户名」匹配，已有主机更新、缺失主机新增，其余保留。
    Merge,
    /// 覆盖导入：用备份内容整体替换主机分组、AI 配置与全部设置。
    Overwrite,
}

impl ImportMode {
    pub fn label(self) -> &'static str {
        match self {
            ImportMode::Merge => "合并导入",
            ImportMode::Overwrite => "覆盖导入",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupFile {
    pub format: String,
    pub format_version: u32,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub include_secrets: bool,
    #[serde(default)]
    pub data: BackupData,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BackupData {
    #[serde(default)]
    pub groups: Vec<BackupGroup>,
    #[serde(default)]
    pub ai: BackupAi,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub workspace: Option<SavedWorkspace>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BackupGroup {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub hosts: Vec<BackupHost>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BackupHost {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub addr: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    /// 仅在 `include_secrets` 为真时非空，内容为 DPAPI 密文的十六进制串。
    #[serde(default)]
    pub password_enc: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BackupAi {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key_enc: String,
}

fn default_port() -> u16 {
    22
}

#[derive(Clone, Debug)]
pub struct BackupSummary {
    pub groups: usize,
    pub hosts: usize,
    pub has_ai: bool,
    pub encrypted_secrets: usize,
    pub has_workspace: bool,
    pub exported_at: String,
    pub app_version: String,
}

#[derive(Clone, Debug)]
pub struct PreparedBackup {
    pub path: PathBuf,
    pub file: BackupFile,
    pub summary: BackupSummary,
    /// 解析阶段发现的凭据/背景图提示，导入预览中展示。
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub struct ImportOutcome {
    pub groups: Vec<HostGroup>,
    pub ai: AiConfig,
    pub settings: Settings,
    /// 仅覆盖导入时返回重映射后的工作区；合并导入保留当前工作区（返回 None）。
    pub workspace: Option<SavedWorkspace>,
    pub added_groups: usize,
    pub added_hosts: usize,
    pub updated_hosts: usize,
    pub warnings: Vec<String>,
}

fn timestamp_stamp() -> String {
    let (y, mo, d, h, mi, s) = now_local_parts();
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn exported_at_text() -> String {
    let (y, mo, d, h, mi, s) = now_local_parts();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// 导出建议文件名（不含目录）：`StarsTermAI-Backup-YYYYMMDD-HHMMSS.json`。
pub fn suggested_file_name() -> String {
    format!("StarsTermAI-Backup-{}.json", timestamp_stamp())
}

/// 生成导出 JSON 文本。默认不导出密码/API Key；`include_secrets` 为真时用 DPAPI 加密后写入。
pub fn build_export(
    groups: &[HostGroup],
    ai: &AiConfig,
    settings: &Settings,
    workspace: Option<&SavedWorkspace>,
    include_secrets: bool,
) -> Result<String, String> {
    let mut out_groups = Vec::with_capacity(groups.len());
    for g in groups {
        let mut hosts = Vec::with_capacity(g.hosts.len());
        for h in &g.hosts {
            let password_enc = if include_secrets && !h.password.is_empty() {
                let enc = config::secret::protect(&h.password);
                if enc.is_empty() {
                    return Err(format!("加密主机「{}」的密码失败", h.addr));
                }
                enc
            } else {
                String::new()
            };
            hosts.push(BackupHost {
                id: h.id,
                addr: h.addr.clone(),
                alias: h.alias.clone(),
                port: h.port,
                username: h.username.clone(),
                password_enc,
            });
        }
        out_groups.push(BackupGroup {
            name: g.name.clone(),
            hosts,
        });
    }
    let api_key_enc = if include_secrets && !ai.api_key.is_empty() {
        let enc = config::secret::protect(&ai.api_key);
        if enc.is_empty() {
            return Err("加密 AI API Key 失败".to_string());
        }
        enc
    } else {
        String::new()
    };
    let file = BackupFile {
        format: BACKUP_FORMAT.to_string(),
        format_version: BACKUP_FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at: exported_at_text(),
        include_secrets,
        data: BackupData {
            groups: out_groups,
            ai: BackupAi {
                endpoint: ai.endpoint.clone(),
                model: ai.model.clone(),
                api_key_enc,
            },
            settings: settings.clone(),
            workspace: workspace.cloned(),
        },
    };
    serde_json::to_string_pretty(&file).map_err(|e| format!("生成备份 JSON 失败：{e}"))
}

/// 在指定目录写出备份文件；同名文件存在时自动追加序号，返回最终路径。
pub fn write_backup_file(dir: &Path, content: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建导出目录失败：{e}"))?;
    let base = suggested_file_name();
    let stem = base.trim_end_matches(".json");
    let mut candidate = dir.join(&base);
    let mut n = 2u32;
    while candidate.exists() {
        candidate = dir.join(format!("{stem}-{n}.json"));
        n += 1;
    }
    std::fs::write(&candidate, content.as_bytes()).map_err(|e| format!("写入备份文件失败：{e}"))?;
    Ok(candidate)
}

/// 解析并校验备份 JSON 文本。
pub fn parse_backup(text: &str) -> Result<BackupFile, String> {
    let mut file: BackupFile =
        serde_json::from_str(text).map_err(|e| format!("不是有效的 Stars TermAI 配置文件：{e}"))?;
    if file.format != BACKUP_FORMAT {
        return Err("文件格式不匹配：不是 Stars TermAI 导出的配置文件".to_string());
    }
    if file.format_version == 0 || file.format_version > BACKUP_FORMAT_VERSION {
        return Err(format!(
            "备份文件版本不受支持（v{}），当前仅支持 v{}",
            file.format_version, BACKUP_FORMAT_VERSION
        ));
    }
    if file.data.groups.len() > MAX_GROUPS {
        return Err(format!("备份内容过大：分组数量超过 {MAX_GROUPS}"));
    }
    let mut total_hosts = 0usize;
    for group in &mut file.data.groups {
        let name = group.name.trim().to_string();
        if name.is_empty() {
            return Err("备份中存在空的分组名称".to_string());
        }
        if name.chars().count() > 64 {
            return Err(format!("分组名称过长：{name}"));
        }
        group.name = name;
        for host in &mut group.hosts {
            total_hosts += 1;
            if total_hosts > MAX_HOSTS {
                return Err(format!("备份内容过大：主机数量超过 {MAX_HOSTS}"));
            }
            host.addr = host.addr.trim().to_string();
            host.alias = host.alias.trim().to_string();
            host.username = host.username.trim().to_string();
            if host.addr.is_empty() {
                return Err(format!("分组「{}」中存在空的主机地址", group.name));
            }
            if host.addr.chars().count() > 255
                || host
                    .addr
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(format!(
                    "分组「{}」中的主机地址无效：{}",
                    group.name, host.addr
                ));
            }
            if host.port == 0 {
                return Err(format!("主机「{}」的端口无效：0", host.addr));
            }
            if host.alias.chars().count() > 128 || host.username.chars().count() > 128 {
                return Err(format!("主机「{}」的备注或用户名过长", host.addr));
            }
        }
    }
    Ok(file)
}

fn count_encrypted_secrets(file: &BackupFile) -> usize {
    let host_count = file
        .data
        .groups
        .iter()
        .flat_map(|g| g.hosts.iter())
        .filter(|h| !h.password_enc.is_empty())
        .count();
    host_count + usize::from(!file.data.ai.api_key_enc.is_empty())
}

pub fn summarize(file: &BackupFile) -> BackupSummary {
    BackupSummary {
        groups: file.data.groups.len(),
        hosts: file.data.groups.iter().map(|g| g.hosts.len()).sum(),
        has_ai: !file.data.ai.endpoint.trim().is_empty()
            || !file.data.ai.model.trim().is_empty()
            || !file.data.ai.api_key_enc.is_empty(),
        encrypted_secrets: count_encrypted_secrets(file),
        has_workspace: file
            .data
            .workspace
            .as_ref()
            .is_some_and(|w| !w.sessions.is_empty()),
        exported_at: file.exported_at.clone(),
        app_version: file.app_version.clone(),
    }
}

/// 读取并校验备份文件，生成预览所需信息。读取/解析失败返回中文错误。
pub fn prepare_import(path: &Path) -> Result<PreparedBackup, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取备份文件：{e}"))?;
    if meta.len() > 16 * 1024 * 1024 {
        return Err("备份文件超过 16 MB，已拒绝导入".to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取备份文件失败：{e}"))?;
    prepare_import_text(path, &text)
}

pub fn prepare_import_text(path: &Path, text: &str) -> Result<PreparedBackup, String> {
    let file = parse_backup(text)?;
    let summary = summarize(&file);
    let mut warnings = Vec::new();

    if summary.encrypted_secrets > 0 {
        let mut failed = 0usize;
        for host in file.data.groups.iter().flat_map(|g| g.hosts.iter()) {
            if !host.password_enc.is_empty()
                && config::secret::unprotect(&host.password_enc).is_none()
            {
                failed += 1;
            }
        }
        if !file.data.ai.api_key_enc.is_empty()
            && config::secret::unprotect(&file.data.ai.api_key_enc).is_none()
        {
            failed += 1;
        }
        if failed > 0 {
            warnings.push(format!(
                "有 {failed} 项加密凭据无法在当前 Windows 用户下解密（可能来自其他用户或机器），导入时会跳过，需要导入后重新填写。"
            ));
        }
    } else if summary.hosts > 0 || summary.has_ai {
        warnings.push(
            "该备份未包含密码或 API Key；合并导入会保留本机已有密码，覆盖导入后需重新填写凭据。"
                .to_string(),
        );
    }

    let bg = file.data.settings.app_background_image.trim();
    if !bg.is_empty() && !Path::new(bg).is_file() {
        warnings.push(
            "备份中的背景图路径在当前机器上不存在，导入后将清除背景图设置，可重新选择图片。"
                .to_string(),
        );
    }

    Ok(PreparedBackup {
        path: path.to_path_buf(),
        file,
        summary,
        warnings,
    })
}

fn decrypt_or_warn(enc: &str, warnings: &mut Vec<String>, what: String) -> Option<String> {
    if enc.is_empty() {
        return None;
    }
    match config::secret::unprotect(enc) {
        Some(plain) => Some(plain),
        None => {
            warnings.push(format!("{what}的加密凭据无法解密，已跳过"));
            None
        }
    }
}

/// 按模式把备份应用到当前配置，返回新的配置集合与统计信息。
/// `next_id` 用于给导入/新增主机分配不与现有会话或主机冲突的新 ID。
pub fn apply_import(
    current_groups: &[HostGroup],
    current_ai: &AiConfig,
    current_settings: &Settings,
    backup: &BackupFile,
    mode: ImportMode,
    next_id: &mut u64,
) -> ImportOutcome {
    let mut warnings = Vec::new();
    let mut id_map: HashMap<u64, u64> = HashMap::new();
    let mut added_groups = 0usize;
    let mut added_hosts = 0usize;
    let mut updated_hosts = 0usize;

    let mut alloc = || {
        let id = *next_id;
        *next_id = next_id.saturating_add(1);
        id
    };

    let groups = match mode {
        ImportMode::Merge => {
            let mut groups = current_groups.to_vec();
            for bg in &backup.data.groups {
                let group_idx = if let Some(idx) = groups.iter().position(|g| g.name == bg.name) {
                    idx
                } else {
                    groups.push(HostGroup {
                        name: bg.name.clone(),
                        hosts: Vec::new(),
                    });
                    added_groups += 1;
                    groups.len() - 1
                };
                for bh in &bg.hosts {
                    let existing_idx = groups[group_idx].hosts.iter().position(|h| {
                        h.addr.eq_ignore_ascii_case(&bh.addr)
                            && h.port == bh.port
                            && h.username == bh.username
                    });
                    let password = if !bh.password_enc.is_empty() {
                        decrypt_or_warn(
                            &bh.password_enc,
                            &mut warnings,
                            format!("主机「{}」", bh.addr),
                        )
                    } else {
                        None
                    };
                    if let Some(hi) = existing_idx {
                        let existing = &mut groups[group_idx].hosts[hi];
                        let old_id = existing.id;
                        existing.addr = bh.addr.clone();
                        existing.alias = bh.alias.clone();
                        existing.port = bh.port;
                        existing.username = bh.username.clone();
                        if let Some(p) = password {
                            existing.password = p;
                        }
                        if bh.id != 0 {
                            id_map.insert(bh.id, old_id);
                        }
                        updated_hosts += 1;
                    } else {
                        let id = alloc();
                        if bh.id != 0 {
                            id_map.insert(bh.id, id);
                        }
                        groups[group_idx].hosts.push(Host {
                            id,
                            addr: bh.addr.clone(),
                            alias: bh.alias.clone(),
                            status: HostStatus::Offline,
                            port: bh.port,
                            username: bh.username.clone(),
                            password: password.unwrap_or_default(),
                        });
                        added_hosts += 1;
                    }
                }
            }
            groups
        }
        ImportMode::Overwrite => {
            let mut groups = Vec::with_capacity(backup.data.groups.len());
            for bg in &backup.data.groups {
                let mut hosts = Vec::with_capacity(bg.hosts.len());
                for bh in &bg.hosts {
                    let id = alloc();
                    if bh.id != 0 {
                        id_map.insert(bh.id, id);
                    }
                    let password = decrypt_or_warn(
                        &bh.password_enc,
                        &mut warnings,
                        format!("主机「{}」", bh.addr),
                    )
                    .unwrap_or_default();
                    hosts.push(Host {
                        id,
                        addr: bh.addr.clone(),
                        alias: bh.alias.clone(),
                        status: HostStatus::Offline,
                        port: bh.port,
                        username: bh.username.clone(),
                        password,
                    });
                    added_hosts += 1;
                }
                groups.push(HostGroup {
                    name: bg.name.clone(),
                    hosts,
                });
                added_groups += 1;
            }
            groups
        }
    };

    let ai = match mode {
        ImportMode::Merge => {
            let mut ai = current_ai.clone();
            let imported = &backup.data.ai;
            if !imported.endpoint.trim().is_empty() {
                ai.endpoint = imported.endpoint.trim().to_string();
            }
            if !imported.model.trim().is_empty() {
                ai.model = imported.model.trim().to_string();
            }
            if !imported.api_key_enc.is_empty()
                && let Some(key) =
                    decrypt_or_warn(&imported.api_key_enc, &mut warnings, "AI 配置".to_string())
            {
                ai.api_key = key;
            }
            ai
        }
        ImportMode::Overwrite => {
            let imported = &backup.data.ai;
            let api_key =
                decrypt_or_warn(&imported.api_key_enc, &mut warnings, "AI 配置".to_string())
                    .unwrap_or_default();
            AiConfig {
                endpoint: imported.endpoint.trim().to_string(),
                model: imported.model.trim().to_string(),
                api_key,
            }
        }
    };

    let mut settings = match mode {
        ImportMode::Merge => current_settings.clone().sanitized(),
        ImportMode::Overwrite => backup.data.settings.clone().sanitized(),
    };

    let mut workspace = None;
    if mode == ImportMode::Overwrite {
        if let Some(saved) = &backup.data.workspace {
            let sessions: Vec<SavedSession> = saved
                .sessions
                .iter()
                .filter_map(|s| {
                    let host_ids: Vec<u64> = s
                        .host_ids
                        .iter()
                        .filter_map(|id| id_map.get(id).copied())
                        .collect();
                    if host_ids.is_empty() {
                        return None;
                    }
                    Some(SavedSession {
                        name: s.name.clone(),
                        host_ids,
                        active_terminal: s.active_terminal,
                    })
                })
                .collect();
            if !saved.sessions.is_empty() && sessions.is_empty() {
                warnings
                    .push("备份中的会话恢复布局引用的主机无法映射，已跳过工作区恢复".to_string());
            } else if !sessions.is_empty() {
                workspace = Some(SavedWorkspace {
                    active_session: saved.active_session.min(sessions.len() - 1),
                    sessions,
                });
            }
        }
        let bg = settings.app_background_image.trim().to_string();
        if !bg.is_empty() && !Path::new(&bg).is_file() {
            settings.app_background_image.clear();
            if !warnings.iter().any(|w| w.contains("背景图")) {
                warnings.push(
                    "备份中的背景图路径在当前机器上不存在，已清除背景图设置，可重新选择图片"
                        .to_string(),
                );
            }
        }
    }

    ImportOutcome {
        groups,
        ai,
        settings,
        workspace,
        added_groups,
        added_hosts,
        updated_hosts,
        warnings,
    }
}

/// 便于调用方按模式传参：合并保留本机设置，覆盖替换设置并处理背景图失效。
pub fn apply_import_mode(
    current_groups: &[HostGroup],
    current_ai: &AiConfig,
    current_settings: &Settings,
    backup: &BackupFile,
    mode: ImportMode,
    next_id: &mut u64,
) -> ImportOutcome {
    apply_import(
        current_groups,
        current_ai,
        current_settings,
        backup,
        mode,
        next_id,
    )
}
/// 导入前备份当前 config.json，返回备份文件路径（原配置不存在时返回 None）。
pub fn backup_current_config_before_import() -> Result<Option<PathBuf>, String> {
    let path = config::config_path();
    if !path.is_file() {
        return Ok(None);
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = timestamp_stamp();
    let mut dest = dir.join(format!("config.json.before-import-{stamp}"));
    let mut n = 2u32;
    while dest.exists() {
        dest = dir.join(format!("config.json.before-import-{stamp}-{n}"));
        n += 1;
    }
    std::fs::copy(&path, &dest).map_err(|e| format!("导入前备份当前配置失败：{e}"))?;
    Ok(Some(dest))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample_host(id: u64, addr: &str, user: &str, password: &str) -> Host {
        Host {
            id,
            addr: addr.to_string(),
            alias: format!("alias-{id}"),
            status: HostStatus::Offline,
            port: 22,
            username: user.to_string(),
            password: password.to_string(),
        }
    }

    fn sample_groups() -> Vec<HostGroup> {
        vec![HostGroup {
            name: "生产".to_string(),
            hosts: vec![
                sample_host(1, "10.0.0.1", "root", "p@ss1"),
                sample_host(2, "10.0.0.2", "ops", ""),
            ],
        }]
    }

    #[test]
    fn export_without_secrets_omits_passwords_and_roundtrips() {
        let groups = sample_groups();
        let ai = AiConfig {
            endpoint: "https://api.example.com/v1".to_string(),
            model: "m1".to_string(),
            api_key: "sk-secret".to_string(),
        };
        let settings = Settings::default();
        let text = build_export(&groups, &ai, &settings, None, false).unwrap();
        assert!(!text.contains("p@ss1"));
        assert!(!text.contains("sk-secret"));
        let parsed = parse_backup(&text).unwrap();
        assert_eq!(parsed.format, BACKUP_FORMAT);
        assert_eq!(parsed.format_version, BACKUP_FORMAT_VERSION);
        assert!(!parsed.include_secrets);
        let summary = summarize(&parsed);
        assert_eq!(summary.groups, 1);
        assert_eq!(summary.hosts, 2);
        assert_eq!(summary.encrypted_secrets, 0);
        assert!(summary.has_ai);
    }

    #[test]
    fn reject_wrong_format_and_future_version() {
        assert!(parse_backup("{\"format\":\"other\",\"format_version\":1,\"data\":{}}").is_err());
        let future =
            format!("{{\"format\":\"{BACKUP_FORMAT}\",\"format_version\":99,\"data\":{{}}}}");
        assert!(parse_backup(&future).is_err());
        assert!(parse_backup("not json").is_err());
    }

    #[test]
    fn reject_invalid_host_and_empty_group_name() {
        let mut file = BackupFile {
            format: BACKUP_FORMAT.to_string(),
            format_version: 1,
            app_version: String::new(),
            exported_at: String::new(),
            include_secrets: false,
            data: BackupData {
                groups: vec![BackupGroup {
                    name: " ".to_string(),
                    hosts: vec![],
                }],
                ..Default::default()
            },
        };
        assert!(parse_backup(&serde_json::to_string(&file).unwrap()).is_err());
        file.data.groups[0].name = "G".to_string();
        file.data.groups[0].hosts.push(BackupHost {
            addr: "10.0.0.1".to_string(),
            port: 0,
            ..Default::default()
        });
        assert!(parse_backup(&serde_json::to_string(&file).unwrap()).is_err());
        file.data.groups[0].hosts[0].port = 22;
        assert!(parse_backup(&serde_json::to_string(&file).unwrap()).is_ok());
    }

    #[test]
    fn merge_updates_existing_keeps_password_and_adds_new_with_fresh_ids() {
        let current = vec![HostGroup {
            name: "生产".to_string(),
            hosts: vec![sample_host(7, "10.0.0.1", "root", "keep-me")],
        }];
        let current_ai = AiConfig {
            endpoint: "https://old/v1".to_string(),
            model: "old".to_string(),
            api_key: "old-key".to_string(),
        };
        let current_settings = Settings::default();
        let mut imported = BackupFile {
            format: BACKUP_FORMAT.to_string(),
            format_version: 1,
            app_version: "1.0.0".to_string(),
            exported_at: String::new(),
            include_secrets: false,
            data: BackupData {
                groups: vec![
                    BackupGroup {
                        name: "生产".to_string(),
                        hosts: vec![
                            BackupHost {
                                id: 1,
                                addr: "10.0.0.1".to_string(),
                                alias: "新备注".to_string(),
                                port: 22,
                                username: "root".to_string(),
                                password_enc: String::new(),
                            },
                            BackupHost {
                                id: 2,
                                addr: "10.0.0.9".to_string(),
                                alias: "新增".to_string(),
                                port: 2222,
                                username: "admin".to_string(),
                                password_enc: String::new(),
                            },
                        ],
                    },
                    BackupGroup {
                        name: "测试".to_string(),
                        hosts: vec![BackupHost {
                            id: 3,
                            addr: "10.0.0.10".to_string(),
                            port: 22,
                            username: "root".to_string(),
                            ..Default::default()
                        }],
                    },
                ],
                ai: BackupAi {
                    endpoint: "https://new/v1".to_string(),
                    model: "new".to_string(),
                    api_key_enc: String::new(),
                },
                settings: Settings::default(),
                workspace: None,
            },
        };
        let mut next_id = 100u64;
        let out = apply_import_mode(
            &current,
            &current_ai,
            &current_settings,
            &imported,
            ImportMode::Merge,
            &mut next_id,
        );
        assert_eq!(out.added_groups, 1);
        assert_eq!(out.updated_hosts, 1);
        assert_eq!(out.added_hosts, 2);
        assert_eq!(out.groups.len(), 2);
        let prod = &out.groups[0];
        assert_eq!(prod.hosts.len(), 2);
        assert_eq!(prod.hosts[0].id, 7);
        assert_eq!(prod.hosts[0].alias, "新备注");
        assert_eq!(
            prod.hosts[0].password, "keep-me",
            "默认不含秘密的备份不能清空本机密码"
        );
        assert_eq!(prod.hosts[1].id, 100);
        assert_eq!(prod.hosts[1].port, 2222);
        assert_eq!(out.groups[1].hosts[0].id, 101);
        assert_eq!(out.ai.endpoint, "https://new/v1");
        assert_eq!(
            out.ai.api_key, "old-key",
            "不含密钥的合并不能清空本机 API Key"
        );
        assert_eq!(out.settings, current_settings.clone());
        assert!(out.workspace.is_none());
        assert_eq!(next_id, 102);
        // 避免 imported 未使用告警之外的歧义：id_map 仅内部使用
        imported.format_version = 1;
    }

    #[test]
    fn overwrite_replaces_groups_remaps_workspace_and_warns_bad_secret() {
        let current = sample_groups();
        let current_ai = AiConfig::default();
        let settings = Settings {
            app_background_image: "Z:/definitely-missing/bg.png".to_string(),
            ..Default::default()
        };
        let backup = BackupFile {
            format: BACKUP_FORMAT.to_string(),
            format_version: 1,
            app_version: "1.0.0".to_string(),
            exported_at: String::new(),
            include_secrets: true,
            data: BackupData {
                groups: vec![BackupGroup {
                    name: "新分组".to_string(),
                    hosts: vec![BackupHost {
                        id: 5,
                        addr: "192.168.1.5".to_string(),
                        alias: "hop".to_string(),
                        port: 22,
                        username: "root".to_string(),
                        password_enc: "deadbeef".to_string(),
                    }],
                }],
                ai: BackupAi {
                    endpoint: "https://new/v1".to_string(),
                    model: "m".to_string(),
                    api_key_enc: "not-valid-hex".to_string(),
                },
                settings,
                workspace: Some(SavedWorkspace {
                    sessions: vec![SavedSession {
                        name: "会话1".to_string(),
                        host_ids: vec![5, 999],
                        active_terminal: Some(1),
                    }],
                    active_session: 3,
                }),
            },
        };
        let mut next_id = 50u64;
        let out = apply_import_mode(
            &current,
            &current_ai,
            &Settings::default(),
            &backup,
            ImportMode::Overwrite,
            &mut next_id,
        );
        assert_eq!(out.groups.len(), 1);
        assert_eq!(out.groups[0].name, "新分组");
        assert_eq!(out.groups[0].hosts[0].id, 50);
        assert!(out.groups[0].hosts[0].password.is_empty());
        assert!(out.ai.api_key.is_empty());
        assert!(out.warnings.iter().any(|w| w.contains("无法解密")));
        assert!(out.settings.app_background_image.is_empty());
        assert!(out.warnings.iter().any(|w| w.contains("背景图")));
        let ws = out.workspace.expect("覆盖导入应返回重映射后的工作区");
        assert_eq!(ws.sessions.len(), 1);
        assert_eq!(ws.sessions[0].host_ids, vec![50]);
        assert_eq!(ws.active_session, 0);
    }

    #[test]
    fn encrypted_secret_roundtrip_on_windows() {
        if cfg!(windows) {
            let groups = vec![HostGroup {
                name: "G".to_string(),
                hosts: vec![sample_host(1, "10.0.0.1", "root", "secret-pass")],
            }];
            let ai = AiConfig {
                endpoint: "https://e/v1".to_string(),
                model: "m".to_string(),
                api_key: "sk-abc".to_string(),
            };
            let text = build_export(&groups, &ai, &Settings::default(), None, true).unwrap();
            assert!(!text.contains("secret-pass"));
            assert!(!text.contains("sk-abc"));
            let parsed = parse_backup(&text).unwrap();
            assert_eq!(count_encrypted_secrets(&parsed), 2);
            let mut next_id = 10u64;
            let out = apply_import_mode(
                &[],
                &AiConfig::default(),
                &Settings::default(),
                &parsed,
                ImportMode::Overwrite,
                &mut next_id,
            );
            assert_eq!(out.groups[0].hosts[0].password, "secret-pass");
            assert_eq!(out.ai.api_key, "sk-abc");
            assert!(out.warnings.is_empty(), "warnings={:?}", out.warnings);
        }
    }
}

//! 本地配置持久化：主机分组/连接配置与 AI 接口设置。
//!
//! 落盘位置：`%APPDATA%\StarsTermAI\config.json`（dirs::data_dir()）。
//! 密码与 API Key 使用 Windows DPAPI（当前用户作用域）加密为 hex 存储，
//! 配置文件里看不到明文；换用户或换机器无法解密，加载时按未设置处理。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::{Host, HostGroup, HostStatus};

/// AI 接口设置（OpenAI 兼容 `/chat/completions`）。
#[derive(Clone, Debug, Default)]
pub struct AiConfig {
    /// 接口地址，例如 `https://api.example.com/v1` 或完整的 `.../chat/completions`
    pub endpoint: String,
    /// 模型名，例如 `gpt-4o-mini` / 自定义网关模型名
    pub model: String,
    /// API Key（内存中明文，落盘走 DPAPI 加密）
    pub api_key: String,
}

impl AiConfig {
    pub fn is_configured(&self) -> bool {
        !self.endpoint.trim().is_empty() && !self.model.trim().is_empty()
    }
}

// ---------------------------------------------------------------- 通用设置

/// 界面语言（当前仅提供简体中文）。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    ZhCn,
}

impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Language::ZhCn => "简体中文",
        }
    }
}

/// 日期与时间显示格式。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum DateTimeFormat {
    #[default]
    FollowSystem,
    Hour24,
    Hour12,
}

impl DateTimeFormat {
    pub const ALL: [DateTimeFormat; 3] = [
        DateTimeFormat::FollowSystem,
        DateTimeFormat::Hour24,
        DateTimeFormat::Hour12,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DateTimeFormat::FollowSystem => "跟随系统",
            DateTimeFormat::Hour24 => "24 小时制",
            DateTimeFormat::Hour12 => "12 小时制",
        }
    }
}

/// 外观模式。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
    FollowSystem,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::FollowSystem];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Light => "浅色",
            ThemeMode::Dark => "深色",
            ThemeMode::FollowSystem => "跟随系统",
        }
    }
}

/// 强调色。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccentColor {
    #[default]
    Blue,
    Teal,
    Orange,
    Purple,
}

impl AccentColor {
    pub const ALL: [AccentColor; 4] = [
        AccentColor::Blue,
        AccentColor::Teal,
        AccentColor::Orange,
        AccentColor::Purple,
    ];

    /// 强调色基准色值。
    pub fn hex(self) -> u32 {
        match self {
            AccentColor::Blue => 0x2563EB,
            AccentColor::Teal => 0x0D9488,
            AccentColor::Orange => 0xEA8600,
            AccentColor::Purple => 0x7C3AED,
        }
    }
}

/// 终端字号范围与默认值：设置收敛与 Ctrl+加减快捷键必须共用同一组上下限。
pub const TERMINAL_FONT_MIN: u8 = 10;
pub const TERMINAL_FONT_MAX: u8 = 24;
pub const TERMINAL_FONT_DEFAULT: u8 = 13;

/// 终端默认等宽字体族（本机未安装时启动会自动回退到已安装的首选字体）。
fn default_terminal_font() -> String {
    "Cascadia Mono".to_string()
}

/// 兼容旧版本把终端字体保存为枚举值（cascadia_mono / consolas / courier_new）；
/// 新版本直接保存并读取本机字体族名称。
fn normalize_terminal_font(raw: &str) -> String {
    match raw.trim() {
        "" => default_terminal_font(),
        "cascadia_mono" => "Cascadia Mono".to_string(),
        "consolas" => "Consolas".to_string(),
        "courier_new" => "Courier New".to_string(),
        other => other.to_string(),
    }
}

fn deserialize_terminal_font<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(normalize_terminal_font(&raw))
}

/// 终端光标形状。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    Block,
    #[default]
    Bar,
    Underline,
}

impl CursorStyle {
    pub const ALL: [CursorStyle; 3] =
        [CursorStyle::Block, CursorStyle::Bar, CursorStyle::Underline];

    pub fn label(self) -> &'static str {
        match self {
            CursorStyle::Block => "方块",
            CursorStyle::Bar => "竖线",
            CursorStyle::Underline => "下划线",
        }
    }
}

/// 通用设置（全部持久化到 config.json 的 `settings` 字段）。
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    // 通用
    pub restore_sessions: bool,
    pub confirm_close_active: bool,
    pub language: Language,
    pub date_time_format: DateTimeFormat,
    // 外观
    pub theme_mode: ThemeMode,
    pub accent: AccentColor,
    // 终端
    /// 终端等宽字体族名称（从本机已安装等宽字体中选择；旧版枚举值读取时自动转换）。
    #[serde(deserialize_with = "deserialize_terminal_font")]
    pub terminal_font: String,
    pub terminal_font_size: u8,
    /// 终端软换行（渲染层折行，不改 TerminalBuffer 行模型），默认开启。
    pub terminal_soft_wrap: bool,
    /// 终端行高倍率（0.9–1.4，默认 1.0）。
    pub terminal_line_height_scale: f32,
    /// 终端配色：false 始终深色（默认），true 跟随界面明暗。
    pub terminal_palette_follow_ui: bool,
    pub cursor_style: CursorStyle,
    /// 终端画布复用系统背景图与透明度设置，不再提供独立背景图字段。
    pub copy_clears_selection: bool,
    pub paste_normalize_newlines: bool,
    /// 粘贴内容超过一行时先弹出确认。
    pub paste_confirm_multiline: bool,
    // 系统
    pub monitor_interval_secs: u64,
    pub ssh_timeout_secs: u64,
    /// AI 命令执行超时（秒），范围 5–600。
    pub command_timeout_secs: u64,
    /// AI 命令执行的默认权限模式（启动时应用到 AI 助手）。
    #[serde(default)]
    pub ai_default_approval: crate::model::AiApprovalMode,
    pub audit_limit: usize,
    pub auto_check_update: bool,
    /// 整个软件窗口的自定义背景图（本地绝对路径；空字符串表示默认纯色背景）。
    pub app_background_image: String,
    /// 背景透明度 0–100：0 为完全不透明（遮罩最浓），100 为完全透明（背景图完全透出）。
    pub app_background_transparency: u8,
    /// 左侧主机列表宽度与右侧面板宽度（持久化，启动恢复）。
    pub left_panel_width: f32,
    pub right_panel_width: f32,
    /// 上次展开的右侧面板："" / "ai" / "monitor" / "files"。
    pub right_panel_panel: String,
    /// 上次下载/上传选择的本地目录。
    pub last_transfer_dir: String,
    /// 左侧折叠的分组名（去重并持久化，启动时恢复）。
    pub collapsed_groups: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            restore_sessions: false,
            confirm_close_active: true,
            language: Language::ZhCn,
            date_time_format: DateTimeFormat::FollowSystem,
            theme_mode: ThemeMode::Light,
            accent: AccentColor::Blue,
            terminal_font: default_terminal_font(),
            terminal_font_size: TERMINAL_FONT_DEFAULT,
            terminal_soft_wrap: true,
            terminal_line_height_scale: 1.0,
            terminal_palette_follow_ui: false,
            cursor_style: CursorStyle::Bar,
            copy_clears_selection: true,
            paste_normalize_newlines: true,
            paste_confirm_multiline: true,
            monitor_interval_secs: 2,
            ssh_timeout_secs: 10,
            command_timeout_secs: 30,
            ai_default_approval: crate::model::AiApprovalMode::RequestApproval,
            audit_limit: 500,
            auto_check_update: true,
            app_background_image: String::new(),
            app_background_transparency: 60,
            left_panel_width: 200.0,
            right_panel_width: 300.0,
            right_panel_panel: String::new(),
            last_transfer_dir: String::new(),
            collapsed_groups: Vec::new(),
        }
    }
}

impl Settings {
    /// 把手工改配置或旧版本带来的越界值收敛到可用范围。
    pub fn sanitized(mut self) -> Self {
        self.terminal_font = normalize_terminal_font(&self.terminal_font);
        self.terminal_font_size = self
            .terminal_font_size
            .clamp(TERMINAL_FONT_MIN, TERMINAL_FONT_MAX);
        self.app_background_image = self.app_background_image.trim().to_string();
        self.app_background_transparency = self.app_background_transparency.min(100);
        self.monitor_interval_secs = self.monitor_interval_secs.clamp(1, 300);
        self.ssh_timeout_secs = self.ssh_timeout_secs.clamp(1, 120);
        self.command_timeout_secs = self.command_timeout_secs.clamp(5, 600);
        self.audit_limit = self.audit_limit.clamp(10, 100_000);
        if !self.left_panel_width.is_finite() {
            self.left_panel_width = 200.0;
        }
        if !self.right_panel_width.is_finite() {
            self.right_panel_width = 300.0;
        }
        self.left_panel_width = self.left_panel_width.clamp(200.0, 360.0);
        self.right_panel_width = self.right_panel_width.clamp(300.0, 600.0);
        self.right_panel_panel = match self.right_panel_panel.trim().to_ascii_lowercase().as_str() {
            "ai" => "ai".to_string(),
            "monitor" => "monitor".to_string(),
            "files" => "files".to_string(),
            _ => String::new(),
        };
        self.last_transfer_dir = self.last_transfer_dir.trim().to_string();
        if !self.terminal_line_height_scale.is_finite() {
            self.terminal_line_height_scale = 1.0;
        }
        self.terminal_line_height_scale = self.terminal_line_height_scale.clamp(0.9, 1.4);
        let mut seen_groups = std::collections::HashSet::new();
        let mut clean_groups = Vec::new();
        for raw in self.collapsed_groups {
            let name: String = raw.trim().chars().take(64).collect();
            if !name.is_empty() && seen_groups.insert(name.clone()) && clean_groups.len() < 200 {
                clean_groups.push(name);
            }
        }
        self.collapsed_groups = clean_groups;
        self
    }
}

/// 上次运行保存的会话布局（启动时恢复用）：只保存会话名与主机 id，不保存终端输出。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedSession {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub host_ids: Vec<u64>,
    /// 活动终端在该会话 terminals 中的下标。
    #[serde(default)]
    pub active_terminal: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedWorkspace {
    #[serde(default)]
    pub sessions: Vec<SavedSession>,
    /// 活动会话在 sessions 中的下标。
    #[serde(default)]
    pub active_session: usize,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct HostFile {
    id: u64,
    addr: String,
    #[serde(default)]
    alias: String,
    #[serde(default = "default_port")]
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password_enc: String,
}

fn default_port() -> u16 {
    22
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct GroupFile {
    name: String,
    #[serde(default)]
    hosts: Vec<HostFile>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct AiFile {
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    api_key_enc: String,
}

/// 当前配置结构版本。v2 起终端光标默认由方块改为竖线；v3 起自动检查更新默认开启。
const CONFIG_VERSION: u32 = 3;

fn legacy_config_version() -> u32 {
    1
}

/// 主窗口最近一次正常状态下的位置 / 逻辑尺寸 / 最大化状态（config.json 顶层字段）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
#[derive(Default)]
pub struct WindowState {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub maximized: bool,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct ConfigFile {
    /// 旧配置不含该字段，按 v1 读取并在加载时做一次性默认值迁移。
    #[serde(default = "legacy_config_version")]
    config_version: u32,
    #[serde(default)]
    groups: Vec<GroupFile>,
    #[serde(default)]
    ai: AiFile,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    workspace: Option<SavedWorkspace>,
    #[serde(default)]
    window: WindowState,
}

/// 配置文件完整路径。
pub fn config_path() -> PathBuf {
    let base = dirs::data_dir()
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("StarsTermAI").join("config.json")
}

/// 软件背景图在配置目录中的托管副本存放位置。
pub fn managed_background_dir() -> PathBuf {
    config_path()
        .parent()
        .map(|p| p.join("backgrounds"))
        .unwrap_or_else(|| PathBuf::from("backgrounds"))
}

/// 判断路径是否指向软件托管的背景图副本（用于清除时安全删除，不误删用户原图）。
pub fn is_managed_background(path: &Path) -> bool {
    path.parent() == Some(managed_background_dir().as_path())
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("app-background."))
}

/// 把用户选择的背景图复制到配置目录（`%APPDATA%\StarsTermAI\backgrounds\`），
/// 这样源文件被删除/移动后背景图仍然有效。返回托管副本路径；失败时返回可读错误。
pub fn store_app_background(source: &Path) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err("源图片不存在或不是文件".to_string());
    }
    if is_managed_background(source) {
        return Ok(source.to_path_buf());
    }
    let dir = managed_background_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建背景图目录失败：{e}"))?;
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"))
        .unwrap_or_else(|| "png".to_string());
    let dest = dir.join(format!("app-background.{ext}"));
    // 先复制到临时文件再替换，避免复制中途失败把旧背景图破坏掉。
    let tmp = dir.join(format!("app-background.tmp.{ext}"));
    if let Err(err) = fs::copy(source, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("复制背景图失败：{err}"));
    }
    if let Err(err) = fs::rename(&tmp, &dest) {
        // Windows 下 rename 覆盖目标可能失败：先删旧文件再重命名。
        let _ = fs::remove_file(&dest);
        if let Err(err2) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("保存背景图失败：{err} / {err2}"));
        }
    }
    // 清理扩展名不同的旧托管副本，避免残留多个背景图。
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path != dest && is_managed_background(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(dest)
}

/// 删除软件托管的背景图副本；外部路径不会被删除。
pub fn remove_managed_background(path: &Path) {
    if is_managed_background(path) {
        let _ = fs::remove_file(path);
    }
}

/// 一次配置加载的完整结果：除业务数据外，还带回启动警告与是否发生过损坏/读取失败。
/// 发生失败时调用方不应在启动阶段立即写回配置，避免覆盖用户原始文件。
pub struct LoadedConfig {
    pub groups: Vec<HostGroup>,
    pub ai: AiConfig,
    pub settings: Settings,
    pub workspace: Option<SavedWorkspace>,
    pub window: WindowState,
    pub warnings: Vec<String>,
    pub load_failed: bool,
}

/// 配置文件损坏时的备份路径（与原文件同目录，`config.json.corrupt-<unix秒>`）。
fn corrupt_backup_path(path: &Path) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut candidate = parent.join(format!("{name}.corrupt-{ts}"));
    let mut n = 1u32;
    while candidate.exists() {
        candidate = parent.join(format!("{name}.corrupt-{ts}-{n}"));
        n += 1;
    }
    candidate
}

/// 读取配置。文件不存在返回默认值；读取或解析失败时先备份原文件再返回默认值并附带警告。
pub fn load() -> LoadedConfig {
    load_from_path(&config_path())
}

fn load_from_path(path: &Path) -> LoadedConfig {
    let mut out = LoadedConfig {
        groups: Vec::new(),
        ai: AiConfig::default(),
        settings: Settings::default(),
        workspace: None,
        window: WindowState::default(),
        warnings: Vec::new(),
        load_failed: false,
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return out,
        Err(err) => {
            out.load_failed = true;
            out.warnings.push(format!(
                "读取配置失败：{err}；本次使用默认配置，未覆盖原文件"
            ));
            return out;
        }
    };
    let parsed: Result<ConfigFile, String> = String::from_utf8(bytes)
        .map_err(|e| format!("配置文件不是有效的 UTF-8：{e}"))
        .and_then(|text| serde_json::from_str::<ConfigFile>(&text).map_err(|e| e.to_string()));
    let file = match parsed {
        Ok(file) => file,
        Err(err) => {
            out.load_failed = true;
            let backup = corrupt_backup_path(path);
            match fs::copy(path, &backup) {
                Ok(_) => out.warnings.push(format!(
                    "配置文件损坏（{err}），已备份到 {}，本次使用默认配置",
                    backup.display()
                )),
                Err(copy_err) => out.warnings.push(format!(
                    "配置文件损坏（{err}），且备份失败（{copy_err}）；本次使用默认配置，原文件保持不变"
                )),
            }
            return out;
        }
    };
    let config_version = file.config_version;
    let groups: Vec<HostGroup> = file
        .groups
        .into_iter()
        .map(|g| HostGroup {
            name: g.name,
            hosts: g
                .hosts
                .into_iter()
                .map(|h| {
                    let password = secret::unprotect(&h.password_enc).unwrap_or_else(|| {
                        if !h.password_enc.trim().is_empty() {
                            out.warnings.push(format!(
                                "主机 {} 的保存密码无法解密，请重新编辑该连接并输入密码",
                                if h.addr.trim().is_empty() {
                                    "<未命名>"
                                } else {
                                    h.addr.trim()
                                }
                            ));
                        }
                        String::new()
                    });
                    Host {
                        id: h.id,
                        addr: h.addr,
                        alias: h.alias,
                        status: HostStatus::Offline,
                        port: if h.port == 0 { 22 } else { h.port },
                        username: h.username,
                        password,
                    }
                })
                .collect(),
        })
        .collect();
    let api_key = secret::unprotect(&file.ai.api_key_enc).unwrap_or_else(|| {
        if !file.ai.api_key_enc.trim().is_empty() {
            out.warnings
                .push("AI 接口密钥无法解密，请到 AI 设置中重新填写 API Key".to_string());
        }
        String::new()
    });
    out.groups = groups;
    out.ai = AiConfig {
        endpoint: file.ai.endpoint,
        model: file.ai.model,
        api_key,
    };
    let mut settings = file.settings.sanitized();
    if config_version < CONFIG_VERSION {
        // v1 配置（没有 config_version 字段）里保存的方块光标来自旧默认值，迁移为新的默认竖线；
        // 本次迁移后配置会升级版本，用户之后主动选择方块或关闭自动更新不会被再次覆盖。
        if config_version < 2 && settings.cursor_style == CursorStyle::Block {
            settings.cursor_style = CursorStyle::Bar;
        }
        // v3：自动检查更新默认开启，旧配置一次性迁移为开启。
        settings.auto_check_update = true;
    }
    out.settings = settings;
    out.workspace = file.workspace;
    out.window = file.window;
    out
}

#[derive(Default)]
struct OldCiphertexts {
    hosts: HashMap<u64, String>,
    api_key_enc: String,
}

/// 读取旧配置文件里已落盘的密文，DPAPI 加密失败时据此保留原值而不用空串覆盖。
fn read_old_ciphertexts(path: &Path) -> OldCiphertexts {
    let Ok(text) = fs::read_to_string(path) else {
        return OldCiphertexts::default();
    };
    let Ok(file) = serde_json::from_str::<ConfigFile>(&text) else {
        return OldCiphertexts::default();
    };
    let mut old = OldCiphertexts {
        hosts: HashMap::new(),
        api_key_enc: file.ai.api_key_enc,
    };
    for group in file.groups {
        for host in group.hosts {
            old.hosts.insert(host.id, host.password_enc);
        }
    }
    old
}

/// 写入配置（先写临时文件再替换，避免写一半损坏原配置）。
/// 返回本次保存过程中产生的可见警告（例如某主机密码加密失败但已保留旧密文）。
pub fn save(
    groups: &[HostGroup],
    ai: &AiConfig,
    settings: &Settings,
    workspace: Option<&SavedWorkspace>,
    window: &WindowState,
) -> Result<Vec<String>, String> {
    save_to_path_with_protector(
        &config_path(),
        groups,
        ai,
        settings,
        workspace,
        window,
        &secret::DpapiProtector,
    )
}

fn save_to_path_with_protector(
    path: &Path,
    groups: &[HostGroup],
    ai: &AiConfig,
    settings: &Settings,
    workspace: Option<&SavedWorkspace>,
    window: &WindowState,
    protector: &dyn secret::SecretProtector,
) -> Result<Vec<String>, String> {
    let old = read_old_ciphertexts(path);
    let mut warnings = Vec::new();
    let mut file_groups = Vec::with_capacity(groups.len());
    for group in groups {
        let mut hosts = Vec::with_capacity(group.hosts.len());
        for host in &group.hosts {
            let old_enc = old.hosts.get(&host.id).cloned().unwrap_or_default();
            // 密码未变更的主机直接复用旧密文，避免每次设置/布局变动都重新 DPAPI 加密。
            let unchanged = !old_enc.is_empty()
                && !host.password.is_empty()
                && matches!(protector.unprotect(&old_enc), Ok(Some(ref plain)) if plain == &host.password);
            let password_enc = if unchanged {
                old_enc.clone()
            } else {
                match protector.protect(&host.password) {
                    Ok(cipher) => cipher,
                    Err(err) => {
                        let label = if host.addr.trim().is_empty() {
                            "<未命名>"
                        } else {
                            host.addr.trim()
                        };
                        let warning = format!("主机 {label} 的密码加密失败，已保留原密文：{err}");
                        crate::log::warn("config", &warning);
                        warnings.push(warning);
                        old_enc
                    }
                }
            };
            hosts.push(HostFile {
                id: host.id,
                addr: host.addr.clone(),
                alias: host.alias.clone(),
                port: host.port,
                username: host.username.clone(),
                password_enc,
            });
        }
        file_groups.push(GroupFile {
            name: group.name.clone(),
            hosts,
        });
    }
    let unchanged_api_key = !old.api_key_enc.is_empty()
        && !ai.api_key.is_empty()
        && matches!(protector.unprotect(&old.api_key_enc), Ok(Some(ref plain)) if plain == &ai.api_key);
    let api_key_enc = if unchanged_api_key {
        old.api_key_enc.clone()
    } else {
        match protector.protect(&ai.api_key) {
            Ok(cipher) => cipher,
            Err(err) => {
                let warning = format!("AI 接口密钥加密失败，已保留原密文：{err}");
                crate::log::warn("config", &warning);
                warnings.push(warning);
                old.api_key_enc
            }
        }
    };
    let file = ConfigFile {
        config_version: CONFIG_VERSION,
        groups: file_groups,
        ai: AiFile {
            endpoint: ai.endpoint.clone(),
            model: ai.model.clone(),
            api_key_enc,
        },
        settings: settings.clone(),
        workspace: workspace.cloned(),
        window: window.clone(),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(&file).map_err(|e| format!("序列化配置失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| format!("写入配置失败：{e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("替换配置文件失败：{e}"))?;
    Ok(warnings)
}

/// 密码存储：Windows DPAPI（当前用户作用域）加密，配置文件里只有 hex 密文。
/// 换用户或换机器解不开；不依赖第三方 crate。
pub mod secret {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct Blob {
        cb: u32,
        pb: *mut u8,
    }

    #[cfg(windows)]
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            data_in: *const Blob,
            desc: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const Blob,
            desc: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;

    /// 凭据加解密抽象：生产环境走 Windows DPAPI，测试可注入总是失败的桩验证保密文不被清空。
    pub trait SecretProtector {
        fn protect(&self, plain: &str) -> Result<String, String>;
        fn unprotect(&self, enc: &str) -> Result<Option<String>, String>;
    }

    /// 默认实现：Windows DPAPI（当前用户作用域），密文仍沿用旧 hex 格式保持兼容。
    pub struct DpapiProtector;

    impl SecretProtector for DpapiProtector {
        fn protect(&self, plain: &str) -> Result<String, String> {
            if plain.is_empty() {
                return Ok(String::new());
            }
            #[cfg(windows)]
            {
                let mut input = plain.as_bytes().to_vec();
                let blob_in = Blob {
                    cb: input.len() as u32,
                    pb: input.as_mut_ptr(),
                };
                let mut blob_out = Blob {
                    cb: 0,
                    pb: ptr::null_mut(),
                };
                let ok = unsafe {
                    CryptProtectData(
                        &blob_in,
                        ptr::null(),
                        ptr::null(),
                        ptr::null_mut(),
                        ptr::null_mut(),
                        CRYPTPROTECT_UI_FORBIDDEN,
                        &mut blob_out,
                    )
                };
                if ok == 0 || blob_out.pb.is_null() {
                    let err = std::io::Error::last_os_error();
                    return Err(format!("DPAPI 加密失败：{err}"));
                }
                let cipher = unsafe {
                    std::slice::from_raw_parts(blob_out.pb, blob_out.cb as usize).to_vec()
                };
                unsafe { LocalFree(blob_out.pb as *mut c_void) };
                Ok(to_hex(&cipher))
            }
            #[cfg(not(windows))]
            {
                Err("当前平台不支持 DPAPI 加密".to_string())
            }
        }

        fn unprotect(&self, hex: &str) -> Result<Option<String>, String> {
            if hex.trim().is_empty() {
                return Ok(None);
            }
            let Some(cipher) = from_hex(hex) else {
                return Err("密文不是有效的 hex".to_string());
            };
            #[cfg(windows)]
            {
                let mut input = cipher;
                let blob_in = Blob {
                    cb: input.len() as u32,
                    pb: input.as_mut_ptr(),
                };
                let mut blob_out = Blob {
                    cb: 0,
                    pb: ptr::null_mut(),
                };
                let ok = unsafe {
                    CryptUnprotectData(
                        &blob_in,
                        ptr::null_mut(),
                        ptr::null(),
                        ptr::null_mut(),
                        ptr::null_mut(),
                        CRYPTPROTECT_UI_FORBIDDEN,
                        &mut blob_out,
                    )
                };
                if ok == 0 || blob_out.pb.is_null() {
                    let err = std::io::Error::last_os_error();
                    return Err(format!("DPAPI 解密失败：{err}"));
                }
                let plain = unsafe {
                    std::slice::from_raw_parts(blob_out.pb, blob_out.cb as usize).to_vec()
                };
                unsafe { LocalFree(blob_out.pb as *mut c_void) };
                String::from_utf8(plain)
                    .map(Some)
                    .map_err(|_| "解密结果不是有效的 UTF-8".to_string())
            }
            #[cfg(not(windows))]
            {
                let _ = cipher;
                Err("当前平台不支持 DPAPI 解密".to_string())
            }
        }
    }

    fn to_hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    fn from_hex(text: &str) -> Option<Vec<u8>> {
        let text = text.trim();
        if !text.len().is_multiple_of(2) {
            return None;
        }
        let mut out = Vec::with_capacity(text.len() / 2);
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let hi = (bytes[i] as char).to_digit(16)?;
            let lo = (bytes[i + 1] as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
            i += 2;
        }
        Some(out)
    }

    /// 兼容旧测试调用：加密失败返回空串；保存配置请使用 [`SecretProtector`] 以便保留旧密文并提示失败。
    #[cfg(test)]
    pub fn protect(plain: &str) -> String {
        DpapiProtector.protect(plain).unwrap_or_default()
    }

    /// 兼容旧调用：解密失败按未设置处理；需要区分失败原因时使用 [`SecretProtector`]。
    pub fn unprotect(hex: &str) -> Option<String> {
        DpapiProtector.unprotect(hex).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_density_field_is_ignored_and_not_reserialized() {
        let legacy: Settings =
            serde_json::from_str(r#"{"density":"compact","theme_mode":"dark"}"#).unwrap();
        assert_eq!(legacy.theme_mode, ThemeMode::Dark);
        let default = Settings::default();
        assert_eq!(legacy.accent, default.accent);
        assert_eq!(legacy.terminal_font, default.terminal_font);
        let expected = Settings {
            theme_mode: ThemeMode::Dark,
            ..Default::default()
        };
        assert_eq!(legacy, expected);
        let text = serde_json::to_string(&Settings::default()).unwrap();
        assert!(
            !text.contains("\"density\""),
            "density 字段不应再被序列化：{text}"
        );
    }

    #[test]
    fn window_state_roundtrips_in_config_file() {
        let file = ConfigFile {
            window: WindowState {
                x: Some(100.),
                y: Some(80.),
                width: Some(1600.),
                height: Some(900.),
                maximized: true,
            },
            ..ConfigFile::default()
        };
        let text = serde_json::to_string(&file).unwrap();
        let back: ConfigFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.window, file.window);
    }

    #[test]
    fn secret_roundtrip_on_windows() {
        let cipher = secret::protect("P@ssw0rd-2026");
        assert_ne!(cipher, "P@ssw0rd-2026");
        #[cfg(windows)]
        assert_eq!(secret::unprotect(&cipher).as_deref(), Some("P@ssw0rd-2026"));
    }

    #[test]
    fn empty_secret_stays_empty() {
        assert_eq!(secret::protect(""), "");
        assert_eq!(secret::unprotect(""), None);
    }

    #[test]
    fn ai_config_requires_endpoint_and_model() {
        let mut ai = AiConfig::default();
        assert!(!ai.is_configured());
        ai.endpoint = "https://api.example.com/v1".into();
        assert!(!ai.is_configured());
        ai.model = "test-model".into();
        assert!(ai.is_configured());
    }

    #[test]
    fn legacy_config_without_settings_uses_defaults() {
        let mut file: ConfigFile = serde_json::from_str(r#"{"groups":[]}"#).unwrap();
        assert_eq!(file.settings, Settings::default());
        assert_eq!(file.settings.cursor_style, CursorStyle::Bar);
        assert!(file.workspace.is_none());
        file.settings.theme_mode = ThemeMode::Dark;
        file.settings.accent = AccentColor::Purple;
        file.settings.terminal_font = "Consolas".into();
        file.settings.cursor_style = CursorStyle::Underline;
        file.workspace = Some(SavedWorkspace {
            sessions: vec![SavedSession {
                name: "新会话".into(),
                host_ids: vec![3, 7],
                active_terminal: Some(1),
            }],
            active_session: 0,
        });
        let text = serde_json::to_string(&file).unwrap();
        let back: ConfigFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.settings, file.settings);
        assert_eq!(back.workspace.unwrap().sessions[0].host_ids, vec![3, 7]);
    }

    #[test]
    fn legacy_terminal_background_field_is_ignored() {
        // 旧配置中的终端独立背景图字段已被移除，读取旧文件应正常反序列化为默认设置。
        let legacy: Settings =
            serde_json::from_str(r#"{"terminal_background_image":"C:/old.png"}"#).unwrap();
        assert_eq!(legacy.app_background_image, "");
        assert_eq!(legacy.app_background_transparency, 60);
    }

    #[test]
    fn legacy_terminal_font_values_map_to_family_names() {
        let legacy: Settings = serde_json::from_str(r#"{"terminal_font":"consolas"}"#).unwrap();
        assert_eq!(legacy.terminal_font, "Consolas");
        let legacy: Settings = serde_json::from_str(r#"{"terminal_font":"courier_new"}"#).unwrap();
        assert_eq!(legacy.terminal_font, "Courier New");
        let round = serde_json::to_string(&Settings::default()).unwrap();
        let back: Settings = serde_json::from_str(&round).unwrap();
        assert_eq!(back.terminal_font, "Cascadia Mono");
    }

    #[test]
    fn settings_sanitized_clamps_out_of_range_values() {
        let s = Settings {
            terminal_font_size: 99,
            monitor_interval_secs: 0,
            ssh_timeout_secs: 999,
            command_timeout_secs: 9999,
            audit_limit: 1,
            left_panel_width: f32::NAN,
            right_panel_width: 10.0,
            right_panel_panel: "FILES".into(),
            app_background_transparency: 150,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.terminal_font_size, 24);
        assert_eq!(s.app_background_transparency, 100);
        assert_eq!(s.monitor_interval_secs, 1);
        assert_eq!(s.ssh_timeout_secs, 120);
        assert_eq!(s.command_timeout_secs, 600);
        assert_eq!(s.audit_limit, 10);
        assert_eq!(s.left_panel_width, 200.0);
        assert_eq!(s.right_panel_width, 300.0);
        assert_eq!(s.right_panel_panel, "files");
    }

    #[test]
    fn corrupt_config_is_backed_up_and_reports_warning() {
        let dir = std::env::temp_dir().join(format!(
            "stars-termai-config-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, "{ not valid json").unwrap();
        let loaded = load_from_path(&path);
        assert!(loaded.load_failed);
        assert!(!loaded.warnings.is_empty());
        assert!(loaded.warnings[0].contains("已备份"));
        assert_eq!(loaded.settings, Settings::default());
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).unwrap(),
            "{ not valid json"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_keeps_old_ciphertext_and_returns_warning_when_protect_fails() {
        struct FailingProtector;
        impl secret::SecretProtector for FailingProtector {
            fn protect(&self, _plain: &str) -> Result<String, String> {
                Err("模拟 DPAPI 加密失败".to_string())
            }
            fn unprotect(&self, _enc: &str) -> Result<Option<String>, String> {
                Err("模拟 DPAPI 解密失败".to_string())
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "stars-termai-save-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(
            &path,
            r#"{"config_version":2,"groups":[{"name":"prod","hosts":[{"id":7,"addr":"10.0.0.7","port":22,"username":"root","password_enc":"old-cipher"}]}],"ai":{"endpoint":"https://x/v1","model":"m","api_key_enc":"old-ai-cipher"}}"#,
        )
        .unwrap();

        let groups = vec![HostGroup {
            name: "prod".into(),
            hosts: vec![Host {
                id: 7,
                addr: "10.0.0.7".into(),
                alias: String::new(),
                status: HostStatus::Offline,
                port: 22,
                username: "root".into(),
                password: "new-password".into(),
            }],
        }];
        let ai = AiConfig {
            endpoint: "https://x/v1".into(),
            model: "m".into(),
            api_key: "new-key".into(),
        };
        let warnings = save_to_path_with_protector(
            &path,
            &groups,
            &ai,
            &Settings::default(),
            None,
            &WindowState::default(),
            &FailingProtector,
        )
        .expect("配置仍应保存成功");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("10.0.0.7") && w.contains("加密失败")),
            "应返回可见的失败信息：{warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("AI 接口密钥")),
            "AI 密钥失败也应提示：{warnings:?}"
        );
        let saved: ConfigFile = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.groups[0].hosts[0].password_enc, "old-cipher");
        assert_eq!(saved.ai.api_key_enc, "old-ai-cipher");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undecryptable_ciphertext_produces_warning() {
        let dir = std::env::temp_dir().join(format!(
            "stars-termai-config-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(
            &path,
            r#"{"config_version":2,"groups":[{"name":"g","hosts":[{"id":1,"addr":"10.0.0.9","username":"root","password_enc":"deadbeef"}]}],"ai":{"endpoint":"https://x/v1","model":"m","api_key_enc":"deadbeef"}}"#,
        )
        .unwrap();
        let loaded = load_from_path(&path);
        assert!(!loaded.load_failed);
        assert_eq!(loaded.groups[0].hosts[0].password, "");
        assert!(loaded.warnings.iter().any(|w| w.contains("10.0.0.9")));
        assert!(loaded.warnings.iter().any(|w| w.contains("AI 接口密钥")));
        let _ = fs::remove_dir_all(&dir);
    }
}

//! 真实 SSH 后端：russh + russh-sftp + tokio。
//!
//! - 命令执行 / 状态采集：每次操作一条新 SSH 连接，exec 通道收集输出（带超时）；
//! - SFTP：目录列表、主目录解析、上传、下载、建目录；
//! - 交互终端：独立线程运行 tokio 运行时，打开 PTY + shell 通道，
//!   输入/输出经通道与界面线程交互（[`open_shell`]）。
//!
//! 所有对外方法都是阻塞的，调用方负责放到后台线程/任务里执行；失败一律返回可读原因。

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use russh::ChannelMsg;
use russh::client::{self, Config, Handle};
use russh::keys::{HashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc as tokio_mpsc;

use crate::model::{
    DiskRow, FileEntry, Gauge, Host, Level, MonitorSnapshot, NetMetric, ProcessRow,
};
use crate::protocol::local::{atomic_replace, format_time, human_size, sort_entries};
use crate::protocol::{CancelToken, ProtocolError, RemoteBackend, TransferProgress};
use crate::time_util;

/// 建立 SSH 连接 / 认证的默认超时（秒）；可由设置里的「SSH 连接超时」在运行时调整。
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;
static CONNECT_TIMEOUT_SECS: AtomicU64 = AtomicU64::new(DEFAULT_CONNECT_TIMEOUT_SECS);
/// AI 命令执行的默认超时（秒）；可由设置「AI 命令执行超时」调整（5–600）。
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;
static COMMAND_TIMEOUT_SECS: AtomicU64 = AtomicU64::new(DEFAULT_COMMAND_TIMEOUT_SECS);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(600);
/// 单次命令输出保留上限（256KB）；超出后继续 drain 通道但不再累积，避免远端阻塞。
pub const MAX_EXEC_OUTPUT_BYTES: usize = 256 * 1024;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(30);
const HOST_KEY_MISMATCH_MESSAGE: &str = "主机密钥与首次记录不一致，可能存在中间人攻击；如确认主机已重装，请删除 known_hosts 中对应条目后重试";

/// 更新 SSH 连接超时（1–120 秒），立即对之后建立的新连接生效。
pub fn set_connect_timeout(secs: u64) {
    CONNECT_TIMEOUT_SECS.store(secs.clamp(1, 120), Ordering::Relaxed);
}

fn connect_timeout() -> Duration {
    Duration::from_secs(CONNECT_TIMEOUT_SECS.load(Ordering::Relaxed).max(1))
}

/// 更新 AI 命令执行超时（5–600 秒），立即对之后发起的命令生效。
pub fn set_command_timeout(secs: u64) {
    COMMAND_TIMEOUT_SECS.store(secs.clamp(5, 600), Ordering::Relaxed);
}

fn command_timeout() -> Duration {
    Duration::from_secs(COMMAND_TIMEOUT_SECS.load(Ordering::Relaxed).clamp(5, 600))
}

pub struct SshBackend;

impl SshBackend {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SshBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn io(err: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::Io(err.to_string())
}

static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();

/// SSH 会话池空闲超时与容量上限：超时/超限的旧连接自动淘汰，避免长期运行持续占用资源。
const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const SESSION_POOL_MAX_ENTRIES: usize = 16;
const SESSION_SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// 全局共享的 tokio 运行时（多线程，固定少量 worker）：SSH 连接池、命令执行、
/// SFTP 与交互 shell 线程都复用它，避免每次操作都新建/销毁运行时。
fn runtime() -> Result<&'static tokio::runtime::Runtime, ProtocolError> {
    RUNTIME
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("stars-termai-ssh")
                .enable_all()
                .build()
                .map_err(|e| format!("创建异步运行时失败：{e}"))?;
            runtime.spawn(async {
                let mut ticker = tokio::time::interval(SESSION_SWEEP_INTERVAL);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    prune_session_pool();
                }
            });
            Ok(runtime)
        })
        .as_ref()
        .map_err(|e| io(e.clone()))
}

// ---------------------------------------------------------------- 主机密钥 TOFU

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct HostKeyRecord {
    algorithm: String,
    fingerprint: String,
}

/// 已知主机密钥文件：`%APPDATA%\StarsTermAI\known_hosts.json`。
pub fn known_hosts_path() -> PathBuf {
    dirs::data_dir()
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("StarsTermAI")
        .join("known_hosts.json")
}

fn load_known_hosts_file(path: &Path) -> HashMap<String, HostKeyRecord> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_known_hosts_file(path: &Path, map: &HashMap<String, HostKeyRecord>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

/// TOFU 校验：首次记录算法 + SHA-256 指纹；一致接受；不一致拒绝并返回明确原因。
/// 文件读取失败或损坏时视为空记录并重新记录。
#[cfg(test)]
fn verify_or_record_host_key_at(
    path: &Path,
    host_key: &str,
    algorithm: &str,
    fingerprint: &str,
) -> Result<(), String> {
    let mut map = load_known_hosts_file(path);
    if let Some(existing) = map.get(host_key) {
        if existing.fingerprint.eq_ignore_ascii_case(fingerprint) {
            return Ok(());
        }
        return Err(HOST_KEY_MISMATCH_MESSAGE.to_string());
    }
    map.insert(
        host_key.to_string(),
        HostKeyRecord {
            algorithm: algorithm.to_string(),
            fingerprint: fingerprint.to_string(),
        },
    );
    save_known_hosts_file(path, &map)
}

/// 当前已信任主机密钥条数（供系统设置展示）。
pub fn known_host_count() -> usize {
    let cache = known_hosts_cache();
    let map = cache.lock().unwrap_or_else(|e| e.into_inner());
    map.len()
}

/// 清空已信任主机密钥（供设置中带确认的按钮调用）。返回清除前记录数。
pub fn clear_known_hosts() -> Result<usize, String> {
    let cache = known_hosts_cache();
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    let count = map.len();
    map.clear();
    let path = known_hosts_path();
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除已知主机密钥文件失败：{e}"))?;
    }
    Ok(count)
}

/// 生产环境的内存 known_hosts 缓存：首次访问时从磁盘加载一次，之后读取/写入都在锁内串行化。
fn known_hosts_cache() -> &'static Mutex<HashMap<String, HostKeyRecord>> {
    static CACHE: OnceLock<Mutex<HashMap<String, HostKeyRecord>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(load_known_hosts_file(&known_hosts_path())))
}

/// 异步路径使用：缓存校验 + 落盘整体放到阻塞线程池，避免在 SSH 握手 async 任务里做文件 IO。
async fn verify_or_record_host_key_cached(
    host_key: &str,
    algorithm: &str,
    fingerprint: &str,
) -> Result<(), String> {
    let host_key = host_key.to_string();
    let algorithm = algorithm.to_string();
    let fingerprint = fingerprint.to_string();
    let path = known_hosts_path();
    tokio::task::spawn_blocking(move || {
        let cache = known_hosts_cache();
        let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = map.get(&host_key) {
            if existing.fingerprint.eq_ignore_ascii_case(&fingerprint) {
                return Ok(());
            }
            return Err(HOST_KEY_MISMATCH_MESSAGE.to_string());
        }
        map.insert(
            host_key.clone(),
            HostKeyRecord {
                algorithm,
                fingerprint,
            },
        );
        if let Err(err) = save_known_hosts_file(&path, &map) {
            // 落盘失败时回滚内存缓存，保持与磁盘一致。
            map.remove(&host_key);
            return Err(err);
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("主机密钥校验任务异常：{e}"))?
}

struct TofuHandler {
    host_key: String,
    reject_reason: Arc<Mutex<Option<String>>>,
}

impl client::Handler for TofuHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();
        let algorithm = key.algorithm().to_string();
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        match verify_or_record_host_key_cached(&self.host_key, &algorithm, &fingerprint).await {
            Ok(()) => Ok(true),
            Err(msg) => {
                if let Ok(mut slot) = self.reject_reason.lock() {
                    *slot = Some(msg);
                }
                Ok(false)
            }
        }
    }
}

fn conn_key(host: &Host) -> ConnKey {
    let addr = host.addr.trim().to_string();
    let port = if host.port == 0 { 22 } else { host.port };
    let user = if host.username.trim().is_empty() {
        "root".to_string()
    } else {
        host.username.trim().to_string()
    };
    // FNV-1a 64 位哈希，仅用于区分不同密码的连接缓存键，不落盘。
    let mut pass_hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in host.password.as_bytes() {
        pass_hash ^= *b as u64;
        pass_hash = pass_hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    ConnKey {
        addr,
        port,
        user,
        pass_hash,
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ConnKey {
    addr: String,
    port: u16,
    user: String,
    pass_hash: u64,
}

type SharedSession = Arc<tokio::sync::Mutex<Handle<TofuHandler>>>;

struct PoolEntry {
    session: SharedSession,
    last_used: Instant,
}

fn session_pool() -> &'static Mutex<HashMap<ConnKey, PoolEntry>> {
    static POOL: OnceLock<Mutex<HashMap<ConnKey, PoolEntry>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

struct CachedSftp {
    sftp: Arc<SftpSession>,
    last_used: Instant,
}

fn sftp_cache() -> &'static Mutex<HashMap<ConnKey, CachedSftp>> {
    static CACHE: OnceLock<Mutex<HashMap<ConnKey, CachedSftp>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remove_cached_sftp(key: &ConnKey) {
    let _ = sftp_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 清理池中空闲超时的连接；仍被调用方持有的会话视为使用中并刷新时间戳。
fn prune_session_pool() {
    let now = Instant::now();
    let mut map = session_pool().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, entry| {
        if Arc::strong_count(&entry.session) > 1 {
            entry.last_used = now;
            true
        } else {
            now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT
        }
    });
    let live: std::collections::HashSet<ConnKey> = map.keys().cloned().collect();
    let mut sftp = sftp_cache().lock().unwrap_or_else(|e| e.into_inner());
    sftp.retain(|key, entry| {
        live.contains(key) && now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT
    });
}

/// 池容量达到上限时淘汰最久未使用的空闲连接；若全部使用中则退回按最久未用淘汰。
fn evict_lru_pool_entry(map: &mut HashMap<ConnKey, PoolEntry>) {
    let idle_key = map
        .iter()
        .filter(|(_, entry)| Arc::strong_count(&entry.session) <= 1)
        .min_by_key(|(_, entry)| entry.last_used)
        .map(|(key, _)| key.clone());
    let victim = idle_key.or_else(|| {
        map.iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone())
    });
    if let Some(key) = victim {
        map.remove(&key);
        remove_cached_sftp(&key);
    }
}

async fn get_session(host: &Host, force_new: bool) -> Result<SharedSession, ProtocolError> {
    let key = conn_key(host);
    let now = Instant::now();
    if !force_new {
        let mut map = session_pool().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, entry| {
            if Arc::strong_count(&entry.session) > 1 {
                entry.last_used = now;
                true
            } else {
                now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT
            }
        });
        if let Some(entry) = map.get_mut(&key) {
            entry.last_used = now;
            return Ok(entry.session.clone());
        }
    }
    let handle = connect_async(host).await?;
    let shared = Arc::new(tokio::sync::Mutex::new(handle));
    let now = Instant::now();
    let mut map = session_pool().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, entry| {
        if Arc::strong_count(&entry.session) > 1 {
            entry.last_used = now;
            true
        } else {
            now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT
        }
    });
    if !map.contains_key(&key) && map.len() >= SESSION_POOL_MAX_ENTRIES {
        evict_lru_pool_entry(&mut map);
    }
    map.insert(
        key,
        PoolEntry {
            session: shared.clone(),
            last_used: now,
        },
    );
    Ok(shared)
}

fn invalidate_session(host: &Host) {
    let key = conn_key(host);
    let _ = session_pool()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    remove_cached_sftp(&key);
}

/// 连接级错误允许重试一次；超时不重试，避免把命令超时放大为两倍。
fn is_retryable_conn_error(message: &str) -> bool {
    let msg = message.to_ascii_lowercase();
    if msg.contains("超时") || msg.contains("主机密钥") || msg.contains("认证") {
        return false;
    }
    [
        "连接已关闭",
        "ssh 会话",
        "连接中断",
        "连接失败",
        "打开 ssh 会话失败",
        "执行远端命令失败",
        "发送",
        "channel",
        "eof",
        "reset",
        "broken pipe",
        "not connected",
    ]
    .iter()
    .any(|needle| msg.contains(needle))
}

async fn connect_async(host: &Host) -> Result<Handle<TofuHandler>, ProtocolError> {
    let addr = host.addr.trim().to_string();
    let port = if host.port == 0 { 22 } else { host.port };
    let config = Arc::new(Config::default());
    let reject_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let handler = TofuHandler {
        host_key: format!("{addr}:{port}"),
        reject_reason: reject_reason.clone(),
    };
    let connecting = client::connect(config, (addr.clone(), port), handler);
    let timeout = connect_timeout();
    let mut session = match tokio::time::timeout(timeout, connecting).await {
        Ok(Ok(session)) => session,
        Ok(Err(err)) => {
            if let Some(msg) = reject_reason.lock().ok().and_then(|mut slot| slot.take()) {
                return Err(io(msg));
            }
            return Err(io(format!("连接 {addr}:{port} 失败：{err}")));
        }
        Err(_) => return Err(io(format!("连接 {addr}:{port} 超时"))),
    };
    let user = if host.username.trim().is_empty() {
        "root"
    } else {
        host.username.trim()
    };
    let pass = host.password.clone();
    let auth = session.authenticate_password(user, pass);
    let result = tokio::time::timeout(timeout, auth)
        .await
        .map_err(|_| io(format!("{user}@{addr} 认证超时")))?
        .map_err(|e| io(format!("密码认证出错：{e}")))?;
    if !result.success() {
        return Err(io(format!(
            "{user}@{addr}:{port} 认证被拒绝（请检查登录账户或密码）"
        )));
    }
    Ok(session)
}

/// 通道异常关闭且未收到 ExitStatus 时追加到命令结果末尾的固定文案，上层与模型据此不得误判成功。
pub const EXIT_CODE_UNKNOWN_MARKER: &str = "[exit code unknown: channel closed without ExitStatus]";

/// 单次命令执行结果。
struct ExecOutput {
    bytes: Vec<u8>,
    truncated: bool,
    exit_code: Option<u32>,
    exit_signal: Option<String>,
}

/// 向有上限的输出缓冲追加数据，返回是否发生截断；超限后继续 drain 但不累积。
fn append_limited(out: &mut Vec<u8>, truncated: &mut bool, data: &[u8], limit: usize) {
    if out.len() >= limit {
        if !data.is_empty() {
            *truncated = true;
        }
        return;
    }
    let room = limit - out.len();
    if data.len() > room {
        out.extend_from_slice(&data[..room]);
        *truncated = true;
    } else {
        out.extend_from_slice(data);
    }
}

async fn exec_attempt(
    session: &SharedSession,
    cmd: &[u8],
    max_bytes: usize,
) -> Result<ExecOutput, ProtocolError> {
    let channel = {
        let guard = session.lock().await;
        if guard.is_closed() {
            return Err(io("SSH 连接已关闭"));
        }
        guard
            .channel_open_session()
            .await
            .map_err(|e| io(format!("打开 SSH 会话失败：{e}")))?
    };
    channel
        .exec(true, cmd.to_vec())
        .await
        .map_err(|e| io(format!("执行远端命令失败：{e}")))?;
    let mut out: Vec<u8> = Vec::new();
    let mut truncated = false;
    // 初始为 None：只有真正收到 ExitStatus 才算拿到退出码，避免通道异常关闭被误报为成功。
    let mut code: Option<u32> = None;
    let mut signal: Option<String> = None;
    let mut channel = channel;
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data } => {
                append_limited(&mut out, &mut truncated, &data, max_bytes);
            }
            ChannelMsg::ExtendedData { data, .. } => {
                append_limited(&mut out, &mut truncated, &data, max_bytes);
            }
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            ChannelMsg::ExitSignal { signal_name, .. } => {
                signal = Some(format!("{signal_name:?}"));
            }
            _ => {}
        }
    }
    Ok(ExecOutput {
        bytes: out,
        truncated,
        exit_code: code,
        exit_signal: signal,
    })
}

/// 执行远端命令（复用连接池，失败失效后重试一次），返回限长后的输出。
fn exec_with_timeout(
    host: &Host,
    command: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<ExecOutput, ProtocolError> {
    let rt = runtime()?;
    let cmd = command.as_bytes().to_vec();
    rt.block_on(async move {
        let mut last_err: Option<ProtocolError> = None;
        for attempt in 0..2 {
            let session = match get_session(host, attempt > 0).await {
                Ok(session) => session,
                Err(err) => {
                    let retryable = is_retryable_conn_error(&err.to_string());
                    if attempt == 0 && retryable {
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
            };
            let attempt_res =
                tokio::time::timeout(timeout, exec_attempt(&session, &cmd, max_bytes)).await;
            match attempt_res {
                Ok(Ok(out)) => return Ok(out),
                Ok(Err(err)) => {
                    invalidate_session(host);
                    if attempt == 0 && is_retryable_conn_error(&err.to_string()) {
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
                Err(_) => {
                    invalidate_session(host);
                    return Err(io(format!("执行远端命令超时（{} 秒）", timeout.as_secs())));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| io("执行远端命令失败")))
    })
}

fn exec_for_command(host: &Host, command: &str) -> Result<ExecOutput, ProtocolError> {
    exec_with_timeout(host, command, command_timeout(), MAX_EXEC_OUTPUT_BYTES)
}

/// 统一格式化命令输出：退出码未知或被信号终止时都明确标注，避免上层把异常关闭当成成功。
fn format_command_result(
    bytes: &[u8],
    exit_code: Option<u32>,
    exit_signal: Option<&str>,
    truncated: bool,
) -> String {
    let mut text = String::from_utf8_lossy(bytes)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    let mut append_line = |line: &str| {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
    };
    if let Some(signal) = exit_signal {
        append_line(&format!("[命令被信号终止：{signal}]"));
    }
    if let Some(code) = exit_code {
        if code != 0 {
            append_line(&format!("[命令退出码 {code}]"));
        }
    } else {
        // 退出码未知的固定标记必须留在最后一行，供模型识别并禁止断言命令成功。
        if truncated {
            append_line("[输出过长已截断，仅保留前 256KB]");
        }
        append_line(EXIT_CODE_UNKNOWN_MARKER);
        return text;
    }
    if truncated {
        append_line("[输出过长已截断，仅保留前 256KB]");
    }
    if text.is_empty() && exit_signal.is_none() {
        text = "（命令执行成功，无输出）".to_string();
    }
    text
}

// ---------------------------------------------------------------- 状态采集脚本与解析

/// 一次采集全部监控指标的远程脚本（只用 POSIX sh + /proc + procps）。
const SNAPSHOT_SCRIPT: &str = r#"export LC_ALL=C
echo '@@HOST'; hostname 2>/dev/null || uname -n
echo '@@OS'; (. /etc/os-release 2>/dev/null; printf '%s\n' "${PRETTY_NAME:-$(uname -s)}")
echo '@@UPTIME'; uptime -p 2>/dev/null | sed 's/^up //'
echo '@@CPU1'; head -n 1 /proc/stat
echo '@@NPROC'; (nproc 2>/dev/null || grep -c '^processor' /proc/cpuinfo)
echo '@@LOAD'; cat /proc/loadavg
sleep 0.4
echo '@@CPU2'; head -n 1 /proc/stat
echo '@@MEM'; free -b | sed -n '2p'
echo '@@DISK'; df -P -B1 2>/dev/null | tail -n +2
echo '@@NET1'; cat /proc/net/dev
sleep 0.4
echo '@@NET2'; cat /proc/net/dev
echo '@@PS'; ps -eo pid,comm,pcpu,rss,stat --sort=-pcpu 2>/dev/null | head -n 11
echo '@@DATE'; date '+%H:%M:%S'
"#;

fn split_sections(text: &str) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(tag) = line.strip_prefix("@@") {
            let tag = tag.trim().to_string();
            map.entry(tag.clone()).or_default();
            current = Some(tag);
        } else if let Some(tag) = &current
            && let Some(list) = map.get_mut(tag)
        {
            list.push(line.to_string());
        }
    }
    map
}

fn sec<'a>(map: &'a HashMap<String, Vec<String>>, name: &str) -> &'a [String] {
    map.get(name).map(|v| v.as_slice()).unwrap_or(&[])
}

fn first_nonempty(lines: &[String]) -> &str {
    lines
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

/// `/proc/stat` 的 cpu 行 → (总时间, 空闲时间)。
fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let nums: Vec<u64> = parts.filter_map(|s| s.parse().ok()).collect();
    if nums.len() < 5 {
        return None;
    }
    let total: u64 = nums.iter().take(8).sum();
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

fn cpu_percent(first: &str, second: &str) -> u8 {
    let (Some((t1, i1)), Some((t2, i2))) = (parse_cpu_line(first), parse_cpu_line(second)) else {
        return 0;
    };
    if t2 <= t1 {
        return 0;
    }
    let dt = (t2 - t1) as f64;
    let busy = dt - (i2.saturating_sub(i1)) as f64;
    ((busy / dt) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// `/proc/net/dev` → (rx 字节, tx 字节, 第一个非 lo 网卡名)。
fn parse_net_dev(lines: &[String]) -> (u64, u64, Option<String>) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut iface = None;
    for line in lines {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || name == "lo" {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        rx += cols[0].parse::<u64>().unwrap_or(0);
        tx += cols[8].parse::<u64>().unwrap_or(0);
        if iface.is_none() {
            iface = Some(name.to_string());
        }
    }
    (rx, tx, iface)
}

/// 解析 `free -b` 的 Mem 行，返回 (total, used, cache)。索引：0 total、1 used、
/// 2 free、3 shared、4 buff/cache、5 available；使用量按 total - available 计算。
fn parse_mem(line: &str) -> Option<(u64, u64, u64)> {
    let cols: Vec<&str> = line.split_whitespace().collect();
    let nums: Vec<u64> = cols
        .iter()
        .skip(1)
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    if nums.len() < 6 {
        return None;
    }
    let total = nums[0];
    let cache = nums[4];
    let available = nums[5];
    let used = total.saturating_sub(available);
    Some((total, used, cache))
}

fn parse_disks(lines: &[String]) -> Vec<DiskRow> {
    let mut disks = Vec::new();
    for line in lines {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let Ok(total) = cols[1].parse::<u64>() else {
            continue;
        };
        let used = cols[2].parse::<u64>().unwrap_or(0);
        if total == 0 {
            continue;
        }
        let mount = cols[5];
        if ["/dev", "/sys", "/proc", "/run", "/snap"]
            .iter()
            .any(|p| mount.starts_with(p))
        {
            continue;
        }
        let percent = cols[4]
            .trim_end_matches('%')
            .parse::<u8>()
            .unwrap_or_else(|_| ((used as f64 / total as f64) * 100.0).round() as u8)
            .min(100);
        disks.push(DiskRow {
            device: cols[0].to_string(),
            mount: mount.to_string(),
            usage: format!("{} / {}", human_size(used), human_size(total)),
            percent,
        });
    }
    disks
}

fn parse_processes(lines: &[String]) -> Vec<ProcessRow> {
    let mut rows = Vec::new();
    for line in lines {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        let Ok(pid) = cols[0].parse::<u32>() else {
            continue;
        };
        let rss_kb = cols[3].parse::<u64>().unwrap_or(0);
        let stat = cols[4];
        let running = !stat.starts_with('Z') && !stat.starts_with('T');
        rows.push(ProcessRow {
            name: cols[1].to_string(),
            pid,
            cpu: cols[2].to_string(),
            mem: human_size(rss_kb * 1024),
            running,
        });
        if rows.len() >= 10 {
            break;
        }
    }
    rows
}

/// 把采集脚本的输出解析成界面所需的 [`MonitorSnapshot`]。
pub fn parse_snapshot(host: &Host, text: &str) -> Option<MonitorSnapshot> {
    let map = split_sections(text);
    let host_lines = sec(&map, "HOST");
    let os_lines = sec(&map, "OS");
    if host_lines.is_empty() && os_lines.is_empty() {
        return None;
    }
    let host_name = first_nonempty(host_lines);
    let host_name = if host_name.is_empty() {
        host.addr.clone()
    } else {
        host_name.to_string()
    };
    let os = first_nonempty(os_lines).to_string();
    let uptime = first_nonempty(sec(&map, "UPTIME"))
        .trim_start_matches("up ")
        .to_string();
    let nproc: u32 = first_nonempty(sec(&map, "NPROC"))
        .parse()
        .unwrap_or(1)
        .max(1);
    let load_line = first_nonempty(sec(&map, "LOAD"));
    let load_parts: Vec<&str> = load_line.split_whitespace().collect();
    let l1 = load_parts.first().copied().unwrap_or("0");
    let l5 = load_parts.get(1).copied().unwrap_or("0");
    let l15 = load_parts.get(2).copied().unwrap_or("0");

    let cpu1 = first_nonempty(sec(&map, "CPU1"));
    let cpu2 = first_nonempty(sec(&map, "CPU2"));
    let cpu_pct = cpu_percent(cpu1, cpu2);

    let mut mem_pct = 0u8;
    let mut mem_sub = String::from("无内存信息");
    if let Some((total, used, cache)) = parse_mem(first_nonempty(sec(&map, "MEM"))) {
        // 内存使用率按 (total - available) / total 计算（parse_mem 已用 available 求 used）。
        if total > 0 {
            mem_pct = ((used as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8;
        }
        mem_sub = format!(
            "{} / {} · 缓存 {}",
            human_size(used),
            human_size(total),
            human_size(cache)
        );
    }

    let disks = parse_disks(sec(&map, "DISK"));
    let root_disk = disks
        .iter()
        .find(|d| d.mount == "/")
        .or_else(|| disks.iter().max_by_key(|d| d.percent));
    let (disk_pct, disk_sub) = match root_disk {
        Some(d) => (d.percent, format!("{} · 挂载 {}", d.usage, d.mount)),
        None => (0, "无磁盘信息".to_string()),
    };

    let net1 = parse_net_dev(sec(&map, "NET1"));
    let net2 = parse_net_dev(sec(&map, "NET2"));
    let dt = 0.4f64;
    let rx_mb = ((net2.0.saturating_sub(net1.0)) as f64 / dt / 1024.0 / 1024.0).abs();
    let tx_mb = ((net2.1.saturating_sub(net1.1)) as f64 / dt / 1024.0 / 1024.0).abs();
    let net_iface = net2.2.or(net1.2).unwrap_or_else(|| "网卡".to_string());

    let processes = parse_processes(sec(&map, "PS"));
    let collected = first_nonempty(sec(&map, "DATE"));
    let collected_at = if collected.is_empty() {
        time_util::now_hms()
    } else {
        collected.to_string()
    };

    Some(MonitorSnapshot {
        host_name,
        ip: host.addr.clone(),
        os,
        uptime,
        collected_at,
        cpu: Gauge {
            percent: cpu_pct,
            sub: format!("{nproc} 核 · 负载 {l1} / {l5} / {l15}"),
            level: Level::from_percent(cpu_pct),
        },
        mem: Gauge {
            percent: mem_pct,
            sub: mem_sub,
            level: Level::from_percent(mem_pct),
        },
        disk: Gauge {
            percent: disk_pct,
            sub: disk_sub,
            level: Level::from_percent(disk_pct),
        },
        net: NetMetric {
            value: format!("{rx_mb:.2} / {tx_mb:.2} MB/s"),
            sub: format!("↓ 接收 · ↑ 发送 · {net_iface}"),
        },
        processes,
        disks,
    })
}

// ---------------------------------------------------------------- SFTP

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = Result<T, ProtocolError>> + 'a>>;

/// SFTP 通道是否出现损坏/断开迹象：缓存会话在此类错误时丢弃并重试一次以自愈。
fn is_sftp_session_broken(message: &str) -> bool {
    let msg = message.to_ascii_lowercase();
    [
        "channel",
        "eof",
        "closed",
        "closed channel",
        "not connected",
        "broken pipe",
        "sftp 会话",
        "sftp session",
        "ssh 连接已关闭",
    ]
    .iter()
    .any(|needle| msg.contains(needle))
}

/// 获取（或创建）当前 SSH 连接上的缓存 SFTP 会话；返回 `(会话, 是否复用缓存)`。
async fn get_sftp_session(
    host: &Host,
    session: &SharedSession,
) -> Result<(Arc<SftpSession>, bool), ProtocolError> {
    let key = conn_key(host);
    let now = Instant::now();
    {
        let mut cache = sftp_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get_mut(&key) {
            if now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT {
                entry.last_used = now;
                return Ok((entry.sftp.clone(), true));
            }
            cache.remove(&key);
        }
    }
    let channel = {
        let guard = session.lock().await;
        if guard.is_closed() {
            return Err(io("SSH 连接已关闭"));
        }
        guard
            .channel_open_session()
            .await
            .map_err(|e| io(format!("打开 SSH 会话失败：{e}")))?
    };
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| io(format!("请求 SFTP 子系统失败：{e}")))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| io(format!("启动 SFTP 会话失败：{e}")))?;
    let sftp = Arc::new(sftp);
    let now = Instant::now();
    let mut cache = sftp_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, entry| now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT);
    cache.insert(
        key,
        CachedSftp {
            sftp: sftp.clone(),
            last_used: now,
        },
    );
    Ok((sftp, false))
}

fn with_sftp<T>(
    host: &Host,
    timeout: Duration,
    f: impl for<'a> Fn(&'a SftpSession) -> BoxFut<'a, T>,
) -> Result<T, ProtocolError> {
    let rt = runtime()?;
    rt.block_on(async {
        let mut last_err: Option<ProtocolError> = None;
        for attempt in 0..2 {
            let session = match get_session(host, attempt > 0).await {
                Ok(session) => session,
                Err(err) => {
                    if attempt == 0 && is_retryable_conn_error(&err.to_string()) {
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
            };
            let mut reused = false;
            let work = async {
                let (sftp, was_reused) = get_sftp_session(host, &session).await?;
                reused = was_reused;
                f(&sftp).await
            };
            match tokio::time::timeout(timeout, work).await {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(err)) => {
                    let message = err.to_string();
                    invalidate_session(host);
                    if attempt == 0
                        && (is_retryable_conn_error(&message)
                            || (reused && is_sftp_session_broken(&message)))
                    {
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
                Err(_) => {
                    invalidate_session(host);
                    return Err(io("SFTP 操作超时"));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| io("SFTP 操作失败")))
    })
}

impl RemoteBackend for SshBackend {
    fn test_connection(&self, host: &Host) -> Result<String, ProtocolError> {
        let rt = runtime()?;
        let host = host.clone();
        rt.block_on(async move {
            // 测试连接固定 8 秒超时，不跟随全局 SSH 连接超时设置。
            let session =
                match tokio::time::timeout(Duration::from_secs(8), connect_async(&host)).await {
                    Ok(result) => result?,
                    Err(_) => return Err(io("连接测试超时（8 秒）")),
                };
            let addr = host.addr.trim();
            let port = if host.port == 0 { 22 } else { host.port };
            let user = if host.username.trim().is_empty() {
                "root"
            } else {
                host.username.trim()
            };
            let msg = format!("连接成功：{user}@{addr}:{port}");
            // 仅验证连通性与认证，拿到结果后立即释放本次临时 SSH 会话。
            drop(session);
            Ok(msg)
        })
    }

    fn run_command(&self, host: &Host, command: &str) -> Result<String, ProtocolError> {
        let out = exec_for_command(host, command)?;
        Ok(format_command_result(
            &out.bytes,
            out.exit_code,
            out.exit_signal.as_deref(),
            out.truncated,
        ))
    }

    fn snapshot(&self, host: &Host) -> Result<MonitorSnapshot, ProtocolError> {
        // 状态采集最多等待 30 秒，不受命令执行超时设置放大。
        let timeout = command_timeout().min(SNAPSHOT_TIMEOUT);
        let out = exec_with_timeout(host, SNAPSHOT_SCRIPT, timeout, MAX_EXEC_OUTPUT_BYTES)?;
        let text = String::from_utf8_lossy(&out.bytes);
        let success = matches!(out.exit_code, Some(0));
        if !success && !text.contains("@@HOST") {
            let tail: String = text.chars().take(200).collect();
            let code_label = out
                .exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "未知".to_string());
            let signal_note = out
                .exit_signal
                .as_deref()
                .map(|s| format!("，信号 {s}"))
                .unwrap_or_default();
            return Err(io(format!(
                "远端采集失败（退出码 {code_label}{signal_note}）：{tail}"
            )));
        }
        parse_snapshot(host, &text).ok_or_else(|| io("远端状态解析失败：返回格式不符合预期"))
    }

    fn list_dir(&self, host: &Host, path: &str) -> Result<Vec<FileEntry>, ProtocolError> {
        let path = if path.trim().is_empty() { "." } else { path }.to_string();
        with_sftp(host, LIST_TIMEOUT, move |sftp| {
            let path = path.clone();
            Box::pin(async move {
                let rd = sftp
                    .read_dir(path.as_str())
                    .await
                    .map_err(|e| io(format!("读取远程目录 {path} 失败：{e}")))?;
                let mut entries = Vec::new();
                for item in rd {
                    let name = item.file_name().to_string();
                    let meta = item.metadata();
                    let is_dir = item.file_type().is_dir();
                    let size = if is_dir {
                        "—".to_string()
                    } else {
                        human_size(meta.len())
                    };
                    let time = meta.modified().ok().map(format_time).unwrap_or_default();
                    entries.push(FileEntry {
                        name,
                        is_dir,
                        size,
                        time,
                    });
                }
                sort_entries(&mut entries);
                Ok(entries)
            })
        })
    }

    fn home_dir(&self, host: &Host) -> Result<String, ProtocolError> {
        with_sftp(host, LIST_TIMEOUT, |sftp| {
            Box::pin(async move {
                let path = sftp
                    .canonicalize(".")
                    .await
                    .map_err(|e| io(format!("获取远程主目录失败：{e}")))?;
                Ok(path.to_string())
            })
        })
    }

    fn probe(&self, host: &Host) -> bool {
        let port = if host.port == 0 { 22 } else { host.port };
        let addr = host.addr.trim().to_string();
        let Ok(rt) = runtime() else {
            return false;
        };
        // DNS 解析与 TCP 建链共用同一个 2 秒预算，避免不可解析域名或慢地址拖住探测线程。
        rt.block_on(async move {
            tokio::time::timeout(Duration::from_secs(2), async move {
                let Ok(addrs) = tokio::net::lookup_host((addr.as_str(), port)).await else {
                    return false;
                };
                for candidate in addrs {
                    if tokio::net::TcpStream::connect(candidate).await.is_ok() {
                        return true;
                    }
                }
                false
            })
            .await
            .unwrap_or(false)
        })
    }

    fn upload(
        &self,
        host: &Host,
        local: &Path,
        remote: &str,
        progress: TransferProgress,
        cancel: CancelToken,
    ) -> Result<u64, ProtocolError> {
        let local = local.to_path_buf();
        let remote = remote.to_string();
        if !local.is_file() {
            return Err(io(format!("本地文件不存在：{}", local.display())));
        }
        let total_size = std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
        let progress_cb = progress;
        let cancel_token = cancel;
        with_sftp(host, TRANSFER_TIMEOUT, move |sftp| {
            let local = local.clone();
            let remote = remote.clone();
            let progress = progress_cb.clone();
            let cancel = cancel_token.clone();
            Box::pin(async move {
                // 上传先写同目录隐藏 .part 临时文件，目标原名全程不被打开；
                // 成功且未取消后再改名覆盖，失败/取消只清理临时文件。
                let temp_remote = remote_temp_path(&remote);
                let result: Result<u64, ProtocolError> = async {
                    let mut file = tokio::fs::File::open(&local)
                        .await
                        .map_err(|e| io(format!("打开本地文件失败：{e}")))?;
                    let mut target = sftp
                        .open_with_flags(
                            temp_remote.as_str(),
                            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE,
                        )
                        .await
                        .map_err(|e| io(format!("打开远程临时文件失败：{e}")))?;
                    let mut buf = vec![0u8; 64 * 1024];
                    let mut total = 0u64;
                    progress(0, total_size);
                    loop {
                        if cancel.is_cancelled() {
                            return Err(ProtocolError::Cancelled);
                        }
                        let n = file
                            .read(&mut buf)
                            .await
                            .map_err(|e| io(format!("读取本地文件失败：{e}")))?;
                        if n == 0 {
                            break;
                        }
                        target
                            .write_all(&buf[..n])
                            .await
                            .map_err(|e| io(format!("写入远程临时文件失败：{e}")))?;
                        total += n as u64;
                        // 进度以最终字节数为准，临时文件大小不参与进度计算。
                        progress(total, total_size);
                    }
                    target
                        .shutdown()
                        .await
                        .map_err(|e| io(format!("关闭远程临时文件失败：{e}")))?;
                    drop(target);
                    if cancel.is_cancelled() {
                        return Err(ProtocolError::Cancelled);
                    }
                    atomic_replace_remote(sftp, &temp_remote, &remote).await?;
                    progress(total, total_size);
                    Ok(total)
                }
                .await;
                if result.is_err() {
                    let _ = sftp.remove_file(temp_remote.as_str()).await;
                }
                result
            })
        })
    }

    fn download(
        &self,
        host: &Host,
        remote: &str,
        local: &Path,
        progress: TransferProgress,
        cancel: CancelToken,
    ) -> Result<u64, ProtocolError> {
        let local = local.to_path_buf();
        let remote = remote.to_string();
        let progress_cb = progress;
        let cancel_token = cancel;
        with_sftp(host, TRANSFER_TIMEOUT, move |sftp| {
            let local = local.clone();
            let remote = remote.clone();
            let progress = progress_cb.clone();
            let cancel = cancel_token.clone();
            Box::pin(async move {
                if cancel.is_cancelled() {
                    return Err(ProtocolError::Cancelled);
                }
                let total_size = sftp
                    .metadata(remote.as_str())
                    .await
                    .map(|meta| meta.len())
                    .unwrap_or(0);
                let mut source = sftp
                    .open(remote.as_str())
                    .await
                    .map_err(|e| io(format!("打开远程文件失败：{e}")))?;
                let file_name = local
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "download".to_string());
                let temp_path = local.with_file_name(format!(".{file_name}.part"));
                let mut guard = TempFileGuard {
                    path: temp_path.clone(),
                    armed: true,
                };
                let mut file = tokio::fs::File::create(&temp_path)
                    .await
                    .map_err(|e| io(format!("创建本地临时文件失败：{e}")))?;
                let mut buf = vec![0u8; 64 * 1024];
                let mut total = 0u64;
                progress(0, total_size);
                loop {
                    if cancel.is_cancelled() {
                        return Err(ProtocolError::Cancelled);
                    }
                    let n = source
                        .read(&mut buf)
                        .await
                        .map_err(|e| io(format!("读取远程文件失败：{e}")))?;
                    if n == 0 {
                        break;
                    }
                    file.write_all(&buf[..n])
                        .await
                        .map_err(|e| io(format!("写入本地文件失败：{e}")))?;
                    total += n as u64;
                    progress(total, total_size);
                }
                file.sync_all()
                    .await
                    .map_err(|e| io(format!("刷新本地文件失败：{e}")))?;
                drop(file);
                if cancel.is_cancelled() {
                    return Err(ProtocolError::Cancelled);
                }
                // 临时文件已完整写入并同步，同目录原子替换覆盖目标，不再先删除原文件。
                atomic_replace_local_async(temp_path.clone(), local.clone())
                    .await
                    .map_err(|e| io(format!("保存本地文件失败：{e}")))?;
                guard.armed = false;
                progress(total, total_size);
                Ok(total)
            })
        })
    }

    fn mkdir(&self, host: &Host, remote: &str) -> Result<(), ProtocolError> {
        let remote = remote.to_string();
        with_sftp(host, LIST_TIMEOUT, move |sftp| {
            let remote = remote.clone();
            Box::pin(async move {
                sftp.create_dir(remote.as_str())
                    .await
                    .map_err(|e| io(format!("创建远程目录失败：{e}")))
            })
        })
    }

    fn create_file(&self, host: &Host, remote: &str) -> Result<(), ProtocolError> {
        let remote = remote.to_string();
        with_sftp(host, LIST_TIMEOUT, move |sftp| {
            let remote = remote.clone();
            Box::pin(async move {
                let file = sftp
                    .open_with_flags(
                        remote.as_str(),
                        OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE,
                    )
                    .await
                    .map_err(|e| io(format!("创建远程文件失败：{e}")))?;
                drop(file);
                Ok(())
            })
        })
    }

    fn delete(&self, host: &Host, remote: &str, is_dir: bool) -> Result<(), ProtocolError> {
        let remote = remote.to_string();
        with_sftp(host, LIST_TIMEOUT, move |sftp| {
            let remote = remote.clone();
            Box::pin(async move {
                if is_dir {
                    sftp.remove_dir(remote.as_str())
                        .await
                        .map_err(|e| io(format!("删除远程目录失败：{e}")))
                } else {
                    sftp.remove_file(remote.as_str())
                        .await
                        .map_err(|e| io(format!("删除远程文件失败：{e}")))
                }
            })
        })
    }

    fn rename(&self, host: &Host, from: &str, to: &str) -> Result<(), ProtocolError> {
        let from = from.to_string();
        let to = to.to_string();
        with_sftp(host, LIST_TIMEOUT, move |sftp| {
            let from = from.clone();
            let to = to.clone();
            Box::pin(async move {
                sftp.rename(from.as_str(), to.as_str())
                    .await
                    .map_err(|e| io(format!("重命名远程路径失败：{e}")))
            })
        })
    }
}

/// 本地覆盖改名放到阻塞线程池，避免 1GB 传输期间的文件系统调用占用 tokio worker。
async fn atomic_replace_local_async(src: PathBuf, dst: PathBuf) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || atomic_replace(&src, &dst))
        .await
        .map_err(std::io::Error::other)?
}

/// 本地下载临时文件守卫：未成功替换前（出错 / 取消 / 线程 panic）自动清理 `.part` 文件。
struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 生成与远端目标同目录的隐藏临时路径：`/a/b/file.txt` → `/a/b/.file.txt.part`。
fn remote_temp_path(remote: &str) -> String {
    let (dir, name) = match remote.rfind('/') {
        Some(0) => ("/", &remote[1..]),
        Some(idx) => (&remote[..=idx], &remote[idx + 1..]),
        None => ("", remote),
    };
    format!("{dir}.{name}.part")
}

/// 远端改名覆盖：优先使用支持原子替换的 posix-rename；服务器不支持时退回普通 rename，
/// 再失败则用备份改名方式尽量保住原文件（该回退在极短窗口内不是严格原子）。
async fn atomic_replace_remote(
    sftp: &SftpSession,
    temp: &str,
    remote: &str,
) -> Result<(), ProtocolError> {
    match sftp.posix_rename(temp, remote).await {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(e) => return Err(io(format!("替换远程文件失败：{e}"))),
    }
    if let Err(rename_err) = sftp.rename(temp, remote).await {
        if !sftp.try_exists(remote).await.unwrap_or(false) {
            return Err(io(format!("替换远程文件失败：{rename_err}")));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let backup = format!("{temp}.bak-{}-{nanos}", std::process::id());
        sftp.rename(remote, backup.as_str())
            .await
            .map_err(|e| io(format!("备份原远程文件失败：{e}")))?;
        match sftp.rename(temp, remote).await {
            Ok(()) => {
                let _ = sftp.remove_file(backup.as_str()).await;
                Ok(())
            }
            Err(e) => match sftp.rename(backup.as_str(), remote).await {
                Ok(()) => Err(io(format!("替换远程文件失败：{e}"))),
                Err(restore_err) => Err(io(format!(
                    "替换远程文件失败：{e}；恢复原远程文件也失败：{restore_err}"
                ))),
            },
        }
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------- 交互 PTY shell

/// 发给远端 shell 的消息（输入、窗口尺寸变化、关闭）。
pub enum ShellMsg {
    Data(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

/// shell 线程回传给界面的连接事件。
pub enum ShellEvent {
    Connected,
    Data(Vec<u8>),
    Closed(Option<String>),
}

/// 交互终端句柄：界面线程通过它把键盘输入送进远端 PTY。
pub struct ShellHandle {
    tx: tokio_mpsc::UnboundedSender<ShellMsg>,
}

impl ShellHandle {
    pub fn send(&self, bytes: &[u8]) {
        let _ = self.tx.send(ShellMsg::Data(bytes.to_vec()));
    }

    /// 终端尺寸变化时通知远端 PTY 执行窗口调整（SIGWINCH -> `window-change` 请求）。
    pub fn resize(&self, cols: u32, rows: u32) {
        let _ = self.tx.send(ShellMsg::Resize {
            cols: cols.max(1),
            rows: rows.max(1),
        });
    }

    pub fn close(&self) {
        let _ = self.tx.send(ShellMsg::Close);
    }
}

/// 建立一条 SSH 交互终端：连接 + 认证 + PTY + shell 在独立线程里执行，
/// 返回输入句柄与事件接收端（Connected / Data / Closed）。
/// `wake` 可选：shell 线程在连接/输出/关闭事件到达时唤醒界面后台泵，减少轮询空转。
pub fn open_shell(
    host: &Host,
    cols: u32,
    rows: u32,
    wake: Option<Arc<tokio::sync::Notify>>,
) -> (ShellHandle, Receiver<ShellEvent>) {
    let (tx_in, rx_in) = tokio_mpsc::unbounded_channel::<ShellMsg>();
    let (tx_ev, rx_ev): (Sender<ShellEvent>, Receiver<ShellEvent>) = std::sync::mpsc::channel();
    let host = host.clone();
    let tx_err = tx_ev.clone();
    let _ = std::thread::Builder::new()
        .name("termai-ssh-shell".to_string())
        .spawn(move || {
            let notify = || {
                if let Some(wake) = &wake {
                    wake.notify_one();
                }
            };
            let rt = match runtime() {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = tx_err.send(ShellEvent::Closed(Some(err.to_string())));
                    notify();
                    return;
                }
            };
            rt.block_on(async move {
                let connect = async {
                    let session = connect_async(&host).await?;
                    let channel = session
                        .channel_open_session()
                        .await
                        .map_err(|e| io(format!("打开 SSH 会话失败：{e}")))?;
                    channel
                        .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
                        .await
                        .map_err(|e| io(format!("申请伪终端失败：{e}")))?;
                    channel
                        .request_shell(true)
                        .await
                        .map_err(|e| io(format!("启动远端 shell 失败：{e}")))?;
                    Ok::<_, ProtocolError>((session, channel))
                };
                let (session, channel) = match tokio::time::timeout(connect_timeout(), connect).await
                {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(err)) => {
                        let _ = tx_ev.send(ShellEvent::Closed(Some(err.to_string())));
                        notify();
                        return;
                    }
                    Err(_) => {
                        let _ = tx_ev.send(ShellEvent::Closed(Some(format!(
                            "连接 {}:{} 超时",
                            host.addr, host.port
                        ))));
                        notify();
                        return;
                    }
                };
                let _keep_session = session;
                let _ = tx_ev.send(ShellEvent::Connected);
                notify();
                let (mut read_half, write_half) = channel.split();
                let mut input = rx_in;
                loop {
                    tokio::select! {
                        msg = input.recv() => match msg {
                            Some(ShellMsg::Data(bytes)) => {
                                if let Err(err) = write_half.data_bytes(bytes).await {
                                    let _ = tx_ev.send(ShellEvent::Closed(Some(format!("发送输入失败：{err}"))));
                                    notify();
                                    return;
                                }
                            }
                            Some(ShellMsg::Resize { cols, rows }) => {
                                if let Err(err) = write_half.window_change(cols, rows, 0, 0).await {
                                    let _ = tx_ev.send(ShellEvent::Closed(Some(format!("调整远端终端尺寸失败：{err}"))));
                                    notify();
                                    return;
                                }
                            }
                            Some(ShellMsg::Close) | None => {
                                break;
                            }
                        },
                        msg = read_half.wait() => match msg {
                            Some(ChannelMsg::Data { data }) => {
                                let _ = tx_ev.send(ShellEvent::Data(data.to_vec()));
                                notify();
                            }
                            Some(ChannelMsg::ExtendedData { data, .. }) => {
                                let _ = tx_ev.send(ShellEvent::Data(data.to_vec()));
                                notify();
                            }
                            Some(ChannelMsg::ExitStatus { .. }) | Some(ChannelMsg::Eof) => {}
                            Some(_) => {}
                            None => break,
                        },
                    }
                }
                let _ = tx_ev.send(ShellEvent::Closed(None));
                notify();
            });
        });
    (ShellHandle { tx: tx_in }, rx_ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        Host {
            id: 1,
            addr: "10.0.0.1".into(),
            alias: "测试".into(),
            status: crate::model::HostStatus::Offline,
            port: 22,
            username: "root".into(),
            password: String::new(),
        }
    }

    const SAMPLE: &str = "@@HOST\napp-server-01\n@@OS\nCentOS Linux 7 (Core)\n@@UPTIME\n3 days, 4 hours\n@@CPU1\ncpu  100 0 50 850 0 0 0 0 0 0\n@@NPROC\n4\n@@LOAD\n0.50 0.40 0.30 1/200 1234\n@@CPU2\ncpu  150 0 60 890 0 0 0 0 0 0\n@@MEM\nMem: 17179869184 8589934592 4294967296 0 2147483648 8589934592\n@@DISK\n/dev/sda1 107374182400 34359738368 73014444032 32% /\n/dev/sdb1 214748364800 107374182400 107374182400 50% /data\ntmpfs 1048576 0 1048576 0% /dev/shm\n@@NET1\nInter-| Receive | Transmit\n lo: 1 0 0 0 0 0 0 0 1 0 0 0 0 0 0 0\n eth0: 1000 0 0 0 0 0 0 0 2000 0 0 0 0 0 0 0\n@@NET2\n lo: 999 0 0 0 0 0 0 0 999 0 0 0 0 0 0 0\n eth0: 1048576 0 0 0 0 0 0 0 2097152 0 0 0 0 0 0 0\n@@PS\n  PID COMMAND %CPU   RSS STAT\n 1204 java 18.2 3174400 Ssl\n  621 crond 0.0 12288 Z\n@@DATE\n14:20:31\n";

    #[test]
    fn parses_snapshot_sections() {
        let m = parse_snapshot(&host(), SAMPLE).expect("解析采集样例");
        assert_eq!(m.host_name, "app-server-01");
        assert_eq!(m.os, "CentOS Linux 7 (Core)");
        assert_eq!(m.uptime, "3 days, 4 hours");
        assert_eq!(m.cpu.percent, 60);
        assert_eq!(m.cpu.sub, "4 核 · 负载 0.50 / 0.40 / 0.30");
        assert!(m.mem.percent >= 50);
        assert_eq!(m.disk.percent, 32);
        assert_eq!(m.disks.len(), 2);
        assert_eq!(m.disks[1].mount, "/data");
        assert_eq!(m.processes.len(), 2);
        assert!(m.processes[0].running);
        assert!(!m.processes[1].running);
        assert_eq!(m.collected_at, "14:20:31");
        assert!(m.net.value.contains("MB/s"));
    }

    #[test]
    fn rejects_garbage_snapshot() {
        assert!(parse_snapshot(&host(), "hello world").is_none());
    }

    #[test]
    fn parse_mem_uses_buff_cache_and_available_columns() {
        // total used free shared buff/cache available
        let parsed = parse_mem("Mem: 100 40 30 1 20 55").expect("解析内存行");
        assert_eq!(parsed, (100, 45, 20));
        // available 很少时不能把第 6 列错当成可用内存
        let parsed2 = parse_mem("Mem: 1000 200 300 10 250 750").expect("解析内存行");
        assert_eq!(parsed2, (1000, 250, 250));
    }

    #[test]
    fn snapshot_mem_percent_prefers_total_minus_available() {
        let sample = "@@HOST\nh\n@@OS\nLinux\n@@MEM\nMem: 1000 200 300 10 250 750\n";
        let snapshot = parse_snapshot(&host(), sample).expect("解析快照");
        assert_eq!(snapshot.mem.percent, 25);
        assert!(snapshot.mem.sub.contains("250 B / 1000 B"));
        assert!(snapshot.mem.sub.contains("缓存 250 B"));
    }

    #[test]
    fn append_limited_caps_output_and_flags_truncation() {
        let mut out = Vec::new();
        let mut truncated = false;
        append_limited(&mut out, &mut truncated, b"hello", 8);
        assert!(!truncated);
        append_limited(&mut out, &mut truncated, b" world", 8);
        assert!(truncated);
        assert_eq!(out, b"hello wo");
        append_limited(&mut out, &mut truncated, b" more", 8);
        assert_eq!(out, b"hello wo");
    }

    #[test]
    fn tofu_records_first_key_and_rejects_changed_key() {
        let path = std::env::temp_dir().join(format!(
            "stars-termai-known-hosts-test-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        verify_or_record_host_key_at(&path, "10.0.0.1:22", "ssh-ed25519", "SHA256:aaa")
            .expect("首次记录");
        verify_or_record_host_key_at(&path, "10.0.0.1:22", "ssh-ed25519", "SHA256:aaa")
            .expect("指纹一致");
        let err = verify_or_record_host_key_at(&path, "10.0.0.1:22", "ssh-ed25519", "SHA256:bbb")
            .expect_err("指纹变化必须拒绝");
        assert!(err.contains("主机密钥与首次记录不一致"));
        // 文件损坏视为空记录并重新记录
        std::fs::write(&path, "not-json").expect("写入损坏内容");
        verify_or_record_host_key_at(&path, "10.0.0.2:22", "ssh-rsa", "SHA256:ccc")
            .expect("损坏后重新记录");
        let stored = load_known_hosts_file(&path);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored["10.0.0.2:22"].fingerprint, "SHA256:ccc");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn retry_classifier_ignores_timeout_and_auth() {
        assert!(is_retryable_conn_error("SSH 连接已关闭"));
        assert!(is_retryable_conn_error("执行远端命令失败：channel closed"));
        assert!(!is_retryable_conn_error("执行远端命令超时（30 秒）"));
        assert!(!is_retryable_conn_error("密码认证被拒绝"));
        assert!(!is_retryable_conn_error(HOST_KEY_MISMATCH_MESSAGE));
    }

    #[test]
    fn command_result_formats_known_and_unknown_exit_status() {
        assert_eq!(format_command_result(b"ok\n", Some(0), None, false), "ok");
        let failed = format_command_result(b"boom", Some(2), None, false);
        assert!(failed.contains("boom"));
        assert!(failed.ends_with("[命令退出码 2]"), "{failed}");

        let unknown = format_command_result(b"partial output", None, None, false);
        assert!(unknown.starts_with("partial output"));
        assert!(unknown.ends_with(EXIT_CODE_UNKNOWN_MARKER), "{unknown}");

        let signaled = format_command_result(b"", None, Some("KILL"), true);
        assert!(signaled.contains("[命令被信号终止：KILL]"), "{signaled}");
        assert!(signaled.contains("输出过长已截断"), "{signaled}");
        assert!(signaled.ends_with(EXIT_CODE_UNKNOWN_MARKER), "{signaled}");

        assert_eq!(
            format_command_result(b"", Some(0), None, false),
            "（命令执行成功，无输出）"
        );
        let empty_unknown = format_command_result(b"", None, None, false);
        assert!(empty_unknown.ends_with(EXIT_CODE_UNKNOWN_MARKER));
    }
}

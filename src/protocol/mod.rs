//! 协议层门面：定义与远端主机交互的后端抽象。
//!
//! 分层约定：
//! - `vte`   终端仿真（PTY 字节流 → 屏幕行缓冲）
//! - `sftp`  SFTP 文件传输任务与队列
//! - `ssh`   真实 SSH 后端（russh + russh-sftp + tokio）：PTY 交互终端、exec 命令、主机状态采集、SFTP 目录列表与文件上传/下载
//! - `local` 本地文件系统操作与大小/时间格式化
//!
//! UI 层只依赖 [`RemoteBackend`] trait，不直接触碰任何连接细节。

pub mod local;
pub mod sftp;
pub mod ssh;
pub mod vte;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::model::{FileEntry, Host, MonitorSnapshot};

/// 传输取消令牌：界面点击「取消」时置位，传输循环在分块边界检测并中止。
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// 传输进度回调：(已传输字节, 总字节；总字节未知时为 0)。使用 Arc 方便传入后台线程。
pub type TransferProgress = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// 协议层统一错误。
#[derive(Debug, Clone)]
pub enum ProtocolError {
    /// 连接、认证或 IO 失败
    Io(String),
    /// 用户取消了传输
    Cancelled,
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProtocolError::Io(msg) => write!(f, "{msg}"),
            ProtocolError::Cancelled => write!(f, "已取消"),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// 远端主机后端抽象。所有方法同步返回，耗时操作由调用方放到后台线程/任务里执行。
pub trait RemoteBackend: Send + Sync {
    /// 仅测试 TCP 连接 + 密码认证是否可用，不保存配置、不复用连接池、不发起命令。
    fn test_connection(&self, host: &Host) -> Result<String, ProtocolError>;

    /// 执行一条 shell 命令，返回合并后的标准输出/错误输出文本。
    fn run_command(&self, host: &Host, command: &str) -> Result<String, ProtocolError>;

    /// 采集一次主机状态快照（状态监控视图的数据源）。
    fn snapshot(&self, host: &Host) -> Result<MonitorSnapshot, ProtocolError>;

    /// 列出远端目录内容（文件管理视图远程面板的数据源）。
    fn list_dir(&self, host: &Host, path: &str) -> Result<Vec<FileEntry>, ProtocolError>;

    /// 远端登录用户的主目录（SFTP canonicalize(".")）。
    fn home_dir(&self, host: &Host) -> Result<String, ProtocolError>;

    /// TCP 端口探测主机是否在线。
    fn probe(&self, host: &Host) -> bool;

    /// 通过 SFTP 上传本地文件到远端路径（流式分块、可报告进度、可取消），返回传输字节数。
    fn upload(
        &self,
        host: &Host,
        local: &Path,
        remote: &str,
        progress: TransferProgress,
        cancel: CancelToken,
    ) -> Result<u64, ProtocolError>;

    /// 通过 SFTP 下载远端文件到本地路径（先写临时文件再原子替换、可报告进度、可取消），返回传输字节数。
    fn download(
        &self,
        host: &Host,
        remote: &str,
        local: &Path,
        progress: TransferProgress,
        cancel: CancelToken,
    ) -> Result<u64, ProtocolError>;

    /// 在远端创建目录。
    fn mkdir(&self, host: &Host, remote: &str) -> Result<(), ProtocolError>;

    /// 在远端创建一个空文件（目标已存在时报错，不覆盖原文件）。
    fn create_file(&self, host: &Host, remote: &str) -> Result<(), ProtocolError>;

    /// 删除远端文件或空目录。
    fn delete(&self, host: &Host, remote: &str, is_dir: bool) -> Result<(), ProtocolError>;

    /// 重命名 / 移动远端路径。
    fn rename(&self, host: &Host, from: &str, to: &str) -> Result<(), ProtocolError>;
}

//! SFTP 文件传输模块：传输任务与队列（双向：上传 / 下载）。
//!
//! 任务由界面层入队后，在后台线程调用 [`crate::protocol::RemoteBackend`] 的
//! `upload` / `download` 真正执行，并把执行状态回写到这里供文件面板展示。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::protocol::CancelToken;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferDirection {
    Upload,
    Download,
}

impl TransferDirection {
    pub fn label(self) -> &'static str {
        match self {
            TransferDirection::Upload => "上传",
            TransferDirection::Download => "下载",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct TransferTask {
    pub id: u64,
    pub direction: TransferDirection,
    pub source: String,
    pub target: String,
    pub state: TransferState,
    /// 失败原因（仅 Failed 时有值）
    pub error: Option<String>,
    /// 界面展示用进度（字节）；由后台 `sync_progress` 从共享原子量同步。
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// 后台传输线程实时写入的进度原子量。
    pub progress_done: Arc<AtomicU64>,
    pub progress_total: Arc<AtomicU64>,
    /// 取消令牌：点击「取消」置位，传输循环在分块边界中止。
    pub cancel: CancelToken,
}

/// 传输队列：按提交顺序排队，上传 / 下载共用一条队列。
#[derive(Default)]
pub struct TransferQueue {
    pub tasks: Vec<TransferTask>,
}

impl TransferQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enqueue(
        &mut self,
        id: u64,
        direction: TransferDirection,
        source: impl Into<String>,
        target: impl Into<String>,
    ) -> &TransferTask {
        let progress_done = Arc::new(AtomicU64::new(0));
        let progress_total = Arc::new(AtomicU64::new(0));
        self.tasks.push(TransferTask {
            id,
            direction,
            source: source.into(),
            target: target.into(),
            state: TransferState::Queued,
            error: None,
            bytes_done: 0,
            bytes_total: 0,
            progress_done,
            progress_total,
            cancel: CancelToken::new(),
        });
        self.tasks.last().expect("just pushed")
    }

    /// 把后台线程写入的进度同步到界面字段；返回是否有变化（用于决定是否重绘）。
    pub fn sync_progress(&mut self) -> bool {
        let mut changed = false;
        for task in &mut self.tasks {
            if task.state != TransferState::Running {
                continue;
            }
            let done = task.progress_done.load(Ordering::Relaxed);
            let total = task.progress_total.load(Ordering::Relaxed);
            if done != task.bytes_done || total != task.bytes_total {
                task.bytes_done = done;
                task.bytes_total = total;
                changed = true;
            }
        }
        changed
    }

    /// 请求取消指定任务：排队中直接标记取消，运行中由传输循环检测后中止。
    pub fn request_cancel(&mut self, id: u64) -> bool {
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if !matches!(task.state, TransferState::Queued | TransferState::Running) {
            return false;
        }
        task.cancel.cancel();
        if task.state == TransferState::Queued {
            task.state = TransferState::Cancelled;
            task.error = Some("已取消".to_string());
        }
        true
    }

    /// 取任务当前取消令牌（传给后台传输线程）。
    pub fn cancel_token(&self, id: u64) -> Option<CancelToken> {
        self.tasks
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.cancel.clone())
    }

    /// 取任务进度原子量（传给后台传输线程的进度回调）。
    pub fn progress_handles(&self, id: u64) -> Option<(Arc<AtomicU64>, Arc<AtomicU64>)> {
        self.tasks
            .iter()
            .find(|t| t.id == id)
            .map(|t| (t.progress_done.clone(), t.progress_total.clone()))
    }

    pub fn task_mut(&mut self, id: u64) -> Option<&mut TransferTask> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    pub fn set_state(&mut self, id: u64, state: TransferState, error: Option<String>) {
        if let Some(task) = self.task_mut(id) {
            task.state = state;
            task.error = error;
        }
    }

    pub fn count(&self, direction: TransferDirection) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.direction == direction)
            .count()
    }

    pub fn pending(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| matches!(t.state, TransferState::Queued | TransferState::Running))
            .count()
    }

    pub fn failed(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.state == TransferState::Failed)
            .count()
    }

    pub fn summary(&self) -> String {
        let pending = self.pending();
        let failed = self.failed();
        if pending == 0 && failed == 0 {
            "传输队列：空闲".to_string()
        } else if pending == 0 {
            format!("传输队列：空闲 · 失败 {failed} 项")
        } else if failed == 0 {
            format!("传输队列：{pending} 项待传输")
        } else {
            format!("传输队列：{pending} 项待传输 · 失败 {failed} 项")
        }
    }
}

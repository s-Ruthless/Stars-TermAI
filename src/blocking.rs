//! 阻塞任务辅助：SSH/SFTP、本地目录遍历、AI HTTP、更新检查等同步阻塞操作
//! 投递到固定大小的常驻工作线程池执行，避免频繁创建线程和占用 GPUI 异步执行器。

use std::future::Future;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send + 'static>;

/// 固定工作线程池：线程数 = CPU 数并限制在 1–8，常驻复用。
fn job_sender() -> &'static Sender<Job> {
    static SENDER: OnceLock<Sender<Job>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 8);
        for idx in 0..workers {
            let rx = rx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("stars-termai-worker-{idx}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                            guard.recv()
                        };
                        match job {
                            Ok(job) => job(),
                            Err(_) => break,
                        }
                    }
                });
        }
        tx
    })
}

/// 把阻塞闭包投递到常驻工作线程，返回 `Result<T, String>`（队列关闭或任务异常终止时给出提示）。
pub fn run<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Result<T, String>> {
    let (tx, rx) = futures::channel::oneshot::channel();
    let submit = job_sender().send(Box::new(move || {
        let _ = tx.send(f());
    }));
    async move {
        if submit.is_err() {
            return Err("后台任务队列已关闭".to_string());
        }
        rx.await.map_err(|_| "后台任务异常终止".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_pool_runs_queued_jobs_and_returns_results() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let (a, b, c) = runtime.block_on(async {
            let a = run(|| 1 + 1).await.unwrap();
            let b = run(|| "ok".to_string()).await.unwrap();
            let c = run(|| 21 * 2).await.unwrap();
            (a, b, c)
        });
        assert_eq!(a, 2);
        assert_eq!(b, "ok");
        assert_eq!(c, 42);
    }
}

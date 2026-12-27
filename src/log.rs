//! 轻量本地文件日志：写入 `%APPDATA%\StarsTermAI\logs\termai-YYYYMMDD.log`，
//! 启动时清理 7 天前的日志文件。调用方不得传入密码、API Key 或完整终端输出。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// 单个日志文件超过 8MB 后轮转为 `.log.1`，避免长期运行日志无限膨胀。
const MAX_LOG_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// 进程内日志写入与轮转串行化锁，防止多线程交错写入或同时轮转。
static LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn log_dir() -> PathBuf {
    crate::config::config_path()
        .parent()
        .map(|p| p.join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"))
}

fn date_stamp() -> String {
    let (y, m, d, _, _, _) = crate::time_util::now_local_parts();
    format!("{y:04}{m:02}{d:02}")
}

fn timestamp() -> String {
    let (y, m, d, h, min, s) = crate::time_util::now_local_parts();
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
}

fn is_log_file_name(name: &str) -> bool {
    name.starts_with("termai-") && (name.ends_with(".log") || name.contains(".log."))
}

/// 初始化日志目录并清理超过 7 天的旧日志（含 `.log.1` 轮转文件）。
pub fn init() {
    let dir = log_dir();
    let _ = fs::create_dir_all(&dir);
    let cutoff = SystemTime::now().checked_sub(std::time::Duration::from_secs(7 * 24 * 3600));
    if let (Ok(entries), Some(cutoff)) = (fs::read_dir(&dir), cutoff) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_log = path
                .file_name()
                .map(|n| is_log_file_name(&n.to_string_lossy()))
                .unwrap_or(false);
            if !is_log {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
                && modified < cutoff
            {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// 把一行日志写入指定目录/文件：先到 8MB 阈值轮转，再在锁保护下一次性写入完整一行。
fn write_line_at(dir: &Path, file_name: &str, line: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(file_name);
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() >= MAX_LOG_FILE_BYTES
    {
        let rotated = dir.join(format!("{file_name}.1"));
        if fs::rename(&path, &rotated).is_err() {
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&path, &rotated);
        }
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = writeln!(file, "{line}");
}

/// 追加一条日志；任何 IO 失败都静默忽略，不影响主流程。
pub fn write(level: &str, category: &str, message: &str) {
    // 禁止日志内容夹带换行伪造条目。
    let one_line = message.replace(['\r', '\n'], " ");
    let line = format!("[{}] [{}] [{}] {}", timestamp(), level, category, one_line);
    let file_name = format!("termai-{}.log", date_stamp());
    write_line_at(&log_dir(), &file_name, &line);
}

pub fn info(category: &str, message: impl AsRef<str>) {
    write("INFO", category, message.as_ref());
}

pub fn warn(category: &str, message: impl AsRef<str>) {
    write("WARN", category, message.as_ref());
}

pub fn error(category: &str, message: impl AsRef<str>) {
    write("ERROR", category, message.as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Arc;

    fn temp_log_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "stars-termai-log-test-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn concurrent_writes_do_not_interleave_or_drop_lines() {
        let dir = temp_log_dir("concurrent");
        let dir = Arc::new(dir);
        let mut handles = Vec::new();
        for thread_id in 0..20 {
            let dir = dir.clone();
            handles.push(std::thread::spawn(move || {
                for seq in 0..1000 {
                    let line = format!("thread-{thread_id} seq-{seq}");
                    write_line_at(&dir, "termai-test.log", &line);
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let content = fs::read_to_string(dir.join("termai-test.log")).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 20_000);
        let mut seen = HashSet::with_capacity(20_000);
        for line in lines {
            let parts: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(parts.len(), 2, "日志行被交错：{line}");
            assert!(parts[0].starts_with("thread-"));
            assert!(parts[1].starts_with("seq-"));
            assert!(seen.insert(line.to_string()), "出现重复行：{line}");
        }
        assert_eq!(seen.len(), 20_000);
        let _ = fs::remove_dir_all(dir.as_ref());
    }

    #[test]
    fn oversized_log_is_rotated_to_numbered_suffix() {
        let dir = temp_log_dir("rotate");
        let path = dir.join("termai-test.log");
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_LOG_FILE_BYTES).unwrap();
        drop(file);
        write_line_at(&dir, "termai-test.log", "after-rotation");
        let rotated = dir.join("termai-test.log.1");
        assert!(rotated.exists());
        assert_eq!(fs::metadata(&rotated).unwrap().len(), MAX_LOG_FILE_BYTES);
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "after-rotation");
        assert!(is_log_file_name("termai-20261227.log.1"));
        let _ = fs::remove_dir_all(&dir);
    }
}

//! 本地文件系统操作：本地面板目录列表、新建目录、大小/时间格式化。
//! 全部为同步 std::fs 调用，由界面层放到后台线程执行。

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::FileEntry;

/// 本地面板的初始目录：当前用户主目录。
pub fn home_dir() -> String {
    dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".to_string())
}

#[cfg(windows)]
mod win_atomic_replace {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    pub(super) fn replace(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let src_wide: Vec<u16> = src
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = dst
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: 两个路径都以 NUL 结尾并保持存活到调用结束；失败时直接读取系统错误码。
        let ok = unsafe {
            MoveFileExW(
                src_wide.as_ptr(),
                dst_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

/// 用同目录临时文件原子替换目标文件：先完整写入并同步临时文件，成功后再改名覆盖目标；
/// Windows 使用 MoveFileExW 的替换语义，其他平台使用 rename。
pub fn atomic_replace(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        win_atomic_replace::replace(src, dst)
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(src, dst)
    }
}

/// 列出本地目录内容（目录在前，其余按名称不区分大小写排序）。
pub fn list_dir(path: &str) -> Result<Vec<FileEntry>, String> {
    let rd = fs::read_dir(path).map_err(|e| format!("读取本地目录失败：{e}"))?;
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        let Ok(meta) = item.metadata() else { continue };
        let is_dir = meta.is_dir();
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
}

/// 在本地创建目录（父目录不存在时逐级创建）。
pub fn mkdir(path: &str) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("创建本地目录失败：{e}"))
}

/// 目录优先 + 名称升序。
pub fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// 路径上级目录：到根目录时返回 None。
pub fn parent_dir(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    p.parent().and_then(|parent| {
        let text = parent.to_string_lossy().to_string();
        let text = if text.is_empty() {
            parent.to_string_lossy().to_string()
        } else {
            text
        };
        if text == path {
            None
        } else if text.is_empty() {
            Some(std::path::MAIN_SEPARATOR.to_string())
        } else {
            Some(text)
        }
    })
}

/// 远程 POSIX 路径的上级目录。
pub fn parent_remote(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(i) => Some(trimmed[..i].to_string()),
        None => Some(".".to_string()),
    }
}

/// 人类可读的文件大小（B / K / M / G）。
pub fn human_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let (value, unit) = if b < K * K {
        (b / K, "K")
    } else if b < K * K * K {
        (b / K / K, "M")
    } else {
        (b / K / K / K, "G")
    };
    let text = if value >= 100.0 {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    };
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    format!("{text} {unit}")
}

/// 修改时间：按系统本地时区格式化为 `MM-DD HH:MM`。
pub fn format_time(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_epoch_local(secs)
}

pub fn format_epoch_local(secs: i64) -> String {
    let (_, month, day, hh, mm, _) = crate::time_util::unix_to_local_parts(secs);
    format!("{month:02}-{day:02} {hh:02}:{mm:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1024), "1 K");
        assert_eq!(human_size(1536), "1.5 K");
        assert_eq!(human_size(1024 * 1024), "1 M");
        assert_eq!(human_size(200 * 1024 * 1024), "200 M");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3 G");
    }

    #[test]
    fn formats_epoch_local() {
        let (_, month, day, hh, mm, _) = crate::time_util::unix_to_local_parts(0);
        assert_eq!(
            format_epoch_local(0),
            format!("{month:02}-{day:02} {hh:02}:{mm:02}")
        );
    }

    #[test]
    fn remote_parent_paths() {
        assert_eq!(
            parent_remote("/data/app/logs").as_deref(),
            Some("/data/app")
        );
        assert_eq!(parent_remote("/data").as_deref(), Some("/"));
        assert_eq!(parent_remote("/"), None);
    }

    #[test]
    fn lists_real_temp_dir() {
        let dir = std::env::temp_dir();
        let entries = list_dir(&dir.to_string_lossy()).expect("读取临时目录");
        assert!(entries.iter().any(|e| e.name == "." || !e.name.is_empty()));
    }

    #[test]
    fn atomic_replace_creates_replaces_and_preserves_target_on_error() {
        let dir = std::env::temp_dir().join(format!(
            "stars-termai-atomic-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();

        // 目标不存在：创建成功且内容完整。
        let src = dir.join("new.txt");
        let dst = dir.join("target.txt");
        fs::write(&src, b"fresh-content").unwrap();
        atomic_replace(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "fresh-content");

        // 目标已存在且内容更长：被完整覆盖，无旧内容残留。
        let src2 = dir.join("newer.txt");
        fs::write(&dst, b"this is a much longer old file content").unwrap();
        fs::write(&src2, b"new").unwrap();
        atomic_replace(&src2, &dst).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "new");

        // 源不存在：返回 Err 且目标内容不变。
        let missing = dir.join("missing.txt");
        let err = atomic_replace(&missing, &dst).unwrap_err();
        assert!(err.raw_os_error().is_some(), "{err}");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "new");

        let _ = fs::remove_dir_all(&dir);
    }
}

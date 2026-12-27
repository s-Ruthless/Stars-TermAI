//! 由 `ai/mod.rs` 机械拆分（仅移动，不改行为）。
use super::*;

/// 用户对动作的最终决定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Pending,
    Approved,
    Rejected,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Decision::Pending => "待确认",
            Decision::Approved => "已确认",
            Decision::Rejected => "已拒绝",
        }
    }
}

/// 一条审计记录（JSONL 每行一个对象）。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub time: String,
    pub host: String,
    pub action: String,
    pub decision: Decision,
}

/// 审计日志文件上限：超过 10MB 或行数超过 `limit * 4` 时在启动阶段重写为最近 `limit` 条。
pub const AUDIT_FILE_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// 审计日志文件路径：`%APPDATA%\StarsTermAI\audit.jsonl`。
pub fn audit_path() -> std::path::PathBuf {
    dirs::data_dir()
        .or_else(|| std::env::var_os("APPDATA").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("StarsTermAI")
        .join("audit.jsonl")
}

/// 审计日志：顺序记录所有 AI 动作与用户决定，只保留最近 `limit` 条（默认 500），
/// 并追加写入 `%APPDATA%\StarsTermAI\audit.jsonl` 持久化。
pub struct AuditLog {
    entries: Vec<AuditEntry>,
    next_seq: u64,
    limit: usize,
    time_format: DateTimeFormat,
    path: Option<std::path::PathBuf>,
    write_warning: Option<String>,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next_seq: 0,
            limit: DEFAULT_AUDIT_LIMIT,
            time_format: DateTimeFormat::FollowSystem,
            path: None,
            write_warning: None,
        }
    }
}

/// 审计日志默认保留条数。
pub const DEFAULT_AUDIT_LIMIT: usize = 500;

impl AuditLog {
    /// 仅内存的审计日志（测试或无持久化场景，不触碰磁盘）。
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    /// 启动加载：从 `%APPDATA%\StarsTermAI\audit.jsonl` 恢复最近 `limit` 条并恢复 `next_seq`。
    /// 返回 (日志, 可选警告)。文件损坏行会跳过；读取失败不影响启动。
    pub fn load(limit: usize, time_format: DateTimeFormat) -> (Self, Option<String>) {
        Self::load_from_path(audit_path(), limit, time_format)
    }

    pub(crate) fn load_from_path(
        path: std::path::PathBuf,
        limit: usize,
        time_format: DateTimeFormat,
    ) -> (Self, Option<String>) {
        let limit = limit.max(1);
        let mut log = Self {
            entries: Vec::new(),
            next_seq: 0,
            limit,
            time_format,
            path: Some(path.clone()),
            write_warning: None,
        };
        let mut warning: Option<String> = None;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (log, None),
            Err(err) => {
                warning = Some(format!("读取审计日志失败：{err}"));
                return (log, warning);
            }
        };
        let file_len = bytes.len() as u64;
        let text = String::from_utf8_lossy(&bytes);
        let mut all_lines = 0usize;
        let mut parsed: Vec<AuditEntry> = Vec::new();
        let mut bad_lines = 0usize;
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            all_lines += 1;
            match serde_json::from_str::<AuditEntry>(line) {
                Ok(entry) => parsed.push(entry),
                Err(_) => bad_lines += 1,
            }
        }
        parsed.sort_by_key(|e| e.seq);
        log.next_seq = parsed.iter().map(|e| e.seq).max().unwrap_or(0);
        if parsed.len() > limit {
            let overflow = parsed.len() - limit;
            parsed.drain(0..overflow);
        }
        log.entries = parsed;
        if bad_lines > 0 && warning.is_none() {
            warning = Some(format!("审计日志有 {bad_lines} 行损坏内容已跳过"));
        }
        if (file_len > AUDIT_FILE_MAX_BYTES || all_lines > limit.saturating_mul(4))
            && let Err(err) = log.rewrite_recent()
            && warning.is_none()
        {
            warning = Some(format!("精简审计日志失败：{err}"));
        }
        (log, warning)
    }

    /// 调整保留条数上限，立即裁剪多余的旧记录（至少保留 1 条）。
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(1);
        self.trim();
    }

    /// 设置审计记录的时间显示格式（只影响之后写入的记录）。
    pub fn set_time_format(&mut self, fmt: DateTimeFormat) {
        self.time_format = fmt;
    }

    fn trim(&mut self) {
        if self.entries.len() > self.limit {
            let overflow = self.entries.len() - self.limit;
            self.entries.drain(0..overflow);
        }
    }

    pub fn record(
        &mut self,
        host: impl Into<String>,
        action: impl Into<String>,
        decision: Decision,
    ) -> u64 {
        self.next_seq += 1;
        let seq = self.next_seq;
        let entry = AuditEntry {
            seq,
            time: format_time(self.time_format),
            host: host.into(),
            action: action.into(),
            decision,
        };
        if let Some(path) = &self.path
            && let Err(err) = append_entry(path, &entry)
            && self.write_warning.is_none()
        {
            self.write_warning = Some(format!("审计日志写入失败：{err}"));
        }
        self.entries.push(entry);
        self.trim();
        seq
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 最近 `count` 条（按时间顺序，旧 → 新）。
    pub fn recent(&self, count: usize) -> &[AuditEntry] {
        let start = self.entries.len().saturating_sub(count);
        &self.entries[start..]
    }

    /// 取出一次性的写入失败提示（由界面展示到状态栏，只提示一次）。
    pub fn take_write_warning(&mut self) -> Option<String> {
        self.write_warning.take()
    }

    /// 导出当前内存保留的全部审计记录为 JSONL 文本。
    pub fn export_jsonl(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            if let Ok(line) = serde_json::to_string(entry) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// 导出当前内存保留的全部审计记录为可读 TXT 文本。
    pub fn export_txt(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(&format!(
                "#{} [{}] {} | {} | {}\n",
                entry.seq,
                entry.time,
                entry.decision.label(),
                entry.host,
                entry.action
            ));
        }
        out
    }

    fn rewrite_recent(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut text = String::new();
        for entry in &self.entries {
            text.push_str(&serde_json::to_string(entry).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        let tmp = path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(crate) fn append_entry(path: &std::path::Path, entry: &AuditEntry) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(line.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .map_err(|e| e.to_string())
}

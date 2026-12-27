//! 业务数据模型：主机、会话标签、监控快照、文件面板、AI 对话。
//! 只描述界面需要的数据形状，不包含任何网络/IO 逻辑（由 protocol 层提供）。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::ai::RiskLevel;
use crate::protocol::vte::TerminalBuffer;

// ---------------------------------------------------------------- 右侧导航面板

/// 窗口最右侧竖向导航对应的三个面板：AI 助手 / 状态监控 / 文件管理。
/// 默认全部收起，点击右侧导航图标展开对应面板，再点一次收起。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RightPanel {
    Ai,
    Monitor,
    Files,
}

impl RightPanel {
    pub const ALL: [RightPanel; 3] = [RightPanel::Ai, RightPanel::Monitor, RightPanel::Files];

    pub fn label(self) -> &'static str {
        match self {
            RightPanel::Ai => "AI 助手",
            RightPanel::Monitor => "状态监控",
            RightPanel::Files => "文件管理",
        }
    }
}

// ---------------------------------------------------------------- 主机 / 会话

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HostStatus {
    Online,
    Offline,
}

/// 一台可连接的主机（左侧主机列表的叶子节点）。
#[derive(Clone)]
pub struct Host {
    pub id: u64,
    pub addr: String,
    /// 备注名：应用 / 数据库 / test01 / jump
    pub alias: String,
    pub status: HostStatus,
    /// SSH 端口（默认 22）
    pub port: u16,
    /// 登录账户
    pub username: String,
    /// 登录密码（运行时明文只在内存中使用；落盘时由 config 模块经 Windows DPAPI 加密保存）
    pub password: String,
}

impl Host {
    pub fn is_online(&self) -> bool {
        self.status == HostStatus::Online
    }
}

/// 左侧会话树的分组（院区、环境等）。
#[derive(Clone)]
pub struct HostGroup {
    pub name: String,
    pub hosts: Vec<Host>,
}

/// 终端连接状态（每个终端连接是一条独立的远端连接）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConnState {
    Connecting,
    Connected,
    Disconnected,
}

/// 一条终端连接：持有自己独立的终端缓冲、监控快照与本地/远程文件面板。
/// 同一条连接可以连同一台主机，也可以连不同主机。
pub struct TerminalConn {
    pub id: u64,
    pub host_id: u64,
    /// 连接标题（默认取主机地址，同一主机的第 N 条连接带 `#N` 后缀）
    pub title: String,
    pub state: ConnState,
    pub terminal: TerminalBuffer,
    /// 最新一次采集的主机状态；None 表示尚未采集到
    pub monitor: Option<MonitorSnapshot>,
    /// 最近一次状态采集失败原因
    pub monitor_error: Option<String>,
    pub local: FilePane,
    pub remote: FilePane,
    /// 最近一次本地 / 远程目录读取失败原因
    pub local_error: Option<String>,
    pub remote_error: Option<String>,
}

/// 一个会话：同一工作上下文内可以同时挂多条终端连接，
/// 通过会话内的终端标签切换，而不是切换会话本身。
pub struct Session {
    pub id: u64,
    pub name: String,
    pub terminals: Vec<TerminalConn>,
    pub active_terminal: Option<u64>,
    /// 当前会话独立的 AI 对话记录（切换会话时跟随切换）。
    pub ai_messages: Vec<ChatMessage>,
    /// 当前会话的 AI 输入框草稿。
    pub ai_draft: String,
    /// 已添加到 AI 对话、但尚未随问题发送的终端上下文附件。
    pub ai_attachments: Vec<AiAttachment>,
    /// 当前会话是否有 AI 请求进行中（含等待模型回复、自动执行命令与自动续跑）。
    pub ai_busy: bool,
    /// 发送给模型的会话级对话历史：("user" | "assistant", content)，包含命令执行结果。
    pub ai_llm_log: Vec<(String, String)>,
    /// 本轮用户请求内「完全允许」已自动执行的命令步数（用于单轮上限保护）。
    pub ai_auto_steps: u32,
    /// AI 请求代次：每次停止或发起新请求都会递增；迟到的回复/续跑代次不一致时直接丢弃。
    pub ai_generation: u64,
}

/// 单个会话保留的 AI 消息上限，超出后丢弃最旧消息，避免长会话渲染卡顿。
pub const AI_MAX_MESSAGES: usize = 200;

impl Session {
    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            terminals: Vec::new(),
            active_terminal: None,
            ai_messages: Vec::new(),
            ai_draft: String::new(),
            ai_attachments: Vec::new(),
            ai_busy: false,
            ai_llm_log: Vec::new(),
            ai_auto_steps: 0,
            ai_generation: 0,
        }
    }

    /// 追加一条 AI 对话消息，并按 [`AI_MAX_MESSAGES`] 裁剪最旧消息。
    /// 裁掉最旧消息时保留最近一条待确认命令卡片，避免用户尚未确认的命令凭空消失。
    pub fn push_ai_message(&mut self, msg: ChatMessage) {
        self.ai_messages.push(msg);
        if self.ai_messages.len() <= AI_MAX_MESSAGES {
            return;
        }
        let overflow = self.ai_messages.len() - AI_MAX_MESSAGES;
        let protected = self.ai_messages.iter().rposition(|m| {
            matches!(
                &m.command,
                Some(card) if card.state == CommandState::Pending
            )
        });
        let mut remove = vec![false; self.ai_messages.len()];
        let mut removed = 0;
        for (idx, flag) in remove.iter_mut().enumerate() {
            if removed == overflow {
                break;
            }
            if Some(idx) == protected {
                continue;
            }
            *flag = true;
            removed += 1;
        }
        let mut idx = 0;
        self.ai_messages.retain(|_| {
            let keep = !remove[idx];
            idx += 1;
            keep
        });
    }

    pub fn active_conn(&self) -> Option<&TerminalConn> {
        self.terminals
            .iter()
            .find(|t| Some(t.id) == self.active_terminal)
    }

    pub fn active_conn_mut(&mut self) -> Option<&mut TerminalConn> {
        let id = self.active_terminal?;
        self.terminals.iter_mut().find(|t| t.id == id)
    }
}

// ---------------------------------------------------------------- 状态监控

/// 阈值等级，决定进度条颜色：正常=靛蓝，警戒=橙，危险=红。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warn,
    Danger,
}

impl Level {
    /// 使用率超过阈值时自动升级：>= 90 危险，>= 65 警戒。
    pub fn from_percent(percent: u8) -> Level {
        if percent >= 90 {
            Level::Danger
        } else if percent >= 65 {
            Level::Warn
        } else {
            Level::Normal
        }
    }
}

/// 一张指标卡：百分比 + 说明 + 进度条。
#[derive(Clone)]
pub struct Gauge {
    pub percent: u8,
    pub sub: String,
    pub level: Level,
}

/// 网络吞吐卡：数值文本 + 说明 + 进度条占比。
#[derive(Clone)]
pub struct NetMetric {
    pub value: String,
    pub sub: String,
}

#[derive(Clone)]
pub struct ProcessRow {
    pub name: String,
    pub pid: u32,
    pub cpu: String,
    pub mem: String,
    pub running: bool,
}

#[derive(Clone)]
pub struct DiskRow {
    pub device: String,
    pub mount: String,
    pub usage: String,
    pub percent: u8,
}

/// 一次采集得到的主机状态快照。
#[derive(Clone)]
pub struct MonitorSnapshot {
    pub host_name: String,
    pub ip: String,
    pub os: String,
    pub uptime: String,
    pub collected_at: String,
    pub cpu: Gauge,
    pub mem: Gauge,
    pub disk: Gauge,
    pub net: NetMetric,
    pub processes: Vec<ProcessRow>,
    pub disks: Vec<DiskRow>,
}

// ---------------------------------------------------------------- 文件管理

#[derive(Clone)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: String,
    /// 修改时间（文件详情元信息中展示）。
    pub time: String,
}

/// 单个文件面板（本地或远程）的状态：当前目录、条目、已选行、目录切换历史。
#[derive(Clone)]
pub struct FilePane {
    pub cwd: String,
    pub entries: Vec<FileEntry>,
    pub selected: HashSet<usize>,
    /// 后退栈：记录之前访问过的目录。
    pub back_history: Vec<String>,
    /// 前进栈：记录后退时可再进入的下一级目录。
    pub forward_history: Vec<String>,
}

impl FilePane {
    pub fn new(cwd: impl Into<String>, entries: Vec<FileEntry>, selected: &[usize]) -> Self {
        Self {
            cwd: cwd.into(),
            entries,
            selected: selected.iter().copied().collect(),
            back_history: Vec::new(),
            forward_history: Vec::new(),
        }
    }

    pub fn toggle(&mut self, idx: usize) {
        if idx < self.entries.len() && !self.selected.remove(&idx) {
            self.selected.insert(idx);
        }
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }
}

// ---------------------------------------------------------------- AI 对话

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChatRole {
    User,
    Ai,
}

/// AI 命令执行权限：
/// - `RequestApproval`（默认）：AI 给出的命令先展示为待确认卡片，用户点「确认执行」才运行；
/// - `FullAccess`：AI 给出的命令自动允许并执行，仍写入审计日志。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum AiApprovalMode {
    #[default]
    RequestApproval,
    FullAccess,
}

impl AiApprovalMode {
    pub const ALL: [AiApprovalMode; 2] =
        [AiApprovalMode::RequestApproval, AiApprovalMode::FullAccess];

    pub fn label(self) -> &'static str {
        match self {
            AiApprovalMode::RequestApproval => "请求批准",
            AiApprovalMode::FullAccess => "完全允许",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            AiApprovalMode::RequestApproval => "命令先展示，需点确认执行",
            AiApprovalMode::FullAccess => "命令自动执行并回传结果；高危/极高风险命令仍不会自动执行",
        }
    }

    /// 输入区底部提示短句（宽度有限，保持单行不截断）。
    pub fn footer_hint(self) -> &'static str {
        match self {
            AiApprovalMode::RequestApproval => "命令需确认执行",
            AiApprovalMode::FullAccess => "自动执行（高危不自动）",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommandState {
    Pending,
    /// 用户手动点击「确认执行」。
    Confirmed,
    /// 「完全允许」模式下由程序自动允许执行。
    AutoApproved,
    Rejected,
    /// 发起命令的终端连接已不存在，卡片保留但不可再执行。
    Unavailable,
}

/// AI 给出的一条待确认命令卡片。记录发起时绑定的终端连接与目标主机，
/// 确认执行时只允许在原始连接上执行，连接已关闭则置为不可用，绝不改投到其它终端。
#[derive(Clone)]
pub struct CommandCard {
    pub action_id: u64,
    pub command: String,
    pub state: CommandState,
    pub conn_id: Option<u64>,
    pub host_id: Option<u64>,
    pub host_addr: String,
    pub risk: RiskLevel,
}

/// 纯函数解析待确认命令的执行目标：`conns` 为当前仍存在的 `(conn_id, host_id)` 列表。
/// 不使用“当前活动终端”，因此用户切到别的终端页签后仍执行到发起命令的那台主机。
pub fn resolve_command_target(
    card: &CommandCard,
    conns: &[(u64, u64)],
) -> Result<(u64, u64), &'static str> {
    let (Some(conn_id), Some(host_id)) = (card.conn_id, card.host_id) else {
        return Err("原终端连接已关闭，无法执行");
    };
    if conns
        .iter()
        .any(|(cid, hid)| *cid == conn_id && *hid == host_id)
    {
        Ok((conn_id, host_id))
    } else {
        Err("原终端连接已关闭，无法执行")
    }
}

/// 添加到 AI 对话的终端上下文附件（其他 Agent 常称 context attachment / chip）：
/// 不直接拼进输入框，而是作为独立上下文条目挂在输入区上方，发送时随消息一起交给模型。
#[derive(Clone)]
pub struct AiAttachment {
    pub id: u64,
    /// 来源标签：终端选区 / 终端全部
    pub source: String,
    /// 完整上下文原文（发送给模型）
    pub text: String,
    /// 行数（界面显示用）
    pub lines: usize,
}

impl AiAttachment {
    /// 单行预览：取第一条非空行，供上下文小卡片展示。
    pub fn preview(&self) -> String {
        self.text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim()
            .replace('\t', " ")
    }
}

#[derive(Clone)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
    /// 这条用户消息随附的终端上下文附件。
    pub attachments: Vec<AiAttachment>,
    pub command: Option<CommandCard>,
}

impl ChatMessage {
    pub fn user_with_attachments(text: impl Into<String>, attachments: Vec<AiAttachment>) -> Self {
        Self {
            role: ChatRole::User,
            text: text.into(),
            attachments,
            command: None,
        }
    }

    pub fn ai(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Ai,
            text: text.into(),
            attachments: Vec::new(),
            command: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_preview_uses_first_non_empty_line() {
        let a = AiAttachment {
            id: 1,
            source: "终端选区".to_string(),
            text: "\n  ls -la\t/tmp  \nsecond line".to_string(),
            lines: 2,
        };
        assert_eq!(a.preview(), "ls -la /tmp");
    }

    #[test]
    fn empty_attachment_preview_is_empty() {
        let a = AiAttachment {
            id: 2,
            source: "终端全部".to_string(),
            text: "   \n\t\n".to_string(),
            lines: 2,
        };
        assert_eq!(a.preview(), "");
    }

    #[test]
    fn pending_command_binds_to_original_terminal_even_when_another_is_active() {
        use crate::ai::classify_command;
        let card = CommandCard {
            action_id: 1,
            command: "uptime".into(),
            state: CommandState::Pending,
            conn_id: Some(10),
            host_id: Some(2),
            host_addr: "10.0.0.2:22".into(),
            risk: classify_command("uptime"),
        };
        // 当前活动终端是 20/3，但卡片仍解析到发起时的 10/2。
        assert_eq!(
            resolve_command_target(&card, &[(10, 2), (20, 3)]),
            Ok((10, 2))
        );
        // 原连接已关闭：拒绝执行，不能改投到其它终端。
        assert_eq!(
            resolve_command_target(&card, &[(20, 3)]),
            Err("原终端连接已关闭，无法执行")
        );
        let unbound = CommandCard {
            conn_id: None,
            ..card
        };
        assert!(resolve_command_target(&unbound, &[(10, 2)]).is_err());
    }

    #[test]
    fn approval_modes_expose_expected_labels_and_order() {
        assert_eq!(AiApprovalMode::ALL.len(), 2);
        assert_eq!(AiApprovalMode::ALL[0], AiApprovalMode::RequestApproval);
        assert_eq!(AiApprovalMode::ALL[1], AiApprovalMode::FullAccess);
        assert_eq!(AiApprovalMode::RequestApproval.label(), "请求批准");
        assert_eq!(AiApprovalMode::FullAccess.label(), "完全允许");
        assert_eq!(
            AiApprovalMode::RequestApproval.footer_hint(),
            "命令需确认执行"
        );
        assert_eq!(
            AiApprovalMode::FullAccess.footer_hint(),
            "自动执行（高危不自动）"
        );
        assert!(AiApprovalMode::FullAccess.description().contains("高危"));
        assert!(CommandState::AutoApproved != CommandState::Pending);
    }

    #[test]
    fn session_ai_messages_capped_at_limit() {
        let mut s = Session::new(1, "会话");
        for i in 0..(AI_MAX_MESSAGES + 25) {
            s.push_ai_message(ChatMessage::ai(format!("msg-{i}")));
        }
        assert_eq!(s.ai_messages.len(), AI_MAX_MESSAGES);
        assert_eq!(s.ai_messages.first().unwrap().text, "msg-25");
        assert_eq!(
            s.ai_messages.last().unwrap().text,
            format!("msg-{}", AI_MAX_MESSAGES + 24)
        );
        // 代次可独立递增，用于丢弃迟到回复。
        s.ai_generation = s.ai_generation.wrapping_add(1);
        assert_eq!(s.ai_generation, 1);
    }

    #[test]
    fn history_trim_keeps_latest_pending_command_card() {
        let mut s = Session::new(1, "会话");
        for i in 0..(AI_MAX_MESSAGES - 10) {
            s.push_ai_message(ChatMessage::ai(format!("msg-{i}")));
        }
        let card = CommandCard {
            action_id: 7,
            command: "reboot".into(),
            state: CommandState::Pending,
            conn_id: Some(1),
            host_id: Some(2),
            host_addr: "10.0.0.2:22".into(),
            risk: RiskLevel::High,
        };
        let mut pending = ChatMessage::ai("需要确认");
        pending.command = Some(card);
        s.push_ai_message(pending);
        for i in 0..30 {
            s.push_ai_message(ChatMessage::ai(format!("tail-{i}")));
        }
        assert_eq!(s.ai_messages.len(), AI_MAX_MESSAGES);
        assert!(s.ai_messages.iter().any(|m| {
            m.command
                .as_ref()
                .is_some_and(|c| c.action_id == 7 && c.state == CommandState::Pending)
        }));
        // 状态已非 Pending 后不再受保护，正常按旧消息裁掉。
        for m in &mut s.ai_messages {
            if let Some(c) = &mut m.command {
                c.state = CommandState::Confirmed;
            }
        }
        for i in 0..(AI_MAX_MESSAGES + 5) {
            s.push_ai_message(ChatMessage::ai(format!("later-{i}")));
        }
        assert_eq!(s.ai_messages.len(), AI_MAX_MESSAGES);
        assert!(!s.ai_messages.iter().any(|m| m.command.is_some()));
    }

    #[test]
    fn sessions_keep_independent_ai_history_draft_attachments_and_busy() {
        let mut s1 = Session::new(1, "会话 1");
        let mut s2 = Session::new(2, "会话 2");
        let attachment = AiAttachment {
            id: 9,
            source: "终端选区".to_string(),
            text: "df -h".to_string(),
            lines: 1,
        };
        s1.ai_messages.push(ChatMessage::user_with_attachments(
            "分析磁盘占用",
            vec![attachment.clone()],
        ));
        s1.ai_draft = "草稿一".to_string();
        s1.ai_attachments.push(attachment);
        s1.ai_busy = true;

        assert_eq!(s1.ai_messages.len(), 1);
        assert_eq!(s1.ai_messages[0].role, ChatRole::User);
        assert_eq!(s1.ai_messages[0].text, "分析磁盘占用");
        assert_eq!(s1.ai_messages[0].attachments.len(), 1);
        assert_eq!(s1.ai_messages[0].attachments[0].source, "终端选区");
        assert!(s1.ai_busy);
        assert_eq!(s1.ai_draft, "草稿一");
        assert_eq!(s1.ai_attachments.len(), 1);

        // 另一个会话的 AI 状态完全独立。
        assert!(s2.ai_messages.is_empty());
        assert!(s2.ai_draft.is_empty());
        assert!(s2.ai_attachments.is_empty());
        assert!(!s2.ai_busy);

        // 清空/替换会话 AI 状态不影响其他会话。
        s1.ai_attachments.clear();
        s2.ai_messages.push(ChatMessage::ai("会话 2 回复"));
        assert_eq!(s2.ai_messages.len(), 1);
        assert_eq!(s2.ai_messages[0].role, ChatRole::Ai);
        assert_eq!(s1.ai_messages.len(), 1);
    }
}

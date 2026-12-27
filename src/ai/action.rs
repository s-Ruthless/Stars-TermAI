//! 由 `ai/mod.rs` 机械拆分（仅移动，不改行为）。

/// AI 可执行动作的白名单（function calling schema 的 Rust 侧映射）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// 在当前会话执行一条命令
    RunCommand,
    /// 新建会话（连接一台主机）
    NewSession,
    /// 关闭当前会话
    CloseSession,
    /// 列出远端目录
    SftpList,
    /// 从远端下载文件到本地
    SftpPull,
    /// 从本地上传文件到远端
    SftpPush,
    /// 读取主机状态快照
    ReadMonitor,
}

impl ActionKind {
    pub const ALLOWED: [ActionKind; 7] = [
        ActionKind::RunCommand,
        ActionKind::NewSession,
        ActionKind::CloseSession,
        ActionKind::SftpList,
        ActionKind::SftpPull,
        ActionKind::SftpPush,
        ActionKind::ReadMonitor,
    ];

    /// 对应的 function calling 函数名。
    pub fn name(self) -> &'static str {
        match self {
            ActionKind::RunCommand => "RunCommand",
            ActionKind::NewSession => "NewSession",
            ActionKind::CloseSession => "CloseSession",
            ActionKind::SftpList => "SftpList",
            ActionKind::SftpPull => "SftpPull",
            ActionKind::SftpPush => "SftpPush",
            ActionKind::ReadMonitor => "ReadMonitor",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ActionKind::RunCommand => "执行命令",
            ActionKind::NewSession => "新建会话",
            ActionKind::CloseSession => "关闭会话",
            ActionKind::SftpList => "列出目录",
            ActionKind::SftpPull => "下载文件",
            ActionKind::SftpPush => "上传文件",
            ActionKind::ReadMonitor => "读取状态",
        }
    }
}

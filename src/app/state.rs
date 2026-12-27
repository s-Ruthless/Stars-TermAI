//! StarsTermAiApp 状态结构与相关类型（由 app.rs 机械拆分）。
use super::*;

// ---- 卡片宽度与可拖拽调整范围 ----
pub(crate) const LEFT_PANEL_MIN_W: f32 = 200.;
pub(crate) const LEFT_PANEL_MAX_W: f32 = 360.;
pub(crate) const RIGHT_PANEL_MIN_W: f32 = 300.;
pub(crate) const RIGHT_PANEL_MAX_W: f32 = 600.;
/// 中间终端区最小可用宽度。
pub(crate) const CENTER_MIN_W: f32 = 520.;
/// 窗口左右固定留白 + 栏间距 + 最右导航栏宽度（12×5 + 52）。
pub(crate) const LAYOUT_CHROME_W: f32 = 112.;

/// 根据窗口逻辑宽度、用户偏好宽度、右侧面板是否展开，返回 (left, right) 实际生效宽度。
/// 只约束实际渲染宽度，不修改调用方保存的偏好宽度；窗口重新拉大后自动恢复偏好宽度。
pub(crate) fn resolve_panel_widths(
    window_w: f32,
    left_pref: f32,
    right_pref: f32,
    right_open: bool,
) -> (f32, f32) {
    let narrow = window_w < 1300.0;
    let right_min = if right_open {
        if narrow { 260.0 } else { RIGHT_PANEL_MIN_W }
    } else {
        0.0
    };
    let center_min = if narrow { 560.0 } else { CENTER_MIN_W };
    let left = left_pref.clamp(LEFT_PANEL_MIN_W, LEFT_PANEL_MAX_W);
    let right = if right_open {
        right_pref.clamp(right_min, RIGHT_PANEL_MAX_W)
    } else {
        0.0
    };
    // 面板总宽预算：至少给中间区留 CENTER_MIN_W（窄窗口提高到 560）。
    let budget = (window_w - LAYOUT_CHROME_W - center_min).max(LEFT_PANEL_MIN_W + right_min);
    let mut left = left;
    let mut right = right;
    if left + right > budget {
        let excess = left + right - budget;
        // 优先压缩右侧面板到最小宽度。
        let right_slack = (right - right_min).max(0.0);
        let cut_right = excess.min(right_slack);
        right -= cut_right;
        // 仍不够再压缩左栏到最小宽度。
        let remain = excess - cut_right;
        if remain > 0.0 {
            let left_slack = (left - LEFT_PANEL_MIN_W).max(0.0);
            left -= remain.min(left_slack);
        }
    }
    (left, right)
}

/// 可拖拽调整宽度的分栏：终端卡片左缘（改左侧主机列表宽度）、右侧面板卡片左缘（改面板宽度）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResizeKind {
    LeftPanel,
    RightPanel,
}

/// 正在进行的左右拉伸拖拽：起点鼠标 x 与起始宽度。
#[derive(Clone, Copy)]
pub(crate) struct ResizeDrag {
    pub(crate) kind: ResizeKind,
    pub(crate) start_x: f32,
    pub(crate) start_w: f32,
}

/// 左侧右键菜单的作用对象。
#[derive(Clone)]
pub enum MenuTarget {
    Host(u64),
    Group(String),
    /// 页签栏右键：作用对象为某个会话（关闭当前/其他/全部、重命名、复制等）。
    Tab {
        session_id: u64,
        conn_id: Option<u64>,
    },
    /// 终端画布右键：复制选中 / 复制全部 / 添加到 AI 对话。
    Terminal {
        conn_id: u64,
    },
    /// 文件管理远程条目右键：打开目录 / 下载 / 重命名 / 删除等。
    RemoteFile {
        conn_id: u64,
        idx: usize,
    },
    /// 文件管理列表空白处右键：上传文件。
    RemoteBlank {
        conn_id: u64,
    },
}

/// 新建 / 编辑连接弹窗的结构化字段错误：直接对应输入框，不再靠字符串前缀猜测。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnFormError {
    Group(String),
    Addr(String),
    Port(String),
    User(String),
    Pass(String),
}

/// 通过校验后的连接表单字段（不保存；提交与测试连接共用）。
#[derive(Clone)]
pub(crate) struct ConnFields {
    pub(crate) addr: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) password: String,
    pub(crate) alias: String,
}

/// 终端选区：按整行选中，记录所属终端连接 + 锚点行 / 焦点行（含当前输入行）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSelection {
    pub conn_id: u64,
    pub anchor: usize,
    pub focus: usize,
    /// 字符列（`None` 表示整行选择，如搜索定位 / 全选）。
    pub anchor_col: Option<usize>,
    pub focus_col: Option<usize>,
}

/// 等待确认是否已由 WM_CHAR/输入法接管的可打印按键。
#[derive(Clone, Debug)]
pub struct PendingTerminalKey {
    pub id: u64,
    pub conn_id: u64,
    pub text: String,
}

/// AI 输出文本选区：记录所属会话、消息下标以及锚点/焦点在消息原文中的字节偏移。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiTextSelection {
    pub session_id: u64,
    pub message_idx: usize,
    pub anchor: usize,
    pub cursor: usize,
}

impl AiTextSelection {
    /// 规范化后的选中字节区间（不区分拖选方向）。
    pub fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
}

/// 左侧右键菜单状态（窗口坐标 + 作用对象）。
#[derive(Clone)]
pub struct ContextMenuState {
    pub target: MenuTarget,
    pub x: f32,
    pub y: f32,
}

/// 确认弹窗要执行的动作。
#[derive(Clone)]
pub enum ConfirmAction {
    DeleteHost(u64),
    DeleteGroup(String),
    CloseSession(u64),
    CloseOtherSessions(u64),
    CloseAllSessions,
    /// 用户已确认关闭窗口（允许本次关闭并退出应用）。
    CloseWindow,
    ClearKnownHosts,
    /// 恢复全部默认设置（含 AI 配置）。
    ResetSettings,
    /// 删除远程条目（支持 Ctrl 多选批量删除）：(绝对路径, 名称, 是否目录)。
    DeleteRemote {
        conn_id: u64,
        items: Vec<(String, String, bool)>,
    },
    OverwriteUpload {
        conn_id: u64,
        paths: Vec<PathBuf>,
    },
    OverwriteDownload {
        conn_id: u64,
        dir: String,
        files: Vec<String>,
        dirs: Vec<String>,
    },
}

#[derive(Clone)]
pub struct ConfirmState {
    pub title: String,
    pub message: String,
    pub confirm_label: &'static str,
    pub action: ConfirmAction,
}

/// 会话里仍在连接 / 运行中的终端数量（含正在连接，用于关闭前二次确认）。
pub(crate) fn active_terminal_count(session: &Session) -> usize {
    session
        .terminals
        .iter()
        .filter(|t| t.state != ConnState::Disconnected)
        .count()
}

/// 新建文件夹弹窗状态（本地 / 远程）。
#[derive(Clone)]
pub struct FolderDialogState {
    pub conn_id: u64,
    pub is_local: bool,
    pub input: gpui::Entity<TextInput>,
    pub error: Option<String>,
    /// 非空时表示「重命名已有条目」，值是原条目名称；为空时表示新建文件夹。
    pub rename_from: Option<String>,
    /// 为 true 时表示「新建文件」而不是「新建文件夹」。
    pub is_file: bool,
}

/// 一次文件传输任务（界面侧重试/回写状态用）。
pub(crate) struct TransferJob {
    pub(crate) task_id: u64,
    pub(crate) source: String,
    pub(crate) target: String,
    pub(crate) name: String,
    /// 下载任务是否为目录（目录递归下载全部文件）。
    pub(crate) is_dir: bool,
}

/// 拼接远端路径（目录 + 名称）。
pub(crate) fn join_remote_path(dir: &str, name: &str) -> String {
    let base = dir.trim_end_matches('/');
    if base.is_empty() {
        format!("/{name}")
    } else {
        format!("{base}/{name}")
    }
}

/// 递归收集远端目录下的全部文件：(远端文件路径, 对应本地文件路径)。
pub(crate) fn collect_remote_tree(
    backend: &Arc<dyn RemoteBackend>,
    host: &Host,
    remote_dir: &str,
    local_dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
    cancel: &crate::protocol::CancelToken,
) -> Result<(), ProtocolError> {
    if cancel.is_cancelled() {
        return Err(ProtocolError::Cancelled);
    }
    let entries = backend.list_dir(host, remote_dir)?;
    std::fs::create_dir_all(local_dir)
        .map_err(|e| ProtocolError::Io(format!("创建本地目录失败：{e}")))?;
    for entry in entries {
        if entry.name == "." || entry.name == ".." {
            continue;
        }
        let remote_child = join_remote_path(remote_dir, &entry.name);
        let local_child = local_dir.join(&entry.name);
        if entry.is_dir {
            collect_remote_tree(backend, host, &remote_child, &local_child, out, cancel)?;
        } else {
            out.push((remote_child, local_child));
        }
    }
    Ok(())
}

/// 递归下载远端整个目录（含子目录与文件）到本地目录，返回累计字节数。
pub(crate) fn download_remote_dir(
    backend: &Arc<dyn RemoteBackend>,
    host: &Host,
    remote_dir: &str,
    local_dir: &Path,
    progress: crate::protocol::TransferProgress,
    cancel: crate::protocol::CancelToken,
) -> Result<u64, ProtocolError> {
    let mut files = Vec::new();
    collect_remote_tree(backend, host, remote_dir, local_dir, &mut files, &cancel)?;
    let done_base = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut total_bytes = 0u64;
    for (remote_file, local_file) in files {
        if cancel.is_cancelled() {
            return Err(ProtocolError::Cancelled);
        }
        if let Some(parent) = local_file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ProtocolError::Io(format!("创建本地目录失败：{e}")))?;
        }
        let cb: crate::protocol::TransferProgress = {
            let outer = progress.clone();
            let base = done_base.clone();
            Arc::new(move |done, _total| {
                let base_done = base.load(std::sync::atomic::Ordering::Relaxed);
                outer(base_done + done, 0);
            })
        };
        let bytes = backend.download(host, &remote_file, &local_file, cb, cancel.clone())?;
        done_base.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
        total_bytes += bytes;
        progress(total_bytes, 0);
    }
    Ok(total_bytes)
}

pub struct StarsTermAiApp {
    // ---- 数据 ----
    pub groups: Vec<HostGroup>,
    /// 左侧被折叠的分组名（展开/隐藏状态，按分组名记录）。
    pub collapsed_groups: HashSet<String>,
    /// 全部会话（每个会话内可挂多条终端连接；页签栏按会话顺序平铺展示）。
    pub sessions: Vec<Session>,
    /// 当前活动会话 id。
    pub active_session: u64,
    /// 右侧导航当前展开的面板（AI 助手 / 状态监控 / 文件管理）；None = 全部收起（默认）。
    pub right_panel: Option<RightPanel>,
    /// 左侧主机列表卡片宽度偏好（运行期可拖拽终端卡片左缘调整；实际渲染宽度会按窗口宽度收敛）。
    pub left_panel_w: f32,
    /// 右侧展开面板卡片宽度偏好（运行期可拖拽面板卡片左缘调整；实际渲染宽度会按窗口宽度收敛）。
    pub data_panel_w: f32,
    /// 当前窗口逻辑宽度（每次 render 从 viewport_size 更新，用于计算面板实际生效宽度）。
    pub window_w: f32,
    /// 会话页签栏横向滚动偏移（px，0 = 显示最左侧页签）。
    pub tab_scroll_x: f32,
    /// 页签滚动视口实际宽度（由 prepaint 记录，用于 clamp 与自动滚动到活动页签）。
    pub tab_viewport_w: f32,
    /// 当前正在进行的分栏宽度拖拽。
    pub(crate) resize_drag: Option<ResizeDrag>,
    /// 通用设置弹窗是否打开。
    pub settings_open: bool,
    /// 配置导出 / 导入弹窗状态（位于设置弹窗之上）。
    pub backup_dialog: Option<crate::app::backup::BackupDialogState>,
    pub settings_tab: SettingsTab,
    /// 设置弹窗中当前展开的下拉（终端字体 / 字号）。
    pub settings_dropdown: Option<SettingsDropdown>,
    /// 设置弹窗「背景透明度」滑轨在窗口中的横向位置与宽度（用来把鼠标 x 换算成百分比）。
    pub bg_slider_track: Option<(f32, f32)>,
    /// 是否正在拖动背景透明度滑轨。
    pub bg_slider_dragging: bool,
    /// 已保存的通用设置（全部生效并写入 config.json）。
    pub settings: Settings,
    /// 启动时枚举的本机已安装等宽字体族（终端字体下拉选项）。
    pub installed_mono_fonts: Vec<String>,
    /// 设置弹窗「终端字体」下拉列表的纵向滚动状态。
    pub settings_font_scroll: ScrollHandle,
    /// 设置弹窗右侧内容区的纵向滚动状态（统一滚动条指示器）。
    pub settings_content_scroll: ScrollHandle,
    /// 文件管理远程文件列表的纵向滚动状态。
    pub file_list_scroll: ScrollHandle,
    /// 状态监控面板的纵向滚动状态。
    pub monitor_scroll: ScrollHandle,
    /// 审计日志弹窗列表的纵向滚动状态。
    pub audit_scroll: ScrollHandle,
    /// 通用弹窗（dialog::shell）主体滚动状态。
    pub dialog_body_scroll: ScrollHandle,
    /// 新建连接弹窗表单与分组下拉的滚动状态。
    pub new_conn_scroll: ScrollHandle,
    pub new_conn_group_scroll: ScrollHandle,
    /// 文件管理路径面包屑的横向滚动状态与上一次记录的路径（路径变化时自动滚到末级目录）。
    pub remote_crumb_scroll: ScrollHandle,
    pub remote_crumb_cwd: std::cell::RefCell<String>,
    /// 远程文件条目鼠标左键按下标记：用于区分「点条目」与「点列表空白处」，避免条目点击被空白处清选逻辑误伤。
    pub(crate) remote_row_down: bool,
    /// 设置弹窗卡片在窗口中的实际 bounds（x, y, width, height），由卡片探针记录。
    pub settings_card_bounds: Option<(f32, f32, f32, f32)>,
    /// 终端字体 / 字号选择框的实际 bounds，用于卡片级下拉浮层实时锚定。
    pub settings_font_anchor: Option<(f32, f32, f32, f32)>,
    pub settings_size_anchor: Option<(f32, f32, f32, f32)>,
    /// 主窗口最近一次正常状态下的位置 / 逻辑尺寸 / 最大化状态，关闭时写入 config.json。
    pub window_state: config::WindowState,
    /// 已持久化的会话布局（「启动时恢复上次会话」开启时在每次会话变化后更新）。
    pub(crate) saved_workspace: Option<SavedWorkspace>,
    /// 配置写盘脏标记 / 防抖截止时间 / 后台写盘线程通道。
    pub(crate) persist_dirty: bool,
    pub(crate) persist_due: Option<Instant>,
    pub(crate) persist_tx: Sender<PersistJob>,
    pub(crate) persist_result_rx: Receiver<Result<Vec<String>, String>>,
    /// 最近一次检查更新的结果文案（关于页展示）。
    pub update_status: Option<String>,
    /// 是否正在检查更新。
    pub checking_update: bool,
    /// 已发现的可安装更新（存在时底部状态栏显示更新提示，点击自动下载安装）。
    pub available_update: Option<crate::update::UpdateInfo>,
    /// 是否正在下载更新安装包。
    pub downloading_update: bool,
    /// 发现新版本时弹出一次的更新弹窗内容（关闭后保留 available_update 作为底部提示）。
    pub update_dialog: Option<crate::update::UpdateInfo>,
    /// 上次状态监控自动刷新时间（按设置里的刷新间隔触发）。
    pub(crate) last_monitor_tick: Instant,
    /// 监控进程列表排序：0 原始顺序，1 CPU 降序，2 内存降序。
    pub monitor_process_sort: u8,
    /// 上次重建状态栏时钟时的 Unix 秒（秒变化时触发重绘）。
    pub(crate) last_clock_sec: u64,
    /// 终端光标闪烁相位：true 时显示光标，每 530ms 翻转一次。
    pub cursor_blink_on: bool,
    pub(crate) last_cursor_blink_tick: Instant,
    /// 上次检测系统深浅色主题的时间（跟随系统模式）。
    pub(crate) last_theme_check: Instant,
    /// 上次运行期重探离线主机的时间（每 60 秒一次）。
    pub(crate) last_probe_tick: Instant,
    /// 窗口当前是否处于激活/可见状态；最小化或失焦时暂停光标闪烁与空转刷新。
    pub(crate) window_active: bool,
    /// shell 输出/状态变化时唤醒后台泵，避免高频空轮询。
    pub(crate) shell_wake: Arc<tokio::sync::Notify>,
    /// 每个终端连接最近一次已通知远端的 PTY 尺寸（列, 行），用于避免重复发送。
    pub(crate) shell_sizes_sent: HashMap<u64, (u32, u32)>,
    /// 终端尺寸变化防抖：(列, 行, 目标生效时刻)。
    pub(crate) pending_resize: HashMap<u64, (u32, u32, Instant)>,
    /// 右侧导航栏底部「设置」按钮悬停状态（用于提示气泡）。
    pub rail_settings_hover: bool,
    pub ai_input: gpui::Entity<TextInput>,
    /// AI 输入框高度（向上拖动顶部手柄可放大，运行期状态）。
    pub ai_input_height: f32,
    /// AI 输入框顶部拖动状态：(按下时的鼠标 y, 按下时的高度)。
    pub(crate) ai_input_drag: Option<(f32, f32)>,
    /// 当前 ai_input 内容对应的会话 id（用于切换会话时保存 / 回填各自草稿）。
    pub(crate) ai_input_session: u64,
    /// AI 命令执行权限（全局运行期设置，默认请求批准；重启恢复默认，不落盘）。
    pub ai_approval: AiApprovalMode,
    /// AI 权限下拉菜单是否展开。
    pub ai_approval_menu_open: bool,
    pub audit: AuditLog,
    /// 审计日志查看弹窗是否打开。
    pub audit_dialog_open: bool,
    /// 审计日志弹窗内的操作提示（复制/导出结果）。
    pub audit_status: Option<String>,
    /// 启动期配置/审计加载警告横幅（可关闭；同时状态栏会显示）。
    pub warning_banner: Option<String>,
    /// 多行粘贴确认弹窗：(待粘贴文本, 目标连接 id)。
    pub paste_pending: Option<(String, u64)>,
    /// 终端内容搜索栏是否展开。
    pub terminal_search_open: bool,
    pub terminal_search_input: gpui::Entity<TextInput>,
    pub(crate) terminal_search_matches: Vec<usize>,
    pub(crate) terminal_search_index: usize,
    pub transfers: TransferQueue,
    /// 文件面板「全部传输任务」弹层是否展开。
    pub transfer_tasks_open: bool,
    pub backend: Arc<dyn RemoteBackend>,
    pub status: String,

    // ---- AI 设置 ----
    pub ai: AiConfig,
    pub ai_settings_open: bool,
    pub ai_endpoint_input: gpui::Entity<TextInput>,
    pub ai_key_input: gpui::Entity<TextInput>,
    pub ai_model_input: gpui::Entity<TextInput>,
    pub ai_settings_error: Option<String>,
    /// AI 设置弹窗「测试连接」是否进行中
    pub ai_testing: bool,
    /// 最近一次测试连接结果：(是否成功, 提示文案)
    pub ai_test_status: Option<(bool, String)>,
    /// 测试连接请求序号：关闭/重新测试时让旧请求结果失效
    pub(crate) ai_test_seq: u64,

    // ---- 新建连接弹窗 ----
    pub new_conn_open: bool,
    /// 分组下拉是否展开
    pub new_conn_group_open: bool,
    /// 是否切到「输入新分组名」模式（false = 从下拉里选已有分组）
    pub new_conn_group_new: bool,
    /// 下拉里当前选中的已有分组名（空 = 未选）
    pub new_conn_group_pick: String,
    /// 新建分组名输入框（仅在 new_conn_group_new 模式下使用）
    pub new_conn_group: gpui::Entity<TextInput>,
    pub new_conn_addr: gpui::Entity<TextInput>,
    pub new_conn_port: gpui::Entity<TextInput>,
    pub new_conn_user: gpui::Entity<TextInput>,
    pub new_conn_pass: gpui::Entity<TextInput>,
    /// 密码框是否明文显示（小眼睛按钮切换；每次打开弹窗默认密文）
    pub new_conn_pass_visible: bool,
    pub new_conn_alias: gpui::Entity<TextInput>,
    pub new_conn_error: Option<ConnFormError>,
    /// 「测试连接」是否进行中
    pub new_conn_testing: bool,
    /// 最近一次测试连接结果：(是否成功, 提示文案)
    pub new_conn_test_result: Option<(bool, String)>,
    /// 测试连接请求序号：修改表单 / 关闭 / 重新测试后让旧请求结果失效
    pub(crate) new_conn_test_seq: u64,
    /// 正在编辑的连接 id（None = 新建连接）
    pub conn_dialog_edit: Option<u64>,

    /// 左侧主机列表搜索框（按主机地址 / 备注实时过滤）
    pub host_search: gpui::Entity<TextInput>,

    // ---- 左侧右键菜单 / 重命名 / 确认 / 新建文件夹弹窗 ----
    pub context_menu: Option<ContextMenuState>,
    /// 重命名分组弹窗：(原分组名, 输入框)
    pub rename_group: Option<(String, gpui::Entity<TextInput>)>,
    pub rename_error: Option<String>,
    /// 重命名会话弹窗：(会话 id, 输入框)
    pub rename_session: Option<(u64, gpui::Entity<TextInput>)>,
    pub rename_session_error: Option<String>,
    pub confirm: Option<ConfirmState>,
    /// 已确认关闭窗口：窗口关闭钩子看到为 true 时放行。
    pub allow_close: bool,
    pub folder_dialog: Option<FolderDialogState>,

    // ---- 运行时：交互终端 / 后台轮询 ----
    /// 每条终端连接对应的 shell 输入句柄
    pub(crate) shells: HashMap<u64, ShellHandle>,
    /// 每条终端连接对应的 shell 事件接收端（输出字节 / 连接状态）
    pub(crate) shell_events: HashMap<u64, Receiver<ShellEvent>>,
    /// 终端画布的键盘焦点（点击终端后聚焦，按键直接送入远端 PTY）
    pub terminal_focus: FocusHandle,
    /// AI 输出文本的键盘焦点（鼠标选中后按 Ctrl+C 复制选区）
    pub ai_output_focus: FocusHandle,
    /// AI 输出文本选区（跨消息仅保留当前操作的一条）
    pub ai_text_selection: Option<AiTextSelection>,
    /// 是否正在按住左键拖选 AI 输出文本
    pub ai_selecting: bool,
    /// 终端文本选区（拖选 / 点击行选中，供复制）
    pub term_selection: Option<TerminalSelection>,
    /// 是否正在按住左键拖选终端行
    pub term_selecting: bool,
    /// 终端底部横向滚动条拖动状态：(按下时的鼠标 x, 按下时的横向偏移像素)
    pub terminal_hscroll_drag: Option<(f32, f32)>,
    /// 关闭自动换行时，记录上次已跟随光标横向滚动的 (连接 id, 光标前字符数, 当前行字符数)，
    /// 只在输入/光标变化时自动滚动，避免打断用户手动横向拖动。
    pub terminal_scroll_follow: Option<(u64, usize, usize)>,
    /// 可打印按键的 WM_CHAR 兜底队列：若系统未投递 WM_CHAR，超时后直接发送按键文本。
    pub pending_terminal_keys: Vec<PendingTerminalKey>,
    /// 兜底按键自增 id。
    pub next_pending_key_id: u64,
    /// 中文输入法组合中的临时文本（只显示在终端光标处，上屏后一次性写入远端）。
    pub terminal_composition: Option<String>,
    /// 终端输入区最近一次绘制边界，用于摆放 IME 候选窗。
    pub terminal_input_bounds: Option<gpui::Bounds<gpui::Pixels>>,
    /// 本地面板默认初始目录（用户主目录）
    pub(crate) local_home: String,
    /// 正在采集状态快照的连接 id（防止重复请求）
    pub(crate) monitor_loading: HashSet<u64>,

    // ---- 界面辅助 ----
    pub terminal_scroll: ScrollHandle,
    pub chat_scroll: ScrollHandle,
    pub caption_hover: Option<CaptionButton>,
    pub caption_tip: Option<CaptionButton>,
    pub caption_tip_seq: u64,
    /// 页签栏「＋」是否悬停，以及 350ms 后显示的「新会话」提示气泡。
    pub session_new_hover: bool,
    pub session_new_tip: bool,
    pub session_new_tip_seq: u64,
    /// 右侧导航栏图标悬停时显示的提示气泡。
    pub rail_tip: Option<RightPanel>,
    /// 当前鼠标悬停的右侧导航按钮（独立于提示气泡状态，用于稳定绘制 hover 背景）。
    pub rail_hover_panel: Option<RightPanel>,
    pub(crate) next_id: u64,
}

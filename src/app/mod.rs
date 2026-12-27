//! 应用主模块：核心生命周期与持久化方法保留在此，其余按领域拆分到子模块。

//! Stars TermAI 主应用：状态容器、事件处理与根渲染。
//!
//! 数据来源全部为真实实现：
//! - 连接/分组配置来自本地配置文件（`config.rs`，DPAPI 加密密码）；
//! - 终端 / 监控 / 文件管理经 `protocol::ssh::SshBackend` 走真实 SSH / SFTP；
//! - 本地文件面板直接读取本机文件系统；
//! - AI 助手调用配置的 OpenAI 兼容接口（`ai::request_reply`），命令卡片需人工确认后执行；
//! - 审计日志记录所有确认 / 拒绝的动作。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;

use gpui::{
    AnyElement, Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    ObjectFit, PathPromptOptions, Render, ScrollHandle, Window, div, img, prelude::*, px, rgb,
};

use crate::ai::{self, AuditLog, Decision};
use crate::config::{self, AiConfig, SavedSession, SavedWorkspace, Settings, ThemeMode};
use crate::model::{
    AiApprovalMode, AiAttachment, ChatMessage, ChatRole, CommandCard, CommandState, ConnState,
    FilePane, Host, HostGroup, HostStatus, RightPanel, Session, TerminalConn,
};
use crate::protocol::local;
use crate::protocol::sftp::{TransferDirection, TransferQueue, TransferState};
use crate::protocol::ssh::{self, ShellEvent, ShellHandle};
use crate::protocol::vte::TerminalBuffer;
use crate::protocol::{ProtocolError, RemoteBackend};
use crate::theme;
use crate::ui;
use crate::ui::settings_dialog::{SettingsDropdown, SettingsTab};
use crate::ui::text_input::TextInput;
use crate::ui::titlebar::CaptionButton;
use crate::win_frame::install_window_frame;

/// 单轮用户请求内「完全允许」最多连续自动执行的命令步数（防止模型陷入死循环）。
const AI_MAX_AUTO_STEPS: u32 = 8;
/// 配置写盘防抖窗口：连续拖动分栏 / 修改设置合并为一次后台写盘。
const PERSIST_DEBOUNCE: Duration = Duration::from_millis(500);

/// 统一后台阻塞任务样板：`blocking::run(...).await`，把线程池错误映射为 `ProtocolError::Io`，
/// 返回原任务结果（包括业务自身的成功/失败）。只做包装，不改错误文案与回调顺序。
async fn run_blocking_protocol<T>(
    f: impl FnOnce() -> Result<T, ProtocolError> + Send + 'static,
) -> Result<T, ProtocolError>
where
    T: Send + 'static,
{
    match crate::blocking::run(f).await {
        Ok(result) => result,
        Err(err) => Err(ProtocolError::Io(err)),
    }
}

/// 写盘快照：在界面线程克隆后交给后台配置线程，避免写盘阻塞渲染。
#[derive(Clone)]
pub(crate) struct PersistSnapshot {
    groups: Vec<HostGroup>,
    ai: AiConfig,
    settings: Settings,
    workspace: Option<SavedWorkspace>,
    window: config::WindowState,
}

impl PersistSnapshot {
    /// 真正落盘并记录一次“保存配置”日志（成功/失败都在这里统一记录）。
    pub(crate) fn save(self) -> Result<Vec<String>, String> {
        let result = config::save(
            &self.groups,
            &self.ai,
            &self.settings,
            self.workspace.as_ref(),
            &self.window,
        );
        match &result {
            Ok(_) => crate::log::info("config", "保存配置"),
            Err(err) => crate::log::error("config", format!("保存配置失败：{err}")),
        }
        result
    }
}

pub(crate) enum PersistJob {
    Save(PersistSnapshot),
    Flush(PersistSnapshot, Sender<()>),
}

/// 独立配置写盘线程：串行执行保存任务，关闭窗口时可通过 Flush 等待最新配置落盘。
fn start_persist_worker() -> (Sender<PersistJob>, Receiver<Result<Vec<String>, String>>) {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<PersistJob>();
    let (result_tx, result_rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
    let _ = std::thread::Builder::new()
        .name("stars-termai-config".to_string())
        .spawn(move || {
            while let Ok(job) = job_rx.recv() {
                match job {
                    PersistJob::Save(snapshot) => {
                        let _ = result_tx.send(snapshot.save());
                    }
                    PersistJob::Flush(snapshot, ack) => {
                        let _ = result_tx.send(snapshot.save());
                        let _ = ack.send(());
                    }
                }
            }
        });
    (job_tx, result_rx)
}

impl StarsTermAiApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // 去掉系统在窗口左/右/下绘制的非客户区边框，客户区铺满整个窗口。
        install_window_frame(window);
        // 窗口最大化/还原时刷新标题栏按钮图标，同时在内存中记录正常状态下的 bounds 与最大化状态。
        cx.observe_window_bounds(window, |this: &mut Self, window, cx| {
            this.capture_window_state(window);
            cx.notify();
        })
        .detach();
        // 记录窗口激活/最小化状态：失焦或最小化时暂停光标闪烁与空闲刷新。
        cx.observe_window_activation(window, |this: &mut Self, window, _cx| {
            let active = window.is_window_active();
            if this.window_active != active {
                this.window_active = active;
                if !active {
                    this.cursor_blink_on = true;
                }
            }
        })
        .detach();

        let backend: Arc<dyn RemoteBackend> = Arc::new(ssh::SshBackend::new());
        let loaded = config::load();
        let config::LoadedConfig {
            groups,
            ai,
            mut settings,
            workspace: saved_workspace,
            window: saved_window,
            mut warnings,
            load_failed,
        } = loaded;
        if load_failed {
            crate::log::error("config", "配置文件读取/解析失败，本次使用默认配置");
        }
        for w in &warnings {
            crate::log::warn("config", w);
        }
        // 枚举本机已安装的等宽字体；若配置里的字体未安装，回退到本机可用的首选字体。
        let mut installed_mono_fonts = theme::installed_mono_fonts(cx);
        if installed_mono_fonts.is_empty() {
            installed_mono_fonts = ["Cascadia Mono", "Consolas", "Courier New"]
                .iter()
                .map(|name| name.to_string())
                .collect();
        }
        if !installed_mono_fonts
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&settings.terminal_font))
        {
            let fallback = ["Cascadia Mono", "Consolas", "Courier New"]
                .iter()
                .find(|candidate| {
                    installed_mono_fonts
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(candidate))
                })
                .map(|name| name.to_string())
                .unwrap_or_else(|| installed_mono_fonts[0].clone());
            settings.terminal_font = fallback;
        }
        // 先把已保存的外观 / 终端 / 系统设置应用到运行时主题、SSH 超时与审计日志。
        theme::apply_settings(&settings);
        ssh::set_connect_timeout(settings.ssh_timeout_secs);
        ssh::set_command_timeout(settings.command_timeout_secs);
        let (audit, audit_warn) = AuditLog::load(settings.audit_limit, settings.date_time_format);
        if let Some(w) = audit_warn {
            warnings.push(w);
        }
        let warning_banner = if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("\n"))
        };
        let initial_status = if let Some(w) = warning_banner.clone() {
            w.replace('\n', "；")
        } else {
            "就绪".to_string()
        };
        let default_layout = Settings::default();
        let initial_ai_approval = settings.ai_default_approval;
        let initial_right_panel = None;
        let max_host_id = groups
            .iter()
            .flat_map(|g| g.hosts.iter())
            .map(|h| h.id)
            .max()
            .unwrap_or(0);
        let local_home = local::home_dir();
        let terminal_focus = cx.focus_handle();
        let ai_output_focus = cx.focus_handle();
        let (persist_tx, persist_result_rx) = start_persist_worker();

        let mut app = Self {
            groups,
            collapsed_groups: settings.collapsed_groups.iter().cloned().collect(),
            sessions: Vec::new(),
            active_session: 0,
            right_panel: initial_right_panel,
            // 重启后界面布局始终回到默认状态：左侧 200、右侧 300、右侧面板全部收起；
            // 拖拽产生的面板宽度偏好只在本次运行内生效，不再跨启动恢复。
            left_panel_w: default_layout.left_panel_width,
            data_panel_w: default_layout.right_panel_width,
            window_w: f32::from(window.viewport_size().width),
            tab_scroll_x: 0.0,
            tab_viewport_w: 0.0,
            resize_drag: None,
            settings_open: false,
            backup_dialog: None,
            settings_tab: SettingsTab::General,
            settings_dropdown: None,
            bg_slider_track: None,
            bg_slider_dragging: false,
            settings,
            installed_mono_fonts,
            settings_font_scroll: ScrollHandle::new(),
            settings_content_scroll: ScrollHandle::new(),
            file_list_scroll: ScrollHandle::new(),
            monitor_scroll: ScrollHandle::new(),
            audit_scroll: ScrollHandle::new(),
            dialog_body_scroll: ScrollHandle::new(),
            new_conn_scroll: ScrollHandle::new(),
            new_conn_group_scroll: ScrollHandle::new(),
            remote_crumb_scroll: ScrollHandle::new(),
            remote_crumb_cwd: std::cell::RefCell::new(String::new()),
            remote_row_down: false,
            settings_card_bounds: None,
            settings_font_anchor: None,
            settings_size_anchor: None,
            window_state: saved_window,
            saved_workspace,
            persist_dirty: false,
            persist_due: None,
            persist_tx,
            persist_result_rx,
            update_status: None,
            checking_update: false,
            available_update: None,
            downloading_update: false,
            update_dialog: None,
            last_monitor_tick: Instant::now(),
            monitor_process_sort: 0,
            last_clock_sec: 0,
            cursor_blink_on: true,
            last_cursor_blink_tick: Instant::now(),
            last_theme_check: Instant::now(),
            last_probe_tick: Instant::now(),
            window_active: true,
            shell_wake: Arc::new(tokio::sync::Notify::new()),
            shell_sizes_sent: HashMap::new(),
            pending_resize: HashMap::new(),
            rail_settings_hover: false,
            ai_input_height: 96.0,
            ai_input_drag: None,
            ai_input: cx.new(|cx| {
                let mut input = TextInput::code(cx, "输入运维指令，如排查 CPU 高占用", "");
                input.set_submit_on_enter(true);
                input
            }),
            ai_input_session: 0,
            ai_approval: initial_ai_approval,
            ai_approval_menu_open: false,
            audit,
            audit_dialog_open: false,
            audit_status: None,
            warning_banner,
            paste_pending: None,
            terminal_search_open: false,
            terminal_search_input: cx.new(|cx| TextInput::new(cx, "搜索终端内容", "")),
            terminal_search_matches: Vec::new(),
            terminal_search_index: 0,
            transfers: TransferQueue::new(),
            transfer_tasks_open: false,
            backend,
            status: initial_status,
            ai,
            ai_settings_open: false,
            ai_endpoint_input: cx
                .new(|cx| TextInput::new(cx, "例如 https://api.example.com/v1", "")),
            ai_key_input: cx.new(|cx| TextInput::secret(cx, "API Key（可留空）", "")),
            ai_model_input: cx.new(|cx| TextInput::new(cx, "模型名，如 gpt-4o-mini", "")),
            ai_settings_error: None,
            ai_testing: false,
            ai_test_status: None,
            ai_test_seq: 0,
            new_conn_open: false,
            new_conn_group_open: false,
            new_conn_group_new: false,
            new_conn_group_pick: String::new(),
            new_conn_group: cx.new(|cx| TextInput::new(cx, "输入新分组名", "")),
            new_conn_addr: cx.new(|cx| TextInput::new(cx, "例如 10.1.1.30", "")),
            new_conn_port: cx.new(|cx| TextInput::new(cx, "默认 22", "")),
            new_conn_user: cx.new(|cx| TextInput::new(cx, "登录账户，如 root", "")),
            new_conn_pass: cx.new(|cx| TextInput::secret(cx, "登录密码", "")),
            new_conn_pass_visible: false,
            new_conn_alias: cx.new(|cx| TextInput::new(cx, "如：生产-应用服务器01", "")),
            new_conn_error: None,
            new_conn_testing: false,
            new_conn_test_result: None,
            new_conn_test_seq: 0,
            conn_dialog_edit: None,
            host_search: cx.new(|cx| TextInput::new(cx, "搜索主机、用户、备注", "")),
            context_menu: None,
            rename_group: None,
            rename_error: None,
            rename_session: None,
            rename_session_error: None,
            confirm: None,
            allow_close: false,
            folder_dialog: None,
            shells: HashMap::new(),
            shell_events: HashMap::new(),
            terminal_focus,
            ai_output_focus,
            ai_text_selection: None,
            ai_selecting: false,
            terminal_hscroll_drag: None,
            terminal_scroll_follow: None,
            pending_terminal_keys: Vec::new(),
            next_pending_key_id: 1,
            term_selection: None,
            term_selecting: false,
            terminal_composition: None,
            terminal_input_bounds: None,
            local_home,
            monitor_loading: HashSet::new(),
            terminal_scroll: ScrollHandle::new(),
            chat_scroll: ScrollHandle::new(),
            caption_hover: None,
            caption_tip: None,
            caption_tip_seq: 0,
            session_new_hover: false,
            session_new_tip: false,
            session_new_tip_seq: 0,
            rail_tip: None,
            rail_hover_panel: None,
            next_id: max_host_id + 1,
        };

        // 启动时不预置会话：无会话即隐藏页签，点击左侧主机后才自动新建会话。
        let host_search = app.host_search.clone();
        cx.observe(&host_search, |_, _, cx| cx.notify()).detach();
        let terminal_search = app.terminal_search_input.clone();
        cx.observe(&terminal_search, |this: &mut Self, _, cx| {
            this.refresh_terminal_search(true, cx);
        })
        .detach();
        // 设置页内修改任意 AI 表单项后立即校验并自动保存；同时让旧测试结果失效。
        for input in [
            app.ai_endpoint_input.clone(),
            app.ai_model_input.clone(),
            app.ai_key_input.clone(),
        ] {
            cx.observe(&input, |this: &mut Self, _, cx| {
                this.on_ai_settings_field_changed(cx);
            })
            .detach();
        }
        // 新建连接：主机地址框内容变化时尝试拆分粘贴的 user@host:port，并清理过期测试结果。
        let nc_addr = app.new_conn_addr.clone();
        cx.observe(&nc_addr, |this: &mut Self, _, cx| {
            this.on_new_conn_addr_changed(cx);
        })
        .detach();
        // 端口 / 账户 / 密码变化后使旧的测试连接结果立即失效。
        for input in [
            app.new_conn_port.clone(),
            app.new_conn_user.clone(),
            app.new_conn_pass.clone(),
        ] {
            cx.observe(&input, |this: &mut Self, _, cx| {
                if this.new_conn_open {
                    this.clear_new_conn_test_result(cx);
                }
            })
            .detach();
        }
        // 「启动时恢复上次会话」开启时，按上次保存的会话与主机重新建立终端连接。
        if app.settings.restore_sessions
            && let Some(workspace) = app.saved_workspace.clone()
        {
            app.restore_workspace(&workspace, cx);
        }
        app.probe_all_hosts(cx);
        app.start_background_loops(cx);
        // 配置读取/解析失败（含备份失败）时启动阶段不立即写回，避免覆盖用户原始配置；
        // 用户之后主动修改设置或主机时才会写入新配置。
        if !load_failed {
            app.persist();
        }
        if app.settings.auto_check_update && crate::update::is_configured() {
            app.check_update(false, cx);
        }
        app
    }

    pub(crate) fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 当前会话布局快照（仅会话名 / 主机 id / 活动项，不保存终端输出）。
    pub(crate) fn workspace_snapshot(&self) -> SavedWorkspace {
        let sessions = self
            .sessions
            .iter()
            .map(|s| SavedSession {
                name: s.name.clone(),
                host_ids: s.terminals.iter().map(|t| t.host_id).collect(),
                active_terminal: s
                    .active_terminal
                    .and_then(|cid| s.terminals.iter().position(|t| t.id == cid)),
            })
            .collect();
        let active_session = self
            .sessions
            .iter()
            .position(|s| s.id == self.active_session)
            .unwrap_or(0);
        SavedWorkspace {
            sessions,
            active_session,
        }
    }

    /// 按保存的会话布局恢复会话页签和终端连接（重新建立 SSH 连接）。
    pub(crate) fn restore_workspace(&mut self, workspace: &SavedWorkspace, cx: &mut Context<Self>) {
        let mut restored_ids: Vec<u64> = Vec::new();
        for saved in &workspace.sessions {
            let sid = self.alloc_id();
            let name = if saved.name.trim().is_empty() {
                self.next_new_session_name()
            } else {
                saved.name.clone()
            };
            self.sessions.push(Session::new(sid, name));
            self.active_session = sid;
            for (idx, hid) in saved.host_ids.iter().enumerate() {
                let Some(host) = self.host(*hid).cloned() else {
                    continue;
                };
                let conn = self.build_terminal(&host);
                let cid = conn.id;
                if let Some(s) = self.sessions.iter_mut().find(|s| s.id == sid) {
                    s.terminals.push(conn);
                    if saved.active_terminal == Some(idx) {
                        s.active_terminal = Some(cid);
                    }
                }
                self.start_shell(cid, &host);
            }
            if let Some(s) = self.sessions.iter_mut().find(|s| s.id == sid)
                && s.active_terminal.is_none()
            {
                s.active_terminal = s.terminals.first().map(|t| t.id);
            }
            restored_ids.push(sid);
        }
        if restored_ids.is_empty() {
            self.active_session = 0;
            self.ensure_active_tab_visible(cx);
            return;
        }
        self.active_session = restored_ids
            .get(workspace.active_session)
            .copied()
            .unwrap_or(restored_ids[0]);
        self.status = format!("已恢复上次的 {} 个会话", restored_ids.len());
        self.terminal_scroll.scroll_to_bottom();
        self.ensure_active_tab_visible(cx);
        cx.notify();
    }

    /// 记录窗口状态：最大化时只更新 maximized 标记，保留上一次正常状态的位置与逻辑尺寸。
    pub fn capture_window_state(&mut self, window: &Window) {
        let maximized = window.is_maximized();
        self.window_state.maximized = maximized;
        if maximized {
            return;
        }
        let bounds = window.bounds();
        let x = f32::from(bounds.origin.x);
        let y = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        if x.is_finite()
            && y.is_finite()
            && w.is_finite()
            && h.is_finite()
            && w >= 320.
            && h >= 240.
        {
            self.window_state.x = Some(x);
            self.window_state.y = Some(y);
            self.window_state.width = Some(w);
            self.window_state.height = Some(h);
        }
    }

    /// 关闭前保存窗口 bounds / 最大化状态并强制刷新写盘（不等防抖窗口）。
    pub fn capture_and_persist_window(&mut self, window: &Window) {
        self.capture_window_state(window);
        self.persist();
        self.flush_persist_sync();
    }

    pub(crate) fn persist_snapshot(&self) -> PersistSnapshot {
        PersistSnapshot {
            groups: self.groups.clone(),
            ai: self.ai.clone(),
            settings: self.settings.clone(),
            workspace: self.saved_workspace.clone(),
            window: self.window_state.clone(),
        }
    }

    /// 标记配置为脏并重置 500ms 防抖截止时间；真正的写盘由后台节拍统一触发。
    pub(crate) fn persist(&mut self) {
        if self.settings.restore_sessions {
            self.saved_workspace = Some(self.workspace_snapshot());
        }
        self.persist_dirty = true;
        self.persist_due = Some(Instant::now() + PERSIST_DEBOUNCE);
    }

    /// 防抖到期后把快照交给后台配置线程写盘，不阻塞界面线程。
    pub(crate) fn flush_persist_async(&mut self) {
        if !self.persist_dirty {
            return;
        }
        self.persist_dirty = false;
        self.persist_due = None;
        let snapshot = self.persist_snapshot();
        if self
            .persist_tx
            .send(PersistJob::Save(snapshot.clone()))
            .is_err()
        {
            // 写盘线程异常退出时退回直接保存，避免配置丢失。
            let _ = snapshot.save();
        }
    }

    /// 窗口关闭时强制刷新：等待后台线程把最新快照写完；失败时同步兜底。
    pub(crate) fn flush_persist_sync(&mut self) {
        self.persist_dirty = false;
        self.persist_due = None;
        let snapshot = self.persist_snapshot();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        let sent = self
            .persist_tx
            .send(PersistJob::Flush(snapshot.clone(), ack_tx))
            .is_ok();
        if !sent || ack_rx.recv_timeout(Duration::from_secs(5)).is_err() {
            let _ = snapshot.save();
        }
        let _ = self.drain_persist_outcomes();
    }

    pub(crate) fn drain_persist_outcomes(&mut self) -> bool {
        let mut changed = false;
        while let Ok(outcome) = self.persist_result_rx.try_recv() {
            match outcome {
                Ok(warnings) if !warnings.is_empty() => {
                    self.status = warnings.join("；");
                    changed = true;
                }
                Ok(_) => {}
                Err(err) => {
                    self.status = format!("保存配置失败：{err}");
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn tick_persist(&mut self) {
        let due = self
            .persist_due
            .map(|deadline| Instant::now() >= deadline)
            .unwrap_or(false);
        if self.persist_dirty && due {
            self.flush_persist_async();
        }
        self.drain_persist_outcomes();
    }

    /// 会话布局变化后写盘（仅在开启「启动时恢复上次会话」时保存）。
    pub(crate) fn persist_workspace(&mut self) {
        if self.settings.restore_sessions {
            self.persist();
        }
    }

    /// 设置弹窗修改任意设置项的统一入口：收敛参数 → 立即生效 → 写盘 → 重绘。
    pub fn change_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let prev = self.settings.clone();
        f(&mut self.settings);
        self.settings = self.settings.clone().sanitized();
        if prev == self.settings {
            return;
        }
        self.on_settings_changed(&prev, cx);
        self.persist();
        cx.notify();
    }

    pub(crate) fn on_settings_changed(&mut self, prev: &Settings, cx: &mut Context<Self>) {
        theme::apply_settings(&self.settings);
        ssh::set_connect_timeout(self.settings.ssh_timeout_secs);
        ssh::set_command_timeout(self.settings.command_timeout_secs);
        self.audit.set_limit(self.settings.audit_limit);
        self.audit.set_time_format(self.settings.date_time_format);
        if prev.monitor_interval_secs != self.settings.monitor_interval_secs {
            // 调短刷新间隔后尽快触发一次新的采集。
            self.last_monitor_tick = Instant::now()
                .checked_sub(Duration::from_secs(self.settings.monitor_interval_secs))
                .unwrap_or_else(Instant::now);
        }
        if self.settings.theme_mode == ThemeMode::FollowSystem
            && prev.theme_mode != ThemeMode::FollowSystem
        {
            self.last_theme_check = Instant::now()
                .checked_sub(Duration::from_secs(3))
                .unwrap_or_else(Instant::now);
        }
        if self.settings.restore_sessions && !prev.restore_sessions {
            self.saved_workspace = Some(self.workspace_snapshot());
        }
        if self.settings.auto_check_update
            && !prev.auto_check_update
            && crate::update::is_configured()
        {
            self.check_update(false, cx);
        }
    }

    /// 主窗口关闭请求：存在活动终端且开启「关闭活动终端前确认」时拦截关闭并弹出确认框。
    /// 返回 true 表示允许关闭窗口。
    pub fn check_close_request(&mut self, cx: &mut Context<Self>) -> bool {
        if self.allow_close || !self.settings.confirm_close_active {
            return true;
        }
        let running: usize = self.sessions.iter().map(active_terminal_count).sum();
        if running == 0 {
            return true;
        }
        if self.confirm.is_none() {
            self.confirm = Some(ConfirmState {
                title: "关闭 Stars TermAI".to_string(),
                message: format!(
                    "当前仍有 {running} 个活动终端连接，关闭窗口会断开全部连接。确定退出吗？"
                ),
                confirm_label: "退出",
                action: ConfirmAction::CloseWindow,
            });
            cx.notify();
        }
        false
    }

    /// 打开日志目录（用于排查问题）。
    pub fn open_log_dir(&mut self, cx: &mut Context<Self>) {
        let dir = crate::log::log_dir();
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(windows)]
        let result = std::process::Command::new("explorer.exe").arg(&dir).spawn();
        #[cfg(not(windows))]
        let result = std::process::Command::new("xdg-open").arg(&dir).spawn();
        match result {
            Ok(_) => self.status = format!("已打开日志目录：{}", dir.display()),
            Err(err) => self.status = format!("打开日志目录失败：{err}"),
        }
        cx.notify();
    }

    /// 在资源管理器中打开配置文件所在目录（并选中 config.json）。
    pub fn open_config_dir(&mut self, cx: &mut Context<Self>) {
        let path = config::config_path();
        let Some(parent) = path.parent() else {
            return;
        };
        let _ = std::fs::create_dir_all(parent);
        #[cfg(windows)]
        let result = if path.exists() {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn()
        } else {
            std::process::Command::new("explorer.exe")
                .arg(parent)
                .spawn()
        };
        #[cfg(not(windows))]
        let result = std::process::Command::new("xdg-open").arg(parent).spawn();
        match result {
            Ok(_) => self.status = format!("已打开配置目录：{}", parent.display()),
            Err(err) => self.status = format!("打开配置目录失败：{err}"),
        }
        cx.notify();
    }

    /// 检查最新版本（Gitee 最新 Release）。`manual = true` 时无论结果如何都写入状态栏。
    pub fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.checking_update {
            return;
        }
        if !crate::update::is_configured() {
            // 未配置更新源：自动检查静默跳过，手动检查才给出明确提示。
            if manual {
                let msg = crate::update::release_api_url()
                    .err()
                    .unwrap_or_else(|| "尚未配置更新源".to_string());
                self.update_status = Some(msg.clone());
                self.status = format!("检查更新失败：{msg}");
                cx.notify();
            }
            return;
        }
        self.checking_update = true;
        if manual {
            self.update_status = Some("正在检查更新…".to_string());
            self.status = "正在检查更新…".to_string();
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let result = match crate::blocking::run(crate::update::check_latest).await {
                Ok(result) => result,
                Err(err) => Err(err),
            };
            this.update(cx, |app, cx| {
                app.checking_update = false;
                let current = env!("CARGO_PKG_VERSION");
                let msg = match result {
                    Ok(Some(info)) => {
                        let msg = format!("发现新版本 v{}（当前 v{current}）", info.version);
                        app.available_update = Some(info.clone());
                        app.update_dialog = Some(info);
                        msg
                    }
                    Ok(None) => {
                        app.available_update = None;
                        app.update_dialog = None;
                        format!("已是最新版本（v{current}）")
                    }
                    Err(err) => {
                        app.available_update = None;
                        app.update_dialog = None;
                        format!("检查更新失败：{err}")
                    }
                };
                app.update_status = Some(msg.clone());
                if manual || msg.starts_with("发现新版本") {
                    app.status = msg;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 关闭更新弹窗（底部状态栏仍保留「发现新版本」下载提示）。
    pub fn close_update_dialog(&mut self, cx: &mut Context<Self>) {
        if self.update_dialog.take().is_some() {
            cx.notify();
        }
    }

    /// 更新弹窗点击「立即更新」：关闭弹窗并开始下载安装。
    pub fn confirm_update_dialog(&mut self, cx: &mut Context<Self>) {
        self.update_dialog = None;
        self.start_update_download(cx);
        cx.notify();
    }

    /// 点击底部「发现新版本」提示：重新打开发版更新弹窗（不直接下载）。
    pub fn open_update_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(info) = self.available_update.clone() {
            self.update_dialog = Some(info);
            cx.notify();
        }
    }

    /// 点击底部更新提示：后台下载安装包（校验 SHA256）后显示安装进度并自动完成安装，重启到新版本。
    pub fn start_update_download(&mut self, cx: &mut Context<Self>) {
        if self.downloading_update {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };
        self.downloading_update = true;
        let msg = format!("正在下载更新 v{}…", info.version);
        self.update_status = Some(msg.clone());
        self.status = msg;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let version = info.version.clone();
            let result =
                crate::blocking::run(move || crate::update::download_installer(&info)).await;
            let result = match result {
                Ok(inner) => inner,
                Err(err) => Err(err),
            };
            this.update(cx, |app, cx| {
                app.downloading_update = false;
                match result {
                    Ok(path) => {
                        app.update_status = Some(format!("更新 v{version} 下载完成，正在安装…"));
                        app.status = format!("更新 v{version} 下载完成，正在安装并重启…");
                        app.persist();
                        app.flush_persist_sync();
                        match crate::update::launch_installer(&path) {
                            Ok(()) => {
                                app.allow_close = true;
                                cx.quit();
                            }
                            Err(err) => {
                                app.update_status = Some(err.clone());
                                app.status = err;
                                cx.notify();
                            }
                        }
                    }
                    Err(err) => {
                        app.update_status = Some(err.clone());
                        app.status = format!("更新失败：{err}");
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ 查询

    pub fn host(&self, host_id: u64) -> Option<&Host> {
        self.groups
            .iter()
            .flat_map(|g| g.hosts.iter())
            .find(|h| h.id == host_id)
    }

    pub fn host_mut(&mut self, host_id: u64) -> Option<&mut Host> {
        self.groups
            .iter_mut()
            .flat_map(|g| g.hosts.iter_mut())
            .find(|h| h.id == host_id)
    }

    pub(crate) fn find_conn(&self, conn_id: u64) -> Option<&TerminalConn> {
        self.sessions
            .iter()
            .flat_map(|s| s.terminals.iter())
            .find(|t| t.id == conn_id)
    }

    pub(crate) fn find_conn_mut(&mut self, conn_id: u64) -> Option<&mut TerminalConn> {
        self.sessions
            .iter_mut()
            .flat_map(|s| s.terminals.iter_mut())
            .find(|t| t.id == conn_id)
    }

    /// 当前活动会话（没有会话时返回 None）。
    pub fn session(&self) -> Option<&Session> {
        self.sessions
            .iter()
            .find(|s| s.id == self.active_session)
            .or_else(|| self.sessions.first())
    }

    pub fn session_mut(&mut self) -> Option<&mut Session> {
        let id = self.active_session;
        if self.sessions.iter().any(|s| s.id == id) {
            self.sessions.iter_mut().find(|s| s.id == id)
        } else {
            self.sessions.first_mut()
        }
    }

    pub fn active_conn(&self) -> Option<&TerminalConn> {
        self.session()?.active_conn()
    }

    pub(crate) fn active_conn_mut(&mut self) -> Option<&mut TerminalConn> {
        self.session_mut()?.active_conn_mut()
    }

    pub fn active_host_id(&self) -> Option<u64> {
        self.active_conn().map(|t| t.host_id)
    }

    // ------------------------------------------------------------ 会话级 AI 对话状态

    /// 当前会话的 AI 对话记录（切换会话时自动切换）。
    pub fn active_ai_messages(&self) -> &[ChatMessage] {
        self.session()
            .map(|s| s.ai_messages.as_slice())
            .unwrap_or(&[])
    }

    /// 当前会话已添加、尚未发送的终端上下文附件。
    pub fn active_ai_attachments(&self) -> &[AiAttachment] {
        self.session()
            .map(|s| s.ai_attachments.as_slice())
            .unwrap_or(&[])
    }

    /// 当前会话是否正在等待 AI 回复。
    pub fn active_ai_busy(&self) -> bool {
        self.session().map(|s| s.ai_busy).unwrap_or(false)
    }

    /// 移除当前会话 AI 输入区里的某个上下文附件。
    pub fn remove_ai_attachment(&mut self, attachment_id: u64, cx: &mut Context<Self>) {
        if let Some(s) = self.session_mut() {
            let before = s.ai_attachments.len();
            s.ai_attachments.retain(|a| a.id != attachment_id);
            if s.ai_attachments.len() != before {
                self.status = "已移除 AI 对话上下文附件".to_string();
                cx.notify();
            }
        }
    }

    /// 切换活动会话时同步 AI 输入框：先保存旧会话草稿，再回填新会话草稿。
    /// 在每帧渲染开头调用，保证所有切换会话的入口（页签、关闭、删除主机等）都不会串草稿。
    pub(crate) fn sync_ai_input_session(&mut self, cx: &mut Context<Self>) {
        let active = self.session().map(|s| s.id).unwrap_or(0);
        if self.ai_input_session == active {
            return;
        }
        self.ai_approval_menu_open = false;
        let current_text = self.ai_input.read(cx).text();
        let prev_id = self.ai_input_session;
        let prev_exists = if let Some(prev) = self.sessions.iter_mut().find(|s| s.id == prev_id) {
            prev.ai_draft = current_text.clone();
            true
        } else {
            false
        };
        self.ai_input_session = active;
        let draft = if !prev_exists && prev_id == 0 {
            // 从「尚无会话」进入首个会话：保留用户此前输入的草稿
            if let Some(s) = self.sessions.iter_mut().find(|s| s.id == active) {
                s.ai_draft = current_text.clone();
            }
            current_text
        } else {
            self.sessions
                .iter()
                .find(|s| s.id == active)
                .map(|s| s.ai_draft.clone())
                .unwrap_or_default()
        };
        self.ai_input
            .update(cx, |input, cx| input.set_text_silent(&draft, cx));
        self.chat_scroll.scroll_to_bottom();
    }

    // ------------------------------------------------------------ 后台任务

    /// 启动常驻后台轮询：shell 输出/状态变化时通过 [`Notify`] 立即唤醒，
    /// 有活动 shell 时仅做 150ms 兜底轮询；无 shell 或窗口最小化时降低到 1 秒一次，
    /// 不再以 60ms 持续空转。
    pub(crate) fn start_background_loops(&mut self, cx: &mut Context<Self>) {
        let wake = self.shell_wake.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let busy = this
                    .update(cx, |app, _| app.window_active && !app.shells.is_empty())
                    .unwrap_or(false);
                let delay = if busy { 150 } else { 1000 };
                let notified = wake.notified();
                let timer = cx.background_executor().timer(Duration::from_millis(delay));
                futures::pin_mut!(notified, timer);
                futures::future::select(notified, timer).await;
                let updated = this.update(cx, |app, cx| {
                    app.pump_shells(cx);
                    app.tick_background(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 后台节拍：按设置的刷新间隔触发状态监控刷新（仅 Monitor 面板展开时）、
    /// 时钟秒级刷新、系统主题跟随、每 60 秒重探离线主机与光标闪烁。
    pub(crate) fn tick_background(&mut self, cx: &mut Context<Self>) {
        // 防抖写盘与结果回收不依赖窗口激活状态，失焦/最小化期间也要落盘最新设置。
        let before = self.status.clone();
        self.tick_persist();
        if self.status != before {
            cx.notify();
        }
        // 窗口最小化/失焦：暂停光标闪烁、时钟重绘与监控刷新，减少后台与渲染开销。
        if !self.window_active {
            return;
        }
        // 传输任务进度由后台线程写入原子量，这里同步到界面并触发重绘。
        if self.transfers.sync_progress() {
            self.status = self.transfers.summary();
            cx.notify();
        }
        let now = Instant::now();
        let interval = Duration::from_secs(self.settings.monitor_interval_secs.clamp(1, 300));
        if now.duration_since(self.last_monitor_tick) >= interval {
            self.last_monitor_tick = now;
            if self.right_panel == Some(RightPanel::Monitor) {
                self.refresh_monitors(cx);
            }
        }
        let sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if sec != self.last_clock_sec {
            self.last_clock_sec = sec;
            cx.notify();
        }
        // 终端光标闪烁：窗口可见且存在已连接终端时每 530ms 翻转显隐。
        if now.duration_since(self.last_cursor_blink_tick) >= Duration::from_millis(530) {
            self.last_cursor_blink_tick = now;
            let connected = self
                .sessions
                .iter()
                .any(|s| s.terminals.iter().any(|t| t.state == ConnState::Connected));
            if connected {
                self.cursor_blink_on = !self.cursor_blink_on;
                cx.notify();
            } else {
                self.cursor_blink_on = true;
            }
        }
        let system_theme_changed = crate::win_frame::take_theme_change();
        if self.settings.theme_mode == ThemeMode::FollowSystem
            && (system_theme_changed
                || now.duration_since(self.last_theme_check) >= Duration::from_secs(2))
        {
            self.last_theme_check = now;
            if theme::system_prefers_dark() != theme::is_dark() {
                theme::apply_settings(&self.settings);
                cx.notify();
            }
        }
        // 运行期每 60 秒重探当前标记为离线的主机（并发执行，不阻塞界面）。
        if now.duration_since(self.last_probe_tick) >= Duration::from_secs(60) {
            self.last_probe_tick = now;
            let offline: Vec<Host> = self
                .groups
                .iter()
                .flat_map(|g| g.hosts.iter())
                .filter(|h| h.status == HostStatus::Offline)
                .cloned()
                .collect();
            if !offline.is_empty() {
                self.probe_hosts(offline, cx);
            }
        }
    }

    /// 启动时并发探测所有已保存主机的端口可达性（TCP 连接，2 秒超时）。
    pub(crate) fn probe_all_hosts(&mut self, cx: &mut Context<Self>) {
        let hosts: Vec<Host> = self
            .groups
            .iter()
            .flat_map(|g| g.hosts.iter().cloned())
            .collect();
        self.last_probe_tick = Instant::now();
        self.probe_hosts(hosts, cx);
    }

    /// 并发探测一批主机（每个探测在固定工作线程池执行，同一时刻最多 8 个并发）。
    pub(crate) fn probe_hosts(&mut self, hosts: Vec<Host>, cx: &mut Context<Self>) {
        if hosts.is_empty() {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let results: Vec<(u64, bool)> = futures::stream::iter(hosts.into_iter().map(|host| {
                let backend = backend.clone();
                async move {
                    let host_id = host.id;
                    let online = crate::blocking::run(move || backend.probe(&host))
                        .await
                        .unwrap_or(false);
                    (host_id, online)
                }
            }))
            .buffer_unordered(8)
            .collect()
            .await;
            let _ = this.update(cx, |app, cx| {
                let mut changed = false;
                for (host_id, online) in results {
                    let next = if online {
                        HostStatus::Online
                    } else {
                        HostStatus::Offline
                    };
                    if let Some(row) = app.host_mut(host_id)
                        && row.status != next
                    {
                        row.status = next;
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn set_host_online(&mut self, host_id: u64, online: bool, cx: &mut Context<Self>) {
        let Some(host) = self.host_mut(host_id) else {
            return;
        };
        let next = if online {
            HostStatus::Online
        } else {
            HostStatus::Offline
        };
        if host.status != next {
            host.status = next;
            cx.notify();
        }
    }

    /// 拉取各交互终端的 PTY 事件并更新界面状态。
    pub(crate) fn pump_shells(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.shell_events.keys().copied().collect();
        let mut any_output = false;
        let mut changed = false;
        let mut connected: Vec<(u64, u64)> = Vec::new();
        for id in ids {
            loop {
                let event = self.shell_events.get(&id).and_then(|rx| rx.try_recv().ok());
                let Some(event) = event else { break };
                match event {
                    ShellEvent::Connected => {
                        let host_id = self.find_conn(id).map(|c| (c.host_id, c.state));
                        if let Some((host_id, state)) = host_id
                            && state != ConnState::Connected
                        {
                            if let Some(h) = self.host(host_id) {
                                crate::log::info(
                                    "ssh",
                                    format!(
                                        "已连接 {}@{}:{}",
                                        if h.username.is_empty() {
                                            "root"
                                        } else {
                                            h.username.as_str()
                                        },
                                        h.addr,
                                        h.port
                                    ),
                                );
                            }
                            let host = self.host(host_id).cloned();
                            if let Some(conn) = self.find_conn_mut(id) {
                                conn.state = ConnState::Connected;
                                if let Some(host) = host.as_ref() {
                                    let user = if host.username.is_empty() {
                                        "root"
                                    } else {
                                        host.username.as_str()
                                    };
                                    conn.terminal.banner(format!(
                                        "已连接到 {user}@{}:{}",
                                        host.addr, host.port
                                    ));
                                }
                            }
                            connected.push((id, host_id));
                            changed = true;
                        }
                    }
                    ShellEvent::Data(bytes) => {
                        if let Some(conn) = self.find_conn_mut(id) {
                            conn.terminal.feed(&bytes);
                            any_output = true;
                            changed = true;
                        }
                    }
                    ShellEvent::Closed(reason) => {
                        crate::log::warn(
                            "ssh",
                            format!(
                                "连接已断开 conn={id} 原因={}",
                                reason.clone().unwrap_or_else(|| "远端关闭".to_string())
                            ),
                        );
                        let mut host_id = None;
                        let mut connecting_failed = false;
                        if let Some(conn) = self.find_conn_mut(id) {
                            host_id = Some(conn.host_id);
                            let was = conn.state;
                            conn.state = ConnState::Disconnected;
                            if was != ConnState::Disconnected {
                                let reason_text =
                                    reason.clone().unwrap_or_else(|| "连接已关闭".to_string());
                                if was == ConnState::Connecting {
                                    connecting_failed = true;
                                    conn.terminal.banner(format!(
                                        "连接失败：{reason_text}。主机配置已保存，请检查地址、端口、账号或密码后重试"
                                    ));
                                } else {
                                    let msg = match reason {
                                        Some(msg) => format!("连接已断开：{msg}"),
                                        None => "连接已关闭".to_string(),
                                    };
                                    conn.terminal.banner(msg);
                                }
                                changed = true;
                            }
                        }
                        if connecting_failed {
                            self.status = "主机已保存，但连接失败".to_string();
                            cx.notify();
                        }
                        self.shells.remove(&id);
                        self.shell_events.remove(&id);
                        self.shell_sizes_sent.remove(&id);
                        self.pending_resize.remove(&id);
                        if let Some(host_id) = host_id {
                            let still_online = self
                                .sessions
                                .iter()
                                .flat_map(|s| s.terminals.iter())
                                .any(|c| c.host_id == host_id && c.state == ConnState::Connected);
                            if !still_online {
                                self.set_host_online(host_id, false, cx);
                            }
                        }
                    }
                }
            }
        }
        if any_output {
            self.terminal_scroll.scroll_to_bottom();
        }
        if changed {
            cx.notify();
        }
        for (conn_id, host_id) in connected {
            self.set_host_online(host_id, true, cx);
            if self.right_panel == Some(RightPanel::Monitor) {
                self.load_monitor(conn_id, cx);
            }
            self.load_remote_home(conn_id, cx);
        }
        // 有新 shell 事件或终端输出时立即唤醒界面刷新（泵本身也可能被输出唤醒）。
        if any_output || changed {
            self.shell_wake.notify_one();
        }
    }

    /// 监控面板展开时，定时刷新当前会话内已连接终端的快照。
    pub(crate) fn refresh_monitors(&mut self, cx: &mut Context<Self>) {
        if self.right_panel != Some(RightPanel::Monitor) {
            return;
        }
        let Some(session) = self.session() else {
            return;
        };
        let ids: Vec<u64> = session
            .terminals
            .iter()
            .filter(|t| t.state == ConnState::Connected)
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.load_monitor(id, cx);
        }
    }

    /// 后台采集指定连接的主机状态快照。
    pub(crate) fn load_monitor(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        if self.monitor_loading.contains(&conn_id) {
            return;
        }
        let Some(host_id) = self.find_conn(conn_id).map(|c| c.host_id) else {
            return;
        };
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        self.monitor_loading.insert(conn_id);
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let b = backend.clone();
            let h = host.clone();
            let result = run_blocking_protocol(move || b.snapshot(&h)).await;
            this.update(cx, |app, cx| {
                app.monitor_loading.remove(&conn_id);
                if let Some(conn) = app.find_conn_mut(conn_id) {
                    match result {
                        Ok(snapshot) => {
                            conn.monitor = Some(snapshot);
                            conn.monitor_error = None;
                        }
                        Err(err) => {
                            conn.monitor_error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 连接建立后加载远端主目录列表。
    pub(crate) fn load_remote_home(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        let Some(host_id) = self.find_conn(conn_id).map(|c| c.host_id) else {
            return;
        };
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let b = backend.clone();
            let h = host.clone();
            let result = run_blocking_protocol(move || {
                let home = b.home_dir(&h)?;
                let entries = b.list_dir(&h, &home)?;
                Ok::<_, ProtocolError>((home, entries))
            })
            .await;
            this.update(cx, |app, cx| {
                if let Some(conn) = app.find_conn_mut(conn_id) {
                    match result {
                        Ok((home, entries)) => {
                            conn.remote = FilePane::new(home, entries, &[]);
                            conn.remote_error = None;
                        }
                        Err(err) => {
                            conn.remote_error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

mod ai_flow;
pub(crate) mod backup;
mod files;
mod render;
mod session;
mod state;
mod ui_state;

use render::key_to_bytes;
pub(crate) use state::*;

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn wide_window_keeps_preferred_widths() {
        let (left, right) = resolve_panel_widths(1600., 360., 600., true);
        assert!((left - 360.).abs() < 0.01);
        assert!((right - 600.).abs() < 0.01);
    }

    #[test]
    fn narrow_window_compresses_right_then_left_to_protect_center() {
        let (left, right) = resolve_panel_widths(1180., 360., 600., true);
        // 窗口 <1300 时右侧面板最小宽度收窄到 260，中间终端区保底 560。
        assert!((right - 260.).abs() < 0.01, "right={right}");
        assert!(
            (LEFT_PANEL_MIN_W..=LEFT_PANEL_MAX_W).contains(&left),
            "left={left}"
        );
        assert!((1180. - LAYOUT_CHROME_W - left - right) >= 560. - 0.01);
        // 窗口重新拉大后恢复偏好宽度。
        let (left2, right2) = resolve_panel_widths(1600., 360., 600., true);
        assert!((left2 - 360.).abs() < 0.01);
        assert!((right2 - 600.).abs() < 0.01);
    }

    #[test]
    fn closed_right_panel_has_zero_width() {
        let (left, right) = resolve_panel_widths(1180., 360., 600., false);
        assert!((right - 0.).abs() < 0.01);
        assert!((left - 360.).abs() < 0.01);
    }

    #[test]
    fn extreme_narrow_window_keeps_both_minimums() {
        let (left, right) = resolve_panel_widths(1000., 360., 600., true);
        assert!((left - LEFT_PANEL_MIN_W).abs() < 0.01);
        assert!((right - 260.).abs() < 0.01, "right={right}");
        assert!(left >= 0. && right >= 0.);
    }
}

//! 由 `app.rs` 机械拆分的方法分组，方法签名与行为保持不变。
use super::state::*;
use super::*;

impl StarsTermAiApp {
    // ------------------------------------------------------------ 终端连接（会话内）

    /// 准备一条终端连接的初始状态（连接建立前显示「正在连接…」，不含任何演示数据）。
    pub(crate) fn build_terminal(&mut self, host: &Host) -> TerminalConn {
        let id = self.alloc_id();
        // 同一主机的第 N 条连接在标题上追加 #N，便于区分（仅统计当前会话内）。
        let existing = self
            .session()
            .map(|s| s.terminals.iter().filter(|t| t.host_id == host.id).count())
            .unwrap_or(0);
        let base_title = if host.port == 22 {
            host.addr.clone()
        } else {
            format!("{}:{}", host.addr, host.port)
        };
        let title = if existing == 0 {
            base_title
        } else {
            format!("{base_title} #{}", existing + 1)
        };
        let mut terminal = TerminalBuffer::new();
        let user = if host.username.is_empty() {
            "root"
        } else {
            host.username.as_str()
        };
        terminal.banner(format!("正在连接 {user}@{}:{} …", host.addr, host.port));
        let (local, local_error) = match local::list_dir(&self.local_home) {
            Ok(entries) => (FilePane::new(self.local_home.clone(), entries, &[]), None),
            Err(err) => (
                FilePane::new(self.local_home.clone(), vec![], &[]),
                Some(err),
            ),
        };
        TerminalConn {
            id,
            host_id: host.id,
            title,
            state: ConnState::Connecting,
            terminal,
            monitor: None,
            monitor_error: None,
            local,
            remote: FilePane::new("", vec![], &[]),
            local_error,
            remote_error: None,
        }
    }

    /// 为一条终端连接建立真实 SSH PTY shell（后台线程执行，事件由后台轮询取回）。
    pub(crate) fn start_shell(&mut self, conn_id: u64, host: &Host) {
        // 初始尺寸优先沿用最近一次已知 PTY 尺寸，否则按默认窗口估算 110×32。
        let (cols, rows) = self
            .shell_sizes_sent
            .values()
            .last()
            .copied()
            .unwrap_or((110, 32));
        crate::log::info(
            "ssh",
            format!(
                "开始连接 {}@{}:{}",
                if host.username.is_empty() {
                    "root"
                } else {
                    host.username.as_str()
                },
                host.addr,
                host.port
            ),
        );
        let (handle, rx) = ssh::open_shell(host, cols, rows, Some(self.shell_wake.clone()));
        self.shell_sizes_sent.insert(conn_id, (cols, rows));
        self.pending_resize.remove(&conn_id);
        self.shells.insert(conn_id, handle);
        self.shell_events.insert(conn_id, rx);
    }

    /// 终端视图测量到新尺寸后调用：200ms 防抖，同尺寸不重发。
    pub fn request_terminal_resize(
        &mut self,
        conn_id: u64,
        cols: u32,
        rows: u32,
        cx: &mut Context<Self>,
    ) {
        if !self.shells.contains_key(&conn_id) {
            return;
        }
        if self.shell_sizes_sent.get(&conn_id) == Some(&(cols, rows)) {
            return;
        }
        if let Some((pc, pr, _)) = self.pending_resize.get(&conn_id)
            && *pc == cols
            && *pr == rows
        {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(200);
        self.pending_resize.insert(conn_id, (cols, rows, deadline));
        let weak = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = weak.update(cx, |app, cx| {
                app.flush_terminal_resize(conn_id, cols, rows, cx);
            });
        })
        .detach();
    }

    pub(crate) fn flush_terminal_resize(
        &mut self,
        conn_id: u64,
        cols: u32,
        rows: u32,
        cx: &mut Context<Self>,
    ) {
        let Some((pc, pr, _)) = self.pending_resize.get(&conn_id).copied() else {
            return;
        };
        if (pc, pr) != (cols, rows) {
            // 已有更新的尺寸请求，由更新的定时任务处理。
            return;
        }
        if let Some((pc, pr, deadline)) = self.pending_resize.get(&conn_id).copied() {
            let now = Instant::now();
            if (pc, pr) == (cols, rows) && deadline > now {
                // 定时器提前触发：按剩余时间补排一次，避免漏发 PTY resize。
                let weak = cx.weak_entity();
                cx.spawn(async move |_this, cx| {
                    cx.background_executor().timer(deadline - now).await;
                    let _ = weak.update(cx, |app, cx| {
                        app.flush_terminal_resize(conn_id, cols, rows, cx);
                    });
                })
                .detach();
                return;
            }
            if (pc, pr) != (cols, rows) {
                return;
            }
        }
        self.pending_resize.remove(&conn_id);
        if !self.shells.contains_key(&conn_id)
            || self.shell_sizes_sent.get(&conn_id) == Some(&(cols, rows))
        {
            return;
        }
        if let Some(shell) = self.shells.get(&conn_id) {
            shell.resize(cols, rows);
            self.shell_sizes_sent.insert(conn_id, (cols, rows));
        }
    }

    /// 切断并丢弃指定连接的 shell 句柄。
    pub(crate) fn detach_shell(&mut self, conn_id: u64) {
        if let Some(handle) = self.shells.remove(&conn_id) {
            handle.close();
        }
        self.shell_events.remove(&conn_id);
        self.monitor_loading.remove(&conn_id);
        self.shell_sizes_sent.remove(&conn_id);
        self.pending_resize.remove(&conn_id);
        // 立即唤醒后台泵处理后续状态。
        self.shell_wake.notify_one();
    }

    /// 点击左侧主机：在当前会话内打开终端并聚焦（不新增会话，也不切换会话）。
    /// 当前会话已经打开过这台主机时，直接激活已有终端连接，避免重复点击不断新增页签/连接；
    /// 当前没有任何会话（关闭全部会话后）时自动新建一个会话再打开终端。
    pub fn open_host(&mut self, host_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        self.ensure_session();
        let Some(session) = self.session() else {
            return;
        };
        let existing = session
            .terminals
            .iter()
            .find(|t| t.host_id == host_id)
            .map(|t| (t.id, t.title.clone(), t.state));
        let total = session.terminals.len();
        if let Some((conn_id, title, state)) = existing {
            if let Some(session) = self.session_mut() {
                session.active_terminal = Some(conn_id);
            }
            if state == ConnState::Disconnected {
                // 已断开的终端：点击左侧主机直接重新连接，而不是停在已断开状态没反应。
                self.reconnect_terminal(conn_id, cx);
            } else {
                self.status = format!("已切换到终端：{title}（当前会话共 {total} 个终端）");
                self.terminal_scroll.scroll_to_bottom();
                cx.notify();
            }
            self.persist_workspace();
            window.focus(&self.terminal_focus, cx);
            return;
        }
        let conn = self.build_terminal(&host);
        let conn_id = conn.id;
        let title = conn.title.clone();
        let total;
        {
            let Some(session) = self.session_mut() else {
                return;
            };
            session.terminals.push(conn);
            session.active_terminal = Some(conn_id);
            total = session.terminals.len();
        }
        self.start_shell(conn_id, &host);
        self.status = format!("正在连接 {title}（当前会话共 {total} 个终端）");
        self.terminal_scroll.scroll_to_bottom();
        window.focus(&self.terminal_focus, cx);
        self.persist_workspace();
        cx.notify();
    }

    /// 左侧「新建连接」按钮：打开「新建连接」弹窗，由用户选择分组并填写主机地址。
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_connection(window, cx);
    }

    /// 页签栏「＋」：新建会话并切换到新会话。
    /// 当前会话有终端时，自动为新会话打开一条到同一服务器的独立连接（同一服务器可开多个会话）；
    /// 仅当当前会话没有任何终端时，才新建空会话。
    pub fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self
            .session()
            .and_then(|s| s.active_conn().or_else(|| s.terminals.last()))
            .and_then(|conn| self.host(conn.host_id).cloned());
        if let Some(host) = host {
            // 复用同一套「新建会话 + 打开指定主机终端」创建逻辑。
            let (name, title) = self.open_host_in_fresh_session(&host, cx);
            self.status = format!("已新建会话：{name}（已打开 {title} 终端）");
            self.terminal_scroll.scroll_to_bottom();
            window.focus(&self.terminal_focus, cx);
        } else {
            let id = self.alloc_id();
            let name = self.next_new_session_name();
            self.sessions.push(Session::new(id, name.clone()));
            self.active_session = id;
            self.status = format!("已新建会话：{name}（点击左侧主机在当前会话内打开终端）");
            self.ensure_active_tab_visible(cx);
        }
        self.persist_workspace();
        cx.notify();
    }

    /// 生成新建会话的名称：默认「新会话」；已被占用时取最小可用序号「新会话 2」「新会话 3」…
    /// 关闭会话后再新建会复用空出的序号，不会出现「会话 3」但当前只有 2 个会话的跳号/错位。
    pub(crate) fn next_new_session_name(&self) -> String {
        let base = "新会话";
        if !self.sessions.iter().any(|s| s.name == base) {
            return base.to_string();
        }
        let mut n = 2u64;
        loop {
            let name = format!("{base} {n}");
            if !self.sessions.iter().any(|s| s.name == name) {
                return name;
            }
            n += 1;
        }
    }

    /// 仅在没有会话时创建一个空会话（用于点击左侧主机 / 发送 AI 消息自动建会话）。
    pub(crate) fn ensure_session(&mut self) -> u64 {
        if self.sessions.is_empty() {
            let id = self.alloc_id();
            let name = self.next_new_session_name();
            self.sessions.push(Session::new(id, name));
            self.active_session = id;
        }
        self.active_session
    }

    /// 切换活动会话后自动把其页签滚动进可视区域；如果滚动偏移实际变化，则触发重绘。
    pub fn ensure_active_tab_visible(&mut self, cx: &mut Context<Self>) {
        if self.recompute_tab_scroll() {
            cx.notify();
        }
    }

    /// 重新计算页签横向滚动偏移：保证活动页签完整可见，并收敛到 [0, max_scroll]。
    /// 返回 scroll_x 是否发生变化。
    pub(crate) fn recompute_tab_scroll(&mut self) -> bool {
        if self.sessions.is_empty() {
            let changed = self.tab_scroll_x.abs() > 0.01;
            self.tab_scroll_x = 0.0;
            return changed;
        }
        let widths: Vec<f32> = self
            .sessions
            .iter()
            .map(|s| ui::tab_bar::tab_width(&s.name))
            .collect();
        let total_w: f32 = widths.iter().map(|w| w + ui::tab_bar::TAB_GAP).sum();
        let max_scroll = (total_w - self.tab_viewport_w.max(0.)).max(0.);
        let mut x = self.tab_scroll_x.clamp(0., max_scroll);
        if let Some(idx) = self
            .sessions
            .iter()
            .position(|s| s.id == self.active_session)
        {
            let left: f32 = widths
                .iter()
                .take(idx)
                .map(|w| w + ui::tab_bar::TAB_GAP)
                .sum();
            let right = left + widths.get(idx).copied().unwrap_or(0.);
            let viewport = self.tab_viewport_w;
            if viewport > 1. {
                if left < x {
                    x = left;
                } else if right > x + viewport {
                    x = right - viewport;
                }
            }
        }
        x = x.clamp(0., max_scroll);
        let changed = (x - self.tab_scroll_x).abs() > 0.01;
        self.tab_scroll_x = x;
        changed
    }

    /// 鼠标滚轮横向滚动页签（delta_x > 0 表示向右浏览后面的页签）。
    pub fn scroll_tabs_by(&mut self, delta_x: f32, cx: &mut Context<Self>) {
        if self.sessions.is_empty() {
            return;
        }
        let total_w: f32 = self
            .sessions
            .iter()
            .map(|s| ui::tab_bar::tab_width(&s.name) + ui::tab_bar::TAB_GAP)
            .sum();
        let max_scroll = (total_w - self.tab_viewport_w.max(0.)).max(0.);
        let next = (self.tab_scroll_x + delta_x).clamp(0., max_scroll);
        if (next - self.tab_scroll_x).abs() > 0.01 {
            self.tab_scroll_x = next;
            cx.notify();
        }
    }

    /// prepaint 记录页签视口实际宽度；宽度变化后重新 clamp 并确保当前页签可见。
    pub(crate) fn set_tab_viewport_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if width <= 0. || (self.tab_viewport_w - width).abs() < 0.5 {
            return;
        }
        self.tab_viewport_w = width;
        if self.recompute_tab_scroll() {
            cx.notify();
        }
    }

    /// 切换到指定会话（点击空会话页签时使用）。
    pub fn select_session(&mut self, session_id: u64, cx: &mut Context<Self>) {
        if self.sessions.iter().any(|s| s.id == session_id) {
            self.active_session = session_id;
            self.ai_text_selection = None;
            self.ai_selecting = false;
            self.terminal_hscroll_drag = None;
            self.terminal_scroll_follow = None;
            self.status = "就绪".to_string();
            self.terminal_scroll.scroll_to_bottom();
            self.ensure_active_tab_visible(cx);
            self.persist_workspace();
            cx.notify();
        }
    }

    /// 关闭会话入口（页签 × / 右键「关闭当前会话」）：仍有连接中的终端时先弹出二次确认。
    pub fn close_session(&mut self, session_id: u64, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter().find(|s| s.id == session_id) else {
            return;
        };
        let running = active_terminal_count(session);
        if running > 0 && self.settings.confirm_close_active {
            let name = session.name.clone();
            self.context_menu = None;
            self.confirm = Some(ConfirmState {
                title: "关闭会话".to_string(),
                message: format!(
                    "会话「{name}」还有 {running} 个终端正在连接或运行，关闭会话会断开连接，其中正在运行的进程可能被中断。确定关闭吗？"
                ),
                confirm_label: "确认关闭",
                action: ConfirmAction::CloseSession(session_id),
            });
            cx.notify();
            return;
        }
        self.close_session_now(session_id, cx);
    }

    /// 真正关闭会话（空会话或已确认关闭时调用）。
    pub(crate) fn close_session_now(&mut self, session_id: u64, cx: &mut Context<Self>) {
        let Some(si) = self.sessions.iter().position(|s| s.id == session_id) else {
            return;
        };
        let removed = self.sessions.remove(si);
        for conn in &removed.terminals {
            self.detach_shell(conn.id);
        }
        if self.active_session == session_id {
            if let Some(next) = self
                .sessions
                .get(si.min(self.sessions.len().saturating_sub(1)))
            {
                self.active_session = next.id;
            } else {
                self.active_session = 0;
            }
        }
        self.status = format!("已关闭会话：{}", removed.name);
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    // ------------------------------------------------------------ 页签右键菜单

    /// 页签右键：切到该会话（若点在终端页签上也切到该终端）并弹出页签菜单。
    pub fn open_tab_menu(
        &mut self,
        session_id: u64,
        conn_id: Option<u64>,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.sessions.iter_mut().find(|s| s.id == session_id) else {
            return;
        };
        self.active_session = session_id;
        if let Some(cid) = conn_id
            && s.terminals.iter().any(|t| t.id == cid)
        {
            s.active_terminal = Some(cid);
        }
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::Tab {
                session_id,
                conn_id,
            },
            x,
            y,
        });
        self.ensure_active_tab_visible(cx);
        cx.notify();
    }

    /// 页签右键「断开当前终端」：关闭该终端的 SSH 会话并保留终端输出。
    pub fn menu_disconnect_terminal(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.select_terminal(conn_id, cx);
        self.disconnect(cx);
    }

    /// 页签右键「重新连接」：对已断开的当前终端原地重建 SSH 会话。
    pub fn menu_reconnect_terminal(
        &mut self,
        conn_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.reconnect_terminal(conn_id, cx);
        window.focus(&self.terminal_focus, cx);
    }

    pub fn menu_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.new_session(window, cx);
    }

    pub fn menu_rename_session(
        &mut self,
        session_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let Some(initial) = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| TextInput::new(cx, "会话名称", &initial));
        let handle = input.read(cx).handle();
        self.rename_session = Some((session_id, input));
        self.rename_session_error = None;
        window.focus(&handle, cx);
        cx.notify();
    }

    pub fn close_rename_session(&mut self, cx: &mut Context<Self>) {
        if self.rename_session.take().is_some() {
            self.rename_session_error = None;
            cx.notify();
        }
    }

    pub fn submit_rename_session(&mut self, cx: &mut Context<Self>) {
        let Some((sid, input)) = self.rename_session.clone() else {
            return;
        };
        let name = input.read(cx).text().trim().to_string();
        if name.is_empty() {
            self.rename_session_error = Some("会话名不能为空".to_string());
            cx.notify();
            return;
        }
        if self.sessions.iter().any(|s| s.id != sid && s.name == name) {
            self.rename_session_error = Some(format!("已存在同名会话「{name}」"));
            cx.notify();
            return;
        }
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == sid) {
            s.name = name.clone();
        }
        self.rename_session = None;
        self.rename_session_error = None;
        self.status = format!("已重命名会话：{name}");
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    /// 复制当前会话：新开一个同名「副本」会话，并按原会话打开的终端重新建立连接。
    pub fn menu_duplicate_session(&mut self, session_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(src) = self.sessions.iter().find(|s| s.id == session_id) else {
            return;
        };
        let base = format!("{} 副本", src.name);
        let host_ids: Vec<u64> = src.terminals.iter().map(|t| t.host_id).collect();
        let mut name = base.clone();
        let mut n = 2u64;
        while self.sessions.iter().any(|s| s.name == name) {
            name = format!("{base} {n}");
            n += 1;
        }
        let id = self.alloc_id();
        self.sessions.push(Session::new(id, name.clone()));
        self.active_session = id;
        for hid in host_ids {
            if let Some(host) = self.host(hid).cloned() {
                let conn = self.build_terminal(&host);
                let cid = conn.id;
                {
                    if let Some(s) = self.session_mut() {
                        s.terminals.push(conn);
                        s.active_terminal = Some(cid);
                    }
                }
                self.start_shell(cid, &host);
            }
        }
        self.status = format!("已复制为新会话：{name}");
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    pub fn menu_close_session(&mut self, session_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.close_session(session_id, cx);
    }

    pub fn menu_close_other_sessions(&mut self, session_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        if !self.sessions.iter().any(|s| s.id == session_id) {
            return;
        }
        let running: usize = self
            .sessions
            .iter()
            .filter(|s| s.id != session_id)
            .map(active_terminal_count)
            .sum();
        if running > 0 && self.settings.confirm_close_active {
            self.confirm = Some(ConfirmState {
                title: "关闭其他会话".to_string(),
                message: format!(
                    "其他会话中还有 {running} 个终端正在连接或运行，关闭后连接会被断开，其中正在运行的进程可能被中断。确定关闭吗？"
                ),
                confirm_label: "确认关闭",
                action: ConfirmAction::CloseOtherSessions(session_id),
            });
            cx.notify();
            return;
        }
        self.close_other_sessions_now(session_id, cx);
    }

    pub(crate) fn close_other_sessions_now(&mut self, session_id: u64, cx: &mut Context<Self>) {
        if !self.sessions.iter().any(|s| s.id == session_id) {
            return;
        }
        let removed_conns: Vec<u64> = self
            .sessions
            .iter()
            .filter(|s| s.id != session_id)
            .flat_map(|s| s.terminals.iter().map(|t| t.id))
            .collect();
        self.sessions.retain(|s| s.id == session_id);
        for conn_id in removed_conns {
            self.detach_shell(conn_id);
        }
        self.active_session = session_id;
        self.status = "已关闭其他会话".to_string();
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    pub fn menu_close_all_sessions(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let running: usize = self.sessions.iter().map(active_terminal_count).sum();
        if running > 0 && self.settings.confirm_close_active {
            self.confirm = Some(ConfirmState {
                title: "关闭全部会话".to_string(),
                message: format!(
                    "当前还有 {running} 个终端正在连接或运行，关闭全部会话会断开所有连接，其中正在运行的进程可能被中断。确定关闭吗？"
                ),
                confirm_label: "确认关闭",
                action: ConfirmAction::CloseAllSessions,
            });
            cx.notify();
            return;
        }
        self.close_all_sessions_now(cx);
    }

    pub(crate) fn close_all_sessions_now(&mut self, cx: &mut Context<Self>) {
        let old = std::mem::take(&mut self.sessions);
        for session in old {
            for conn in session.terminals {
                self.detach_shell(conn.id);
            }
        }
        self.active_session = 0;
        self.status = "已关闭全部会话".to_string();
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    pub fn select_terminal(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        let Some((si, _pos)) = self.sessions.iter().enumerate().find_map(|(si, s)| {
            s.terminals
                .iter()
                .position(|t| t.id == conn_id)
                .map(|pos| (si, pos))
        }) else {
            return;
        };
        let session = &mut self.sessions[si];
        session.active_terminal = Some(conn_id);
        self.active_session = session.id;
        self.status = "就绪".to_string();
        self.terminal_scroll.scroll_to_bottom();
        self.ensure_active_tab_visible(cx);
        self.persist_workspace();
        cx.notify();
    }

    /// 移除一条终端连接（必要时关闭空会话并修正活动会话 / 活动终端），返回被关闭连接的标题。
    pub(crate) fn remove_terminal(&mut self, conn_id: u64) -> Option<String> {
        let si = self
            .sessions
            .iter()
            .position(|s| s.terminals.iter().any(|t| t.id == conn_id))?;
        let title;
        let emptied;
        {
            let s = &mut self.sessions[si];
            let pos = s.terminals.iter().position(|t| t.id == conn_id)?;
            title = s.terminals.remove(pos).title;
            if s.active_terminal == Some(conn_id) {
                s.active_terminal = s
                    .terminals
                    .get(pos.min(s.terminals.len().saturating_sub(1)))
                    .map(|t| t.id);
            }
            emptied = s.terminals.is_empty();
        }
        self.detach_shell(conn_id);
        if emptied {
            let was_active = self.active_session == self.sessions[si].id;
            self.sessions.remove(si);
            if was_active {
                if let Some(next) = self
                    .sessions
                    .get(si.min(self.sessions.len().saturating_sub(1)))
                {
                    self.active_session = next.id;
                } else {
                    self.active_session = 0;
                }
            }
        }
        self.persist_workspace();
        Some(title)
    }

    // ------------------------------------------------------------ 终端文本选择 / 复制

    /// 返回指定终端当前选区的归一化行范围（闭区间）。
    pub fn terminal_selection_range(&self, conn_id: u64) -> Option<(usize, usize)> {
        let sel = self.term_selection.as_ref()?;
        if sel.conn_id != conn_id {
            return None;
        }
        let total = self.find_conn(conn_id)?.terminal.display_line_count();
        let a = sel.anchor.min(total.saturating_sub(1));
        let b = sel.focus.min(total.saturating_sub(1));
        Some((a.min(b), a.max(b)))
    }

    /// 左键点在终端某一行：开始新的选区（锚点 = 焦点 = 该行）。
    /// 字符粒度开始选区；`col = None` 表示整行选择。
    pub fn start_terminal_selection_at(
        &mut self,
        conn_id: u64,
        line: usize,
        col: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.find_conn(conn_id).is_none() {
            return;
        }
        self.term_selection = Some(TerminalSelection {
            conn_id,
            anchor: line,
            focus: line,
            anchor_col: col,
            focus_col: col,
        });
        self.term_selecting = true;
        cx.notify();
    }

    /// 按住左键拖动经过另一行：扩展选区。
    pub fn extend_terminal_selection_at(
        &mut self,
        conn_id: u64,
        line: usize,
        col: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.term_selecting {
            return;
        }
        let Some(sel) = self.term_selection.as_mut() else {
            return;
        };
        if sel.conn_id == conn_id && (sel.focus != line || sel.focus_col != col) {
            sel.focus = line;
            sel.focus_col = col;
            cx.notify();
        }
    }

    pub fn finish_terminal_selection(&mut self, cx: &mut Context<Self>) {
        if self.term_selecting {
            self.term_selecting = false;
            cx.notify();
        }
    }

    pub fn clear_terminal_selection(&mut self, cx: &mut Context<Self>) {
        if self.term_selection.take().is_some() || self.term_selecting {
            self.term_selecting = false;
            cx.notify();
        }
    }

    /// 复制当前选中的终端行到剪贴板；「复制选中后清除选区」开启时复制后清除选区（后续 Ctrl+C 恢复中断命令）。
    pub fn copy_terminal_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self.term_selection.clone() else {
            self.status = "终端没有选中内容，请先拖选文本".to_string();
            cx.notify();
            return false;
        };
        let Some((lo, hi)) = self.terminal_selection_range(sel.conn_id) else {
            self.term_selection = None;
            self.term_selecting = false;
            cx.notify();
            return false;
        };
        let (start_pt, end_pt) = if sel.anchor_col.is_some() || sel.focus_col.is_some() {
            let a = (sel.anchor, sel.anchor_col);
            let b = (sel.focus, sel.focus_col);
            if (a.0, a.1.unwrap_or(usize::MAX)) <= (b.0, b.1.unwrap_or(usize::MAX)) {
                (a, b)
            } else {
                (b, a)
            }
        } else {
            ((lo, None), (hi, None))
        };
        let text = self
            .find_conn(sel.conn_id)
            .map(|c| c.terminal.text_in_selection(start_pt, end_pt))
            .unwrap_or_default();
        self.term_selecting = false;
        if self.settings.copy_clears_selection || text.is_empty() {
            self.term_selection = None;
        }
        if text.is_empty() {
            self.status = "选中内容为空".to_string();
        } else {
            crate::ui::text_input::set_clipboard(&text);
            self.status = if self.settings.copy_clears_selection {
                format!("已复制 {} 行终端内容", hi - lo + 1)
            } else {
                format!("已复制 {} 行终端内容（保留选区）", hi - lo + 1)
            };
        }
        cx.notify();
        !text.is_empty()
    }

    /// 复制指定终端的全部文本（含当前输入行）。
    pub(crate) fn copy_terminal_all_for(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        let text = self
            .find_conn(conn_id)
            .map(|c| c.terminal.full_text())
            .unwrap_or_default();
        let lines = self
            .find_conn(conn_id)
            .map(|c| c.terminal.display_line_count())
            .unwrap_or(0);
        self.term_selection = None;
        self.term_selecting = false;
        if text.is_empty() {
            self.status = "终端没有可复制的内容".to_string();
        } else {
            crate::ui::text_input::set_clipboard(&text);
            self.status = format!("已复制终端全部内容（{lines} 行）");
        }
        cx.notify();
    }

    /// 读取系统剪贴板文本：优先 GPUI 通道，失败时走 Win32 兜底（与输入框粘贴一致）。
    pub(crate) fn read_clipboard_text(cx: &Context<Self>) -> Option<String> {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .or_else(crate::ui::text_input::clipboard_text_fallback)
    }

    /// 把系统剪贴板文本粘贴到指定终端连接（默认把换行统一转成终端回车 `\r`）。
    pub(crate) fn paste_into_terminal(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(state) = self.find_conn(conn_id).map(|c| c.state) else {
            return;
        };
        if state != ConnState::Connected {
            self.status = "终端未连接，无法粘贴".to_string();
            cx.notify();
            return;
        }
        let Some(text) = Self::read_clipboard_text(cx) else {
            self.status = "剪贴板为空或无法读取".to_string();
            cx.notify();
            return;
        };
        if text.is_empty() {
            self.status = "剪贴板为空".to_string();
            cx.notify();
            return;
        }
        let normalized = if self.settings.paste_normalize_newlines {
            text.replace("\r\n", "\r").replace('\n', "\r")
        } else {
            text
        };
        // 多行粘贴确认：避免误把多行脚本直接送进远端 shell。
        let line_count = normalized.trim_end_matches('\r').matches('\r').count() + 1;
        if self.settings.paste_confirm_multiline && line_count > 1 {
            let chars = normalized.chars().count();
            self.paste_pending = Some((normalized, conn_id));
            self.status =
                format!("剪贴板包含多行内容（{line_count} 行，{chars} 个字符），请确认后再粘贴");
            cx.notify();
            return;
        }
        self.send_paste_text(conn_id, &normalized, cx);
    }

    pub(crate) fn send_paste_text(
        &mut self,
        conn_id: u64,
        normalized: &str,
        cx: &mut Context<Self>,
    ) {
        let chars = normalized.chars().count();
        if let Some(shell) = self.shells.get(&conn_id) {
            shell.send(normalized.as_bytes());
            self.status = format!("已粘贴 {chars} 个字符到终端");
        } else {
            self.status = "终端输入通道不可用，无法粘贴".to_string();
        }
        cx.notify();
    }

    /// 多行粘贴确认弹窗「确认粘贴」。
    pub fn confirm_paste_pending(&mut self, cx: &mut Context<Self>) {
        let Some((text, conn_id)) = self.paste_pending.take() else {
            return;
        };
        let Some(state) = self.find_conn(conn_id).map(|c| c.state) else {
            self.status = "目标终端已关闭，已取消粘贴".to_string();
            cx.notify();
            return;
        };
        if state != ConnState::Connected {
            self.status = "终端未连接，已取消粘贴".to_string();
            cx.notify();
            return;
        }
        self.send_paste_text(conn_id, &text, cx);
    }

    /// 多行粘贴确认弹窗「取消」。
    pub fn cancel_paste_pending(&mut self, cx: &mut Context<Self>) {
        if self.paste_pending.take().is_some() {
            self.status = "已取消粘贴".to_string();
            cx.notify();
        }
    }

    /// 打开终端搜索栏（Ctrl+Shift+F）。
    pub fn open_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_search_open = true;
        self.terminal_search_index = 0;
        self.terminal_search_matches.clear();
        let input = self.terminal_search_input.clone();
        input.update(cx, |input, cx| {
            input.set_text_silent("", cx);
            let handle = input.handle();
            window.focus(&handle, cx);
        });
        cx.notify();
    }

    pub fn close_terminal_search(&mut self, cx: &mut Context<Self>) {
        if self.terminal_search_open {
            self.terminal_search_open = false;
            self.terminal_search_matches.clear();
            self.terminal_search_index = 0;
            cx.notify();
        }
    }

    /// 根据搜索框内容重新计算匹配行；`reset_index = true` 时从第一处开始。
    pub(crate) fn refresh_terminal_search(&mut self, reset_index: bool, cx: &mut Context<Self>) {
        let query = self
            .terminal_search_input
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        self.terminal_search_matches.clear();
        if query.is_empty() {
            self.terminal_search_index = 0;
            if self.terminal_search_open {
                self.status = "输入关键字搜索终端内容".to_string();
                cx.notify();
            }
            return;
        }
        let lines: Vec<String> = match self.active_conn() {
            Some(conn) => conn
                .terminal
                .lines
                .iter()
                .map(|l| l.text.clone())
                .chain(std::iter::once(conn.terminal.current_text()))
                .collect(),
            None => Vec::new(),
        };
        for (idx, text) in lines.iter().enumerate() {
            if text.to_lowercase().contains(&query) {
                self.terminal_search_matches.push(idx);
            }
        }
        let total = self.terminal_search_matches.len();
        if total == 0 {
            self.terminal_search_index = 0;
            self.status = format!("未找到包含「{query}」的终端行");
        } else if reset_index {
            self.terminal_search_index = 0;
        } else {
            self.terminal_search_index %= total;
        }
        if total > 0 {
            self.select_terminal_search_match(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn select_terminal_search_match(&mut self, cx: &mut Context<Self>) {
        let total = self.terminal_search_matches.len();
        if total == 0 {
            return;
        }
        let idx = self.terminal_search_index % total;
        let line = self.terminal_search_matches[idx];
        if let Some(conn_id) = self.active_conn().map(|c| c.id) {
            self.term_selection = Some(TerminalSelection {
                conn_id,
                anchor: line,
                focus: line,
                anchor_col: None,
                focus_col: None,
            });
            self.term_selecting = false;
            self.terminal_scroll_to_line(line);
        }
        self.status = format!("匹配 {} / {}：第 {} 行", idx + 1, total, line + 1);
        cx.notify();
    }

    /// 按行号滚动虚拟化终端（预留上方两行上下文）。
    pub fn terminal_scroll_to_line(&self, line: usize) {
        let row_h = crate::ui::views::terminal::line_height(&self.settings);
        let target = (line as f32 * row_h - row_h * 2.0).max(0.0);
        self.terminal_scroll
            .set_offset(gpui::point(px(0.), px(-target)));
    }

    /// 搜索栏计数：(当前第几处（1 起）, 总匹配行数)。
    pub fn terminal_search_position(&self) -> (usize, usize) {
        let total = self.terminal_search_matches.len();
        if total == 0 {
            (0, 0)
        } else {
            (self.terminal_search_index % total + 1, total)
        }
    }

    /// 搜索栏「下一个 / 回车」：循环跳到下一处匹配。
    pub fn terminal_search_next(&mut self, cx: &mut Context<Self>) {
        let total = self.terminal_search_matches.len();
        if total == 0 {
            return;
        }
        self.terminal_search_index = (self.terminal_search_index + 1) % total;
        self.select_terminal_search_match(cx);
    }

    /// 搜索栏「上一个」：循环跳到上一处匹配。
    pub fn terminal_search_prev(&mut self, cx: &mut Context<Self>) {
        let total = self.terminal_search_matches.len();
        if total == 0 {
            return;
        }
        self.terminal_search_index = (self.terminal_search_index + total - 1) % total;
        self.select_terminal_search_match(cx);
    }

    /// 清空指定终端连接的回滚输出，保留当前提示符与输入行，保持 SSH 连接不变。
    pub(crate) fn clear_terminal_for(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(conn) = self.find_conn_mut(conn_id) else {
            return;
        };
        conn.terminal.clear_scrollback();
        self.term_selection = None;
        self.term_selecting = false;
        self.terminal_scroll.scroll_to_bottom();
        self.status = "已清空终端记录（保留当前提示符）".to_string();
        cx.notify();
    }

    /// 全选当前终端的所有行（Ctrl+Shift+A）。
    pub fn select_all_terminal(&mut self, cx: &mut Context<Self>) {
        let Some((conn_id, total)) = self
            .active_conn()
            .map(|c| (c.id, c.terminal.display_line_count()))
        else {
            return;
        };
        self.term_selection = Some(TerminalSelection {
            conn_id,
            anchor: 0,
            focus: total.saturating_sub(1),
            anchor_col: None,
            focus_col: None,
        });
        self.term_selecting = false;
        self.status = format!("已全选终端内容（{total} 行），按 Ctrl+C 或 Ctrl+Shift+C 复制");
        cx.notify();
    }

    // ------------------------------------------------------------ 终端键盘输入

    /// 终端画布的按键：把按键翻译成终端字节序列发送给远端 PTY。
    /// 有选区时 Ctrl+C（以及始终的 Ctrl+Shift+C）优先复制；Ctrl+Shift+A 全选。
    /// 英文/可打印按键兜底：正常由 Windows WM_CHAR 写入终端；若系统未投递 WM_CHAR，
    /// 30ms 后直接发送该按键文本，避免英文输入无响应（输入法组合到来时会取消兜底）。
    fn queue_pending_terminal_text(&mut self, conn_id: u64, text: String, cx: &mut Context<Self>) {
        let id = self.next_pending_key_id;
        self.next_pending_key_id = self.next_pending_key_id.wrapping_add(1).max(1);
        self.pending_terminal_keys
            .push(PendingTerminalKey { id, conn_id, text });
        let weak = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let _ = weak.update(cx, |this, cx| {
                let Some(pos) = this.pending_terminal_keys.iter().position(|p| p.id == id) else {
                    return;
                };
                let item = this.pending_terminal_keys.remove(pos);
                if this
                    .find_conn(item.conn_id)
                    .is_some_and(|c| c.state == ConnState::Connected)
                    && let Some(shell) = this.shells.get(&item.conn_id)
                {
                    shell.send(item.text.as_bytes());
                    this.cursor_blink_on = true;
                    this.last_cursor_blink_tick = Instant::now();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn on_terminal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 任意模态弹窗打开时，焦点可能仍停留在终端上：拦截全部按键，避免字母输入落到 SSH 会话。
        if self.settings_open
            || self.ai_settings_open
            || self.audit_dialog_open
            || self.new_conn_open
            || self.confirm.is_some()
            || self.folder_dialog.is_some()
            || self.rename_group.is_some()
            || self.rename_session.is_some()
            || self.paste_pending.is_some()
        {
            cx.stop_propagation();
            return;
        }
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let key = ks.key.to_lowercase();
        // Ctrl+Shift+F：打开/聚焦终端内容搜索栏；F3 / Shift+F3 跳转下一处 / 上一处。
        if ctrl && shift && key == "f" {
            self.open_terminal_search(window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "f3" && self.terminal_search_open {
            if shift {
                self.terminal_search_prev(cx);
            } else {
                self.terminal_search_next(cx);
            }
            cx.stop_propagation();
            return;
        }
        // Ctrl+= / Ctrl+- / Ctrl+0：即时调整终端字号（共用 config 字号上下限常量），Ctrl+0 恢复默认值。
        if ctrl && (key == "=" || key == "+" || key == "-" || key == "0") {
            let current = self.settings.terminal_font_size;
            let next = match key.as_str() {
                "-" => current.saturating_sub(1).max(config::TERMINAL_FONT_MIN),
                "0" => config::TERMINAL_FONT_DEFAULT,
                _ => (current + 1).min(config::TERMINAL_FONT_MAX),
            };
            if next != current {
                self.change_settings(cx, |s| s.terminal_font_size = next);
                self.status = format!("终端字号：{next} px");
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        // Ctrl+Tab / Ctrl+Shift+Tab：在会话页签之间循环切换；Ctrl+Shift+T：基于当前会话服务器新建会话。
        if ctrl && key == "tab" {
            let count = self.sessions.len();
            if count > 1
                && let Some(idx) = self
                    .sessions
                    .iter()
                    .position(|s| s.id == self.active_session)
            {
                let next = if shift {
                    (idx + count - 1) % count
                } else {
                    (idx + 1) % count
                };
                let id = self.sessions[next].id;
                self.select_session(id, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ctrl && shift && key == "t" {
            self.new_session(window, cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+Shift+1/2/3：切换右侧 AI / 状态监控 / 文件管理面板（终端内避免与 shell 组合键冲突）。
        if ctrl && shift && matches!(key.as_str(), "1" | "2" | "3") {
            let panel = match key.as_str() {
                "1" => crate::model::RightPanel::Ai,
                "2" => crate::model::RightPanel::Monitor,
                _ => crate::model::RightPanel::Files,
            };
            self.toggle_right_panel(panel, cx);
            cx.stop_propagation();
            return;
        }
        let has_selection = self
            .active_conn()
            .map(|c| c.id)
            .and_then(|id| self.terminal_selection_range(id))
            .is_some();
        if ctrl && key == "c" && (shift || has_selection) {
            self.copy_terminal_selection(cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+V / Ctrl+Shift+V：从系统剪贴板粘贴到当前终端
        if ctrl && key == "v" {
            if let Some(conn_id) = self.active_conn().map(|c| c.id) {
                self.paste_into_terminal(conn_id, cx);
            } else {
                self.status = "当前没有活动终端，无法粘贴".to_string();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ctrl && shift && key == "a" {
            self.select_all_terminal(cx);
            cx.stop_propagation();
            return;
        }
        let Some(conn) = self.active_conn() else {
            return;
        };
        if conn.state != ConnState::Connected {
            return;
        }
        let conn_id = conn.id;
        // 输入法组合期间由 EntityInputHandler 接管文本，不把拼音字母直接发给远端。
        if self.terminal_composition.is_some() && !ctrl && !ks.modifiers.alt {
            cx.stop_propagation();
            return;
        }
        // 可打印字符统一走 EntityInputHandler（Windows WM_CHAR）：普通英文与输入法上屏不会重复发送，
        // 控制键 / 方向键 / 功能键仍在这里翻译成终端字节序列。
        if !ctrl && !ks.modifiers.alt && (key.len() == 1 || key == "space") && key != "escape" {
            let text = ks.key_char.clone().filter(|s| !s.is_empty()).or_else(|| {
                if key == "space" {
                    Some(" ".to_string())
                } else if key.chars().count() == 1 {
                    Some(key.clone())
                } else {
                    None
                }
            });
            if let Some(text) = text {
                self.queue_pending_terminal_text(conn_id, text, cx);
            }
            cx.stop_propagation();
            return;
        }
        let bytes = key_to_bytes(event);
        if bytes.is_empty() {
            return;
        }
        if let Some(shell) = self.shells.get(&conn_id) {
            shell.send(&bytes);
        }
        // 按键后立刻重新亮起光标并重置闪烁相位，输入时不会出现「看不见光标」。
        self.cursor_blink_on = true;
        self.last_cursor_blink_tick = Instant::now();
        cx.notify();
        cx.stop_propagation();
    }

    // ------------------------------------------------------------ 终端右键菜单

    /// 打开终端画布右键菜单（窗口坐标）。
    pub fn open_terminal_menu(&mut self, conn_id: u64, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.find_conn(conn_id).is_none() {
            return;
        }
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::Terminal { conn_id },
            x,
            y,
        });
        cx.notify();
    }

    pub fn menu_terminal_copy_selection(&mut self, _conn_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        // 右键菜单只属于当前活动终端，直接复制其选区，不重置滚动位置。
        self.copy_terminal_selection(cx);
    }

    pub fn menu_terminal_copy_all(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.copy_terminal_all_for(conn_id, cx);
    }

    /// 终端右键「粘贴」：把剪贴板内容发送到对应终端的远端 shell。
    pub fn menu_terminal_paste(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.paste_into_terminal(conn_id, cx);
    }

    /// 终端右键「清空终端」：清空本地终端输出记录，不改变远端连接与进程。
    pub fn menu_terminal_clear(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        self.clear_terminal_for(conn_id, cx);
    }

    /// 终端右键「添加到 AI 对话」：有选区时取选中行，无选区时取终端全部内容，
    /// 作为独立上下文附件挂到当前会话的 AI 输入区上方（不直接写入输入框）；
    /// 展开右侧 AI 助手并聚焦输入框，等待用户补充问题后随消息一起发送。
    pub fn menu_terminal_add_to_ai(
        &mut self,
        conn_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let selected = self.terminal_selection_range(conn_id);
        let (text, lines, from_selection) = if let Some((lo, hi)) = selected {
            let text = self
                .find_conn(conn_id)
                .map(|c| c.terminal.text_in_line_range(lo, hi))
                .unwrap_or_default();
            (text, hi - lo + 1, true)
        } else {
            let text = self
                .find_conn(conn_id)
                .map(|c| c.terminal.full_text())
                .unwrap_or_default();
            let lines = self
                .find_conn(conn_id)
                .map(|c| c.terminal.display_line_count())
                .unwrap_or(0);
            (text, lines, false)
        };
        if text.trim().is_empty() {
            self.status = if from_selection {
                "选中的终端内容为空，未添加到 AI 对话".to_string()
            } else {
                "终端没有可添加到 AI 对话的内容".to_string()
            };
            cx.notify();
            return;
        }
        let source = if from_selection {
            "终端选区"
        } else {
            "终端全部"
        };
        let attachment = AiAttachment {
            id: self.alloc_id(),
            source: source.to_string(),
            text,
            lines,
        };
        let Some(session) = self
            .sessions
            .iter_mut()
            .find(|s| s.terminals.iter().any(|t| t.id == conn_id))
        else {
            return;
        };
        session.ai_attachments.push(attachment);
        self.right_panel = Some(RightPanel::Ai);
        self.rail_tip = None;
        let handle = self.ai_input.read(cx).handle();
        window.focus(&handle, cx);
        self.status = if from_selection {
            format!("已将选中的 {lines} 行终端内容添加到 AI 对话上下文")
        } else {
            format!("已将终端 {lines} 行内容添加到 AI 对话上下文")
        };
        cx.notify();
    }
}

// ------------------------------------------------------------ 终端输入法（IME）
impl gpui::EntityInputHandler for StarsTermAiApp {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<String> {
        let text = self.terminal_composition.as_deref().unwrap_or("");
        let len = text.encode_utf16().count();
        let start = range_utf16.start.min(len);
        let end = range_utf16.end.min(len);
        actual_range.replace(start..end);
        let mut acc = String::new();
        let mut u16_i = 0usize;
        for ch in text.chars() {
            let w = ch.len_utf16();
            if u16_i >= start && u16_i + w <= end {
                acc.push(ch);
            }
            u16_i += w;
        }
        Some(acc)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(gpui::UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.terminal_composition
            .as_ref()
            .map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.terminal_composition = None;
        self.pending_terminal_keys.clear();
        window.notify_text_input_changed(&self.terminal_focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // 上屏：把整串文本一次性写入当前活动终端；组合期间不写入。
        self.terminal_composition = None;
        if !text.is_empty()
            && let Some(pos) = self
                .pending_terminal_keys
                .iter()
                .position(|p| p.text == text)
        {
            self.pending_terminal_keys.remove(pos);
        }
        if !text.is_empty()
            && let Some(conn) = self.active_conn()
            && conn.state == ConnState::Connected
            && let Some(shell) = self.shells.get(&conn.id)
        {
            shell.send(text.as_bytes());
            self.cursor_blink_on = true;
            self.last_cursor_blink_tick = Instant::now();
        }
        window.notify_text_input_changed(&self.terminal_focus);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.terminal_composition = if new_text.is_empty() {
            None
        } else {
            Some(new_text.to_string())
        };
        // 输入法开始组合后，可打印按键由输入法接管，取消 WM_CHAR 兜底。
        self.pending_terminal_keys.clear();
        window.notify_text_input_changed(&self.terminal_focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        element_bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let base = self.terminal_input_bounds.unwrap_or(element_bounds);
        Some(gpui::Bounds::new(
            base.origin,
            gpui::size(gpui::px(2.), base.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<usize> {
        None
    }
}

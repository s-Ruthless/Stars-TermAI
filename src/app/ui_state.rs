//! 由 `app.rs` 机械拆分的方法分组，方法签名与行为保持不变。
use super::state::*;
use super::*;

impl StarsTermAiApp {
    // ------------------------------------------------------------ 左侧分组折叠

    /// 展开 / 隐藏左侧某个主机分组。
    pub fn toggle_group(&mut self, name: String, cx: &mut Context<Self>) {
        if !self.collapsed_groups.remove(&name) {
            self.collapsed_groups.insert(name);
        }
        self.sync_collapsed_groups_setting();
        self.persist();
        cx.notify();
    }

    /// 把当前折叠分组集合同步进 Settings，保证重启后恢复折叠状态。
    pub(crate) fn sync_collapsed_groups_setting(&mut self) {
        let mut list: Vec<String> = self.collapsed_groups.iter().cloned().collect();
        list.sort();
        self.settings.collapsed_groups = list;
    }

    // ------------------------------------------------------------ 新建连接弹窗

    // 默认分组为空（不预选任何分组），不选则归入「未分组」。
    pub fn open_new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.conn_dialog_edit = None;
        self.fill_new_connection_form("", cx);
        let handle = self.new_conn_addr.read(cx).handle();
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 从某个分组标题旁的「＋」打开弹窗：分组预填为该分组。
    pub fn open_new_connection_in_group(
        &mut self,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.conn_dialog_edit = None;
        self.fill_new_connection_form(&group, cx);
        let handle = self.new_conn_addr.read(cx).handle();
        window.focus(&handle, cx);
        cx.notify();
    }

    pub(crate) fn fill_new_connection_form(&mut self, group: &str, cx: &mut Context<Self>) {
        self.new_conn_group_open = false;
        self.new_conn_group_new = false;
        // 只有左下角「新建连接」传空分组（不预选）；点击分组「＋」或编辑连接时按实际分组预填（含「未分组」）。
        self.new_conn_group_pick = if group.is_empty() {
            String::new()
        } else {
            group.to_string()
        };
        self.new_conn_group
            .update(cx, |input, cx| input.set_text_silent("", cx));
        self.new_conn_addr
            .update(cx, |input, cx| input.set_text_silent("", cx));
        // 端口留空时提交按默认 22 处理；新建时账户不预填，避免误用 root。
        self.new_conn_port
            .update(cx, |input, cx| input.set_text_silent("", cx));
        self.new_conn_user
            .update(cx, |input, cx| input.set_text_silent("", cx));
        self.new_conn_pass_visible = false;
        self.new_conn_pass.update(cx, |input, cx| {
            input.set_masked(true);
            input.set_text_silent("", cx);
        });
        self.new_conn_alias
            .update(cx, |input, cx| input.set_text_silent("", cx));
        self.new_conn_error = None;
        self.new_conn_testing = false;
        self.new_conn_test_result = None;
        self.new_conn_test_seq = self.new_conn_test_seq.wrapping_add(1);
        self.new_conn_open = true;
    }

    /// 修改连接表单后清除上一次测试连接结果，并让仍在途的测试请求失效。
    pub fn clear_new_conn_test_result(&mut self, cx: &mut Context<Self>) {
        if self.new_conn_testing || self.new_conn_test_result.is_some() {
            self.new_conn_testing = false;
            self.new_conn_test_result = None;
            self.new_conn_test_seq = self.new_conn_test_seq.wrapping_add(1);
            cx.notify();
        }
    }

    /// 主机地址输入变化：识别粘贴的 `user@host:port` 等形式并自动拆分回填；普通输入不受影响。
    pub(crate) fn on_new_conn_addr_changed(&mut self, cx: &mut Context<Self>) {
        if !self.new_conn_open {
            return;
        }
        let text = self.new_conn_addr.read(cx).text();
        if let Some((user, host, port)) = ui::new_conn_dialog::parse_ssh_target(&text) {
            if text.trim() != host {
                self.new_conn_addr
                    .update(cx, |input, cx| input.set_text_silent(&host, cx));
            }
            if let Some(user) = user {
                self.new_conn_user
                    .update(cx, |input, cx| input.set_text_silent(&user, cx));
            }
            if let Some(port) = port {
                self.new_conn_port
                    .update(cx, |input, cx| input.set_text_silent(&port.to_string(), cx));
            }
        }
        self.clear_new_conn_test_result(cx);
    }

    /// 弹窗内是否有输入框正处于中文输入法组合态（组合态回车不得提交）。
    pub fn new_conn_is_composing(&self, cx: &gpui::App) -> bool {
        let inputs = [
            &self.new_conn_group,
            &self.new_conn_addr,
            &self.new_conn_port,
            &self.new_conn_user,
            &self.new_conn_pass,
            &self.new_conn_alias,
        ];
        inputs.iter().any(|input| input.read(cx).is_composing())
    }

    pub(crate) fn focus_conn_error(
        &self,
        error: &ConnFormError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = match error {
            ConnFormError::Group(_) if self.new_conn_group_new => {
                self.new_conn_group.read(cx).handle()
            }
            ConnFormError::Addr(_) | ConnFormError::Group(_) => {
                self.new_conn_addr.read(cx).handle()
            }
            ConnFormError::Port(_) => self.new_conn_port.read(cx).handle(),
            ConnFormError::User(_) => self.new_conn_user.read(cx).handle(),
            ConnFormError::Pass(_) => self.new_conn_pass.read(cx).handle(),
        };
        window.focus(&handle, cx);
    }

    /// 校验连接字段（不保存）：地址格式 / 端口（空=22）/ 账户 / 新建时必填密码。
    pub(crate) fn read_conn_fields(
        &self,
        require_password: bool,
        cx: &gpui::App,
    ) -> Result<ConnFields, ConnFormError> {
        let addr = self.new_conn_addr.read(cx).text().trim().to_string();
        if let Err(msg) = ui::new_conn_dialog::validate_host_addr(&addr) {
            return Err(ConnFormError::Addr(msg));
        }
        let port_text = self.new_conn_port.read(cx).text().trim().to_string();
        let port: u16 = if port_text.is_empty() {
            22
        } else {
            match port_text.parse::<u16>() {
                Ok(port) if port >= 1 => port,
                _ => return Err(ConnFormError::Port("端口需为 1–65535 的数字".to_string())),
            }
        };
        let username = self.new_conn_user.read(cx).text().trim().to_string();
        if username.is_empty() {
            return Err(ConnFormError::User("请填写登录账户".to_string()));
        }
        let password = self.new_conn_pass.read(cx).text();
        if require_password && password.is_empty() {
            return Err(ConnFormError::Pass("请填写登录密码".to_string()));
        }
        let alias = self.new_conn_alias.read(cx).text().trim().to_string();
        Ok(ConnFields {
            addr,
            port,
            username,
            password,
            alias,
        })
    }

    pub(crate) fn fail_conn_form(
        &mut self,
        error: ConnFormError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_conn_error(&error, window, cx);
        self.new_conn_error = Some(error);
        cx.notify();
    }

    /// 用当前表单值测试 SSH 连接（不保存配置、不关闭弹窗、不新增主机）。
    pub fn test_new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_conn_testing {
            return;
        }
        let require_password = self.conn_dialog_edit.is_none();
        let fields = match self.read_conn_fields(require_password, cx) {
            Ok(fields) => fields,
            Err(error) => {
                self.fail_conn_form(error, window, cx);
                return;
            }
        };
        self.new_conn_error = None;
        self.new_conn_test_result = None;
        self.new_conn_testing = true;
        self.new_conn_test_seq = self.new_conn_test_seq.wrapping_add(1);
        let seq = self.new_conn_test_seq;
        let password_empty = fields.password.is_empty();
        let host = Host {
            id: self.conn_dialog_edit.unwrap_or(0),
            addr: fields.addr,
            alias: fields.alias,
            status: HostStatus::Offline,
            port: fields.port,
            username: fields.username,
            password: fields.password,
        };
        let backend = self.backend.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let b = backend.clone();
            let h = host.clone();
            let result = run_blocking_protocol(move || b.test_connection(&h)).await;
            this.update(cx, |app, cx| {
                if app.new_conn_test_seq != seq || !app.new_conn_open {
                    return;
                }
                app.new_conn_testing = false;
                match result {
                    Ok(msg) => {
                        let msg = if password_empty {
                            format!("{msg}（按空密码测试）")
                        } else {
                            msg
                        };
                        app.new_conn_test_result = Some((true, msg));
                        app.status = "连接测试成功".to_string();
                    }
                    Err(err) => {
                        let msg: String = format!("连接失败：{err}").chars().take(240).collect();
                        app.new_conn_test_result = Some((false, msg));
                        app.status = "连接测试失败".to_string();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 切换「新建连接 / 编辑连接」弹窗密码框的明文 / 密文显示（密码右侧小眼睛按钮）。
    pub fn toggle_new_conn_pass_visible(&mut self, cx: &mut Context<Self>) {
        self.new_conn_pass_visible = !self.new_conn_pass_visible;
        let masked = !self.new_conn_pass_visible;
        self.new_conn_pass.update(cx, |input, cx| {
            input.set_masked(masked);
            cx.notify();
        });
        cx.notify();
    }

    pub fn close_new_connection(&mut self, cx: &mut Context<Self>) {
        if self.new_conn_open {
            self.new_conn_open = false;
            self.new_conn_group_open = false;
            self.new_conn_group_new = false;
            self.new_conn_error = None;
            self.new_conn_testing = false;
            self.new_conn_test_result = None;
            self.new_conn_test_seq = self.new_conn_test_seq.wrapping_add(1);
            self.conn_dialog_edit = None;
            cx.notify();
        }
    }

    /// 展开 / 收起分组下拉。
    pub fn toggle_new_conn_group_dropdown(&mut self, cx: &mut Context<Self>) {
        self.new_conn_group_open = !self.new_conn_group_open;
        self.new_conn_error = None;
        cx.notify();
    }

    /// 点窗口其他区域时收起分组下拉（不关闭弹窗）。
    pub fn close_new_conn_group_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.new_conn_group_open {
            self.new_conn_group_open = false;
            cx.notify();
        }
    }

    /// 在下拉里点选一个已有分组：回填并收起下拉。
    pub fn pick_new_conn_group(&mut self, group: String, cx: &mut Context<Self>) {
        self.new_conn_group_pick = group;
        self.new_conn_group_new = false;
        self.new_conn_group_open = false;
        self.new_conn_error = None;
        cx.notify();
    }

    /// 下拉底部「新建分组…」：切到输入新分组名模式。
    pub fn start_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_conn_group_open = false;
        self.new_conn_group_new = true;
        self.new_conn_group
            .update(cx, |input, cx| input.set_text_silent("", cx));
        self.new_conn_error = None;
        let handle = self.new_conn_group.read(cx).handle();
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 从「输入新分组名」返回下拉选择（不预选，保持未选 = 未分组）。
    pub fn back_to_existing_groups(&mut self, cx: &mut Context<Self>) {
        self.new_conn_group_new = false;
        self.new_conn_error = None;
        cx.notify();
    }

    /// 提交新建连接：校验 → 按分组加入主机列表（分组不存在则新建分组）→ 复用当前会话或新建会话打开终端。
    pub fn submit_new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let group_name = if self.new_conn_group_new {
            let name = self.new_conn_group.read(cx).text().trim().to_string();
            if name.is_empty() {
                self.fail_conn_form(
                    ConnFormError::Group("请填写新分组名".to_string()),
                    window,
                    cx,
                );
                return;
            }
            name
        } else if self.new_conn_group_pick.trim().is_empty() {
            // 不选分组：归入「未分组」
            "未分组".to_string()
        } else {
            self.new_conn_group_pick.trim().to_string()
        };
        let edit_id = self.conn_dialog_edit;
        let fields = match self.read_conn_fields(edit_id.is_none(), cx) {
            Ok(fields) => fields,
            Err(error) => {
                self.fail_conn_form(error, window, cx);
                return;
            }
        };
        let ConnFields {
            addr,
            port,
            username,
            password,
            alias,
        } = fields;
        if self.groups.iter().any(|g| {
            g.name == group_name
                && g.hosts
                    .iter()
                    .any(|h| h.addr == addr && h.port == port && Some(h.id) != edit_id)
        }) {
            self.fail_conn_form(
                ConnFormError::Addr(format!("分组「{group_name}」下已存在主机 {addr}:{port}")),
                window,
                cx,
            );
            return;
        }

        // 编辑已有连接：就地更新，或移动到目标分组
        if let Some(edit_id) = edit_id {
            let Some(old_group) = self
                .groups
                .iter()
                .position(|g| g.hosts.iter().any(|h| h.id == edit_id))
            else {
                self.close_new_connection(cx);
                return;
            };
            let host_pos = self.groups[old_group]
                .hosts
                .iter()
                .position(|h| h.id == edit_id)
                .unwrap_or(0);
            let old_status = self.groups[old_group].hosts[host_pos].status;
            let updated = Host {
                id: edit_id,
                addr: addr.clone(),
                alias,
                status: old_status,
                port,
                username: username.clone(),
                password,
            };
            if self.groups[old_group].name == group_name {
                self.groups[old_group].hosts[host_pos] = updated;
            } else {
                self.groups[old_group].hosts.remove(host_pos);
                match self.groups.iter_mut().find(|g| g.name == group_name) {
                    Some(group) => group.hosts.push(updated),
                    None => self.groups.push(HostGroup {
                        name: group_name.clone(),
                        hosts: vec![updated],
                    }),
                }
            }
            self.sync_terminal_titles(edit_id);
            self.close_new_connection(cx);
            self.persist();
            self.status = format!("已更新连接：{username}@{addr}:{port}（分组：{group_name}）");
            cx.notify();
            return;
        }

        // 新建连接：加入分组（分组不存在则新建）
        let host_id = self.alloc_id();
        let host = Host {
            id: host_id,
            addr: addr.clone(),
            alias,
            status: HostStatus::Offline,
            port,
            username: username.clone(),
            password,
        };
        match self.groups.iter_mut().find(|g| g.name == group_name) {
            Some(group) => group.hosts.push(host.clone()),
            None => self.groups.push(HostGroup {
                name: group_name.clone(),
                hosts: vec![host.clone()],
            }),
        }

        self.close_new_connection(cx);
        self.persist();
        // 按当前会话状态决定：空会话 / 当前终端就是这台主机 → 在当前会话打开或复用；
        // 当前终端是其他主机 → 新建会话页签打开，不替换现有连接。
        let reuse_current = self
            .session()
            .map(|s| match s.active_conn() {
                Some(conn) => conn.host_id == host_id,
                None => true,
            })
            .unwrap_or(true);
        if reuse_current {
            self.open_host(host_id, window, cx);
        } else {
            self.open_host_in_new_session(host_id, window, cx);
        }
        self.persist_workspace();
        let pwd_hint = if host.password.is_empty() {
            "密码未设置"
        } else {
            "密码已设置"
        };
        self.status =
            format!("已新建连接：{username}@{addr}:{port}（分组：{group_name}，{pwd_hint}）");
        cx.notify();
    }

    /// 在一个新建的独立会话页签中打开指定主机，返回 (会话名, 终端标题)。
    /// 页签栏＋、右键主机「打开终端」、新建连接（当前终端是其他主机时）共用同一套创建逻辑。
    pub(crate) fn open_host_in_fresh_session(
        &mut self,
        host: &Host,
        cx: &mut Context<Self>,
    ) -> (String, String) {
        let id = self.alloc_id();
        let name = self.next_new_session_name();
        self.sessions.push(Session::new(id, name.clone()));
        self.active_session = id;
        let conn = self.build_terminal(host);
        let conn_id = conn.id;
        let title = conn.title.clone();
        if let Some(session) = self.session_mut() {
            session.terminals.push(conn);
            session.active_terminal = Some(conn_id);
        }
        self.start_shell(conn_id, host);
        // 新建会话后自动滚动到新页签（此刻 active_session 已切换，页签尚未预排版时
        // 首次会以当前视口宽度做一次收敛；视口宽度在 prepaint 后还会再校准一次）。
        self.ensure_active_tab_visible(cx);
        (name, title)
    }

    /// 在新建独立会话页签中打开主机（不替换当前会话已有终端）。
    pub(crate) fn open_host_in_new_session(
        &mut self,
        host_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let (name, title) = self.open_host_in_fresh_session(&host, cx);
        self.status = format!("已新建会话：{name}（已打开 {title} 终端）");
        self.terminal_scroll.scroll_to_bottom();
        window.focus(&self.terminal_focus, cx);
        self.persist_workspace();
        cx.notify();
    }

    // ------------------------------------------------------------ 左侧右键菜单 / 编辑 / 删除 / 分组管理

    /// 打开主机右键菜单（窗口坐标）。
    pub fn open_host_menu(&mut self, host_id: u64, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.host(host_id).is_none() {
            return;
        }
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::Host(host_id),
            x,
            y,
        });
        cx.notify();
    }

    /// 打开分组右键菜单。
    pub fn open_group_menu(&mut self, name: String, x: f32, y: f32, cx: &mut Context<Self>) {
        if !self.groups.iter().any(|g| g.name == name) {
            return;
        }
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::Group(name),
            x,
            y,
        });
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn group_name_of(&self, host_id: u64) -> Option<String> {
        self.groups
            .iter()
            .find(|g| g.hosts.iter().any(|h| h.id == host_id))
            .map(|g| g.name.clone())
    }

    /// 右键「打开终端」：新建一个会话（独立页签）并在其中打开该主机的终端连接。
    pub fn menu_open_terminal(
        &mut self,
        host_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let (name, title) = self.open_host_in_fresh_session(&host, cx);
        self.status = format!("已新建会话：{name}（已打开 {title} 终端）");
        self.terminal_scroll.scroll_to_bottom();
        window.focus(&self.terminal_focus, cx);
        self.persist_workspace();
        cx.notify();
    }

    /// 用已有连接的配置填充编辑连接弹窗。
    pub(crate) fn open_connection_dialog_with(
        &mut self,
        host: &Host,
        group: &str,
        edit_id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fill_new_connection_form(group, cx);
        self.conn_dialog_edit = edit_id;
        let host = host.clone();
        self.new_conn_addr
            .update(cx, |i, cx| i.set_text_silent(&host.addr, cx));
        self.new_conn_port
            .update(cx, |i, cx| i.set_text_silent(&host.port.to_string(), cx));
        self.new_conn_user
            .update(cx, |i, cx| i.set_text_silent(&host.username, cx));
        self.new_conn_pass
            .update(cx, |i, cx| i.set_text_silent(&host.password, cx));
        self.new_conn_alias
            .update(cx, |i, cx| i.set_text_silent(&host.alias, cx));
        let handle = self.new_conn_addr.read(cx).handle();
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 右键「编辑连接…」：打开预填的编辑弹窗，保存后更新主机配置。
    pub fn menu_edit_connection(
        &mut self,
        host_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let group = self.group_name_of(host_id).unwrap_or_default();
        self.open_connection_dialog_with(&host, &group, Some(host_id), window, cx);
    }

    /// 右键「复制主机地址」：写入剪贴板。
    pub fn menu_copy_host_addr(&mut self, host_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        if let Some(addr) = self.host(host_id).map(|h| h.addr.clone()) {
            ui::text_input::set_clipboard(&addr);
            self.status = format!("已复制主机地址：{addr}");
        }
        cx.notify();
    }

    /// 关闭指定主机在全部会话内的终端连接，返回关闭数量（关闭后为空的会话会一并移除）。
    pub(crate) fn close_terminals_of(&mut self, host_ids: &[u64], cx: &mut Context<Self>) -> usize {
        let conn_ids: Vec<u64> = self
            .sessions
            .iter()
            .flat_map(|s| s.terminals.iter())
            .filter(|t| host_ids.contains(&t.host_id))
            .map(|t| t.id)
            .collect();
        let mut removed = 0;
        for id in conn_ids {
            if self.remove_terminal(id).is_some() {
                removed += 1;
            }
        }
        self.ensure_active_tab_visible(cx);
        removed
    }

    /// 右键「关闭该主机的终端」：关闭该主机在当前会话内的所有终端连接。
    pub fn menu_close_host_terminals(&mut self, host_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        let addr = self
            .host(host_id)
            .map(|h| h.addr.clone())
            .unwrap_or_default();
        let n = self.close_terminals_of(&[host_id], cx);
        self.status = if n == 0 {
            format!("{addr} 当前没有打开的终端")
        } else {
            format!("已关闭 {addr} 的 {n} 个终端")
        };
        cx.notify();
    }

    /// 右键「删除连接」：先弹确认框。
    pub fn menu_delete_host(&mut self, host_id: u64, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(host) = self.host(host_id) else {
            return;
        };
        let addr = if host.port == 22 {
            host.addr.clone()
        } else {
            format!("{}:{}", host.addr, host.port)
        };
        self.confirm = Some(ConfirmState {
            title: "删除连接".to_string(),
            message: format!(
                "确定删除连接 {addr} 吗？该主机已打开的终端也会一并关闭，此操作不可撤销。"
            ),
            confirm_label: "确认删除",
            action: ConfirmAction::DeleteHost(host_id),
        });
        cx.notify();
    }

    pub(crate) fn delete_host_now(&mut self, host_id: u64, cx: &mut Context<Self>) {
        let addr = self
            .host(host_id)
            .map(|h| h.addr.clone())
            .unwrap_or_default();
        for group in self.groups.iter_mut() {
            group.hosts.retain(|h| h.id != host_id);
        }
        let n = self.close_terminals_of(&[host_id], cx);
        self.persist();
        self.status = if n > 0 {
            format!("已删除连接：{addr}（同时关闭 {n} 个终端）")
        } else {
            format!("已删除连接：{addr}")
        };
    }

    /// 编辑连接后同步该主机终端标签标题（地址 / 端口可能变了）。
    pub(crate) fn sync_terminal_titles(&mut self, host_id: u64) {
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let base = if host.port == 22 {
            host.addr.clone()
        } else {
            format!("{}:{}", host.addr, host.port)
        };
        for session in self.sessions.iter_mut() {
            let mut seq = 0u64;
            for conn in session
                .terminals
                .iter_mut()
                .filter(|c| c.host_id == host_id)
            {
                seq += 1;
                conn.title = if seq == 1 {
                    base.clone()
                } else {
                    format!("{base} #{seq}")
                };
            }
        }
    }

    /// 分组右键「在该分组新建连接」。
    pub fn menu_new_in_group(
        &mut self,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.open_new_connection_in_group(group, window, cx);
    }

    /// 分组右键「重命名分组…」。
    pub fn menu_rename_group(
        &mut self,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let initial = group.clone();
        let input = cx.new(|cx| TextInput::new(cx, "分组名称", &initial));
        let handle = input.read(cx).handle();
        self.rename_group = Some((group, input));
        self.rename_error = None;
        window.focus(&handle, cx);
        cx.notify();
    }

    pub fn close_rename_group(&mut self, cx: &mut Context<Self>) {
        if self.rename_group.take().is_some() {
            self.rename_error = None;
            cx.notify();
        }
    }

    pub fn submit_rename_group(&mut self, cx: &mut Context<Self>) {
        let Some((old_name, input)) = self.rename_group.clone() else {
            return;
        };
        let new_name = input.read(cx).text().trim().to_string();
        if new_name.is_empty() {
            self.rename_error = Some("分组名不能为空".to_string());
            cx.notify();
            return;
        }
        if new_name != old_name && self.groups.iter().any(|g| g.name == new_name) {
            self.rename_error = Some(format!("已存在同名分组「{new_name}」"));
            cx.notify();
            return;
        }
        if new_name == old_name {
            self.close_rename_group(cx);
            return;
        }
        if let Some(group) = self.groups.iter_mut().find(|g| g.name == old_name) {
            group.name = new_name.clone();
        }
        if self.collapsed_groups.remove(&old_name) {
            self.collapsed_groups.insert(new_name.clone());
        }
        self.sync_collapsed_groups_setting();
        if self.new_conn_group_pick == old_name {
            self.new_conn_group_pick = new_name.clone();
        }
        self.rename_group = None;
        self.rename_error = None;
        self.persist();
        self.status = format!("已重命名分组：{old_name} → {new_name}");
        cx.notify();
    }

    /// 分组右键「删除分组」：先弹确认框。
    pub fn menu_delete_group(&mut self, group: String, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(g) = self.groups.iter().find(|g| g.name == group) else {
            return;
        };
        let count = g.hosts.len();
        let message = if count == 0 {
            format!("确定删除分组「{group}」吗？")
        } else {
            format!(
                "确定删除分组「{group}」吗？组内 {count} 台主机会一并删除，相关终端也会关闭，此操作不可撤销。"
            )
        };
        self.confirm = Some(ConfirmState {
            title: "删除分组".to_string(),
            message,
            confirm_label: "确认删除",
            action: ConfirmAction::DeleteGroup(group),
        });
        cx.notify();
    }

    pub(crate) fn delete_group_now(&mut self, group_name: &str, cx: &mut Context<Self>) {
        let host_ids: Vec<u64> = self
            .groups
            .iter()
            .filter(|g| g.name == group_name)
            .flat_map(|g| g.hosts.iter().map(|h| h.id))
            .collect();
        self.groups.retain(|g| g.name != group_name);
        self.collapsed_groups.remove(group_name);
        self.sync_collapsed_groups_setting();
        if self.new_conn_group_pick == group_name {
            self.new_conn_group_pick.clear();
        }
        let n = self.close_terminals_of(&host_ids, cx);
        self.persist();
        self.status = if n > 0 {
            format!("已删除分组：{group_name}（关闭 {n} 个终端）")
        } else {
            format!("已删除分组：{group_name}")
        };
    }

    // ------------------------------------------------------------ 确认弹窗

    pub fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_some() {
            cx.notify();
        }
    }

    pub fn confirm_ok(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.confirm.take() else {
            return;
        };
        match state.action {
            ConfirmAction::DeleteHost(host_id) => self.delete_host_now(host_id, cx),
            ConfirmAction::DeleteGroup(name) => self.delete_group_now(&name, cx),
            ConfirmAction::CloseSession(session_id) => self.close_session_now(session_id, cx),
            ConfirmAction::CloseOtherSessions(session_id) => {
                self.close_other_sessions_now(session_id, cx)
            }
            ConfirmAction::CloseAllSessions => self.close_all_sessions_now(cx),
            ConfirmAction::CloseWindow => {
                self.allow_close = true;
                cx.quit();
            }
            ConfirmAction::ResetSettings => self.reset_settings_to_defaults(cx),
            ConfirmAction::ClearKnownHosts => match ssh::clear_known_hosts() {
                Ok(count) if count > 0 => {
                    self.status =
                        format!("已清空 {count} 条已信任主机密钥，下次连接将重新记录指纹");
                }
                Ok(_) => self.status = "没有已信任的主机密钥记录".to_string(),
                Err(err) => self.status = format!("清空主机密钥失败：{err}"),
            },
            ConfirmAction::DeleteRemote { conn_id, items } => {
                self.delete_remote_now(conn_id, items, cx)
            }
            ConfirmAction::OverwriteUpload { conn_id, paths } => {
                self.upload_files(conn_id, paths, true, cx);
            }
            ConfirmAction::OverwriteDownload {
                conn_id,
                dir,
                files,
                dirs,
            } => {
                self.queue_download_to_dir(conn_id, files, dirs, dir, true, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn delete_remote_now(
        &mut self,
        conn_id: u64,
        items: Vec<(String, String, bool)>,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        let Some((host_id, state)) = self.find_conn(conn_id).map(|c| (c.host_id, c.state)) else {
            return;
        };
        if state != ConnState::Connected {
            self.status = "当前终端未连接，无法删除远程条目".to_string();
            cx.notify();
            return;
        }
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        self.status = if items.len() == 1 {
            format!("正在删除远程条目：{}", items[0].1)
        } else {
            format!("正在删除 {} 个远程条目", items.len())
        };
        cx.notify();
        let backend = self.backend.clone();
        let total = items.len();
        cx.spawn(async move |this, cx| {
            let b = backend.clone();
            let h = host.clone();
            let mut first_error: Option<String> = None;
            let mut deleted = 0usize;
            for (path, name, is_dir) in items {
                let target = path.clone();
                let b = b.clone();
                let h = h.clone();
                let result = run_blocking_protocol(move || b.delete(&h, &target, is_dir)).await;
                match result {
                    Ok(()) => deleted += 1,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(format!("{name}：{err}"));
                        }
                    }
                }
            }
            let _ = this.update(cx, |app, cx| {
                if let Some(err) = first_error {
                    app.status = if deleted > 0 {
                        format!("已删除 {deleted}/{total} 个条目，其余失败：{err}")
                    } else {
                        format!("删除远程条目失败：{err}")
                    };
                } else {
                    app.status = if total == 1 {
                        "已删除远程条目（1 个）".to_string()
                    } else {
                        format!("已删除 {deleted} 个远程条目")
                    };
                }
                app.refresh_files_for(conn_id, false, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 设置中点击「清空已信任主机密钥」：先弹出确认框，确认后删除记录。
    pub fn request_clear_known_hosts(&mut self, cx: &mut Context<Self>) {
        let count = ssh::known_host_count();
        self.confirm = Some(ConfirmState {
            title: "清空已信任主机密钥".to_string(),
            message: format!(
                "将删除 {count} 条已记住的 SSH 主机密钥指纹。清空后首次连接每台主机会重新记录验证，确认继续？"
            ),
            confirm_label: "清空",
            action: ConfirmAction::ClearKnownHosts,
        });
        cx.notify();
    }

    // ------------------------------------------------------------ 右侧导航面板 / 文件管理

    /// 切换右侧导航面板（AI 助手 / 状态监控 / 文件管理）；再点当前项收起。
    /// 状态监控 / 文件管理在没有活动终端（例如关闭全部会话后）也可展开，面板内显示未连接空态。
    pub fn toggle_right_panel(&mut self, panel: RightPanel, cx: &mut Context<Self>) {
        self.rail_tip = None;
        self.ai_approval_menu_open = false;
        self.right_panel = if self.right_panel == Some(panel) {
            None
        } else {
            Some(panel)
        };
        self.settings.right_panel_panel = match self.right_panel {
            Some(RightPanel::Ai) => "ai".to_string(),
            Some(RightPanel::Monitor) => "monitor".to_string(),
            Some(RightPanel::Files) => "files".to_string(),
            None => String::new(),
        };
        self.ensure_active_tab_visible(cx);
        self.persist();
        if self.right_panel == Some(RightPanel::Monitor)
            && let Some((conn_id, state)) = self.active_conn().map(|c| (c.id, c.state))
            && state == ConnState::Connected
        {
            self.load_monitor(conn_id, cx);
        }
        cx.notify();
    }

    /// 右侧导航图标悬停 / 离开时切换提示气泡。
    pub fn set_rail_hover(&mut self, panel: RightPanel, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered { Some(panel) } else { None };
        let mut changed = false;
        if self.rail_tip != next {
            self.rail_tip = next;
            changed = true;
        }
        if self.rail_hover_panel != next {
            self.rail_hover_panel = next;
            changed = true;
        }
        if hovered && self.rail_settings_hover {
            self.rail_settings_hover = false;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// 收起当前右侧面板（由面板标题栏关闭按钮或导航栏顶部折叠按钮触发）。
    pub fn close_right_panel(&mut self, cx: &mut Context<Self>) {
        self.rail_tip = None;
        self.ai_approval_menu_open = false;
        if self.right_panel.take().is_some() {
            self.ensure_active_tab_visible(cx);
            cx.notify();
        }
    }

    // ------------------------------------------------------------ 卡片宽度拖拽 / 通用设置弹窗

    /// 左侧面板当前实际生效宽度（受窗口宽度与中间终端区最小宽度约束）。
    pub fn effective_left_panel_w(&self) -> f32 {
        resolve_panel_widths(
            self.window_w,
            self.left_panel_w,
            self.data_panel_w,
            self.right_panel.is_some(),
        )
        .0
    }

    /// 右侧面板当前实际生效宽度；右侧面板未展开时返回 0。
    pub fn effective_right_panel_w(&self) -> f32 {
        resolve_panel_widths(
            self.window_w,
            self.left_panel_w,
            self.data_panel_w,
            self.right_panel.is_some(),
        )
        .1
    }

    /// 在分栏拖拽手柄上按下左键：记录起点鼠标 x 与当前宽度，后续由 body 的鼠标移动更新。
    pub fn begin_panel_resize(&mut self, kind: ResizeKind, mouse_x: f32, cx: &mut Context<Self>) {
        // 从当前实际生效宽度开始拖，避免窗口缩小后一按手柄就跳到偏好宽度。
        let start_w = match kind {
            ResizeKind::LeftPanel => self.effective_left_panel_w(),
            ResizeKind::RightPanel => self.effective_right_panel_w(),
        };
        self.resize_drag = Some(ResizeDrag {
            kind,
            start_x: mouse_x,
            start_w,
        });
        self.rail_tip = None;
        self.ai_approval_menu_open = false;
        cx.notify();
    }

    /// 双击分栏线：把对应面板宽度恢复为默认值。
    pub fn reset_panel_width(&mut self, kind: ResizeKind, cx: &mut Context<Self>) {
        let defaults = Settings::default();
        match kind {
            ResizeKind::LeftPanel => {
                self.left_panel_w = defaults.left_panel_width;
                self.status = "已恢复左侧主机列表默认宽度".to_string();
            }
            ResizeKind::RightPanel => {
                self.data_panel_w = defaults.right_panel_width;
                self.status = "已恢复右侧面板默认宽度".to_string();
            }
        }
        self.resize_drag = None;
        self.ensure_active_tab_visible(cx);
        self.persist();
        cx.notify();
    }

    /// 拖动分栏手柄时按鼠标 x 位移更新对应卡片宽度（带最小 / 最大宽度限制）。
    pub fn update_panel_resize(&mut self, mouse_x: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.resize_drag else {
            return;
        };
        let dx = mouse_x - drag.start_x;
        let right_open = self.right_panel.is_some();
        let (eff_left, eff_right) = resolve_panel_widths(
            self.window_w,
            self.left_panel_w,
            self.data_panel_w,
            right_open,
        );
        let narrow = self.window_w < 1300.0;
        let right_min = if right_open {
            if narrow { 260.0 } else { RIGHT_PANEL_MIN_W }
        } else {
            0.0
        };
        let center_min = if narrow { 560.0 } else { CENTER_MIN_W };
        let budget =
            (self.window_w - LAYOUT_CHROME_W - center_min).max(LEFT_PANEL_MIN_W + right_min);
        let next = match drag.kind {
            // 终端左缘向右拖：左侧主机列表变宽；向左拖：主机列表收窄。动态上限保证中间区不小于 CENTER_MIN_W。
            ResizeKind::LeftPanel => {
                let max = (budget - eff_right).clamp(LEFT_PANEL_MIN_W, LEFT_PANEL_MAX_W);
                (drag.start_w + dx).clamp(LEFT_PANEL_MIN_W, max)
            }
            // 右侧面板左缘向左拖：面板变宽；向右拖：面板收窄。
            ResizeKind::RightPanel => {
                let max = (budget - eff_left).clamp(right_min.max(240.0), RIGHT_PANEL_MAX_W);
                (drag.start_w - dx).clamp(right_min.min(max), max)
            }
        };
        let changed = match drag.kind {
            ResizeKind::LeftPanel => {
                if (self.left_panel_w - next).abs() > f32::EPSILON {
                    self.left_panel_w = next;
                    true
                } else {
                    false
                }
            }
            ResizeKind::RightPanel => {
                if (self.data_panel_w - next).abs() > f32::EPSILON {
                    self.data_panel_w = next;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.ensure_active_tab_visible(cx);
            cx.notify();
        }
    }

    /// 松开左键结束分栏拖拽。
    pub fn end_panel_resize(&mut self, cx: &mut Context<Self>) {
        if self.resize_drag.take().is_some() {
            self.settings.left_panel_width = self.left_panel_w;
            self.settings.right_panel_width = self.data_panel_w;
            self.ensure_active_tab_visible(cx);
            self.persist();
            cx.notify();
        }
    }

    /// 打开右侧面板底部的通用设置弹窗。
    pub fn open_settings_dialog(&mut self, cx: &mut Context<Self>) {
        self.rail_tip = None;
        self.rail_settings_hover = false;
        self.context_menu = None;
        self.ai_approval_menu_open = false;
        self.ai_settings_open = false;
        self.prefill_ai_settings_inputs(cx);
        self.settings_dropdown = None;
        self.settings_open = true;
        cx.notify();
    }

    /// 关闭通用设置弹窗。
    pub fn close_settings_dialog(&mut self, cx: &mut Context<Self>) {
        self.rail_settings_hover = false;
        self.settings_dropdown = None;
        if self.settings_open {
            self.settings_open = false;
            cx.notify();
        }
    }

    /// 切换设置弹窗左侧分类（同时收起已展开的下拉）。
    pub fn pick_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.settings_tab != tab || self.settings_dropdown.is_some() {
            self.settings_tab = tab;
            self.settings_dropdown = None;
            self.settings_content_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
            cx.notify();
        }
    }

    /// 展开 / 收起设置弹窗里的下拉选项。
    pub fn toggle_settings_dropdown(&mut self, dropdown: SettingsDropdown, cx: &mut Context<Self>) {
        let opening = self.settings_dropdown != Some(dropdown);
        self.settings_dropdown = if opening { Some(dropdown) } else { None };
        if opening && dropdown == SettingsDropdown::TerminalFont {
            // 每次展开字体列表都从顶部开始浏览。
            self.settings_font_scroll = ScrollHandle::new();
        }
        cx.notify();
    }

    /// 收起设置弹窗里已展开的下拉（点空白处、遮罩或选中选项后调用）。
    pub fn close_settings_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.settings_dropdown.take().is_some() {
            cx.notify();
        }
    }

    /// 恢复默认设置前的二次确认。
    pub fn request_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_dropdown = None;
        self.confirm = Some(ConfirmState {
            title: "恢复默认设置".to_string(),
            message: "将把全部通用设置以及 AI 模型配置（接口地址、模型名称、API Key）恢复为默认状态，此操作不可撤销，确认继续？".to_string(),
            confirm_label: "恢复默认",
            action: ConfirmAction::ResetSettings,
        });
        cx.notify();
    }

    /// 把全部设置恢复为默认值（含 AI 配置，但不影响主机、会话及当前面板布局）。
    pub fn reset_settings_to_defaults(&mut self, cx: &mut Context<Self>) {
        self.settings_dropdown = None;
        self.cursor_blink_on = true;
        self.last_cursor_blink_tick = Instant::now();
        let defaults = Settings::default();
        self.ai_approval = defaults.ai_default_approval;
        // 清空 AI 模型配置与表单
        self.ai = crate::config::AiConfig::default();
        self.ai_endpoint_input
            .update(cx, |i, cx| i.set_text_silent("", cx));
        self.ai_model_input
            .update(cx, |i, cx| i.set_text_silent("", cx));
        self.ai_key_input
            .update(cx, |i, cx| i.set_text_silent("", cx));
        self.ai_settings_open = false;
        self.ai_settings_error = None;
        self.ai_testing = false;
        self.ai_test_status = None;
        self.ai_test_seq = self.ai_test_seq.wrapping_add(1);
        self.change_settings(cx, |s| *s = defaults);
        self.persist();
        self.status = "已恢复默认设置".to_string();
        cx.notify();
    }

    /// 把鼠标窗口坐标 x 换算为背景透明度（0–100）并即时预览；`persist = true` 时写入配置。
    /// 拖动过程中只更新内存与主题避免频繁写盘，松手时再统一持久化。
    pub fn update_bg_transparency_from_x(&mut self, x: f32, persist: bool, cx: &mut Context<Self>) {
        let Some((left, width)) = self.bg_slider_track else {
            return;
        };
        if width <= 1.0 {
            return;
        }
        let ratio = ((x - left) / width).clamp(0.0, 1.0);
        let value = (ratio * 100.0).round() as u8;
        let changed = self.settings.app_background_transparency != value;
        if changed {
            self.settings.app_background_transparency = value;
            theme::apply_settings(&self.settings);
        }
        if persist {
            self.bg_slider_dragging = false;
            if changed {
                self.persist();
            }
        }
        cx.notify();
    }

    /// 结束背景透明度滑轨拖动并持久化最终值。
    pub fn finish_bg_slider_drag(&mut self, cx: &mut Context<Self>) {
        if !self.bg_slider_dragging {
            return;
        }
        self.bg_slider_dragging = false;
        self.persist();
        cx.notify();
    }

    /// 打开系统原生的图片选择框选择整个软件窗口的背景图；选中后立即生效并持久化。
    pub fn pick_app_background(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择软件背景图片".into()),
        });
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    // 选中后把图片复制到配置目录，源图之后被删除/移动也不影响背景显示。
                    match crate::config::store_app_background(&path) {
                        Ok(stored) => {
                            let stored = stored.to_string_lossy().to_string();
                            let _ = this.update(cx, |app, cx| {
                                app.change_settings(cx, |s| s.app_background_image = stored);
                                app.status = "背景图已保存到设置目录".to_string();
                                cx.notify();
                            });
                        }
                        Err(err) => {
                            let _ = this.update(cx, |app, cx| {
                                app.status = format!("设置背景图失败：{err}");
                                cx.notify();
                            });
                        }
                    }
                }
            }
            Ok(Err(err)) => {
                let _ = this.update(cx, |app, cx| {
                    app.status = format!("打开图片选择框失败：{err}");
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    /// 清除软件背景图，并删除配置目录中的托管副本（不会动用户原始图片）。
    pub fn clear_app_background(&mut self, cx: &mut Context<Self>) {
        let old = self.settings.app_background_image.trim().to_string();
        if !old.is_empty() {
            crate::config::remove_managed_background(std::path::Path::new(&old));
        }
        self.change_settings(cx, |s| s.app_background_image.clear());
    }

    /// 右侧导航底部设置按钮悬停状态切换提示气泡。
    pub fn set_rail_settings_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.rail_settings_hover != hovered {
            self.rail_settings_hover = hovered;
            if hovered {
                self.rail_tip = None;
                self.rail_hover_panel = None;
            }
            cx.notify();
        }
    }

    // ------------------------------------------------------------ 标题栏悬停提示

    /// 记录鼠标在标题栏按钮上的悬停状态；停留 350ms 后才显示提示气泡。
    pub fn set_caption_hover(
        &mut self,
        button: CaptionButton,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            if self.caption_hover == Some(button) {
                return;
            }
            self.caption_hover = Some(button);
            self.caption_tip = None;
            self.caption_tip_seq = self.caption_tip_seq.wrapping_add(1);
            let seq = self.caption_tip_seq;
            ui::titlebar::schedule_tip_delay(cx, seq, button);
        } else if self.caption_hover == Some(button) {
            self.caption_hover = None;
            self.caption_tip = None;
            self.caption_tip_seq = self.caption_tip_seq.wrapping_add(1);
            cx.notify();
        }
    }

    pub fn show_caption_tip_if(&mut self, seq: u64, button: CaptionButton, cx: &mut Context<Self>) {
        if self.caption_tip_seq == seq && self.caption_hover == Some(button) {
            self.caption_tip = Some(button);
            cx.notify();
        }
    }

    pub fn clear_caption_tip(&mut self, cx: &mut Context<Self>) {
        if self.caption_hover.is_some() || self.caption_tip.is_some() {
            self.caption_hover = None;
            self.caption_tip = None;
            self.caption_tip_seq = self.caption_tip_seq.wrapping_add(1);
            cx.notify();
        }
    }

    // ------------------------------------------------------------ 页签栏「＋」悬停提示

    pub fn set_session_new_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            if self.session_new_hover {
                return;
            }
            self.session_new_hover = true;
            self.session_new_tip = false;
            self.session_new_tip_seq = self.session_new_tip_seq.wrapping_add(1);
            let seq = self.session_new_tip_seq;
            ui::tab_bar::schedule_new_session_tip_delay(cx, seq);
            cx.notify();
        } else if self.session_new_hover {
            self.session_new_hover = false;
            self.session_new_tip = false;
            self.session_new_tip_seq = self.session_new_tip_seq.wrapping_add(1);
            cx.notify();
        }
    }

    pub fn show_session_new_tip_if(&mut self, seq: u64, cx: &mut Context<Self>) {
        if self.session_new_tip_seq == seq && self.session_new_hover {
            self.session_new_tip = true;
            cx.notify();
        }
    }

    pub fn clear_session_new_tip(&mut self, cx: &mut Context<Self>) {
        if self.session_new_hover || self.session_new_tip {
            self.session_new_hover = false;
            self.session_new_tip = false;
            self.session_new_tip_seq = self.session_new_tip_seq.wrapping_add(1);
            cx.notify();
        }
    }
}

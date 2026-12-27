//! 由 `app.rs` 机械拆分的方法分组，方法签名与行为保持不变。
use super::state::*;
use super::*;

impl StarsTermAiApp {
    pub fn file_clicked(
        &mut self,
        is_local: bool,
        idx: usize,
        clicks: usize,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        if clicks >= 2 {
            let dir_name = self.active_conn().and_then(|tab| {
                let pane = if is_local { &tab.local } else { &tab.remote };
                pane.entries
                    .get(idx)
                    .filter(|entry| entry.is_dir)
                    .map(|entry| entry.name.clone())
            });
            if let Some(name) = dir_name {
                self.enter_dir(is_local, &name, cx);
                return;
            }
        }
        let ctrl = modifiers.control || modifiers.platform;
        if let Some(tab) = self.active_conn_mut() {
            let pane = if is_local {
                &mut tab.local
            } else {
                &mut tab.remote
            };
            if idx >= pane.entries.len() {
                return;
            }
            if ctrl || modifiers.shift {
                pane.toggle(idx);
            } else {
                // 单击选中；再次单击已单独选中的条目则取消选中。
                let only_this_selected = pane.selected.len() == 1 && pane.selected.contains(&idx);
                pane.selected.clear();
                if !only_this_selected {
                    pane.selected.insert(idx);
                }
            }
        }
        cx.notify();
    }

    /// 右键远程文件条目前：若该条目未选中则切换为单选，已选中则保留 Ctrl 多选集合。
    pub fn open_remote_file_menu(
        &mut self,
        conn_id: u64,
        idx: usize,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.find_conn_mut(conn_id) else {
            return;
        };
        if idx >= conn.remote.entries.len() {
            return;
        }
        if !conn.remote.selected.contains(&idx) {
            conn.remote.selected.clear();
            conn.remote.selected.insert(idx);
        }
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::RemoteFile { conn_id, idx },
            x,
            y,
        });
        cx.notify();
    }

    /// 文件条目左键按下标记（文件行拦截后由列表空白处点击判断消费）。
    pub fn mark_remote_row_down(&mut self) {
        self.remote_row_down = true;
    }

    /// 远程列表空白处左键点击：无条目按下时清空当前远程目录的选择。
    pub fn clear_remote_selection_on_blank(&mut self, conn_id: u64, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.remote_row_down) {
            return;
        }
        let Some(conn) = self.find_conn_mut(conn_id) else {
            return;
        };
        if !conn.remote.selected.is_empty() {
            conn.remote.selected.clear();
            cx.notify();
        }
    }

    /// 文件管理列表空白处右键：取消已选文件并弹出上传文件菜单。
    pub fn open_remote_blank_menu(&mut self, conn_id: u64, x: f32, y: f32, cx: &mut Context<Self>) {
        self.remote_row_down = false;
        let Some(conn) = self.find_conn_mut(conn_id) else {
            return;
        };
        conn.remote.selected.clear();
        self.context_menu = Some(ContextMenuState {
            target: MenuTarget::RemoteBlank { conn_id },
            x,
            y,
        });
        cx.notify();
    }

    /// 文件管理路径面包屑跳转：切换到指定远程目录并记入后退 / 前进历史。
    pub fn jump_remote_path(&mut self, target: String, cx: &mut Context<Self>) {
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法切换远程目录".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let current = tab.remote.cwd.clone();
        if current == target {
            return;
        }
        if let Some(conn) = self.find_conn_mut(conn_id) {
            if !current.is_empty() {
                conn.remote.back_history.push(current);
            }
            conn.remote.forward_history.clear();
            conn.remote.cwd = target.clone();
            conn.remote.entries.clear();
            conn.remote.selected.clear();
            conn.remote_error = None;
        }
        self.refresh_files_for(conn_id, false, cx);
        self.status = format!("进入远程目录：{target}");
        cx.notify();
    }

    /// 右键菜单「打开目录」：进入当前活动连接的指定远程目录条目。
    pub fn menu_enter_remote_dir(&mut self, conn_id: u64, idx: usize, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(name) = self.find_conn(conn_id).and_then(|conn| {
            conn.remote
                .entries
                .get(idx)
                .filter(|e| e.is_dir)
                .map(|e| e.name.clone())
        }) else {
            return;
        };
        if self.active_conn().map(|c| c.id) != Some(conn_id) {
            return;
        }
        self.enter_dir(false, &name, cx);
    }

    pub(crate) fn enter_dir(&mut self, is_local: bool, name: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.active_conn() else {
            return;
        };
        let conn_id = tab.id;
        let new_cwd = if is_local {
            let base = if tab.local.cwd.is_empty() {
                self.local_home.clone()
            } else {
                tab.local.cwd.clone()
            };
            PathBuf::from(&base)
                .join(name)
                .to_string_lossy()
                .to_string()
        } else {
            let base = if tab.remote.cwd.is_empty() {
                "/".to_string()
            } else {
                tab.remote.cwd.clone()
            };
            if base.ends_with('/') {
                format!("{base}{name}")
            } else {
                format!("{base}/{name}")
            }
        };
        if let Some(conn) = self.find_conn_mut(conn_id) {
            let pane = if is_local {
                &mut conn.local
            } else {
                &mut conn.remote
            };
            // 进入下一级目录：当前目录压入后退栈，并清空前进栈。
            if !pane.cwd.is_empty() {
                pane.back_history.push(pane.cwd.clone());
            }
            pane.forward_history.clear();
            pane.cwd = new_cwd.clone();
            pane.entries.clear();
            pane.selected.clear();
            if is_local {
                conn.local_error = None;
            } else {
                conn.remote_error = None;
            }
        }
        self.refresh_files_for(conn_id, is_local, cx);
        self.status = format!(
            "进入{}目录：{new_cwd}",
            if is_local { "本地" } else { "远程" }
        );
        cx.notify();
    }

    /// 文件面板左箭头：回到上一级目录（优先回退到之前访问过的目录，没有历史时回到父目录）。
    pub fn file_back(&mut self, is_local: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_conn() else {
            return;
        };
        let conn_id = tab.id;
        let pane = if is_local { &tab.local } else { &tab.remote };
        if pane.cwd.is_empty() {
            return;
        }
        let (target, from_history) = if let Some(prev) = pane.back_history.last().cloned() {
            (Some(prev), true)
        } else {
            let parent = if is_local {
                local::parent_dir(&pane.cwd)
            } else {
                local::parent_remote(&pane.cwd)
            };
            (parent, false)
        };
        let Some(target) = target else {
            self.status = "已到达根目录".to_string();
            cx.notify();
            return;
        };
        let current = pane.cwd.clone();
        if let Some(conn) = self.find_conn_mut(conn_id) {
            let pane = if is_local {
                &mut conn.local
            } else {
                &mut conn.remote
            };
            if from_history {
                pane.back_history.pop();
            }
            if !current.is_empty() {
                pane.forward_history.push(current);
            }
            pane.cwd = target.clone();
            pane.entries.clear();
            pane.selected.clear();
        }
        self.refresh_files_for(conn_id, is_local, cx);
        self.status = format!(
            "返回{}目录：{target}",
            if is_local { "本地" } else { "远程" }
        );
        cx.notify();
    }

    /// 文件面板右箭头：前进到下一级目录（沿历史记录返回刚才离开的目录）。
    pub fn file_forward(&mut self, is_local: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_conn() else {
            return;
        };
        let Some(target) = (if is_local {
            tab.local.forward_history.last().cloned()
        } else {
            tab.remote.forward_history.last().cloned()
        }) else {
            self.status = "没有下一级目录".to_string();
            cx.notify();
            return;
        };
        let conn_id = tab.id;
        let current = if is_local {
            tab.local.cwd.clone()
        } else {
            tab.remote.cwd.clone()
        };
        if let Some(conn) = self.find_conn_mut(conn_id) {
            let pane = if is_local {
                &mut conn.local
            } else {
                &mut conn.remote
            };
            pane.forward_history.pop();
            if !current.is_empty() {
                pane.back_history.push(current);
            }
            pane.cwd = target.clone();
            pane.entries.clear();
            pane.selected.clear();
        }
        self.refresh_files_for(conn_id, is_local, cx);
        self.status = format!(
            "进入{}目录：{target}",
            if is_local { "本地" } else { "远程" }
        );
        cx.notify();
    }

    /// 刷新当前活动连接的文件面板。
    pub fn refresh_files(&mut self, is_local: bool, cx: &mut Context<Self>) {
        let Some(conn_id) = self.active_conn().map(|c| c.id) else {
            return;
        };
        self.refresh_files_for(conn_id, is_local, cx);
    }

    /// 后台重新读取指定连接的本地 / 远程目录。
    pub fn refresh_files_for(&mut self, conn_id: u64, is_local: bool, cx: &mut Context<Self>) {
        let Some(conn) = self.find_conn(conn_id) else {
            return;
        };
        let host_id = conn.host_id;
        let cwd = if is_local {
            conn.local.cwd.clone()
        } else {
            conn.remote.cwd.clone()
        };
        if is_local {
            let target = if cwd.is_empty() {
                self.local_home.clone()
            } else {
                cwd
            };
            cx.spawn(async move |this, cx| {
                let t = target.clone();
                let result = match crate::blocking::run(move || local::list_dir(&t)).await {
                    Ok(result) => result,
                    Err(err) => Err(err),
                };
                this.update(cx, |app, cx| {
                    if let Some(conn) = app.find_conn_mut(conn_id) {
                        match result {
                            Ok(entries) => {
                                conn.local.cwd = target.clone();
                                conn.local.entries = entries;
                                conn.local.selected.clear();
                                conn.local_error = None;
                            }
                            Err(err) => {
                                conn.local.entries.clear();
                                conn.local.selected.clear();
                                conn.local_error = Some(err);
                            }
                        }
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        } else {
            let Some(host) = self.host(host_id).cloned() else {
                return;
            };
            let backend = self.backend.clone();
            let cwd_for_task = if cwd.is_empty() { ".".to_string() } else { cwd };
            let needs_home = cwd_for_task == ".";
            cx.spawn(async move |this, cx| {
                let b = backend.clone();
                let h = host.clone();
                let c = cwd_for_task.clone();
                let result = run_blocking_protocol(move || {
                    if needs_home {
                        let home = b.home_dir(&h)?;
                        let entries = b.list_dir(&h, &home)?;
                        Ok::<_, ProtocolError>((home, entries))
                    } else {
                        let entries = b.list_dir(&h, &c)?;
                        Ok((c, entries))
                    }
                })
                .await;
                this.update(cx, |app, cx| {
                    if let Some(conn) = app.find_conn_mut(conn_id) {
                        match result {
                            Ok((dir, entries)) => {
                                // 原地更新目录内容，保留 back/forward 目录切换历史。
                                conn.remote.cwd = dir;
                                conn.remote.entries = entries;
                                conn.remote.selected.clear();
                                conn.remote_error = None;
                            }
                            Err(err) => {
                                conn.remote.entries.clear();
                                conn.remote.selected.clear();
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

    /// 文件面板「新建文件夹」：弹出名称输入框。
    pub fn new_folder_hint(&mut self, is_local: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if !is_local && tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法操作远程目录".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let input = cx.new(|cx| TextInput::new(cx, "新文件夹名称", ""));
        let handle = input.read(cx).handle();
        self.folder_dialog = Some(FolderDialogState {
            conn_id,
            is_local,
            input,
            error: None,
            rename_from: None,
            is_file: false,
        });
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 文件面板「新建文件」：在当前目录弹出文件名输入框（创建一个空文件）。
    pub fn new_file_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法操作远程目录".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let input = cx.new(|cx| TextInput::new(cx, "新文件名称", ""));
        let handle = input.read(cx).handle();
        self.folder_dialog = Some(FolderDialogState {
            conn_id,
            is_local: false,
            input,
            error: None,
            rename_from: None,
            is_file: true,
        });
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 文件面板「重命名」：对当前单选远程条目打开重命名弹窗（预填原名称）。
    pub fn rename_selected_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法重命名远程条目".to_string();
            cx.notify();
            return;
        }
        if tab.remote.selected.len() != 1 {
            self.status = "重命名一次只能选择一个远程条目".to_string();
            cx.notify();
            return;
        }
        let Some(name) = tab
            .remote
            .selected
            .iter()
            .next()
            .and_then(|idx| tab.remote.entries.get(*idx).map(|entry| entry.name.clone()))
        else {
            self.status = "请先选择要重命名的远程条目".to_string();
            cx.notify();
            return;
        };
        let conn_id = tab.id;
        let input = cx.new(|cx| TextInput::new(cx, "新名称", &name));
        let handle = input.read(cx).handle();
        self.folder_dialog = Some(FolderDialogState {
            conn_id,
            is_local: false,
            input,
            error: None,
            rename_from: Some(name),
            is_file: false,
        });
        window.focus(&handle, cx);
        cx.notify();
    }

    /// 文件右键菜单 / 工具栏「删除」：对当前选中的远程条目（支持 Ctrl 多选）弹出确认框。
    pub fn delete_selected_remote(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法删除远程条目".to_string();
            cx.notify();
            return;
        }
        let mut indices: Vec<usize> = tab.remote.selected.iter().copied().collect();
        indices.sort_unstable();
        let base = tab.remote.cwd.trim_end_matches('/').to_string();
        let items: Vec<(String, String, bool)> = indices
            .into_iter()
            .filter_map(|idx| {
                let entry = tab.remote.entries.get(idx)?;
                let path = format!("{base}/{}", entry.name);
                Some((path, entry.name.clone(), entry.is_dir))
            })
            .collect();
        if items.is_empty() {
            self.status = "请先选择要删除的远程条目".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let (title, message) = if items.len() == 1 {
            let (path, _, is_dir) = &items[0];
            (
                if *is_dir {
                    "删除远程目录"
                } else {
                    "删除远程文件"
                }
                .to_string(),
                format!(
                    "将永久删除远程{}：{path}{}",
                    if *is_dir { "目录" } else { "文件" },
                    if *is_dir {
                        "（仅空目录可删除）"
                    } else {
                        ""
                    }
                ),
            )
        } else {
            let preview: Vec<String> = items
                .iter()
                .take(5)
                .map(|(_, name, _)| name.clone())
                .collect();
            let more = if items.len() > 5 {
                format!(" 等 {} 项", items.len())
            } else {
                String::new()
            };
            (
                format!("批量删除远程条目（{} 项）", items.len()),
                format!(
                    "将永久删除选中的 {} 个远程条目：{}{more}（目录仅空目录可删除）",
                    items.len(),
                    preview.join("、")
                ),
            )
        };
        self.confirm = Some(ConfirmState {
            title,
            message,
            confirm_label: "删除",
            action: ConfirmAction::DeleteRemote { conn_id, items },
        });
        cx.notify();
    }

    pub fn close_folder_dialog(&mut self, cx: &mut Context<Self>) {
        if self.folder_dialog.take().is_some() {
            cx.notify();
        }
    }

    pub fn submit_folder_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_dialog.clone() else {
            return;
        };
        let name = dialog.input.read(cx).text().trim().to_string();
        if name.is_empty() {
            if let Some(d) = self.folder_dialog.as_mut() {
                d.error = Some(
                    if dialog.is_file && dialog.rename_from.is_none() {
                        "请填写文件名称"
                    } else {
                        "请填写文件夹名称"
                    }
                    .to_string(),
                );
            }
            cx.notify();
            return;
        }
        if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
            if let Some(d) = self.folder_dialog.as_mut() {
                d.error = Some("名称不能包含路径分隔符，也不能是 . 或 ..".to_string());
            }
            cx.notify();
            return;
        }
        let Some(conn) = self.find_conn(dialog.conn_id) else {
            self.folder_dialog = None;
            cx.notify();
            return;
        };
        let host_id = conn.host_id;
        let cwd = if dialog.is_local {
            conn.local.cwd.clone()
        } else {
            conn.remote.cwd.clone()
        };
        // 重命名模式：把原路径改名为输入的新名称（仅允许改同目录下的名称）。
        if let Some(old_name) = dialog.rename_from.clone() {
            if name == old_name {
                self.folder_dialog = None;
                cx.notify();
                return;
            }
            let base = if cwd.is_empty() {
                if dialog.is_local {
                    self.local_home.clone()
                } else {
                    "/".to_string()
                }
            } else {
                cwd.clone()
            };
            let old_path = if dialog.is_local {
                PathBuf::from(&base)
                    .join(&old_name)
                    .to_string_lossy()
                    .to_string()
            } else if base.ends_with('/') {
                format!("{base}{old_name}")
            } else {
                format!("{base}/{old_name}")
            };
            let new_path = if dialog.is_local {
                PathBuf::from(&base)
                    .join(&name)
                    .to_string_lossy()
                    .to_string()
            } else if base.ends_with('/') {
                format!("{base}{name}")
            } else {
                format!("{base}/{name}")
            };
            if dialog.is_local {
                match std::fs::rename(&old_path, &new_path) {
                    Ok(()) => {
                        self.folder_dialog = None;
                        self.status = format!("已重命名：{old_name} → {name}");
                        self.refresh_files_for(dialog.conn_id, true, cx);
                    }
                    Err(err) => {
                        if let Some(d) = self.folder_dialog.as_mut() {
                            d.error = Some(format!("重命名失败：{err}"));
                        }
                    }
                }
                cx.notify();
                return;
            }
            let Some(host) = self.host(host_id).cloned() else {
                self.folder_dialog = None;
                cx.notify();
                return;
            };
            self.folder_dialog = None;
            self.status = format!("正在重命名远程条目：{old_name} → {name}");
            cx.notify();
            let backend = self.backend.clone();
            let conn_id = dialog.conn_id;
            cx.spawn(async move |this, cx| {
                let b = backend.clone();
                let h = host.clone();
                let from = old_path.clone();
                let to = new_path.clone();
                let result = run_blocking_protocol(move || b.rename(&h, &from, &to)).await;
                let _ = this.update(cx, |app, cx| {
                    match result {
                        Ok(()) => {
                            app.status = format!("已重命名远程条目：{old_name} → {name}");
                            app.refresh_files_for(conn_id, false, cx);
                        }
                        Err(err) => app.status = format!("重命名远程条目失败：{err}"),
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        // 新建文件模式：在当前目录创建一个空文件，不覆盖已存在的同名文件。
        if dialog.is_file {
            if dialog.is_local {
                let base = if cwd.is_empty() {
                    self.local_home.clone()
                } else {
                    cwd
                };
                let path = PathBuf::from(&base).join(&name);
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(_) => {
                        self.folder_dialog = None;
                        self.status = format!("已新建本地文件：{}", path.display());
                        self.refresh_files_for(dialog.conn_id, true, cx);
                    }
                    Err(err) => {
                        if let Some(d) = self.folder_dialog.as_mut() {
                            d.error = Some(format!("新建文件失败：{err}"));
                        }
                    }
                }
                cx.notify();
                return;
            }
            let Some(host) = self.host(host_id).cloned() else {
                self.folder_dialog = None;
                cx.notify();
                return;
            };
            let base = if cwd.is_empty() { "/".to_string() } else { cwd };
            let path = if base.ends_with('/') {
                format!("{base}{name}")
            } else {
                format!("{base}/{name}")
            };
            self.folder_dialog = None;
            self.status = format!("正在新建远程文件：{path}");
            cx.notify();
            let backend = self.backend.clone();
            cx.spawn(async move |this, cx| {
                let b = backend.clone();
                let h = host.clone();
                let p = path.clone();
                let result = run_blocking_protocol(move || b.create_file(&h, &p)).await;
                this.update(cx, |app, cx| {
                    match result {
                        Ok(()) => {
                            app.status = format!("已新建远程文件：{path}");
                            app.refresh_files_for(dialog.conn_id, false, cx);
                        }
                        Err(err) => {
                            app.status = format!("新建远程文件失败：{err}");
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        if dialog.is_local {
            let base = if cwd.is_empty() {
                self.local_home.clone()
            } else {
                cwd
            };
            let path = PathBuf::from(&base).join(&name);
            match local::mkdir(&path.to_string_lossy()) {
                Ok(()) => {
                    self.folder_dialog = None;
                    self.status = format!("已新建本地文件夹：{}", path.display());
                    self.refresh_files_for(dialog.conn_id, true, cx);
                }
                Err(err) => {
                    if let Some(d) = self.folder_dialog.as_mut() {
                        d.error = Some(err);
                    }
                }
            }
            cx.notify();
            return;
        }
        let Some(host) = self.host(host_id).cloned() else {
            self.folder_dialog = None;
            cx.notify();
            return;
        };
        let base = if cwd.is_empty() { "/".to_string() } else { cwd };
        let path = if base.ends_with('/') {
            format!("{base}{name}")
        } else {
            format!("{base}/{name}")
        };
        self.folder_dialog = None;
        self.status = format!("正在新建远程文件夹：{path}");
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let b = backend.clone();
            let h = host.clone();
            let p = path.clone();
            let result = run_blocking_protocol(move || b.mkdir(&h, &p)).await;
            this.update(cx, |app, cx| {
                match result {
                    Ok(()) => {
                        app.status = format!("已新建远程文件夹：{path}");
                        app.refresh_files_for(dialog.conn_id, false, cx);
                    }
                    Err(err) => {
                        app.status = format!("新建远程文件夹失败：{err}");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 把已选文件加入传输队列，并在后台通过 SFTP 真正执行上传 / 下载。
    pub fn transfer(&mut self, direction: TransferDirection, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法传输文件".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let host_id = tab.host_id;
        let local_cwd = if tab.local.cwd.is_empty() {
            self.local_home.clone()
        } else {
            tab.local.cwd.clone()
        };
        let remote_cwd = tab.remote.cwd.clone();
        if remote_cwd.is_empty() {
            self.status = "远程目录尚未加载完成，请稍后重试".to_string();
            cx.notify();
            return;
        }
        let (files, dirs, skipped_dirs) = {
            let pane = match direction {
                TransferDirection::Upload => &tab.local,
                TransferDirection::Download => &tab.remote,
            };
            let mut files = Vec::new();
            let mut dirs = Vec::new();
            for (idx, entry) in pane.entries.iter().enumerate() {
                if pane.selected.contains(&idx) {
                    if entry.is_dir {
                        dirs.push(entry.name.clone());
                    } else {
                        files.push(entry.name.clone());
                    }
                }
            }
            let skipped = if direction == TransferDirection::Upload {
                dirs.len()
            } else {
                0
            };
            (files, dirs, skipped)
        };
        if direction == TransferDirection::Upload && files.is_empty() {
            self.status = if skipped_dirs > 0 {
                "已选项目只有文件夹：请选择文件后再上传".to_string()
            } else {
                "请先在本地列表选择要上传的文件".to_string()
            };
            cx.notify();
            return;
        }
        if direction == TransferDirection::Download && files.is_empty() && dirs.is_empty() {
            self.status = "请先在远程列表选择要下载的文件或目录".to_string();
            cx.notify();
            return;
        }
        // 下载：弹出系统目录选择框，记住上次选择的目录，再核对覆盖冲突后入队。
        if direction == TransferDirection::Download {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("选择下载保存目录".into()),
            });
            cx.spawn(async move |this, cx| match rx.await {
                Ok(Ok(Some(paths))) => {
                    let Some(dir) = paths.into_iter().next() else {
                        return;
                    };
                    let dir = dir.to_string_lossy().to_string();
                    let _ = this.update(cx, |app, cx| {
                        app.settings.last_transfer_dir = dir.clone();
                        app.persist();
                        app.queue_download_to_dir(conn_id, files, dirs, dir, false, cx);
                    });
                }
                Ok(Err(err)) => {
                    let _ = this.update(cx, |app, cx| {
                        app.status = format!("打开下载目录选择框失败：{err}");
                        cx.notify();
                    });
                }
                _ => {}
            })
            .detach();
            return;
        }
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let remote_dir = remote_cwd.trim_end_matches('/').to_string();
        let remote_dir = if remote_dir.is_empty() {
            String::new()
        } else {
            remote_dir
        };
        let mut jobs: Vec<TransferJob> = Vec::new();
        for name in &files {
            let task_id = self.alloc_id();
            let (source, target) = match direction {
                TransferDirection::Upload => (
                    PathBuf::from(&local_cwd)
                        .join(name)
                        .to_string_lossy()
                        .to_string(),
                    format!("{remote_dir}/{name}"),
                ),
                TransferDirection::Download => (
                    format!("{remote_dir}/{name}"),
                    PathBuf::from(&local_cwd)
                        .join(name)
                        .to_string_lossy()
                        .to_string(),
                ),
            };
            self.transfers
                .enqueue(task_id, direction, source.clone(), target.clone());
            jobs.push(TransferJob {
                task_id,
                source,
                target,
                name: name.clone(),
                is_dir: false,
            });
        }
        self.audit.record(
            host.addr.clone(),
            format!(
                "Sftp{} {} 个文件",
                match direction {
                    TransferDirection::Upload => "Push",
                    TransferDirection::Download => "Pull",
                },
                files.len()
            ),
            Decision::Approved,
        );
        if let Some(conn) = self.find_conn_mut(conn_id) {
            for job in &jobs {
                conn.terminal.output(format!(
                    "[文件管理] {}任务已加入队列：{}",
                    direction.label(),
                    job.target
                ));
            }
        }
        self.status = format!("{}任务已加入队列（{} 项）", direction.label(), files.len());
        self.terminal_scroll.scroll_to_bottom();
        cx.notify();

        self.start_transfer_jobs(conn_id, host, direction, jobs, cx);
    }

    /// 把选中的远程文件/目录下载到指定本地目录；目标已存在且未确认覆盖时先弹确认框。
    pub(crate) fn queue_download_to_dir(
        &mut self,
        conn_id: u64,
        files: Vec<String>,
        dirs: Vec<String>,
        dir: String,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((host_id, state, remote_cwd)) = self
            .find_conn(conn_id)
            .map(|c| (c.host_id, c.state, c.remote.cwd.clone()))
        else {
            return;
        };
        if state != ConnState::Connected {
            self.status = "当前终端未连接，无法下载文件".to_string();
            cx.notify();
            return;
        }
        if remote_cwd.trim().is_empty() {
            self.status = "远程目录尚未加载完成，请稍后重试".to_string();
            cx.notify();
            return;
        }
        if files.is_empty() && dirs.is_empty() {
            return;
        }
        let all_names: Vec<String> = files.iter().chain(dirs.iter()).cloned().collect();
        if !overwrite {
            let conflicts: Vec<String> = all_names
                .iter()
                .filter(|name| Path::new(&dir).join(name).exists())
                .cloned()
                .collect();
            if !conflicts.is_empty() {
                let shown = conflicts
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                let more = if conflicts.len() > 6 {
                    format!(" 等 {} 项", conflicts.len())
                } else {
                    String::new()
                };
                self.confirm = Some(ConfirmState {
                    title: "覆盖本地文件".to_string(),
                    message: format!(
                        "下载目录 {} 中已存在：{shown}{more}。继续会覆盖这些文件/目录，确定继续吗？",
                        dir
                    ),
                    confirm_label: "覆盖下载",
                    action: ConfirmAction::OverwriteDownload {
                        conn_id,
                        dir,
                        files,
                        dirs,
                    },
                });
                cx.notify();
                return;
            }
        }
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let remote_dir = remote_cwd.trim_end_matches('/').to_string();
        let mut jobs: Vec<TransferJob> = Vec::new();
        for (name, is_dir) in files
            .iter()
            .map(|n| (n, false))
            .chain(dirs.iter().map(|n| (n, true)))
        {
            let task_id = self.alloc_id();
            let source = format!("{remote_dir}/{name}");
            let target = PathBuf::from(&dir).join(name).to_string_lossy().to_string();
            self.transfers.enqueue(
                task_id,
                TransferDirection::Download,
                source.clone(),
                target.clone(),
            );
            jobs.push(TransferJob {
                task_id,
                source,
                target,
                name: name.clone(),
                is_dir,
            });
        }
        self.audit.record(
            host.addr.clone(),
            format!("SftpPull {} 个文件", jobs.len()),
            Decision::Approved,
        );
        if let Some(conn) = self.find_conn_mut(conn_id) {
            for job in &jobs {
                conn.terminal.output(format!(
                    "[文件管理] {}任务已加入队列：{} → {}",
                    TransferDirection::Download.label(),
                    job.name,
                    job.target
                ));
            }
        }
        self.status = format!(
            "{}任务已加入队列（{} 项）",
            TransferDirection::Download.label(),
            jobs.len()
        );
        self.terminal_scroll.scroll_to_bottom();
        cx.notify();
        self.start_transfer_jobs(conn_id, host, TransferDirection::Download, jobs, cx);
    }

    /// 清空已经结束的传输记录（已完成 / 失败 / 已取消）；排队中与运行中的任务保留。
    pub fn clear_transfer_history(&mut self, cx: &mut Context<Self>) {
        let before = self.transfers.tasks.len();
        self.transfers.tasks.retain(|t| {
            matches!(
                t.state,
                crate::protocol::sftp::TransferState::Queued
                    | crate::protocol::sftp::TransferState::Running
            )
        });
        let removed = before - self.transfers.tasks.len();
        if removed > 0 {
            self.status = format!("已清空 {removed} 条传输记录");
            if self.transfers.tasks.is_empty() {
                self.transfer_tasks_open = false;
            }
        } else {
            self.status = "没有可清空的传输记录（进行中的任务会保留）".to_string();
        }
        cx.notify();
    }

    /// 在系统文件管理器中定位下载完成的本地文件（文件被移动/不存在时退回到所在目录）。
    pub fn reveal_transfer_target(&mut self, task_id: u64, cx: &mut Context<Self>) {
        let Some(task) = self.transfers.tasks.iter().find(|t| t.id == task_id) else {
            return;
        };
        if task.direction != TransferDirection::Download || task.target.is_empty() {
            return;
        }
        let target = PathBuf::from(&task.target);
        let folder = target
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| target.clone());
        #[cfg(windows)]
        let result = if target.is_file() {
            std::process::Command::new("explorer")
                .arg(format!("/select,{}", target.display()))
                .spawn()
        } else {
            std::process::Command::new("explorer")
                .arg(folder.display().to_string())
                .spawn()
        };
        #[cfg(not(windows))]
        let result = {
            let dir = if target.is_file() {
                folder.display().to_string()
            } else {
                target.display().to_string()
            };
            std::process::Command::new("xdg-open").arg(dir).spawn()
        };
        match result {
            Ok(_) => self.status = "已在文件管理器中打开下载位置".to_string(),
            Err(err) => self.status = format!("打开下载位置失败：{err}"),
        }
        cx.notify();
    }

    /// 请求取消一个排队中 / 运行中的传输任务。
    pub fn cancel_transfer(&mut self, task_id: u64, cx: &mut Context<Self>) {
        if self.transfers.request_cancel(task_id) {
            self.status = "已请求取消传输任务".to_string();
        }
        cx.notify();
    }

    /// 执行已入队的上传 / 下载任务（后台通过真实 SFTP 传输，完成后刷新远程目录）。
    pub(crate) fn start_transfer_jobs(
        &mut self,
        conn_id: u64,
        host: Host,
        direction: TransferDirection,
        jobs: Vec<TransferJob>,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        // 提前取出每个任务的取消令牌与进度原子量，供后台线程写入、界面取消。
        let prepared: Vec<(
            TransferJob,
            crate::protocol::CancelToken,
            Arc<std::sync::atomic::AtomicU64>,
            Arc<std::sync::atomic::AtomicU64>,
        )> = jobs
            .into_iter()
            .map(|job| {
                let cancel = self.transfers.cancel_token(job.task_id).unwrap_or_default();
                let (done, total) =
                    self.transfers
                        .progress_handles(job.task_id)
                        .unwrap_or_else(|| {
                            (
                                Arc::new(std::sync::atomic::AtomicU64::new(0)),
                                Arc::new(std::sync::atomic::AtomicU64::new(0)),
                            )
                        });
                (job, cancel, done, total)
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let mut ok_count = 0usize;
            let mut fail_count = 0usize;
            let mut cancelled_count = 0usize;
            for (job, cancel, done_atomic, total_atomic) in prepared {
                if cancel.is_cancelled() {
                    cancelled_count += 1;
                    let _ = this.update(cx, |app, cx| {
                        app.transfers.set_state(
                            job.task_id,
                            TransferState::Cancelled,
                            Some("已取消".to_string()),
                        );
                        cx.notify();
                    });
                    continue;
                }
                let _ = this.update(cx, |app, cx| {
                    app.transfers
                        .set_state(job.task_id, TransferState::Running, None);
                    cx.notify();
                });
                let b = backend.clone();
                let h = host.clone();
                let src = job.source.clone();
                let dst = job.target.clone();
                let cancel_for_task = cancel.clone();
                let job_is_dir = job.is_dir;
                let result = run_blocking_protocol(move || {
                    let progress = {
                        let done_atomic = done_atomic.clone();
                        let total_atomic = total_atomic.clone();
                        let cb: crate::protocol::TransferProgress =
                            Arc::new(move |done: u64, total: u64| {
                                done_atomic.store(done, std::sync::atomic::Ordering::Relaxed);
                                total_atomic.store(total, std::sync::atomic::Ordering::Relaxed);
                            });
                        cb
                    };
                    match direction {
                        TransferDirection::Upload => {
                            b.upload(&h, Path::new(&src), &dst, progress, cancel_for_task)
                        }
                        TransferDirection::Download => {
                            if job_is_dir {
                                download_remote_dir(
                                    &b,
                                    &h,
                                    &src,
                                    Path::new(&dst),
                                    progress,
                                    cancel_for_task,
                                )
                            } else {
                                b.download(&h, &src, Path::new(&dst), progress, cancel_for_task)
                            }
                        }
                    }
                })
                .await;
                let was_cancelled =
                    matches!(result, Err(ProtocolError::Cancelled)) || cancel.is_cancelled();
                let ok = result.is_ok() && !was_cancelled;
                if was_cancelled {
                    cancelled_count += 1;
                } else if ok {
                    ok_count += 1;
                } else {
                    fail_count += 1;
                }
                let _ = this.update(cx, |app, cx| {
                    let state = if was_cancelled {
                        TransferState::Cancelled
                    } else if ok {
                        TransferState::Done
                    } else {
                        TransferState::Failed
                    };
                    let err_text = if was_cancelled {
                        Some("已取消".to_string())
                    } else {
                        result.as_ref().err().map(|e| e.to_string())
                    };
                    if let Some(err) = &err_text
                        && !was_cancelled
                    {
                        crate::log::warn(
                            "transfer",
                            format!("{}失败：{}（{err}）", direction.label(), job.name),
                        );
                    }
                    app.transfers.set_state(job.task_id, state, err_text);
                    let line = if was_cancelled {
                        format!("[文件管理] {}已取消：{}", direction.label(), job.name)
                    } else {
                        match &result {
                            Ok(bytes) => match direction {
                                // 上传完成展示远端最终路径（目录 + 文件名），下载完成展示本地目标路径。
                                TransferDirection::Upload => format!(
                                    "[文件管理] 上传完成：{}（{}）",
                                    job.target,
                                    local::human_size(*bytes)
                                ),
                                TransferDirection::Download => format!(
                                    "[文件管理] 下载完成：{}（{}）",
                                    job.target,
                                    local::human_size(*bytes)
                                ),
                            },
                            Err(err) => format!(
                                "[文件管理] {}失败：{}（{err}）",
                                direction.label(),
                                job.name
                            ),
                        }
                    };
                    if let Some(conn) = app.find_conn_mut(conn_id) {
                        conn.terminal.output(line);
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |app, cx| {
                let summary = if fail_count == 0 && cancelled_count == 0 {
                    format!("{}完成：{ok_count} 个文件", direction.label())
                } else {
                    let mut text = format!(
                        "{}结束：成功 {ok_count} 个，失败 {fail_count} 个",
                        direction.label()
                    );
                    if cancelled_count > 0 {
                        text.push_str(&format!("，已取消 {cancelled_count} 个"));
                    }
                    text
                };
                app.status = summary;
                app.refresh_files_for(conn_id, false, cx);
                app.refresh_files_for(conn_id, true, cx);
                app.terminal_scroll.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
    }

    /// 文件管理「上传」：只显示远程目录，上传时用系统文件选择框选择本地文件。
    pub fn pick_upload_files(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(tab) = self.active_conn() else {
            return;
        };
        if tab.state != ConnState::Connected {
            self.status = "当前终端未连接，无法上传文件".to_string();
            cx.notify();
            return;
        }
        let conn_id = tab.id;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择要上传的文件".into()),
        });
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) if !paths.is_empty() => {
                let _ = this.update(cx, |app, cx| app.upload_files(conn_id, paths, false, cx));
            }
            Ok(Err(err)) => {
                let _ = this.update(cx, |app, cx| {
                    app.status = format!("打开文件选择框失败：{err}");
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    /// 把系统文件选择框选中的本地路径上传到当前远程目录。
    pub(crate) fn upload_files(
        &mut self,
        conn_id: u64,
        paths: Vec<PathBuf>,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((host_id, state, remote_cwd)) = self
            .find_conn(conn_id)
            .map(|c| (c.host_id, c.state, c.remote.cwd.clone()))
        else {
            return;
        };
        if state != ConnState::Connected {
            self.status = "当前终端未连接，无法上传文件".to_string();
            cx.notify();
            return;
        }
        if remote_cwd.is_empty() {
            self.status = "远程目录尚未加载完成，请稍后重试".to_string();
            cx.notify();
            return;
        }
        // 覆盖确认：同名远程文件已存在时先让用户确认（不静默覆盖）。
        if !overwrite {
            let existing: HashSet<String> = self
                .find_conn(conn_id)
                .map(|c| {
                    c.remote
                        .entries
                        .iter()
                        .filter(|e| !e.is_dir)
                        .map(|e| e.name.clone())
                        .collect()
                })
                .unwrap_or_default();
            let conflicts: Vec<String> = paths
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .filter(|name| existing.contains(name))
                .collect();
            if !conflicts.is_empty() {
                let shown = conflicts
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                let more = if conflicts.len() > 6 {
                    format!(" 等 {} 个文件", conflicts.len())
                } else {
                    String::new()
                };
                self.confirm = Some(ConfirmState {
                    title: "覆盖远程文件".to_string(),
                    message: format!(
                        "远程目录已有同名文件：{shown}{more}。继续上传会覆盖这些文件，确定继续吗？"
                    ),
                    confirm_label: "覆盖上传",
                    action: ConfirmAction::OverwriteUpload { conn_id, paths },
                });
                cx.notify();
                return;
            }
        }
        let Some(host) = self.host(host_id).cloned() else {
            return;
        };
        let remote_dir = remote_cwd.trim_end_matches('/').to_string();
        let mut jobs: Vec<TransferJob> = Vec::new();
        let mut skipped_dirs = 0usize;
        for path in paths {
            if path.is_dir() {
                skipped_dirs += 1;
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let task_id = self.alloc_id();
            let source = path.to_string_lossy().to_string();
            let target = format!("{remote_dir}/{name}");
            self.transfers.enqueue(
                task_id,
                TransferDirection::Upload,
                source.clone(),
                target.clone(),
            );
            jobs.push(TransferJob {
                task_id,
                source,
                target,
                name,
                is_dir: false,
            });
        }
        if jobs.is_empty() {
            self.status = if skipped_dirs > 0 {
                format!("已跳过 {skipped_dirs} 个目录，未选择可上传的文件")
            } else {
                "未选择可上传的文件".to_string()
            };
            cx.notify();
            return;
        }
        let skipped_note = if skipped_dirs > 0 {
            format!("，已跳过 {skipped_dirs} 个目录")
        } else {
            String::new()
        };
        self.audit.record(
            host.addr.clone(),
            format!("SftpPush {} 个文件", jobs.len()),
            Decision::Approved,
        );
        if let Some(conn) = self.find_conn_mut(conn_id) {
            for job in &jobs {
                conn.terminal.output(format!(
                    "[文件管理] {}任务已加入队列：{}",
                    TransferDirection::Upload.label(),
                    job.target
                ));
            }
        }
        self.status = format!(
            "{}任务已加入队列（{} 项）{}",
            TransferDirection::Upload.label(),
            jobs.len(),
            skipped_note
        );
        self.terminal_scroll.scroll_to_bottom();
        cx.notify();
        self.start_transfer_jobs(conn_id, host, TransferDirection::Upload, jobs, cx);
    }
}

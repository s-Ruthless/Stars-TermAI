//! 右键菜单：左侧主机（打开新会话 / 编辑 / 复制地址 / 关闭该主机的所有终端 / 删除）、
//! 分组（新建连接 / 重命名 / 删除）、会话页签（新建 / 断开 / 重命名 / 复制 / 关闭）与
//! 终端画布（复制选中 / 复制全部 / 粘贴 / 添加到 AI 对话 / 清空终端）。菜单跟随鼠标位置弹出并按窗口边界收敛。

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, IntoElement, MouseButton, Window, div,
    prelude::*, px, rgb,
};

use crate::app::{MenuTarget, StarsTermAiApp};
use crate::model::ConnState;
use crate::protocol::sftp::TransferDirection;
use crate::theme;

pub fn render(
    app: &StarsTermAiApp,
    window: &Window,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let Some(menu) = app.context_menu.clone() else {
        return div().into_any_element();
    };

    let (rows, est_h): (Vec<AnyElement>, f32) = match &menu.target {
        MenuTarget::Host(host_id) => {
            let host_id = *host_id;
            if app.host(host_id).is_none() {
                return div().into_any_element();
            }
            let rows = vec![
                menu_item(
                    "ctx-host-open",
                    "打开新会话",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_open_terminal(host_id, window, cx)
                    }),
                )
                .into_any_element(),
                menu_item(
                    "ctx-host-edit",
                    "编辑连接…",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_edit_connection(host_id, window, cx)
                    }),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-host-copy",
                    "复制主机地址",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_copy_host_addr(host_id, cx)),
                )
                .into_any_element(),
                menu_item(
                    "ctx-host-close",
                    "关闭该主机的所有终端",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_close_host_terminals(host_id, cx)),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-host-del",
                    "删除连接",
                    true,
                    cx.listener(move |this, _, _, cx| this.menu_delete_host(host_id, cx)),
                )
                .into_any_element(),
            ];
            (rows, 5.0 * 30.0 + 2.0 * 9.0 + 8.0 + 2.0)
        }
        MenuTarget::Group(name) => {
            let name = name.clone();
            if !app.groups.iter().any(|g| g.name == name) {
                return div().into_any_element();
            }
            let n1 = name.clone();
            let n2 = name.clone();
            let n3 = name.clone();
            let rows = vec![
                menu_item(
                    "ctx-group-new",
                    "在该分组新建连接",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_new_in_group(n1.clone(), window, cx)
                    }),
                )
                .into_any_element(),
                menu_item(
                    "ctx-group-rename",
                    "重命名分组…",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_rename_group(n2.clone(), window, cx)
                    }),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-group-del",
                    "删除分组",
                    true,
                    cx.listener(move |this, _, _, cx| this.menu_delete_group(n3.clone(), cx)),
                )
                .into_any_element(),
            ];
            (rows, 3.0 * 30.0 + 9.0 + 8.0 + 2.0)
        }
        MenuTarget::Terminal { conn_id } => {
            let cid = *conn_id;
            if app
                .sessions
                .iter()
                .flat_map(|s| s.terminals.iter())
                .all(|t| t.id != cid)
            {
                return div().into_any_element();
            }
            let has_selection = app.terminal_selection_range(cid).is_some();
            let rows = vec![
                menu_item_hint(
                    "ctx-term-search",
                    "搜索终端内容…",
                    "Ctrl+Shift+F",
                    true,
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.context_menu = None;
                        this.open_terminal_search(window, cx);
                    }),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item_hint_enabled(
                    "ctx-term-copy-sel",
                    "复制选中",
                    "Ctrl+Shift+C",
                    has_selection,
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_terminal_copy_selection(cid, cx)),
                )
                .into_any_element(),
                menu_item(
                    "ctx-term-copy-all",
                    "复制全部",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_terminal_copy_all(cid, cx)),
                )
                .into_any_element(),
                menu_item_hint(
                    "ctx-term-paste",
                    "粘贴",
                    "Ctrl+V",
                    true,
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_terminal_paste(cid, cx)),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-term-ai",
                    "添加到 AI 对话",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_terminal_add_to_ai(cid, window, cx)
                    }),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-term-clear",
                    "清空终端（保留提示符）",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_terminal_clear(cid, cx)),
                )
                .into_any_element(),
            ];
            (rows, 7.0 * 30.0 + 3.0 * 9.0 + 8.0 + 2.0)
        }
        MenuTarget::Tab {
            session_id,
            conn_id,
        } => {
            let sid = *session_id;
            let cid = *conn_id;
            if !app.sessions.iter().any(|s| s.id == sid) {
                return div().into_any_element();
            }
            let mut rows = vec![
                menu_item(
                    "ctx-tab-new",
                    "新建会话",
                    false,
                    cx.listener(|this, _, window, cx| this.menu_new_session(window, cx)),
                )
                .into_any_element(),
            ];
            if let Some(cid) = cid {
                let state = app
                    .sessions
                    .iter()
                    .flat_map(|s| s.terminals.iter())
                    .find(|t| t.id == cid)
                    .map(|t| t.state);
                match state {
                    Some(ConnState::Disconnected) => {
                        rows.push(
                            menu_item(
                                "ctx-tab-reconnect",
                                "重新连接",
                                false,
                                cx.listener(move |this, _, window, cx| {
                                    this.menu_reconnect_terminal(cid, window, cx)
                                }),
                            )
                            .into_any_element(),
                        );
                    }
                    Some(_) => {
                        rows.push(
                            menu_item(
                                "ctx-tab-disconnect",
                                "断开当前终端",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.menu_disconnect_terminal(cid, cx)
                                }),
                            )
                            .into_any_element(),
                        );
                    }
                    None => {}
                }
            }
            rows.push(separator().into_any_element());
            rows.extend(vec![
                menu_item(
                    "ctx-tab-rename",
                    "重命名会话…",
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_rename_session(sid, window, cx)
                    }),
                )
                .into_any_element(),
                menu_item(
                    "ctx-tab-dup",
                    "复制为新会话",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_duplicate_session(sid, cx)),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item(
                    "ctx-tab-close",
                    "关闭当前会话",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_close_session(sid, cx)),
                )
                .into_any_element(),
                menu_item(
                    "ctx-tab-close-others",
                    "关闭其他会话",
                    false,
                    cx.listener(move |this, _, _, cx| this.menu_close_other_sessions(sid, cx)),
                )
                .into_any_element(),
                menu_item(
                    "ctx-tab-close-all",
                    "关闭全部会话",
                    true,
                    cx.listener(|this, _, _, cx| this.menu_close_all_sessions(cx)),
                )
                .into_any_element(),
            ]);
            let est_h = (rows.len() as f32 - 2.0) * 32.0 + 2.0 * 9.0 + 10.0;
            (rows, est_h)
        }
        MenuTarget::RemoteFile { conn_id, idx } => {
            let cid = *conn_id;
            let idx = *idx;
            let Some(conn) = app
                .sessions
                .iter()
                .flat_map(|s| s.terminals.iter())
                .find(|t| t.id == cid)
            else {
                return div().into_any_element();
            };
            let Some(entry) = conn.remote.entries.get(idx) else {
                return div().into_any_element();
            };
            let selected_count = conn.remote.selected.len();
            let is_dir = entry.is_dir;
            let is_connected = conn.state == ConnState::Connected;
            let mut rows: Vec<AnyElement> = Vec::new();
            // 列表被文件行填满、没有空白区域时，新建 / 上传等目录操作同样从条目右键菜单进入。
            rows.push(
                menu_item_enabled(
                    "ctx-file-new-file",
                    "新建文件…",
                    is_connected,
                    false,
                    cx.listener(|this, _, window, cx| this.new_file_hint(window, cx)),
                )
                .into_any_element(),
            );
            rows.push(
                menu_item_enabled(
                    "ctx-file-new-folder",
                    "新建文件夹…",
                    is_connected,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.new_folder_hint(false, window, cx)
                    }),
                )
                .into_any_element(),
            );
            rows.push(
                menu_item_enabled(
                    "ctx-file-upload",
                    "上传文件…",
                    is_connected,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.pick_upload_files(cx);
                    }),
                )
                .into_any_element(),
            );
            rows.push(separator().into_any_element());
            if is_dir {
                rows.push(
                    menu_item(
                        "ctx-file-open",
                        "打开目录",
                        false,
                        cx.listener(move |this, _, _, cx| this.menu_enter_remote_dir(cid, idx, cx)),
                    )
                    .into_any_element(),
                );
            }
            // 文件与目录都支持下载：单个目录右键显示「下载目录」，多选时下载全部选中项（目录会递归下载）。
            let download_label = if is_dir && selected_count <= 1 {
                "下载目录"
            } else {
                "下载选中项"
            };
            rows.push(
                menu_item_enabled(
                    "ctx-file-download",
                    download_label,
                    is_connected && selected_count > 0,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.transfer(TransferDirection::Download, cx);
                    }),
                )
                .into_any_element(),
            );
            rows.push(separator().into_any_element());
            rows.push(
                menu_item_enabled(
                    "ctx-file-rename",
                    "重命名…",
                    is_connected && selected_count == 1,
                    false,
                    cx.listener(|this, _, window, cx| this.rename_selected_remote(window, cx)),
                )
                .into_any_element(),
            );
            rows.push(
                menu_item_enabled(
                    "ctx-file-delete",
                    if selected_count > 1 {
                        "删除选中项"
                    } else {
                        "删除"
                    },
                    is_connected,
                    true,
                    cx.listener(|this, _, _, cx| this.delete_selected_remote(cx)),
                )
                .into_any_element(),
            );
            rows.push(separator().into_any_element());
            rows.push(
                menu_item_enabled(
                    "ctx-file-refresh",
                    "刷新目录",
                    is_connected,
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.refresh_files_for(cid, false, cx);
                    }),
                )
                .into_any_element(),
            );
            rows.push(
                menu_item_enabled(
                    "ctx-file-up",
                    "返回上级目录",
                    is_connected,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.file_back(false, cx);
                    }),
                )
                .into_any_element(),
            );
            let est_h = rows.len() as f32 * 32.0 + 10.0;
            (rows, est_h)
        }
        MenuTarget::RemoteBlank { conn_id } => {
            let cid = *conn_id;
            let Some(conn) = app
                .sessions
                .iter()
                .flat_map(|s| s.terminals.iter())
                .find(|t| t.id == cid)
            else {
                return div().into_any_element();
            };
            let is_connected = conn.state == ConnState::Connected;
            let rows: Vec<AnyElement> = vec![
                menu_item_enabled(
                    "ctx-blank-new-file",
                    "新建文件…",
                    is_connected,
                    false,
                    cx.listener(|this, _, window, cx| this.new_file_hint(window, cx)),
                )
                .into_any_element(),
                menu_item_enabled(
                    "ctx-blank-new-folder",
                    "新建文件夹…",
                    is_connected,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.new_folder_hint(false, window, cx)
                    }),
                )
                .into_any_element(),
                menu_item_enabled(
                    "ctx-file-upload",
                    "上传文件…",
                    is_connected,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.pick_upload_files(cx);
                    }),
                )
                .into_any_element(),
                separator().into_any_element(),
                menu_item_enabled(
                    "ctx-blank-refresh",
                    "刷新目录",
                    is_connected,
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.refresh_files_for(cid, false, cx);
                    }),
                )
                .into_any_element(),
                menu_item_enabled(
                    "ctx-blank-up",
                    "返回上级目录",
                    is_connected,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.file_back(false, cx);
                    }),
                )
                .into_any_element(),
            ];
            let est_h = (rows.len() as f32 - 1.0) * 32.0 + 10.0;
            (rows, est_h)
        }
    };

    let viewport = window.viewport_size();
    // 文件管理右键菜单文案较短，使用更紧凑的宽度；其他菜单保持 192px。
    let w = match &menu.target {
        MenuTarget::RemoteFile { .. } | MenuTarget::RemoteBlank { .. } => 128.0_f32,
        _ => 192.0_f32,
    };
    let max_x = (f32::from(viewport.width) - w - 8.0).max(8.0);
    let max_y = (f32::from(viewport.height) - est_h - 8.0).max(8.0);
    let x = menu.x.clamp(8.0, max_x);
    let y = menu.y.clamp(8.0, max_y);

    div()
        .id("ctx-backdrop")
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .size_full()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_context_menu(cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                this.close_context_menu(cx);
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .id("ctx-menu")
                .absolute()
                .top(px(y))
                .left(px(x))
                .w(px(w))
                .flex()
                .flex_col()
                .py(px(theme::SPACE_1))
                .bg(rgb(theme::surface()))
                .border_1()
                .border_color(rgb(theme::border()))
                .rounded(px(theme::radius_ctrl()))
                .overflow_hidden()
                // 菜单内部按下不冒泡到遮罩（否则选项还没点到菜单就被关了）
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .children(rows),
        )
        .into_any_element()
}

fn menu_item<F>(
    id: impl Into<ElementId>,
    label: &str,
    danger: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    menu_item_enabled(id, label, true, danger, on_click)
}

/// 带禁用态的菜单项：禁用时灰字且不响应悬停 / 点击。
fn menu_item_enabled<F>(
    id: impl Into<ElementId>,
    label: &str,
    enabled: bool,
    danger: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let text_color = if !enabled {
        theme::text_faint()
    } else if danger {
        theme::red()
    } else {
        theme::text()
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(32.))
        .px(px(theme::SPACE_3))
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_BODY))
        .line_height(px(theme::LINE_BODY))
        .text_color(rgb(text_color))
        .when(enabled, move |el| {
            el.cursor_pointer()
                .hover(move |s| {
                    s.bg(rgb(if danger {
                        theme::red_wash()
                    } else {
                        theme::row_hover()
                    }))
                })
                .on_click(on_click)
        })
        .child(label.to_string())
}

fn menu_item_hint<F>(
    id: impl Into<ElementId>,
    label: &str,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    menu_item_hint_enabled(id, label, shortcut, enabled, danger, on_click)
}

fn menu_item_hint_enabled<F>(
    id: impl Into<ElementId>,
    label: &str,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let text_color = if !enabled {
        theme::text_faint()
    } else if danger {
        theme::red()
    } else {
        theme::text()
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(theme::SPACE_3))
        .h(px(32.))
        .px(px(theme::SPACE_3))
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_BODY))
        .line_height(px(theme::LINE_BODY))
        .text_color(rgb(text_color))
        .when(enabled, move |el| {
            el.cursor_pointer()
                .hover(move |s| {
                    s.bg(rgb(if danger {
                        theme::red_wash()
                    } else {
                        theme::row_hover()
                    }))
                })
                .on_click(on_click)
        })
        .child(label.to_string())
        .child(
            div()
                .flex_none()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child(shortcut.to_string()),
        )
}

fn separator() -> impl IntoElement {
    div()
        .flex_none()
        .h(px(1.))
        .my(px(theme::SPACE_1))
        .mx(px(theme::SPACE_2))
        .bg(rgb(theme::border_soft()))
}

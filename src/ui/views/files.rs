//! 文件管理侧栏面板：只展示远程服务器目录（不再显示本地文件列表）。
//! 上传通过列表空白处右键菜单（系统文件选择框）；下载针对远程目录中已选文件/目录（右键菜单，目录递归下载）。
//! 单击选中、再次单击取消选中；目录切换使用左 / 右箭头（后退 / 前进历史）。
//! 窄栏布局适配右侧边栏（300px）。

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, MouseButton, MouseDownEvent, div, prelude::*, px,
    rgb,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::model::{FileEntry, FilePane, TerminalConn};
use crate::protocol::local;
use crate::protocol::sftp::TransferDirection;
use crate::theme;
use crate::ui::widgets;

pub fn render(
    app: &StarsTermAiApp,
    tab: &TerminalConn,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let uploads = app.transfers.count(TransferDirection::Upload);
    let downloads = app.transfers.count(TransferDirection::Download);
    let pending = app.transfers.pending();
    let failed = app.transfers.failed();
    let total_tasks = app.transfers.tasks.len();
    let has_finished = app.transfers.tasks.iter().any(|t| {
        !matches!(
            t.state,
            crate::protocol::sftp::TransferState::Queued
                | crate::protocol::sftp::TransferState::Running
        )
    });
    let task_toggle_label = if app.transfer_tasks_open {
        "收起".to_string()
    } else if total_tasks > 0 {
        format!("全部 {total_tasks}")
    } else {
        "全部".to_string()
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .p(px(theme::SPACE_3))
        .child(file_pane(
            app,
            "远程服务器",
            &tab.remote,
            tab.remote_error.as_deref(),
            tab.id,
            tab.state == crate::model::ConnState::Connected,
            cx,
        ))
        // 底部信息区：选中/队列摘要独立成行，任务列表单独成卡片，避免文字挤在一起。
        .child(
            div()
                .flex_none()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_muted()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .child(
                            div()
                                .flex_none()
                                .child(format!("已选 {} 项", tab.remote.selected_count())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::text_faint()))
                                .child(format!(
                                    "上传 {uploads} · 下载 {downloads}{}{}",
                                    if pending > 0 {
                                        format!(" · 进行中 {pending}")
                                    } else {
                                        String::new()
                                    },
                                    if failed > 0 {
                                        format!(" · 失败 {failed}")
                                    } else {
                                        String::new()
                                    }
                                )),
                        )
                        .child(
                            div()
                                .id("fm-open-all-tasks")
                                .flex_none()
                                .cursor_pointer()
                                .px(px(theme::SPACE_1))
                                .h(px(22.))
                                .rounded(px(theme::radius_micro()))
                                .bg(rgb(theme::accent_wash()))
                                .text_color(rgb(theme::accent()))
                                .hover(|s| s.bg(rgb(theme::accent_wash_soft())))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transfer_tasks_open = !this.transfer_tasks_open;
                                    cx.notify();
                                }))
                                .child(task_toggle_label),
                        )
                        .when(has_finished, |el| {
                            el.child(
                                div()
                                    .id("fm-clear-transfer-history")
                                    .flex_none()
                                    .cursor_pointer()
                                    .px(px(theme::SPACE_1))
                                    .h(px(22.))
                                    .rounded(px(theme::radius_micro()))
                                    .text_color(rgb(theme::text_muted()))
                                    .hover(|s| {
                                        s.bg(rgb(theme::red_wash())).text_color(rgb(theme::red()))
                                    })
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.clear_transfer_history(cx)
                                        }),
                                    )
                                    .child("清空"),
                            )
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(theme::text_faint()))
                        .child("右键上传/下载/重命名/删除 · Ctrl+单击多选"),
                ),
        )
        // 传输任务：默认显示最近进行中/失败或最新完成任务；展开「全部」后显示全部任务。
        .when_some(
            transfer_list(app, app.transfer_tasks_open, cx),
            |el, list| el.child(list),
        )
}

/// 把较长目录压缩为 `…/末两级目录`，窄侧栏里仍能看出保存位置。
fn compact_path(path: &str, max_chars: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_chars {
        return path.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let tail: String = chars[chars.len() - keep..].iter().collect();
    // 尽量从路径分隔符后开始，避免截出半个目录名。
    let tail = match tail.find(['/', '\\']) {
        Some(pos) if pos + 1 < tail.len() => tail[pos + 1..].to_string(),
        _ => tail,
    };
    format!("…{tail}")
}

/// 传输任务名称：下载取远端源文件名，上传取本地源文件名（缺省回退到完整路径）。
fn transfer_name(task: &crate::protocol::sftp::TransferTask) -> String {
    let fallback = &task.source;
    std::path::Path::new(&task.source)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty() && n != "/" && n != ".")
        .unwrap_or_else(|| fallback.to_string())
}

/// 任务保存位置：下载为本地目标所在目录，上传为远端目标所在目录。
fn transfer_target_hint(task: &crate::protocol::sftp::TransferTask) -> String {
    if task.target.is_empty() {
        return String::new();
    }
    let dir = std::path::Path::new(&task.target)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    if dir.is_empty() {
        return String::new();
    }
    let label = if task.direction == TransferDirection::Download {
        "保存至"
    } else {
        "上传至"
    };
    format!("{label} {}", compact_path(&dir, 30))
}

/// 传输任务卡片列表：进行中显示进度条与百分比，失败显示完整原因，完成显示大小与保存目录。
fn transfer_list(
    app: &StarsTermAiApp,
    show_all: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> Option<gpui::AnyElement> {
    use crate::protocol::sftp::TransferState;
    let mut tasks: Vec<_> = app.transfers.tasks.iter().rev().cloned().collect();
    if !show_all {
        let active: Vec<_> = tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.state,
                    TransferState::Queued
                        | TransferState::Running
                        | TransferState::Failed
                        | TransferState::Cancelled
                )
            })
            .cloned()
            .collect();
        tasks = if active.is_empty() {
            // 没有进行中/失败任务时展示最近 2 条完成任务，便于确认下载结果。
            tasks.into_iter().take(2).collect()
        } else {
            active.into_iter().take(2).collect()
        };
    }
    if tasks.is_empty() {
        if show_all {
            return Some(
                div()
                    .id("fm-transfer-list")
                    .flex_none()
                    .w_full()
                    .rounded(px(theme::radius_ctrl()))
                    .border_1()
                    .border_color(rgb(theme::border_soft()))
                    .bg(rgb(theme::bg()))
                    .child(widgets::empty_state("暂无传输任务"))
                    .into_any_element(),
            );
        }
        return None;
    }
    let rows: Vec<AnyElement> = tasks
        .into_iter()
        .map(|task| {
            let name = transfer_name(&task);
            let target_hint = transfer_target_hint(&task);
            let task_id = task.id;
            let can_cancel = matches!(task.state, TransferState::Queued | TransferState::Running);
            let (state_label, state_fg, state_bg) = match task.state {
                TransferState::Queued => ("排队中", theme::text_muted(), theme::neutral_wash()),
                TransferState::Running => ("传输中", theme::accent(), theme::accent_wash()),
                TransferState::Done => ("已完成", theme::green(), theme::green_wash()),
                TransferState::Failed => ("失败", theme::red(), theme::red_wash()),
                TransferState::Cancelled => ("已取消", theme::orange(), theme::neutral_wash()),
            };
            let pct = if task.bytes_total > 0 {
                ((task.bytes_done as f64 / task.bytes_total as f64) * 100.0)
                    .clamp(0.0, 100.0)
                    .round() as u32
            } else {
                0
            };
            let mut card = div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .p(px(theme::SPACE_2))
                .rounded(px(theme::radius_ctrl()))
                .border_1()
                .border_color(rgb(theme::border_soft()))
                .bg(rgb(theme::surface()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_1))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.))
                                .h(px(18.))
                                .rounded(px(theme::radius_micro()))
                                .bg(rgb(theme::accent_wash()))
                                .text_color(rgb(theme::accent()))
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .child(match task.direction {
                                    TransferDirection::Download => "↓",
                                    TransferDirection::Upload => "↑",
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::text()))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(theme::SPACE_2))
                                .h(px(22.))
                                .rounded_full()
                                .bg(rgb(state_bg))
                                .text_color(rgb(state_fg))
                                .child(state_label),
                        )
                        .when(can_cancel, |el| {
                            el.child(
                                div()
                                    .id(("fm-transfer-cancel", task_id))
                                    .flex_none()
                                    .cursor_pointer()
                                    .px(px(theme::SPACE_1))
                                    .h(px(22.))
                                    .rounded(px(theme::radius_micro()))
                                    .text_color(rgb(theme::text_muted()))
                                    .hover(|s| {
                                        s.bg(rgb(theme::red_wash())).text_color(rgb(theme::red()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_transfer(task_id, cx)
                                    }))
                                    .child("取消"),
                            )
                        }),
                );
            match task.state {
                TransferState::Running => {
                    card = card
                        .child(widgets::progress_bar(
                            pct.min(100) as u8,
                            crate::model::Level::from_percent(pct.min(100) as u8),
                            true,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(theme::SPACE_2))
                                .text_color(rgb(theme::text_faint()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(target_hint.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(theme::text_muted()))
                                        .child(if task.bytes_total > 0 {
                                            format!(
                                                "{} / {} · {pct}%",
                                                local::human_size(task.bytes_done),
                                                local::human_size(task.bytes_total)
                                            )
                                        } else {
                                            local::human_size(task.bytes_done)
                                        }),
                                ),
                        );
                }
                TransferState::Queued => {
                    card = card.child(
                        div()
                            .truncate()
                            .text_color(rgb(theme::text_faint()))
                            .child(target_hint.clone()),
                    );
                }
                TransferState::Done => {
                    let size = if task.bytes_total > 0 {
                        format!(" · {}", local::human_size(task.bytes_total))
                    } else {
                        String::new()
                    };
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(theme::SPACE_2))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(rgb(theme::text_faint()))
                                    .child(format!(
                                        "{target_hint}{size}{}",
                                        if task.direction == TransferDirection::Download {
                                            " · 已保存"
                                        } else {
                                            ""
                                        }
                                    )),
                            )
                            .when(task.direction == TransferDirection::Download, |el| {
                                el.child(
                                    div()
                                        .id(("fm-transfer-reveal", task_id))
                                        .flex_none()
                                        .cursor_pointer()
                                        .px(px(theme::SPACE_1))
                                        .h(px(22.))
                                        .rounded(px(theme::radius_micro()))
                                        .text_color(rgb(theme::accent()))
                                        .hover(|s| s.bg(rgb(theme::accent_wash())))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.reveal_transfer_target(task_id, cx)
                                        }))
                                        .child("打开目录"),
                                )
                            }),
                    );
                }
                TransferState::Failed => {
                    let reason = task.error.clone().unwrap_or_else(|| "传输失败".to_string());
                    card = card
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_color(rgb(theme::red()))
                                .child(reason),
                        )
                        .when(!target_hint.is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .text_color(rgb(theme::text_faint()))
                                    .child(target_hint),
                            )
                        });
                }
                TransferState::Cancelled => {
                    card = card.child(div().truncate().text_color(rgb(theme::text_faint())).child(
                        if target_hint.is_empty() {
                            "任务已取消".to_string()
                        } else {
                            target_hint
                        },
                    ));
                }
            }
            card.into_any_element()
        })
        .collect();
    Some(
        div()
            .id("fm-transfer-list")
            .flex_none()
            .w_full()
            .min_w_0()
            .max_h(px(if show_all { 240. } else { 156. }))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_1))
            .text_size(px(theme::TEXT_MICRO))
            .line_height(px(theme::LINE_MICRO))
            .children(rows)
            .into_any_element(),
    )
}

fn file_pane(
    app: &StarsTermAiApp,
    title: &str,
    pane: &FilePane,
    error: Option<&str>,
    tab_id: u64,
    connected: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let rows: Vec<AnyElement> = pane
        .entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| file_row(tab_id, idx, entry, pane.selected.contains(&idx), cx))
        .collect();

    let cwd_label = if pane.cwd.is_empty() {
        "（未连接）".to_string()
    } else {
        pane.cwd.clone()
    };

    let can_back = !pane.back_history.is_empty()
        || (!pane.cwd.is_empty() && local::parent_remote(&pane.cwd).is_some());
    let can_forward = !pane.forward_history.is_empty();

    let empty_content: Option<AnyElement> = if pane.entries.is_empty() {
        if let Some(err) = error {
            Some(widgets::error_state(format!("读取失败：{err}"), None))
        } else if pane.cwd.is_empty() {
            Some(widgets::empty_state_panel(
                icon::FOLDER,
                "未连接",
                "连接建立后自动加载远程目录",
            ))
        } else {
            Some(widgets::empty_state_panel(
                icon::FOLDER,
                "空目录",
                "当前目录下没有文件，右键空白处可上传",
            ))
        }
    } else {
        None
    };

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(theme::bg()))
        .border_1()
        .border_color(rgb(theme::border_soft()))
        .rounded(px(theme::radius_ctrl()))
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(theme::SPACE_1))
                .px(px(theme::SPACE_2))
                .py(px(theme::SPACE_2))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_LABEL))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(title.to_string()),
                )
                // 左箭头：回到上一级目录；右箭头：前进到下一级目录（历史中离开的目录）。
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(header_button(
                            ("file-back", tab_id),
                            icon::ARROW_LEFT,
                            can_back,
                            cx.listener(move |this, _, _, cx| this.file_back(false, cx)),
                        ))
                        .child(header_button(
                            ("file-forward", tab_id),
                            icon::ARROW_RIGHT,
                            can_forward,
                            cx.listener(move |this, _, _, cx| this.file_forward(false, cx)),
                        ))
                        .child(header_button(
                            ("file-refresh", tab_id),
                            icon::REFRESH,
                            true,
                            cx.listener(move |this, _, _, cx| this.refresh_files(false, cx)),
                        ))
                        .child(header_button(
                            ("file-newdir", tab_id),
                            icon::FOLDER_PLUS,
                            true,
                            cx.listener(move |this, _, window, cx| {
                                this.new_folder_hint(false, window, cx)
                            }),
                        ))
                        .child(header_text_button(
                            ("file-upload", tab_id),
                            "上传",
                            connected,
                            cx.listener(move |this, _, _, cx| this.pick_upload_files(cx)),
                        ))
                        .child(header_text_button(
                            ("file-download", tab_id),
                            "下载",
                            connected && !pane.selected.is_empty(),
                            cx.listener(move |this, _, _, cx| {
                                this.transfer(TransferDirection::Download, cx)
                            }),
                        )),
                ),
        )
        // 当前路径单独一行（窄栏不跟标题和操作按钮抢宽度），面包屑每一级都可点击跳转。
        .child(
            div()
                .relative()
                .flex_none()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .px(px(theme::SPACE_2))
                .py(px(theme::SPACE_1))
                .border_b_1()
                .border_color(rgb(theme::border_soft()))
                .bg(rgb(theme::bg()))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_muted()))
                .overflow_hidden()
                .child(path_breadcrumb(app, &cwd_label, tab_id, cx))
                .child(crumb_scroll_indicator(app)),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id(("remote-file", tab_id))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&app.file_list_scroll)
                        .py(px(theme::SPACE_1))
                        // 左键点击列表空白处：取消当前文件选择（条目的左键按下由文件行先标记，避免误清多选）。
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.clear_remote_selection_on_blank(tab_id, cx);
                            }),
                        )
                        // 右键列表空白处：弹出上传文件菜单（条目自身右键会拦截冒泡）。
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_remote_blank_menu(
                                    tab_id,
                                    f32::from(event.position.x),
                                    f32::from(event.position.y),
                                    cx,
                                );
                            }),
                        )
                        .when_some(empty_content, |el, content| el.child(content))
                        .children(rows),
                )
                .child(widgets::scroll_thumb(
                    app.file_list_scroll.clone(),
                    widgets::ScrollAxis::Vertical,
                )),
        )
}

/// 文件面板标题栏小图标按钮：带可见的悬停底色；不可用时置灰且不响应悬停/点击。
fn header_button<F>(
    id: impl Into<gpui::ElementId>,
    path: &'static str,
    enabled: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let mut button = div()
        .id(id)
        .size(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(theme::radius_ctrl()));
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::accent_wash())))
            .on_click(on_click);
    } else {
        button = button.cursor_default();
    }
    button.child(widgets::icon(
        path,
        13.,
        if enabled {
            theme::text_muted()
        } else {
            theme::dot_idle()
        },
    ))
}

/// 标题栏文字小按钮（上传 / 下载）：未选中或未连接时置灰且不响应点击。
fn header_text_button<F>(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    enabled: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let mut button = div()
        .id(id)
        .flex_none()
        .px(px(theme::SPACE_1))
        .py(px(theme::SPACE_1))
        .rounded(px(theme::radius_micro()))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .child(label);
    if enabled {
        button = button
            .cursor_pointer()
            .text_color(rgb(theme::text_muted()))
            .hover(|s| {
                s.bg(rgb(theme::accent_wash()))
                    .text_color(rgb(theme::text()))
            })
            .on_click(on_click);
    } else {
        button = button.cursor_default().text_color(rgb(theme::dot_idle()));
    }
    button
}

fn file_row(
    tab_id: u64,
    idx: usize,
    entry: &FileEntry,
    selected: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let (glyph, glyph_color) = if entry.is_dir {
        (icon::FOLDER, theme::orange())
    } else {
        (icon::FILE_TEXT, theme::text_faint())
    };
    // 窄栏两行：文件名独占第一行，大小与修改时间放第二行，避免大小列挤压文件名。
    let mut meta = entry.size.clone();
    if !entry.time.trim().is_empty() {
        meta = format!("{meta} · {}", entry.time);
    }
    div()
        .id(("remote-file-row", idx))
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_1))
        .cursor_pointer()
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .when(selected, |el| el.bg(rgb(theme::accent_wash())))
        .when(!selected, |el| {
            el.hover(|s| s.bg(rgb(theme::accent_wash_soft())))
        })
        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            let modifiers = event.modifiers();
            this.file_clicked(false, idx, event.click_count(), modifiers, cx)
        }))
        // 左键在条目上按下时先打标记，列表空白处清选逻辑据此跳过（Ctrl 多选与双击进入目录不受影响）。
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.mark_remote_row_down()),
        )
        // 右键：选中当前条目（保留 Ctrl 多选集合）并弹出重命名 / 删除 / 下载等菜单
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_remote_file_menu(
                    tab_id,
                    idx,
                    f32::from(event.position.x),
                    f32::from(event.position.y),
                    cx,
                );
            }),
        )
        .child(widgets::icon(glyph, theme::ICON_SM, glyph_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme::text()))
                        .child(entry.name.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(meta),
                ),
        )
        .into_any_element()
}

/// 远程路径面包屑：根目录与每一级目录都支持点击跳转；
/// 单行显示，超长 / 层级过多时横向滚动（滚轮或横向滚动条），不换行、不撑高面板。
fn path_breadcrumb(
    app: &StarsTermAiApp,
    cwd: &str,
    tab_id: u64,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    if cwd.is_empty() {
        return div()
            .flex_1()
            .min_w_0()
            .truncate()
            .child("（未连接）")
            .into_any_element();
    }
    let mut crumbs: Vec<(String, String)> = Vec::new();
    if cwd.starts_with('/') {
        crumbs.push(("/".to_string(), "/".to_string()));
        let mut acc = String::new();
        for seg in cwd.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(seg);
            crumbs.push((seg.to_string(), acc.clone()));
        }
    } else {
        crumbs.push((cwd.to_string(), cwd.to_string()));
    }
    let mut children: Vec<AnyElement> = Vec::new();
    for (i, (label, path)) in crumbs.iter().enumerate() {
        if i > 0 {
            children.push(
                div()
                    .flex_none()
                    .px(px(1.))
                    .text_color(rgb(theme::text_faint()))
                    .child("›")
                    .into_any_element(),
            );
        }
        let target = path.clone();
        let is_last = i + 1 == crumbs.len();
        children.push(
            div()
                .id(("remote-crumb", i))
                .flex_none()
                .px(px(theme::SPACE_1))
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .text_color(rgb(if is_last {
                    theme::text()
                } else {
                    theme::text_muted()
                }))
                .font_weight(if is_last {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .hover(|s| {
                    s.bg(rgb(theme::accent_wash()))
                        .text_color(rgb(theme::accent()))
                })
                .on_click(
                    cx.listener(move |this, _, _, cx| this.jump_remote_path(target.clone(), cx)),
                )
                .child(label.clone())
                .into_any_element(),
        );
    }
    // 路径变化时自动把当前（末级）目录滚到可见位置，深路径一进来就能看到当前目录。
    if *app.remote_crumb_cwd.borrow() != cwd {
        *app.remote_crumb_cwd.borrow_mut() = cwd.to_string();
        if !children.is_empty() {
            app.remote_crumb_scroll.scroll_to_item(children.len() - 1);
        }
    }
    // 关键：滚动容器自身就是 flex_nowrap 行，直接承载面包屑子项，
    // 这样内容的真实宽度才会大于容器宽度，GPUI 才能计算横向 scroll_max 并响应滚轮横向滚动。
    div()
        .id(("remote-breadcrumb-scroll", tab_id))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_nowrap()
        .items_center()
        .gap_x(px(1.))
        .whitespace_nowrap()
        .overflow_x_scroll()
        .track_scroll(&app.remote_crumb_scroll)
        .children(children)
        .into_any_element()
}

/// 面包屑底部的细横向滚动条指示器：仅在内容溢出时显示滑块，随滚动位置移动。
fn crumb_scroll_indicator(app: &StarsTermAiApp) -> impl IntoElement {
    let scroll = app.remote_crumb_scroll.clone();
    gpui::canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _, window, _cx| {
            let max_offset = f32::from(scroll.max_offset().x);
            let viewport = f32::from(scroll.bounds().size.width);
            let track_w = f32::from(bounds.size.width);
            if max_offset <= 0.5 || viewport <= 1. || track_w <= 1. {
                return;
            }
            let content_w = viewport + max_offset;
            let thumb_w = (track_w * viewport / content_w).clamp(16., track_w);
            let offset = (-f32::from(scroll.offset().x)).clamp(0., max_offset);
            let ratio = if max_offset > 0. {
                offset / max_offset
            } else {
                0.
            };
            let thumb_x = f32::from(bounds.origin.x) + (track_w - thumb_w) * ratio;
            let thumb = gpui::Bounds::new(
                gpui::point(px(thumb_x), bounds.origin.y),
                gpui::size(px(thumb_w), bounds.size.height),
            );
            window.paint_quad(gpui::fill(thumb, rgb(theme::text_faint())));
        },
    )
    .absolute()
    .left(px(8.))
    .right(px(8.))
    .bottom(px(1.))
    .h(px(2.))
}

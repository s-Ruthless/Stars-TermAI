//! 配置备份弹窗：导出选项、导入预览（含合并/覆盖选择）与结果/异常提示。
//! 统一复用 dialog::shell，紧凑标题栏与更新弹窗、设置弹窗保持一致的视觉风格。

use std::rc::Rc;

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::app::backup::BackupDialogState;
use crate::backup::{ImportMode, PreparedBackup};
use crate::theme;
use crate::ui::dialog;
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some(state) = app.backup_dialog.clone() else {
        return div().into_any_element();
    };
    match state {
        BackupDialogState::Export { include_secrets } => render_export(app, cx, include_secrets),
        BackupDialogState::Import { prepared, mode } => render_import(app, cx, &prepared, mode),
        BackupDialogState::Notice {
            title,
            message,
            error,
        } => render_notice(app, cx, title, message, error),
    }
}

fn weak_close(cx: &mut Context<StarsTermAiApp>) -> dialog::CloseHandler {
    let weak = cx.weak_entity();
    Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.close_backup_dialog(cx));
    })
}

fn render_export(
    app: &StarsTermAiApp,
    cx: &mut Context<StarsTermAiApp>,
    include_secrets: bool,
) -> AnyElement {
    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            div()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_HEADING))
                .text_color(rgb(theme::text_muted()))
                .child("备份将保存为 JSON 文件，包含以下内容："),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .bg(rgb(theme::bg()))
                .border_1()
                .border_color(rgb(theme::border()))
                .children(
                    [
                        "主机分组与连接配置（地址、端口、用户名、备注）",
                        "AI 接口配置（接口地址、模型名称、API Key）",
                        "全部应用设置（通用、外观、终端、监控、更新等）",
                        "会话恢复布局（仅页签与主机关系，不含终端输出）",
                    ]
                    .into_iter()
                    .map(|line| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(theme::SPACE_2))
                            .text_size(px(theme::TEXT_LABEL))
                            .line_height(px(theme::LINE_HEADING))
                            .text_color(rgb(theme::text_muted()))
                            .child(
                                div()
                                    .size(px(5.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(theme::accent())),
                            )
                            .child(line)
                    }),
                ),
        )
        .child(
            div()
                .id("backup-include-secrets")
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_3))
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .border_1()
                .border_color(rgb(if include_secrets {
                    theme::accent()
                } else {
                    theme::border()
                }))
                .bg(rgb(theme::bg()))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_backup_include_secrets(cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_LABEL))
                                .line_height(px(theme::LINE_LABEL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::text()))
                                .child("同时导出本机加密凭据"),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::text_faint()))
                                .child("包含主机密码与 AI API Key，仍用当前 Windows 用户 DPAPI 加密，文件中没有明文"),
                        ),
                )
                .child(switch(include_secrets)),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child("下一步选择导出文件夹，文件名自动使用 StarsTermAI-Backup-日期-时间.json；同名时自动追加序号。"),
        )
        .into_any_element();

    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "backup-export-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_backup_dialog(cx)),
        ))
        .child(widgets::button(
            "backup-export-confirm",
            "选择目录并导出",
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.confirm_backup_export(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_enter = Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.confirm_backup_export(cx));
    });
    dialog::shell(
        "backup-export-dialog",
        "导出配置",
        Some("备份主机、连接、AI 配置与全部设置".to_string()),
        dialog::DialogSize::Md,
        body,
        footer,
        Some(weak_close(cx)),
        Some(on_enter),
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            compact_header: true,
            header_close_x: true,
            ..Default::default()
        },
        cx,
    )
}

fn render_import(
    app: &StarsTermAiApp,
    cx: &mut Context<StarsTermAiApp>,
    prepared: &PreparedBackup,
    mode: ImportMode,
) -> AnyElement {
    let summary = &prepared.summary;
    let file_name = prepared
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("配置文件")
        .to_string();
    let meta_line = {
        let mut parts = Vec::new();
        if !summary.exported_at.trim().is_empty() {
            parts.push(format!("导出时间 {}", summary.exported_at.trim()));
        }
        if !summary.app_version.trim().is_empty() {
            parts.push(format!("来源版本 v{}", summary.app_version.trim()));
        }
        parts.join(" · ")
    };

    let mut group_lines: Vec<String> = prepared
        .file
        .data
        .groups
        .iter()
        .take(6)
        .map(|g| format!("{}（{} 台主机）", g.name, g.hosts.len()))
        .collect();
    if prepared.file.data.groups.len() > 6 {
        group_lines.push(format!("…等共 {} 个分组", prepared.file.data.groups.len()));
    }
    let groups_preview = if group_lines.is_empty() {
        "不含主机分组".to_string()
    } else {
        group_lines.join("\n")
    };

    let mut info_lines = Vec::new();
    info_lines.push(format!(
        "导出内容：{} 个分组 · {} 台主机 · {} · {}",
        summary.groups,
        summary.hosts,
        if summary.has_ai {
            "含 AI 配置"
        } else {
            "不含 AI 配置"
        },
        if summary.has_workspace {
            "含会话恢复布局"
        } else {
            "不含会话布局"
        },
    ));
    info_lines.push(format!(
        "凭据：{}",
        if summary.encrypted_secrets > 0 {
            format!("包含 {} 项本机 DPAPI 加密凭据", summary.encrypted_secrets)
        } else {
            "未包含密码与 API Key".to_string()
        }
    ));

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .bg(rgb(theme::bg()))
                .border_1()
                .border_color(rgb(theme::border()))
                .child(
                    div()
                        .text_size(px(theme::TEXT_BODY))
                        .line_height(px(theme::LINE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child(file_name),
                )
                .when(!meta_line.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .child(meta_line),
                    )
                })
                .children(info_lines.into_iter().map(|line| {
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_muted()))
                        .child(line)
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child("备份内容预览"),
                )
                .child(
                    div()
                        .p(px(theme::SPACE_3))
                        .rounded(px(theme::radius_ctrl()))
                        .bg(rgb(theme::bg()))
                        .border_1()
                        .border_color(rgb(theme::border()))
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_HEADING))
                        .text_color(rgb(theme::text_muted()))
                        .whitespace_normal()
                        .child(groups_preview),
                ),
        );

    if !prepared.warnings.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .bg(rgb(theme::accent_wash()))
                .border_1()
                .border_color(rgb(theme::accent()))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text()))
                .children(
                    prepared
                        .warnings
                        .iter()
                        .map(|w| div().whitespace_normal().child(format!("• {w}"))),
                ),
        );
    }

    let body = body
        .child(
            div()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text()))
                .child("导入方式"),
        )
        .child(
            div()
                .flex()
                .items_stretch()
                .gap(px(theme::SPACE_2))
                .child(mode_card(
                    "backup-import-mode-merge",
                    ImportMode::Merge,
                    mode,
                    cx,
                ))
                .child(mode_card(
                    "backup-import-mode-overwrite",
                    ImportMode::Overwrite,
                    mode,
                    cx,
                )),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child(match mode {
                    ImportMode::Merge => "合并导入不会删除现有主机或覆盖密码，也不会改动本机界面与运行设置。",
                    ImportMode::Overwrite => "覆盖导入会用备份替换分组、主机、AI 配置与全部设置；当前配置会先自动备份到配置目录。",
                }),
        )
        .into_any_element();

    let confirm_label = match mode {
        ImportMode::Merge => "确认合并导入",
        ImportMode::Overwrite => "确认覆盖导入",
    };
    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "backup-import-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_backup_dialog(cx)),
        ))
        .child(widgets::button(
            "backup-import-confirm",
            confirm_label,
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.confirm_backup_import(cx)),
        ))
        .into_any_element();

    dialog::shell(
        "backup-import-dialog",
        "导入配置",
        Some("确认备份内容并选择导入方式".to_string()),
        dialog::DialogSize::Md,
        body,
        footer,
        Some(weak_close(cx)),
        None,
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            compact_header: true,
            header_close_x: true,
            ..Default::default()
        },
        cx,
    )
}

fn mode_card(
    id: &'static str,
    value: ImportMode,
    current: ImportMode,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let selected = value == current;
    let (desc, danger) = match value {
        ImportMode::Merge => (
            "更新同名分组中地址、端口、用户名一致的主机并新增缺失项，其余现有主机、密码与设置保持不变。",
            false,
        ),
        ImportMode::Overwrite => (
            "整体替换分组、主机、AI 配置与全部设置；备份中没有的凭据在导入后需要重新填写。",
            true,
        ),
    };
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .cursor_pointer()
        .flex()
        .flex_col()
        .gap(px(3.))
        .p(px(theme::SPACE_3))
        .rounded(px(theme::radius_ctrl()))
        .border_1()
        .border_color(rgb(if selected {
            theme::accent()
        } else {
            theme::border()
        }))
        .bg(rgb(if selected {
            theme::accent_wash()
        } else {
            theme::bg()
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.set_import_mode(value, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(radio(selected))
                .child(
                    div()
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if selected {
                            theme::accent()
                        } else {
                            theme::text()
                        }))
                        .child(value.label()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(if danger && selected {
                    theme::red()
                } else {
                    theme::text_faint()
                }))
                .child(desc),
        )
        .into_any_element()
}

fn render_notice(
    app: &StarsTermAiApp,
    cx: &mut Context<StarsTermAiApp>,
    title: String,
    message: String,
    error: bool,
) -> AnyElement {
    let body = div()
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_HEADING))
        .text_color(rgb(if error {
            theme::red()
        } else {
            theme::text_muted()
        }))
        .whitespace_normal()
        .child(message)
        .into_any_element();
    let footer = div()
        .flex()
        .items_center()
        .justify_end()
        .child(widgets::button(
            "backup-notice-ok",
            if error { "知道了" } else { "完成" },
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.close_backup_dialog(cx)),
        ))
        .into_any_element();
    let weak = cx.weak_entity();
    let on_enter = Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.close_backup_dialog(cx));
    });
    dialog::shell(
        "backup-notice-dialog",
        title,
        None,
        dialog::DialogSize::Md,
        body,
        footer,
        Some(weak_close(cx)),
        Some(on_enter),
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            compact_header: true,
            header_close_x: true,
            ..Default::default()
        },
        cx,
    )
}

fn switch(on: bool) -> AnyElement {
    let track = div()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(2.))
        .rounded_full()
        .bg(rgb(if on {
            theme::accent()
        } else {
            theme::bar_track()
        }));
    let knob = div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .bg(rgb(theme::surface()));
    if on {
        track.child(div().flex_1()).child(knob).into_any_element()
    } else {
        track.child(knob).child(div().flex_1()).into_any_element()
    }
}

fn radio(selected: bool) -> AnyElement {
    let outer = div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(if selected {
            theme::accent()
        } else {
            theme::border()
        }));
    if selected {
        outer
            .child(div().size(px(6.)).rounded_full().bg(rgb(theme::accent())))
            .into_any_element()
    } else {
        outer.into_any_element()
    }
}

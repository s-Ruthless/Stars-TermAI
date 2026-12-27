//! 发现新版本弹窗：展示当前版本 / 最新版本与 Release 更新日志，支持立即更新或稍后。

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::dialog;
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some(info) = app.update_dialog.clone() else {
        return div().into_any_element();
    };
    let current = env!("CARGO_PKG_VERSION");
    let notes = if info.notes.trim().is_empty() {
        "本次更新包含问题修复与体验优化。".to_string()
    } else {
        info.notes.trim().to_string()
    };

    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .child(
                    div()
                        .px(px(theme::SPACE_2))
                        .py(px(2.))
                        .rounded(px(theme::radius_micro()))
                        .bg(rgb(theme::neutral_wash()))
                        .text_color(rgb(theme::text_muted()))
                        .child(format!("当前版本 v{current}")),
                )
                .child(
                    div()
                        .text_color(rgb(theme::text_faint()))
                        .child("→"),
                )
                .child(
                    div()
                        .px(px(theme::SPACE_2))
                        .py(px(2.))
                        .rounded(px(theme::radius_micro()))
                        .bg(rgb(theme::accent_wash()))
                        .text_color(rgb(theme::accent()))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("最新版本 v{}", info.version)),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text()))
                .child("更新内容"),
        )
        .child(
            div()
                .id("update-notes")
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .bg(rgb(theme::bg()))
                .border_1()
                .border_color(rgb(theme::border()))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_HEADING))
                .text_color(rgb(theme::text_muted()))
                .whitespace_normal()
                .child(notes),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child("点击「立即更新」后将自动下载安装包、校验 SHA256 并弹出安装进度窗口，无需点击即可自动完成安装并重启到新版本。"),
        )
        .into_any_element();

    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "update-dialog-later",
            "稍后",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_update_dialog(cx)),
        ))
        .child(widgets::button(
            "update-dialog-install",
            "立即更新",
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.confirm_update_dialog(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new({
        let weak = weak.clone();
        move |_w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.close_update_dialog(cx));
        }
    });
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.confirm_update_dialog(cx));
    });

    dialog::shell(
        "update-dialog",
        format!("发现新版本 v{}", info.version),
        Some("检查更新并选择是否立即安装".to_string()),
        dialog::DialogSize::Md,
        body,
        footer,
        Some(on_close),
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

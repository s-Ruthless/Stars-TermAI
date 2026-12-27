//! 审计日志只读查看弹窗：展示最近 200 条记录，支持复制 JSONL/TXT 与导出到本地文件。

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, rgb};

use crate::ai::Decision;
use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::dialog::{self, DialogSize};
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let entries = app.audit.recent(200);
    let rows: Vec<AnyElement> = if entries.is_empty() {
        vec![widgets::empty_state_panel(
            crate::assets::icon::ACTIVITY,
            "暂无审计记录",
            "AI 命令的确认 / 拒绝记录会自动保存在这里",
        )]
    } else {
        entries
            .iter()
            .rev()
            .map(|entry| {
                let color = match entry.decision {
                    Decision::Approved => theme::green(),
                    Decision::Rejected => theme::red(),
                    Decision::Pending => theme::orange(),
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(theme::SPACE_3))
                    .px(px(theme::SPACE_3))
                    .py(px(theme::SPACE_2))
                    .border_b_1()
                    .border_color(rgb(theme::border_soft()))
                    .child(
                        div()
                            .flex_none()
                            .w(px(42.))
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .child(format!("#{}", entry.seq)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(72.))
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_muted()))
                            .child(entry.time.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.))
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(color))
                            .child(entry.decision.label()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(120.))
                            .truncate()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_muted()))
                            .child(entry.host.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text()))
                            .child(entry.action.clone()),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let status_line = app.audit_status.clone().unwrap_or_else(|| {
        format!(
            "共 {} 条记录 · 当前显示最近 {} 条 · 持久化文件：%APPDATA%\\StarsTermAI\\audit.jsonl",
            app.audit.len(),
            entries.len()
        )
    });

    let body = div()
        .flex()
        .flex_col()
        .min_h(px(460.))
        .child(
            div()
                .flex_none()
                .min_w_0()
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_2))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .whitespace_normal()
                .text_color(rgb(theme::text_faint()))
                .child(status_line),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(380.))
                .mx(px(theme::SPACE_3))
                .mb(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .border_1()
                .border_color(rgb(theme::border()))
                .bg(rgb(theme::bg()))
                .overflow_hidden()
                .child(
                    div()
                        .id("audit-dialog-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&app.audit_scroll)
                        .children(rows),
                )
                .child(widgets::scroll_thumb(
                    app.audit_scroll.clone(),
                    widgets::ScrollAxis::Vertical,
                )),
        )
        .into_any_element();

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "audit-copy-txt",
            "复制可读文本",
            Tone::Neutral,
            true,
            cx.listener(|this, _, _, cx| this.copy_audit_log(false, cx)),
        ))
        .child(widgets::button(
            "audit-copy-jsonl",
            "复制 JSONL",
            Tone::Neutral,
            true,
            cx.listener(|this, _, _, cx| this.copy_audit_log(true, cx)),
        ))
        .child(widgets::button(
            "audit-export",
            "导出到文件",
            Tone::Neutral,
            true,
            cx.listener(|this, _, _, cx| this.export_audit_log(cx)),
        ))
        .child(div().flex_1())
        .child(widgets::button(
            "audit-close",
            "关闭",
            Tone::Primary,
            true,
            cx.listener(|this, _, _, cx| this.close_audit_dialog(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.close_audit_dialog(cx));
    });
    dialog::shell(
        "audit-dialog",
        "审计日志",
        Some("AI 命令确认 / 拒绝记录，只读查看".to_string()),
        DialogSize::Lg,
        body,
        footer,
        Some(on_close.clone()),
        Some(on_close),
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            ..Default::default()
        },
        cx,
    )
}

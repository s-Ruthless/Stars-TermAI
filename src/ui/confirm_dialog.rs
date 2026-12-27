//! 通用确认弹窗（删除连接 / 删除分组等不可撤销操作）——走统一 dialog 外壳。

use gpui::{AnyElement, App, ClickEvent, Context, IntoElement, Window, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::dialog;
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some(confirm) = app.confirm.clone() else {
        return div().into_any_element();
    };
    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "confirm-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.cancel_confirm(cx)),
        ))
        .child(danger_button(
            "confirm-ok",
            confirm.confirm_label,
            cx.listener(|this, _, _, cx| this.confirm_ok(cx)),
        ))
        .into_any_element();
    let body = div()
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .text_size(px(theme::TEXT_BODY))
        .line_height(px(theme::LINE_HEADING))
        .text_color(rgb(theme::text_muted()))
        .child(confirm.message.clone())
        .into_any_element();
    // 危险确认：点击遮罩不关闭（on_close = None），必须明确取消或确认；Esc 仍可取消。
    let weak = cx.weak_entity();
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.confirm_ok(cx));
    });
    dialog::shell(
        "confirm",
        confirm.title,
        None,
        dialog::DialogSize::Sm,
        body,
        footer,
        None,
        Some(on_enter),
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            ..Default::default()
        },
        cx,
    )
}

fn danger_button<F>(id: &'static str, label: &'static str, on_click: F) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .whitespace_nowrap()
        .font_weight(gpui::FontWeight::MEDIUM)
        .h(px(32.))
        .px(px(theme::SPACE_3))
        .rounded(px(theme::radius_ctrl()))
        .text_size(px(theme::TEXT_BODY))
        .line_height(px(theme::LINE_BODY))
        .bg(rgb(theme::danger_solid()))
        .border_1()
        .border_color(rgb(theme::danger_solid()))
        .text_color(rgb(theme::inverse_text()))
        .hover(|s| {
            s.bg(rgb(theme::danger_solid_hover()))
                .border_color(rgb(theme::danger_solid_hover()))
        })
        .on_click(on_click)
        .child(label)
}

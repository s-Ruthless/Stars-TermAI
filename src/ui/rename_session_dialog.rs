//! 重命名会话弹窗：单输入框 + 取消 / 保存（页签右键「重命名会话…」）。

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::dialog::{self, DialogSize};
use crate::ui::text_input::field_shell;
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some((_, input)) = app.rename_session.clone() else {
        return div().into_any_element();
    };
    let focus = input.read(cx).handle();
    let error = app.rename_session_error.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            field_shell(("rename-session-field", 0u64), &focus, error.is_some())
                .child(input.clone()),
        )
        .when_some(error, |el, msg| {
            el.child(
                div()
                    .text_size(px(theme::TEXT_LABEL))
                    .line_height(px(theme::LINE_LABEL))
                    .text_color(rgb(theme::red()))
                    .child(msg),
            )
        })
        .into_any_element();

    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "rename-session-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_rename_session(cx)),
        ))
        .child(widgets::button(
            "rename-session-save",
            "保存",
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.submit_rename_session(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new({
        let weak = weak.clone();
        move |_w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.close_rename_session(cx));
        }
    });
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.submit_rename_session(cx));
    });

    dialog::shell(
        "rename-session",
        "重命名会话",
        None,
        DialogSize::Sm,
        body,
        footer,
        Some(on_close),
        Some(on_enter),
        dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            ..Default::default()
        },
        cx,
    )
}

//! 新建文件夹弹窗：本地 / 远程目录均支持，输入名称后创建并刷新对应文件面板。

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::text_input::field_shell;
use crate::ui::widgets::{self, Tone};

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some(dialog) = app.folder_dialog.clone() else {
        return div().into_any_element();
    };
    let focus = dialog.input.read(cx).handle();
    let error = dialog.error.clone();
    let side = if dialog.is_local { "本地" } else { "远程" };
    let cwd = app
        .sessions
        .iter()
        .flat_map(|s| s.terminals.iter())
        .find(|t| t.id == dialog.conn_id)
        .map(|t| {
            if dialog.is_local {
                t.local.cwd.clone()
            } else {
                t.remote.cwd.clone()
            }
        })
        .unwrap_or_default();
    let subtitle = if cwd.is_empty() {
        format!("位置：{side}")
    } else {
        format!("位置：{side} · {cwd}")
    };

    let is_rename = dialog.rename_from.is_some();
    let is_file = dialog.is_file && !is_rename;
    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            field_shell(("new-folder-field", 0u64), &focus, error.is_some())
                .child(dialog.input.clone()),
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
            "new-folder-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_folder_dialog(cx)),
        ))
        .child(widgets::button(
            "new-folder-create",
            if is_rename { "重命名" } else { "创建" },
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.submit_folder_dialog(cx)),
        ))
        .into_any_element();
    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new({
        let weak = weak.clone();
        move |_w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.close_folder_dialog(cx));
        }
    });
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.submit_folder_dialog(cx));
    });
    crate::ui::dialog::shell(
        "new-folder",
        if is_rename {
            "重命名"
        } else if is_file {
            "新建文件"
        } else {
            "新建文件夹"
        },
        (!subtitle.is_empty()).then_some(subtitle),
        crate::ui::dialog::DialogSize::Sm,
        body,
        footer,
        Some(on_close),
        Some(on_enter),
        crate::ui::dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            ..Default::default()
        },
        cx,
    )
}

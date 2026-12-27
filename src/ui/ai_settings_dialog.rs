//! AI 助手设置弹窗：配置 OpenAI 兼容接口地址、模型名与 API Key（DPAPI 加密保存到本地配置）。

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::theme;
use crate::ui::dialog::{self, DialogSize};
use crate::ui::text_input::field_shell;
use crate::ui::widgets::{self, Tone};

fn labeled(
    id: (&'static str, u64),
    label: &'static str,
    hint: &'static str,
    focus: &gpui::FocusHandle,
    invalid: bool,
    input: gpui::Entity<crate::ui::text_input::TextInput>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_1))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_LABEL))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(hint),
                ),
        )
        .child(field_shell(id, focus, invalid).child(input))
}

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let endpoint_focus = app.ai_endpoint_input.read(cx).handle();
    let model_focus = app.ai_model_input.read(cx).handle();
    let key_focus = app.ai_key_input.read(cx).handle();
    let error = app.ai_settings_error.clone();
    let test_status = app.ai_test_status.clone();
    let testing = app.ai_testing;
    let invalid = error.is_some();

    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(labeled(
            ("ai-endpoint-field", 0u64),
            "接口地址",
            "例如 https://api.openai.com/v1",
            &endpoint_focus,
            invalid,
            app.ai_endpoint_input.clone(),
        ))
        .child(labeled(
            ("ai-model-field", 0u64),
            "模型名称",
            "例如 gpt-4o-mini / qwen-plus",
            &model_focus,
            invalid,
            app.ai_model_input.clone(),
        ))
        .child(labeled(
            ("ai-key-field", 0u64),
            "API Key",
            "可留空（本地网关无鉴权时）",
            &key_focus,
            invalid,
            app.ai_key_input.clone(),
        ))
        .when_some(error, |el, msg| {
            el.child(
                div()
                    .text_size(px(theme::TEXT_LABEL))
                    .line_height(px(theme::LINE_LABEL))
                    .text_color(rgb(theme::red()))
                    .child(msg),
            )
        })
        .when_some(test_status, |el, (ok, msg)| {
            el.child(
                div()
                    .text_size(px(theme::TEXT_LABEL))
                    .line_height(px(theme::LINE_LABEL))
                    .text_color(rgb(if ok { theme::green() } else { theme::red() }))
                    .child(msg),
            )
        })
        .into_any_element();

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button(
            "ai-settings-test",
            if testing {
                "测试中…"
            } else {
                "测试连接"
            },
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.test_ai_settings(cx)),
        ))
        .child(div().flex_1())
        .child(widgets::button(
            "ai-settings-cancel",
            "取消",
            Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.close_ai_settings(cx)),
        ))
        .child(widgets::button(
            "ai-settings-save",
            "保存",
            Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.submit_ai_settings(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new({
        let weak = weak.clone();
        move |_w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.close_ai_settings(cx));
        }
    });
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.submit_ai_settings(cx));
    });

    dialog::shell(
        "ai-settings",
        "AI 助手设置",
        Some(
            "OpenAI 兼容的 /chat/completions 接口；Key 经系统 DPAPI 加密后保存在本地配置中"
                .to_string(),
        ),
        DialogSize::Md,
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

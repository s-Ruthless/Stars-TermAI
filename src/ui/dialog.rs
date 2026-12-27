//! 统一弹窗外壳：半透明遮罩 + 居中卡片（标题 / 可滚动内容 / 按钮区）。
//! 所有模态弹窗共用同一套宽度档位、圆角、边框、遮罩与 Esc / Enter / 点击遮罩关闭行为。

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ScrollHandle, Window, div, prelude::*, px, rgb, rgba,
};

use crate::theme;

/// 关闭/触发回调（Esc、遮罩、Enter 触发主按钮时使用）。
pub type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;
/// 遮罩层鼠标移动接管回调（如拖动设置弹窗的背景透明度滑轨）。
pub type MaskMouseMoveHandler = Rc<dyn Fn(&MouseMoveEvent, &mut Window, &mut App)>;
/// 遮罩层鼠标松开接管回调。
pub type MaskMouseUpHandler = Rc<dyn Fn(&MouseUpEvent, &mut Window, &mut App)>;

/// 弹窗宽度档位：只保留三档，避免每个弹窗各写一个宽度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogSize {
    /// 380px：单输入框、危险确认等轻量弹窗。
    Sm,
    /// 560px：AI 设置、粘贴确认等中等表单。
    Md,
    /// 800px：设置中心、审计日志等复杂弹窗。
    Lg,
}

impl DialogSize {
    pub fn width(self) -> f32 {
        match self {
            DialogSize::Sm => 380.,
            DialogSize::Md => 560.,
            DialogSize::Lg => 800.,
        }
    }
}

/// 统一外壳的可选扩展项（默认零值，不影响普通弹窗）。
#[derive(Default, Clone)]
pub struct ShellOptions {
    /// 卡片最小高度（卡片内容自适应时的下限）。
    pub min_height: Option<f32>,
    /// 卡片固定高度（设置中心等所有分类共用一个稳定工作区高度，内容在内部滚动）。
    pub fixed_height: Option<f32>,
    /// 需要在整个遮罩层接管鼠标移动的交互（如设置背景透明度滑轨拖动）。
    pub on_mask_mouse_move: Option<MaskMouseMoveHandler>,
    /// 需要在整个遮罩层接管鼠标松开结束的交互（如设置背景透明度滑轨拖动）。
    pub on_mask_mouse_up: Option<MaskMouseUpHandler>,
    /// 隐藏 shell 自带底部按钮区（内容内部自带底栏时使用，如设置中心）。
    pub hide_footer: bool,
    /// 主体滚动区的 ScrollHandle；提供时叠加全局统一的自绘滚动条指示器。
    pub scroll: Option<ScrollHandle>,
    /// 紧凑标题栏：标题与副标题同一行，缩小顶部高度。
    pub compact_header: bool,
    /// 在标题栏右上角显示 X 关闭按钮。
    pub header_close_x: bool,
}

/// 构造统一弹窗。
///
/// - 宽度只取 `DialogSize` 三档，并限制为窗口 94% 宽度；
/// - `body` 自动放入滚动区，超出高度时纵向滚动；
/// - `on_close = None` 用于危险确认类弹窗：点遮罩不关闭（必须明确点取消/确认），Esc 仍可取消；
/// - `on_enter` 用于 Enter 触发 footer 中第一个 Primary 按钮。
#[allow(clippy::too_many_arguments)]
pub fn shell(
    id: &'static str,
    title: impl Into<gpui::SharedString>,
    subtitle: Option<String>,
    size: DialogSize,
    body: AnyElement,
    footer: AnyElement,
    on_close: Option<CloseHandler>,
    on_enter: Option<CloseHandler>,
    options: ShellOptions,
    _cx: &mut App,
) -> AnyElement {
    let width = size.width();
    let header_close = if options.header_close_x {
        on_close.clone().map(|close| {
            let hover_bg = theme::red_wash();
            let icon_color = theme::text_faint();
            let hover_icon = theme::red();
            div()
                .id(format!("{id}-close-x"))
                .group(format!("{id}-close-x"))
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .flex_none()
                .cursor_pointer()
                .on_click(move |_, window, cx| close(window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(theme::radius_ctrl()))
                        .group_hover(format!("{id}-close-x"), move |s| s.bg(rgb(hover_bg)))
                        .child(
                            gpui::svg()
                                .path(crate::assets::icon::X)
                                .size(px(12.))
                                .flex_none()
                                .text_color(rgb(icon_color))
                                .group_hover(format!("{id}-close-x"), move |s| {
                                    s.text_color(rgb(hover_icon))
                                }),
                        ),
                )
        })
    } else {
        None
    };
    let header = if options.compact_header {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE_3))
            .h(px(44.))
            .px(px(theme::SPACE_4))
            .border_b_1()
            .border_color(rgb(theme::border_soft()))
            .child(
                div()
                    .flex_none()
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child(title.into()),
            )
            .when_some(subtitle, |el, sub| {
                el.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(sub),
                )
            })
            .child(div().flex_1())
            .when_some(header_close, |el, close| el.child(close))
    } else {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(theme::SPACE_4))
            .pt(px(theme::SPACE_4))
            .pb(px(theme::SPACE_3))
            .border_b_1()
            .border_color(rgb(theme::border_soft()))
            .child(
                div()
                    .text_size(px(theme::TEXT_TITLE))
                    .line_height(px(theme::LINE_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child(title.into()),
            )
            .when_some(subtitle, |el, sub| {
                el.child(
                    div()
                        .truncate()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(sub),
                )
            })
    };

    let card = div()
        .id(format!("{id}-card"))
        .w(px(width))
        .max_w(gpui::relative(0.94))
        .max_h(gpui::relative(0.88))
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_card()))
        .when_some(options.fixed_height, |el, h| el.h(px(h)))
        .when_some(options.min_height, |el, min_h| el.min_h(px(min_h)))
        .shadow(theme::shadow_modal())
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id(format!("{id}-body"))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .when(options.fixed_height.is_some(), |el| el.overflow_hidden())
                        .when(options.fixed_height.is_none(), |el| el.overflow_y_scroll())
                        .when_some(options.scroll.clone(), |el, handle| {
                            el.track_scroll(&handle)
                        })
                        .child(body),
                )
                .when_some(options.scroll.clone(), |el, handle| {
                    el.child(crate::ui::widgets::scroll_thumb(
                        handle,
                        crate::ui::widgets::ScrollAxis::Vertical,
                    ))
                }),
        )
        .when(!options.hide_footer, |el| {
            el.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(theme::SPACE_2))
                    .px(px(theme::SPACE_4))
                    .py(px(theme::SPACE_3))
                    .border_t_1()
                    .border_color(rgb(theme::border_soft()))
                    .child(footer),
            )
        });

    let close_click = on_close.clone();
    let close_key = on_close;
    let enter_key = on_enter;
    let mask_move = options.on_mask_mouse_move.clone();
    let mask_up = options.on_mask_mouse_up.clone();
    div()
        .id(format!("{id}-mask"))
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000052))
        .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
            if let Some(handler) = mask_move.as_ref() {
                handler(ev, window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            if let Some(handler) = mask_up.as_ref() {
                handler(ev, window, cx);
            }
        })
        .on_mouse_down(
            MouseButton::Left,
            move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                if let Some(close) = close_click.as_ref() {
                    close(window, cx);
                }
                cx.stop_propagation();
            },
        )
        .on_key_down(
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let key = event.keystroke.key.as_str();
                if key.eq_ignore_ascii_case("escape") {
                    if let Some(close) = close_key.as_ref() {
                        close(window, cx);
                        cx.stop_propagation();
                    }
                } else if (key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return"))
                    && !event.keystroke.modifiers.shift
                    && let Some(enter) = enter_key.as_ref()
                {
                    enter(window, cx);
                    cx.stop_propagation();
                }
            },
        )
        .child(card)
        .into_any_element()
}

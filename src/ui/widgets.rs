//! 通用小组件：图标、按钮、徽标、进度条。所有界面模块共用同一套视觉规范。

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement, SharedString, Stateful,
    Window, div, prelude::*, px, relative, rgb, svg,
};

use crate::model::Level;
use crate::theme;

/// SVG 图标：路径来自内嵌资源，颜色跟随 `text_color`。
pub fn icon(path: &'static str, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// 与 `icon` 相同，但直接接收 RGBA 颜色（用于半透明背景图模式下需要与面板同源透明的图标）。
pub fn icon_rgba(path: &'static str, size: f32, color: gpui::Rgba) -> impl IntoElement {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// 主操作：靛蓝实底白字
    Primary,
    /// 次操作：白底细描边
    Neutral,
    /// 幽灵按钮：透明底，悬停才出现底色
    Ghost,
}

/// 按钮外壳（不含内容），统一尺寸、圆角、配色与悬停。
fn button_shell(id: impl Into<ElementId>, tone: Tone, small: bool) -> Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(theme::SPACE_1))
        .flex_none()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(small, |el| {
            el.h(px(28.))
                .px(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
        })
        .when(!small, |el| {
            el.h(px(32.))
                .px(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
        });

    match tone {
        Tone::Primary => base
            .bg(rgb(theme::accent()))
            .border_1()
            .border_color(rgb(theme::accent()))
            .text_color(rgb(theme::on_accent()))
            .hover(|s| {
                s.bg(rgb(theme::accent_hover()))
                    .border_color(rgb(theme::accent_hover()))
            }),
        Tone::Neutral => base
            .bg(rgb(theme::surface()))
            .border_1()
            .border_color(rgb(theme::border()))
            .text_color(rgb(theme::text()))
            .hover(|s| s.bg(rgb(theme::bg()))),
        Tone::Ghost => base
            .bg(theme::tint(theme::surface(), 0x00))
            .border_1()
            .border_color(theme::tint(theme::border(), 0x00))
            .text_color(rgb(theme::text_muted()))
            .hover(|s| s.bg(rgb(theme::bg())).text_color(rgb(theme::text()))),
    }
}

/// 纯文字按钮。
pub fn button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tone: Tone,
    small: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    button_shell(id, tone, small)
        .on_click(on_click)
        .child(label.into())
}

/// 置灰禁用按钮：与 `button` 相同尺寸与圆角，灰底淡字、无 hover / 点击响应。
pub fn button_disabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    small: bool,
) -> Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(theme::SPACE_1))
        .flex_none()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .bg(rgb(theme::neutral_wash()))
        .border_1()
        .border_color(rgb(theme::border_soft()))
        .text_color(rgb(theme::text_faint()));
    let base = if small {
        base.h(px(28.))
            .px(px(theme::SPACE_3))
            .rounded(px(theme::radius_ctrl()))
            .text_size(px(theme::TEXT_LABEL))
            .line_height(px(theme::LINE_LABEL))
    } else {
        base.h(px(32.))
            .px(px(theme::SPACE_3))
            .rounded(px(theme::radius_ctrl()))
            .text_size(px(theme::TEXT_BODY))
            .line_height(px(theme::LINE_BODY))
    };
    base.child(label.into())
}

/// 图标 + 文字按钮。`full = true` 时撑满父容器宽度（如「新建会话」）。
pub fn button_with_icon<F>(
    id: impl Into<ElementId>,
    icon_spec: (&'static str, u32),
    label: impl Into<SharedString>,
    tone: Tone,
    small: bool,
    full: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let (icon_path, icon_color) = icon_spec;
    button_shell(id, tone, small)
        .when(full, |el| el.w_full())
        .on_click(on_click)
        .child(icon(icon_path, theme::ICON_MD, icon_color))
        .child(label.into())
}

/// 只有图标的小方按钮（关闭标签、刷新等）。
pub fn icon_button<F>(
    id: impl Into<ElementId>,
    path: &'static str,
    glyph: f32,
    color: u32,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .flex_none()
        .rounded(px(theme::radius_ctrl()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::bg())))
        .on_click(on_click)
        .child(icon(path, glyph, color))
}

/// 胶囊状态徽标：运行中（绿） / 已停止（灰）。
pub fn badge(text: impl Into<SharedString>, active: bool) -> impl IntoElement {
    div()
        .flex_none()
        .whitespace_nowrap()
        .px(px(theme::SPACE_2))
        .py(px(2.))
        .rounded_full()
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .when(active, |el| {
            el.bg(rgb(theme::green_wash()))
                .text_color(rgb(theme::green()))
        })
        .when(!active, |el| {
            el.bg(rgb(theme::neutral_wash()))
                .text_color(rgb(theme::text_faint()))
        })
        .child(text.into())
}

/// 统一提示气泡胶囊：仅样式，不含定位。调用方用 `tooltip_at` 或自行包裹锚点。
pub fn tooltip(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px(px(theme::SPACE_2))
        .py(px(theme::SPACE_1))
        .rounded(px(theme::radius_micro()))
        .bg(rgb(theme::tooltip_bg()))
        .font(theme::ui_font())
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .text_color(rgb(theme::tooltip_text()))
        .whitespace_nowrap()
        .shadow(theme::shadow_pop())
        .child(text.into())
}

/// 绝对定位提示气泡：`center_y` 为相对容器顶部的中心像素，`right_offset` 为距容器右缘距离。
pub fn tooltip_at(
    text: impl Into<SharedString>,
    center_y: f32,
    right_offset: f32,
) -> impl IntoElement {
    const TIP_H: f32 = 26.;
    div()
        .absolute()
        .top(px(center_y - TIP_H / 2.))
        .right(px(right_offset))
        .child(tooltip(text))
}

/// 统一空态：左对齐灰色小字，可嵌在列表/面板中。
pub fn empty_state(text: impl Into<SharedString>) -> AnyElement {
    div()
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_3))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .text_color(rgb(theme::text_muted()))
        .whitespace_normal()
        .child(text.into())
        .into_any_element()
}

/// 面板级统一空态：图标 + 主文案 + 次级提示，并带最小高度避免切换时高度抖动。
pub fn empty_state_panel(
    glyph: &'static str,
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
) -> AnyElement {
    div()
        .flex_1()
        .w_full()
        .min_h(px(140.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_5))
        .py(px(theme::SPACE_5))
        .text_center()
        .child(
            div()
                .size(px(42.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius_card()))
                .bg(rgb(theme::accent_wash()))
                .child(icon(glyph, theme::ICON_LG, theme::accent())),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::text()))
                .child(title.into()),
        )
        .child(
            div()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_muted()))
                .child(desc.into()),
        )
        .into_any_element()
}

pub type RetryHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// 统一错误态：红色错误说明，可选重试按钮。
pub fn error_state(
    text: impl Into<SharedString>,
    retry: Option<(&'static str, RetryHandler)>,
) -> AnyElement {
    let mut root = div()
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_3))
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .text_color(rgb(theme::red()))
        .whitespace_normal()
        .child(text.into());
    if let Some((label, on_click)) = retry {
        root = root.child(button(
            "retry",
            label,
            Tone::Neutral,
            true,
            move |ev, w, cx| on_click(ev, w, cx),
        ));
    }
    root.into_any_element()
}

/// 细进度条：percent 0–100，level 决定填充色。
/// `flex = true` 用于指标卡（撑满剩余宽度），否则固定宽度（用于表格使用率列，由外层限宽）。
/// 0% 不绘制填充，100% 使用完成色（绿色）。
pub fn progress_bar(percent: u8, level: Level, flex: bool) -> impl IntoElement {
    let pct = percent.min(100);
    let color = match level {
        Level::Normal => theme::accent(),
        Level::Warn => theme::orange(),
        Level::Danger => theme::red(),
    };
    let ratio = pct as f32 / 100.;
    let fill_color = if pct >= 100 { theme::green() } else { color };
    div()
        .h(px(6.))
        .rounded_full()
        .bg(rgb(theme::bar_track()))
        .overflow_hidden()
        .when(flex, |el| el.flex_1().min_w_0())
        .when(!flex, |el| el.w_full())
        .when(ratio > 0., |el| {
            el.child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(rgb(fill_color))
                    .w(relative(ratio)),
            )
        })
}

/// 自绘滚动滑块的方向。
#[derive(Clone, Copy)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
}

/// 统一观感的滚动条指示器：轨道透明，只在内容溢出时绘制细圆角滑块。
///
/// 放在滚动容器**外侧**的 `relative` 父容器里（与滚动区同级、最后绘制），
/// 只读取 [`gpui::ScrollHandle`] 的偏移/视口/最大偏移做指示，不接管滚动逻辑与鼠标事件。
pub fn scroll_thumb(scroll: gpui::ScrollHandle, axis: ScrollAxis) -> impl IntoElement {
    scroll_thumb_styled(
        scroll,
        axis,
        theme::border(),
        theme::SCROLLBAR_WIDTH,
        theme::SCROLLBAR_RADIUS,
    )
}

/// 更醒目的滚动滑块（终端底部横向滚动条）：加粗并使用对比更高的前景色。
pub fn scroll_thumb_strong(scroll: gpui::ScrollHandle, axis: ScrollAxis) -> impl IntoElement {
    scroll_thumb_styled(
        scroll,
        axis,
        theme::text_faint(),
        theme::SCROLLBAR_STRONG_WIDTH,
        theme::SCROLLBAR_STRONG_WIDTH / 2.0,
    )
}

fn scroll_thumb_styled(
    scroll: gpui::ScrollHandle,
    axis: ScrollAxis,
    color: u32,
    width: f32,
    radius: f32,
) -> impl IntoElement {
    let thickness = width;
    let indicator = gpui::canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _, window, _cx| {
            let (max_offset, viewport, track_len) = match axis {
                ScrollAxis::Vertical => (
                    f32::from(scroll.max_offset().y),
                    f32::from(scroll.bounds().size.height),
                    f32::from(bounds.size.height),
                ),
                ScrollAxis::Horizontal => (
                    f32::from(scroll.max_offset().x),
                    f32::from(scroll.bounds().size.width),
                    f32::from(bounds.size.width),
                ),
            };
            if max_offset <= 0.5 || viewport <= 1. || track_len <= 1. {
                return;
            }
            let content = viewport + max_offset;
            let thumb_len = (track_len * viewport / content)
                .clamp(theme::SCROLLBAR_MIN_THUMB.min(track_len), track_len);
            let offset = match axis {
                ScrollAxis::Vertical => -f32::from(scroll.offset().y),
                ScrollAxis::Horizontal => -f32::from(scroll.offset().x),
            }
            .clamp(0., max_offset);
            let travel = (track_len - thumb_len).max(0.);
            let pos = if max_offset > 0. {
                travel * (offset / max_offset)
            } else {
                0.
            };
            let origin = match axis {
                ScrollAxis::Vertical => gpui::point(bounds.origin.x, bounds.origin.y + px(pos)),
                ScrollAxis::Horizontal => gpui::point(bounds.origin.x + px(pos), bounds.origin.y),
            };
            let size = match axis {
                ScrollAxis::Vertical => gpui::size(px(thickness), px(thumb_len)),
                ScrollAxis::Horizontal => gpui::size(px(thumb_len), px(thickness)),
            };
            let quad = gpui::fill(gpui::Bounds::new(origin, size), rgb(color))
                .corner_radii(gpui::Corners::all(px(radius)));
            window.paint_quad(quad);
        },
    );
    match axis {
        ScrollAxis::Vertical => div()
            .absolute()
            .top(px(theme::SCROLLBAR_INSET))
            .bottom(px(theme::SCROLLBAR_INSET))
            .right(px(theme::SCROLLBAR_INSET))
            .w(px(width))
            .child(indicator),
        ScrollAxis::Horizontal => div()
            .absolute()
            .left(px(theme::SCROLLBAR_INSET))
            .right(px(theme::SCROLLBAR_INSET))
            .bottom(px(theme::SCROLLBAR_INSET))
            .h(px(width))
            .child(indicator),
    }
}

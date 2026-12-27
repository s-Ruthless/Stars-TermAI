//! 顶部标题栏：自定义标题栏（应用标识 + 副标题）与窗口三键（最小化 / 最大化·还原 / 关闭）。
//!
//! 三键走客户端点击 + 自绘提示：悬停高亮是按钮正中一块 26 × 26 的圆角方色块，
//! 不铺满整格；最大化与向下还原用 Win32 ShowWindowAsync 单一路径切换。

use std::time::Duration;

use gpui::{
    App, Context, FontWeight, IntoElement, Window, WindowControlArea, div, prelude::*, px, rgb,
    rgba,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::config::ThemeMode;
use crate::theme;
use crate::ui::logo;

/// 右上角三个标题栏按钮。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptionButton {
    Theme,
    Min,
    Max,
    Close,
}

impl CaptionButton {
    /// 单个按钮格子的宽度。
    const CELL_W: f32 = 40.;

    /// 按钮中心到窗口右边缘的距离（三键从右到左：关闭、最大化、最小化）。
    fn center_from_right(self) -> f32 {
        match self {
            CaptionButton::Close => Self::CELL_W * 0.5,
            CaptionButton::Max => Self::CELL_W * 1.5,
            CaptionButton::Min => Self::CELL_W * 2.5,
            CaptionButton::Theme => Self::CELL_W * 3.5,
        }
    }

    pub fn tip(self, maximized: bool) -> &'static str {
        match self {
            CaptionButton::Theme => {
                if theme::is_dark() {
                    "日间模式"
                } else {
                    "夜间模式"
                }
            }
            CaptionButton::Min => "最小化",
            CaptionButton::Max => {
                if maximized {
                    "向下还原"
                } else {
                    "最大化"
                }
            }
            CaptionButton::Close => "关闭",
        }
    }
}

/// 标题栏高度（与 Ops-Tools 顶栏一致）
const TITLEBAR_H: f32 = 38.;
/// 左上角 Logo 容器尺寸（与 Ops-Tools 顶栏 Logo 大小一致）
const LOGO_SIZE: f32 = 24.;

pub fn render(
    _app: &StarsTermAiApp,
    maximized: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    div()
        .relative()
        .flex()
        .items_center()
        .h(px(TITLEBAR_H))
        .flex_none()
        .bg(theme::panel_bg(0xDB))
        .border_b_1()
        .border_color(rgb(theme::border()))
        .child(
            div()
                .id("title-drag")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                // 左侧留白与下方主体内容区（app.rs 中 body 的 pl 12）一致，Logo 左缘与主机列表卡片左缘对齐。
                .pl(px(theme::SPACE_3))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    // 彩色渐变 Logo 直接由同源 logo.svg 按当前 DPI 以物理像素 1:1 栅格化绘制，
                    // 不做位图缩放插值；24 × 24 容器尺寸与 Ops-Tools 顶栏 Logo 保持一致。
                    div()
                        .size(px(LOGO_SIZE))
                        .flex_none()
                        .child(logo::titlebar_logo()),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_TITLE))
                        .line_height(px(theme::LINE_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child("Stars TermAI"),
                )
                .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::border())))
                .child(
                    div()
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_LABEL))
                        .text_color(rgb(theme::text_faint()))
                        .child("智能运维终端"),
                ),
        )
        .child(theme_toggle_button(cx))
        // 与「智能运维终端」左侧竖线保持完全一致：1px、14px 高、theme::border()。
        .child(
            div()
                .flex_none()
                .w(px(1.))
                .h(px(14.))
                .bg(rgb(theme::border())),
        )
        .child(window_button(
            "win-min",
            icon::MINUS,
            CaptionButton::Min,
            false,
            |window, _| window.minimize_window(),
            cx,
        ))
        .child(window_button(
            "win-max",
            if maximized {
                icon::RESTORE
            } else {
                icon::SQUARE
            },
            CaptionButton::Max,
            false,
            |window, _| toggle_maximize_window(window),
            cx,
        ))
        .child(window_button(
            "win-close",
            icon::X,
            CaptionButton::Close,
            true,
            |window, _| window.remove_window(),
            cx,
        ))
}

/// 标题栏非关闭按钮（主题切换 / 最小化 / 最大化）统一的悬停填充色。
pub fn caption_hover_bg() -> gpui::Rgba {
    if theme::is_dark() {
        rgba(0xFFFFFF3A)
    } else {
        rgba(0x0F172A24)
    }
}

/// 标题栏日间/夜间主题切换按钮：当前为深色时显示太阳（切到日间），浅色时显示月亮（切到夜间）。
fn theme_toggle_button(cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let dark = theme::is_dark();
    let icon_path = if dark { icon::SUN } else { icon::MOON };
    let icon_color = theme::text_muted();
    let hover_icon = theme::text();
    let hover_bg = caption_hover_bg();

    div()
        .id("theme-toggle")
        .group("theme-toggle")
        .flex()
        .items_center()
        .justify_center()
        .w(px(CaptionButton::CELL_W))
        .h_full()
        .cursor_pointer()
        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
            this.set_caption_hover(CaptionButton::Theme, *hovered, cx);
        }))
        .on_click(cx.listener(|this, _, _, cx| {
            this.clear_caption_tip(cx);
            let next = if theme::is_dark() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            this.change_settings(cx, |s| s.theme_mode = next);
        }))
        .child(
            div()
                .size(px(24.))
                .rounded(px(theme::radius_ctrl()))
                .flex()
                .items_center()
                .justify_center()
                .group_hover("theme-toggle", move |style| style.bg(hover_bg))
                .child(
                    gpui::svg()
                        .path(icon_path)
                        .size(px(14.))
                        .flex_none()
                        .text_color(rgb(icon_color))
                        .group_hover("theme-toggle", move |style| {
                            style.text_color(rgb(hover_icon))
                        }),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn window_button<F>(
    id: &'static str,
    icon_path: &'static str,
    button: CaptionButton,
    close: bool,
    on_click: F,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement
where
    F: Fn(&mut Window, &mut App) + 'static,
{
    let hover_bg = if close {
        theme::tint(theme::red_wash(), 0xFF)
    } else {
        caption_hover_bg()
    };
    let icon_color = theme::text_muted();
    let hover_icon = if close { theme::red() } else { theme::text() };

    div()
        .id(id)
        .group(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(CaptionButton::CELL_W))
        .h_full()
        .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
            this.set_caption_hover(button, *hovered, cx);
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.clear_caption_tip(cx);
            on_click(window, cx);
        }))
        .child(
            div()
                .size(px(24.))
                .rounded(px(theme::radius_ctrl()))
                .flex()
                .items_center()
                .justify_center()
                .group_hover(id, move |style| style.bg(hover_bg))
                .child(
                    gpui::svg()
                        .path(icon_path)
                        .size(px(13.))
                        .flex_none()
                        .text_color(rgb(icon_color))
                        .group_hover(id, move |style| style.text_color(rgb(hover_icon))),
                ),
        )
}

/// 标题栏按钮的自绘提示气泡：深色圆角胶囊 + 白字 + 轻投影，悬在对应按钮正下方。
pub fn render_tip(button: CaptionButton, maximized: bool) -> impl IntoElement {
    // 用一个 240px 宽的透明锚点做水平居中：锚点右缘距窗口右缘 right_offset 时，
    // 锚点中心距窗口右缘 = ANCHOR_W/2 + right_offset，令其等于按钮中心距右缘。
    const ANCHOR_W: f32 = 240.0;
    let right_offset = button.center_from_right() - ANCHOR_W / 2.0;
    div()
        .absolute()
        .top(px(TITLEBAR_H + 4.))
        .right(px(right_offset))
        .w(px(ANCHOR_W))
        .flex()
        .justify_center()
        .child(crate::ui::widgets::tooltip(button.tip(maximized)))
}

/// 让 app 侧在悬停 350ms 后弹出提示气泡（与 Ops-Tools 一致的防抖策略）。
pub fn schedule_tip_delay(cx: &mut Context<StarsTermAiApp>, seq: u64, button: CaptionButton) {
    cx.spawn(async move |this, cx| {
        let _ = cx
            .background_executor()
            .timer(Duration::from_millis(350))
            .await;
        this.update(cx, |this, cx| {
            this.show_caption_tip_if(seq, button, cx);
        })
        .ok();
    })
    .detach();
}

/// 最大化 / 向下还原切换：GPUI 的 `zoom_window()` 只发 SW_MAXIMIZE、没有还原入口，
/// 这里直接用 Win32 的 ShowWindowAsync 按当前状态在 SW_MAXIMIZE / SW_RESTORE 间切换。
#[cfg(windows)]
fn toggle_maximize_window(window: &mut Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const SW_MAXIMIZE: i32 = 3;
    const SW_RESTORE: i32 = 9;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindowAsync(hwnd: *mut std::ffi::c_void, cmd_show: i32) -> i32;
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let cmd = if window.is_maximized() {
        SW_RESTORE
    } else {
        SW_MAXIMIZE
    };
    let hwnd = win32.hwnd.get() as *mut std::ffi::c_void;
    unsafe {
        ShowWindowAsync(hwnd, cmd);
    }
}

#[cfg(not(windows))]
fn toggle_maximize_window(window: &mut Window) {
    window.zoom_window();
}

//! 主区顶部单行会话标签栏：浅蓝底条 + 白色激活页签（顶部圆角 + 底部两侧内凹弧脚）。
//! 页签按会话平铺（一个会话一个页签），宽度随会话名自适应（120–220px，等高、不随激活态缩放），每个页签只显示会话名称；
//! 激活背景是一块独立的白色形状层，切换页签时用弹簧动画在槽位之间平滑滑动。
//! 最左侧第一个页签的左侧弧脚由视口裁掉（不出现左弧度）。末尾「＋」基于当前会话的服务器新建会话并打开新终端。

use gpui::{
    AnimationExt, AnyElement, Context, IntoElement, MouseButton, MouseDownEvent, ScrollDelta,
    ScrollEvent, SpringAnimation, SpringConfig, div, prelude::*, px, rgb,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::model::{ConnState, Session};
use crate::theme;
use crate::ui::widgets;

/// 页签条总高度（紧凑）；左侧主机卡片与右侧图标卡片顶部标题栏共用同一高度。
pub(crate) const TAB_BAR_H: f32 = 34.;
/// 页签主体高度（所有页签等高，激活态不改变尺寸，避免点击时放大缩小）
const TAB_H: f32 = 34.;
/// 激活页签顶部圆角
const TAB_RADIUS: f32 = 8.;
/// 页签宽度自适应范围：短名称紧凑，长名称加宽但不抢占整条页签栏。
const TAB_MIN_W: f32 = 120.;
const TAB_MAX_W: f32 = 220.;
/// 相邻页签槽位间距（弧脚伸进间距里，不遮挡相邻页签）
pub(crate) const TAB_GAP: f32 = 10.;
/// 激活页签底部两侧弧脚尺寸
const TAIL: f32 = 8.;

/// 按会话名估算页签宽度（ASCII 约 7.8px/字符，中文按 14px/字，预留状态点、关闭按钮与内边距）。
pub(crate) fn tab_width(name: &str) -> f32 {
    let text_w: f32 = name
        .chars()
        .map(|ch| if ch.is_ascii() { 7.8 } else { 14.0 })
        .sum();
    (76.0 + text_w).clamp(TAB_MIN_W, TAB_MAX_W)
}

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let has_sessions = !app.sessions.is_empty();
    // 先算出当前激活会话在会话页签中的序号（用于滑动背景定位）。
    let active_idx = app
        .sessions
        .iter()
        .position(|session| session.id == app.active_session)
        .unwrap_or(0);
    let widths: Vec<f32> = app
        .sessions
        .iter()
        .map(|session| tab_width(&session.name))
        .collect();
    let active_w = widths.get(active_idx).copied().unwrap_or(TAB_MIN_W);

    let items: Vec<AnyElement> = app
        .sessions
        .iter()
        .zip(widths.iter())
        .map(|(session, width)| session_tab(session, *width, cx).into_any_element())
        .collect();

    let total_w: f32 = widths.iter().map(|w| w + TAB_GAP).sum();
    let viewport_w = app.tab_viewport_w.max(0.);
    let max_scroll = (total_w - viewport_w).max(0.);
    let scroll_x = app.tab_scroll_x.clamp(0., max_scroll);

    // 激活背景层目标位置：左侧弧脚在槽位左边 TAIL 处；第一个槽位目标为负值，
    // 会被视口裁掉弧脚，所以最左侧页签左侧没有弧度。
    let offset_before: f32 = widths.iter().take(active_idx).map(|w| w + TAB_GAP).sum();
    let target_left = px(offset_before - TAIL);
    let active_bg = div()
        .absolute()
        // 页签从卡片最顶边开始（不再在顶部留一条蓝边），激活页签与卡片顶部平齐。
        .top(px(0.))
        .left(target_left)
        .w(px(active_w + TAIL * 2.))
        .h(px(TAB_H))
        .flex()
        .items_end()
        .child(widgets::icon_rgba(
            icon::TAB_TAIL_LEFT,
            TAIL,
            theme::tab_active_bg(),
        ))
        .child(
            div()
                .flex_none()
                .w(px(active_w))
                .h(px(TAB_H))
                .flex_none()
                .bg(theme::tab_active_bg())
                .rounded_t(px(TAB_RADIUS))
                // 第一个页签紧贴卡片左上角：白底左上角使用与卡片一致的圆角，
                // 不再叠加方形补丁，避免背景图模式下出现直角白块。
                .when(active_idx == 0, |el| {
                    el.rounded_tl(px(theme::radius_card()))
                }),
        )
        .child(widgets::icon_rgba(
            icon::TAB_TAIL_RIGHT,
            TAIL,
            theme::tab_active_bg(),
        ))
        .with_spring(
            "tab-active-bg",
            SpringAnimation::new(SpringConfig::new(420., 41., 1.))
                .to(target_left)
                .from(target_left),
            |el, left| el.left(left),
        );

    // 视口宽度变化（拖拽左右栏 / 展开收起右侧面板 / 缩放窗口）时记录实际宽度，
    // 只在宽度真正变化时更新并重新保证活动页签可见。
    let weak = cx.weak_entity();
    let viewport_prepaint = move |bounds: Vec<gpui::Bounds<gpui::Pixels>>,
                                  _window: &mut gpui::Window,
                                  cx: &mut gpui::App| {
        let Some(viewport) = bounds.first() else {
            return;
        };
        let width = f32::from(viewport.size.width);
        if width <= 0.0 {
            return;
        }
        let _ = weak.update(cx, |this, cx| {
            this.set_tab_viewport_width(width, cx);
        });
    };

    let viewport = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .on_children_prepainted(viewport_prepaint)
        .id("tabs-viewport")
        // 鼠标滚轮 / Shift+滚轮统一转成横向滚动，浏览溢出页签。
        .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            let (dx, dy) = match event.delta {
                ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
                ScrollDelta::Lines(delta) => (delta.x * 36.0, delta.y * 36.0),
            };
            let delta = if dx.abs() > dy.abs() { -dx } else { -dy };
            if delta.abs() > 0.01 {
                this.scroll_tabs_by(delta, cx);
            }
            cx.stop_propagation();
        }))
        // 页签条空白处右键：对当前会话打开页签菜单
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let Some((sid, cid)) = this.session().map(|s| (s.id, s.active_terminal)) else {
                    return;
                };
                this.open_tab_menu(
                    sid,
                    cid,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    cx,
                );
            }),
        )
        // 滚动内容层：页签与激活背景一起平移，active_bg 的 target_left 仍按内容坐标计算，
        // 不额外叠加 scroll_x，滚动后不会错位。
        .child(
            div()
                .relative()
                .h_full()
                .flex()
                .items_end()
                .left(px(-scroll_x))
                .when(has_sessions, |el| el.child(active_bg))
                .children(items),
        );

    // 固定操作区：「＋」放在滚动视口之外，页签再多也始终可见、可点击。
    let actions = div()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .pr(px(theme::SPACE_1))
        .when(has_sessions, |el| {
            el.child(
                div()
                    .id("session-new")
                    .group("session-new")
                    .mx(px(2.))
                    .size(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.set_session_new_hover(*hovered, cx);
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_session_new_tip(cx);
                        this.new_session(window, cx);
                    }))
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::radius_ctrl()))
                            .group_hover("session-new", |s| {
                                s.bg(crate::ui::titlebar::caption_hover_bg())
                            })
                            .child(
                                gpui::svg()
                                    .path(icon::PLUS)
                                    .size(px(theme::ICON_MD))
                                    .flex_none()
                                    .text_color(rgb(theme::text_muted()))
                                    .group_hover("session-new", |s| {
                                        s.text_color(rgb(theme::text()))
                                    }),
                            ),
                    ),
            )
        });

    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(TAB_BAR_H))
        .bg(theme::panel_header_bg())
        .rounded_t(px((theme::radius_card() - 1.).max(0.)))
        .child(viewport)
        .child(actions)
}

/// 页签栏「＋」的悬停提示气泡：按中间卡片右缘与右侧导航栏宽度换算到窗口右侧定位。
pub fn render_new_session_tip(panel_width: Option<f32>) -> impl IntoElement {
    const ANCHOR_W: f32 = 240.0;
    const TITLEBAR_H: f32 = 38.0;
    const DOCK_SIDE: f32 = 12.0;
    const RAIL_W: f32 = 52.0;
    let right_dock_w = DOCK_SIDE + RAIL_W + panel_width.map(|w| w + theme::SPACE_3).unwrap_or(0.);
    // 中间卡片右缘到窗口右缘 = 右侧 dock 宽度 + 中间行 pr(SPACE_3)。
    // 「＋」中心距卡片右缘 = actions pr(4) + mx(2) + 按钮半径(13)。
    let center_from_right = right_dock_w + theme::SPACE_3 + theme::SPACE_1 + 2.0 + 13.0;
    let right_offset = center_from_right - ANCHOR_W / 2.0;
    div()
        .absolute()
        .top(px(TITLEBAR_H + theme::SPACE_3 + TAB_BAR_H + 4.0))
        .right(px(right_offset))
        .w(px(ANCHOR_W))
        .flex()
        .justify_center()
        .child(widgets::tooltip("新会话"))
}

/// 悬停 350ms 后显示「新会话」提示，与标题栏按钮提示节奏一致。
pub fn schedule_new_session_tip_delay(cx: &mut Context<StarsTermAiApp>, seq: u64) {
    cx.spawn(async move |this, cx| {
        let _ = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(350))
            .await;
        this.update(cx, |this, cx| this.show_session_new_tip_if(seq, cx))
            .ok();
    })
    .detach();
}

/// 会话页签：一个会话一个页签，只显示会话名称；状态点反映该会话当前终端，× 关闭整个会话。
fn session_tab(
    session: &Session,
    width: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let sid = session.id;
    let conn_id = session.active_terminal;
    let dot_color = match session.active_conn().map(|c| c.state) {
        Some(ConnState::Connected) => theme::green(),
        Some(ConnState::Connecting) => theme::orange(),
        _ => theme::dot_idle(),
    };

    div()
        .id(("session-tab", sid))
        .w(px(width))
        .h(px(TAB_H))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .mr(px(TAB_GAP))
        .px(px(theme::SPACE_3))
        .rounded_t(px(TAB_RADIUS))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|s| s.bg(theme::tint(theme::surface(), 0x55)))
        .on_click(cx.listener(move |this, _, _, cx| this.select_session(sid, cx)))
        // 鼠标中键关闭页签
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_session(sid, cx);
            }),
        )
        // 页签右键菜单：新建会话 / 断开当前终端 / 重命名 / 复制 / 关闭会话
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_tab_menu(
                    sid,
                    conn_id,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    cx,
                );
            }),
        )
        .child(
            div()
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(rgb(dot_color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(theme::text()))
                .child(session.name.clone()),
        )
        .child(
            div()
                .id(("session-close", sid))
                .group(format!("session-close-{sid}"))
                .size(px(20.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .group_hover(format!("session-close-{sid}"), |s| {
                    s.bg(rgb(theme::red_wash()))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.close_session(sid, cx)))
                .child(
                    gpui::svg()
                        .path(icon::X)
                        .size(px(theme::ICON_SM))
                        .flex_none()
                        .text_color(rgb(theme::tab_text_muted()))
                        .group_hover(format!("session-close-{sid}"), |s| {
                            s.text_color(rgb(theme::red()))
                        }),
                ),
        )
}

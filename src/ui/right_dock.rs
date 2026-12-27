//! 窗口最右侧竖向导航栏 + 展开面板容器。
//! 导航栏常驻：顶部三个中性图标入口（AI 助手 / 状态监控 / 文件管理），最下方为通用设置入口，
//! 只显示图标，鼠标悬停出提示气泡。点击图标在导航栏左侧展开对应面板，再点一次收起；默认全部收起。
//! 展开面板宽度可由用户拖拽卡片左缘调整（默认 300）。

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::model::{RightPanel, TerminalConn};
use crate::theme;
use crate::ui;
use crate::ui::widgets;

/// 导航栏宽度
const RAIL_W: f32 = 52.;
/// 导航栏卡片与窗口右边缘 / 底边缘的留白
const DOCK_SIDE: f32 = 12.;
const DOCK_BOTTOM: f32 = 12.;
/// 导航栏卡片与标题栏下沿之间的顶部留白（与 app.rs 中 right_dock 的 pt 保持一致）
pub(crate) const DOCK_TOP: f32 = 12.;
/// 导航栏顶部内边距
const RAIL_PT: f32 = 8.;
/// 图标按钮尺寸
const TILE_SIZE: f32 = 34.;
/// 图标之间的间距
const TILE_GAP: f32 = 8.;
/// 标题栏高度（提示气泡纵向定位基准）
const TITLEBAR_H: f32 = 38.;
/// 状态栏高度（底部提示气泡纵向定位需要把状态栏计入）。
const STATUS_BAR_H: f32 = 30.;
/// 提示气泡高度（用于垂直居中到图标上）
const TIP_H: f32 = 26.;

fn panel_icon(panel: RightPanel) -> &'static str {
    match panel {
        RightPanel::Ai => icon::SPARKLES,
        RightPanel::Monitor => icon::ACTIVITY,
        RightPanel::Files => icon::FOLDER,
    }
}

fn panel_index(panel: RightPanel) -> usize {
    match panel {
        RightPanel::Ai => 0,
        RightPanel::Monitor => 1,
        RightPanel::Files => 2,
    }
}

fn panel_id(panel: RightPanel) -> &'static str {
    match panel {
        RightPanel::Ai => "rail-tile-ai",
        RightPanel::Monitor => "rail-tile-monitor",
        RightPanel::Files => "rail-tile-files",
    }
}

/// 最右侧竖向导航栏（卡片式：四周留白、圆角描边，纯图标）。
pub fn render_rail(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let mut tiles: Vec<AnyElement> = Vec::new();
    for panel in RightPanel::ALL {
        tiles.push(
            nav_tile(
                panel,
                app.right_panel == Some(panel),
                app.rail_hover_panel == Some(panel),
                cx,
            )
            .into_any_element(),
        );
    }

    div()
        .w(px(RAIL_W))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(theme::panel_bg(0xDB))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_card()))
        .overflow_hidden()
        .shadow(theme::shadow_card())
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(RAIL_PT))
                .pb(px(RAIL_PT))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(TILE_GAP))
                        .children(tiles),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .w(px(24.))
                        .h(px(1.))
                        .mb(px(theme::SPACE_2))
                        .bg(rgb(theme::border_soft())),
                )
                .child(settings_tile(
                    app.settings_open,
                    app.rail_settings_hover,
                    cx,
                )),
        )
}

/// 导航栏最下方「设置」入口：与上方入口（AI / 状态监控 / 文件管理）保持一致的主题色按钮样式，
/// 未选中透明、悬停显示 row_hover 背景，选中为主题色底 + on_accent 图标。
fn settings_tile(
    active: bool,
    hovered: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let color = theme::text_muted();
    let wash = theme::row_hover_bg();
    div()
        .id("rail-tile-settings")
        .size(px(TILE_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::radius_card()))
        .cursor_pointer()
        .when(active, |el| el.bg(rgb(theme::accent())))
        .when(!active && hovered, |el| el.bg(wash))
        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
            this.set_rail_settings_hover(*hovered, cx);
        }))
        .on_click(cx.listener(|this, _, _, cx| this.open_settings_dialog(cx)))
        .child(widgets::icon(
            icon::SETTINGS,
            15.,
            if active { theme::on_accent() } else { color },
        ))
}

fn nav_tile(
    panel: RightPanel,
    active: bool,
    hovered: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let id = panel_id(panel);
    let idle_color = theme::text_muted();
    let hover_wash = theme::row_hover_bg();
    div()
        .id(id)
        .size(px(TILE_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::radius_card()))
        .cursor_pointer()
        .when(active, |el| el.bg(rgb(theme::accent())))
        .when(!active && hovered, |el| el.bg(hover_wash))
        .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
            this.set_rail_hover(panel, *hovered, cx);
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_right_panel(panel, cx)))
        .child(widgets::icon(
            panel_icon(panel),
            15.,
            if active {
                theme::on_accent()
            } else {
                idle_color
            },
        ))
}

/// 图标悬停提示气泡：深色圆角胶囊 + 白字，浮在导航栏左侧对应图标高度处。
pub fn render_tip(panel: RightPanel) -> impl IntoElement {
    let idx = panel_index(panel) as f32;
    let center_y = TITLEBAR_H + DOCK_TOP + RAIL_PT + idx * (TILE_SIZE + TILE_GAP) + TILE_SIZE / 2.;
    widgets::tooltip_at(panel.label(), center_y, DOCK_SIDE + RAIL_W + 8.)
}

/// 导航栏底部「设置」按钮的悬停提示气泡：与面板入口同样式，按设置按钮实际中心对齐。
/// 设置按钮中心距窗口底边 = 状态栏高度 + DOCK_BOTTOM(12) + 导航卡片 pb(RAIL_PT=8) + TILE_SIZE/2(17)。
pub fn render_settings_tip() -> impl IntoElement {
    let center_from_bottom = STATUS_BAR_H + DOCK_BOTTOM + RAIL_PT + TILE_SIZE / 2.;
    div()
        .absolute()
        .bottom(px(center_from_bottom - TIP_H / 2.))
        .right(px(DOCK_SIDE + RAIL_W + 8.))
        .child(widgets::tooltip("设置"))
}

/// 右侧展开面板统一标题栏：三个面板共用同一高度、左右内边距、标题字号与关闭按钮位置。
pub(crate) fn panel_header<F>(
    title: &'static str,
    left_extra: Option<AnyElement>,
    actions: Option<AnyElement>,
    on_close: F,
) -> impl IntoElement
where
    F: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(theme::PANEL_HEADER_H))
        .pl(px(theme::SPACE_4))
        .pr(px(theme::SPACE_2))
        .gap(px(theme::SPACE_2))
        .bg(theme::panel_header_bg())
        .rounded_t(px((theme::radius_card() - 1.).max(0.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(theme::TEXT_TITLE))
                        .line_height(px(theme::LINE_TITLE))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(title),
                )
                .children(left_extra),
        )
        .children(actions)
        // 关闭按钮：热区保持 28px 方便点击，悬停填充方块固定 24px，与标题栏主题切换按钮一致；X 悬停变红。
        .child(
            div()
                .id("panel-close")
                .group("panel-close")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .flex_none()
                .cursor_pointer()
                .on_click(on_close)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(theme::radius_ctrl()))
                        .group_hover("panel-close", |s| s.bg(rgb(theme::red_wash())))
                        .child(
                            gpui::svg()
                                .path(icon::X)
                                .size(px(13.))
                                .flex_none()
                                .text_color(rgb(theme::text_faint()))
                                .group_hover("panel-close", |s| s.text_color(rgb(theme::red()))),
                        ),
                ),
        )
}

/// 状态监控 / 文件管理 的展开面板卡片（停靠在导航栏左侧，宽度跟随 app.data_panel_w 可拖拽调整）。
/// 与导航栏卡片、终端主区之间由外层 12px 间距自然分开，不紧贴。
/// 没有活动终端（例如关闭全部会话后）也正常渲染面板，主体显示未连接空态。
pub fn render_data_panel(
    app: &StarsTermAiApp,
    tab: Option<&TerminalConn>,
    panel: RightPanel,
    width: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let body = match (panel, tab) {
        (RightPanel::Monitor, Some(tab)) => {
            ui::views::monitor::render(app, tab, cx).into_any_element()
        }
        (RightPanel::Files, Some(tab)) => ui::views::files::render(app, tab, cx).into_any_element(),
        (RightPanel::Monitor, None) => widgets::empty_state_panel(
            icon::ACTIVITY,
            "暂无活动终端",
            "在左侧点击主机打开终端后，这里会自动采集并展示主机状态。",
        ),
        (RightPanel::Files, None) => widgets::empty_state_panel(
            icon::FOLDER,
            "暂无活动终端",
            "在左侧点击主机打开终端后，这里可管理该服务器的远程文件。",
        ),
        (RightPanel::Ai, _) => div().into_any_element(),
    };
    div()
        .w(px(width))
        .flex_none()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(theme::panel_bg(0xDB))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_card()))
        .shadow(theme::shadow_card())
        .overflow_hidden()
        .child(panel_header(
            panel.label(),
            None,
            None,
            cx.listener(|this, _, _, cx| this.close_right_panel(cx)),
        ))
        .child(body)
}

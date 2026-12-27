//! 底部状态栏：左侧版本号 / 检查更新与更新提示，正中当前会话与状态文案，右侧时钟。

use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{Context, IntoElement, div, prelude::*, px, rgb};

use crate::ai;
use crate::app::StarsTermAiApp;
use crate::config::DateTimeFormat;
use crate::model::ConnState;
use crate::theme;

/// 状态栏时钟按「秒 + 格式」缓存格式化结果：同一秒内多次重绘不再重复走系统区域格式查询。
fn cached_clock(fmt: DateTimeFormat) -> String {
    static CACHE: OnceLock<Mutex<(Option<DateTimeFormat>, u64, String)>> = OnceLock::new();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut guard = CACHE
        .get_or_init(|| Mutex::new((None, 0, String::new())))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if guard.0 == Some(fmt) && guard.1 == now_secs {
        return guard.2.clone();
    }
    let output = ai::format_datetime(fmt);
    *guard = (Some(fmt), now_secs, output.clone());
    output
}

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let session_title = app
        .session()
        .map(|session| session.name.clone())
        .unwrap_or_else(|| "无会话".to_string());
    let dot_color = match app.active_conn().map(|conn| conn.state) {
        Some(ConnState::Connected) => theme::green(),
        Some(ConnState::Connecting) => theme::orange(),
        _ => theme::dot_idle(),
    };
    let clock = cached_clock(app.settings.date_time_format);

    let checking = app.checking_update;
    let check_button = div()
        .id("status-check-update")
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .h(px(22.))
        .px(px(theme::SPACE_2))
        .rounded(px(theme::radius_micro()))
        .text_color(rgb(if checking {
            theme::text_faint()
        } else {
            theme::text_muted()
        }))
        .when(!checking, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(theme::row_hover())).text_color(rgb(theme::text())))
                .on_click(cx.listener(|this, _, _, cx| this.check_update(true, cx)))
        })
        .child(if checking {
            "检查中…"
        } else {
            "检查更新"
        });

    let update_indicator: Option<gpui::AnyElement> = if app.downloading_update {
        Some(
            div()
                .flex()
                .items_center()
                .flex_none()
                .h(px(22.))
                .px(px(theme::SPACE_2))
                .text_color(rgb(theme::accent()))
                .child("正在下载更新…")
                .into_any_element(),
        )
    } else {
        app.available_update.as_ref().map(|info| {
            div()
                .id("status-update-available")
                .flex()
                .items_center()
                .flex_none()
                .h(px(22.))
                .px(px(theme::SPACE_2))
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .text_color(rgb(theme::accent()))
                .hover(|s| s.bg(rgb(theme::accent_wash())))
                .on_click(cx.listener(|this, _, _, cx| this.open_update_dialog(cx)))
                .child(format!("发现新版本 v{} · 点击更新", info.version))
                .into_any_element()
        })
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_3))
        .h(px(30.))
        .px(px(theme::SPACE_4))
        .bg(theme::panel_bg(0xDB))
        .border_t_1()
        .border_color(rgb(theme::border()))
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .text_color(rgb(theme::text_muted()))
        // 左侧：版本号 + 检查更新 + 新版本下载提示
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
                        .text_color(rgb(theme::text_faint()))
                        .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                )
                .child(check_button)
                .when_some(update_indicator, |el, indicator| el.child(indicator)),
        )
        // 正中：连接状态点 + 当前会话 + 状态文案（左右两侧等宽 flex_1 保证严格居中）
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .size(px(8.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(dot_color)),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(180.))
                        .truncate()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child(session_title),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme::text_faint()))
                        .child("·"),
                )
                .child(div().min_w_0().max_w(px(360.)).truncate().child(
                    if app.status.is_empty() {
                        "就绪".to_string()
                    } else {
                        app.status.clone()
                    },
                )),
        )
        // 右侧：时钟
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .items_center()
                .gap(px(theme::SPACE_3))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme::text_faint()))
                        .child(clock),
                ),
        )
}

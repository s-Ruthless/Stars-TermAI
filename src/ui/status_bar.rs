//! 底部状态栏：左侧连接状态 / 当前会话 / 状态文案，右侧时钟。

use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{IntoElement, div, prelude::*, px, rgb};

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

pub fn render(app: &StarsTermAiApp) -> impl IntoElement {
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

    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(theme::SPACE_3))
        .h(px(30.))
        .px(px(theme::SPACE_4))
        .bg(theme::panel_bg(0xDB))
        .border_t_1()
        .border_color(rgb(theme::border()))
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .text_color(rgb(theme::text_muted()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .min_w_0()
                .flex_1()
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
                .child(div().min_w_0().truncate().child(if app.status.is_empty() {
                    "就绪".to_string()
                } else {
                    app.status.clone()
                })),
        )
        .child(
            div()
                .flex_none()
                .flex()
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

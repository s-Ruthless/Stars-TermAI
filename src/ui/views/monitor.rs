//! 状态监控侧栏面板：主机信息 + 四张指标卡（2×2）+ 进程列表 + 磁盘挂载列表。
//! 数据来自当前终端连接的 `MonitorSnapshot`（由 RemoteBackend::snapshot 采集）。

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use crate::app::StarsTermAiApp;
use crate::model::{Level, MonitorSnapshot, TerminalConn};
use crate::theme;
use crate::ui::widgets;

pub fn render(
    app: &StarsTermAiApp,
    tab: &TerminalConn,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let Some(m) = tab.monitor.as_ref() else {
        let body = match &tab.monitor_error {
            Some(err) => widgets::error_state(format!("状态采集失败：{err}"), None),
            None => widgets::empty_state_panel(
                crate::assets::icon::ACTIVITY,
                "正在采集主机状态…",
                format!(
                    "连接建立后自动采集，面板展开时每 {} 秒刷新",
                    app.settings.monitor_interval_secs.clamp(1, 300)
                ),
            ),
        };
        return div()
            .id("monitor-scroll")
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(theme::SPACE_4))
            .text_size(px(theme::TEXT_LABEL))
            .line_height(px(theme::LINE_LABEL))
            .child(div().w_full().min_w_0().whitespace_normal().child(body));
    };
    let m = m.clone();
    div()
        .id("monitor-root")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .id("monitor-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&app.monitor_scroll)
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_3))
                .p(px(theme::SPACE_3))
                .child(host_strip(&m))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(theme::SPACE_2))
                        .child(metric_row(
                            "CPU 使用率",
                            &format!("{}%", m.cpu.percent),
                            &m.cpu.sub,
                            Some((m.cpu.percent, m.cpu.level)),
                        ))
                        .child(metric_row(
                            "内存",
                            &format!("{}%", m.mem.percent),
                            &m.mem.sub,
                            Some((m.mem.percent, m.mem.level)),
                        ))
                        .child(metric_row(
                            "磁盘 /",
                            &format!("{}%", m.disk.percent),
                            &m.disk.sub,
                            Some((m.disk.percent, m.disk.level)),
                        ))
                        // 网络吞吐不做百分比进度条（吞吐不是占用率），改为纯文本上下行速率。
                        .child(metric_row("网络吞吐", &m.net.value, &m.net.sub, None)),
                )
                .child(process_panel(&m, app.monitor_process_sort, cx))
                .child(disk_panel(&m)),
        )
        .child(crate::ui::widgets::scroll_thumb(
            app.monitor_scroll.clone(),
            crate::ui::widgets::ScrollAxis::Vertical,
        ))
}

fn host_strip(m: &MonitorSnapshot) -> impl IntoElement {
    let items = [
        ("主机", m.host_name.as_str()),
        ("IP", m.ip.as_str()),
        ("系统", m.os.as_str()),
        ("运行", m.uptime.as_str()),
        ("采集于", m.collected_at.as_str()),
    ];
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .gap_x(px(12.))
        .gap_y(px(4.))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .text_color(rgb(theme::text_muted()))
        .children(items.iter().map(|(label, value)| {
            div()
                .flex()
                .min_w_0()
                .gap(px(theme::SPACE_1))
                .child(div().flex_none().child(format!("{label}：")))
                .child(
                    div()
                        .min_w_0()
                        .max_w(gpui::relative(0.6))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child((*value).to_string()),
                )
        }))
}

/// 窄栏（300px）友好的纵向指标行：标题在左、数值在右，下方为说明与进度条。
fn metric_row(title: &str, value: &str, sub: &str, gauge: Option<(u8, Level)>) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_1))
        .bg(rgb(theme::bg()))
        .border_1()
        .border_color(rgb(theme::border_soft()))
        .rounded(px(theme::radius_ctrl()))
        .p(px(theme::SPACE_3))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_muted()))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(theme::TEXT_HEADING))
                        .line_height(px(theme::LINE_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .whitespace_nowrap()
                        .child(value.to_string()),
                ),
        )
        .when(!sub.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(theme::TEXT_MICRO))
                    .line_height(px(theme::LINE_MICRO))
                    .text_color(rgb(theme::text_faint()))
                    .child(sub.to_string()),
            )
        })
        .when_some(gauge, |el, (percent, level)| {
            el.child(
                div()
                    .flex()
                    .mt(px(2.))
                    .child(widgets::progress_bar(percent, level, true)),
            )
        })
}

fn panel_head(title: &str, tag: &str) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .border_b_1()
        .border_color(rgb(theme::border_soft()))
        .child(
            div()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::text()))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child(tag.to_string()),
        )
}

fn panel_shell() -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .bg(rgb(theme::bg()))
        .border_1()
        .border_color(rgb(theme::border_soft()))
        .rounded(px(theme::radius_ctrl()))
        .overflow_hidden()
}

fn parse_percent(s: &str) -> f32 {
    s.trim()
        .trim_end_matches('%')
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0)
}

fn process_panel(
    m: &MonitorSnapshot,
    sort: u8,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let mut procs: Vec<&crate::model::ProcessRow> = m.processes.iter().collect();
    match sort {
        1 => procs.sort_by(|a, b| {
            parse_percent(&b.cpu)
                .partial_cmp(&parse_percent(&a.cpu))
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        2 => procs.sort_by(|a, b| {
            parse_percent(&b.mem)
                .partial_cmp(&parse_percent(&a.mem))
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        _ => {}
    }
    let sort_btn = |id: &'static str, label: &'static str, target: u8, active: bool| {
        div()
            .id(id)
            .px(px(theme::SPACE_2))
            .py(px(1.))
            .rounded(px(theme::radius_micro()))
            .cursor_pointer()
            .bg(if active {
                rgb(theme::accent_wash())
            } else {
                rgb(theme::neutral_wash())
            })
            .text_color(rgb(if active {
                theme::accent()
            } else {
                theme::text_muted()
            }))
            .hover(|s| s.text_color(rgb(theme::text())))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.monitor_process_sort = if this.monitor_process_sort == target {
                        0
                    } else {
                        target
                    };
                    cx.notify();
                }),
            )
            .child(label)
    };
    panel_shell()
        .child(panel_head("进程 / 服务", "点击排序："))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(theme::SPACE_1))
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_1))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .child(div().text_color(rgb(theme::text_faint())).child("排序"))
                .child(sort_btn("proc-sort-cpu", "CPU", 1, sort == 1))
                .child(sort_btn("proc-sort-mem", "内存", 2, sort == 2)),
        )
        .children(procs.iter().map(|p| {
            // 窄栏两行卡片：第一行进程名 + CPU，第二行 PID / 内存 / 状态，避免固定列宽被截断。
            div()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_2))
                .border_b_1()
                .border_color(rgb(theme::border_soft()))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(theme::SPACE_2))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::text()))
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(format!("CPU {}", p.cpu)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .text_color(rgb(theme::text_faint()))
                        .child(format!("PID {}", p.pid))
                        .child(format!("内存 {}", p.mem))
                        .child(widgets::badge(
                            if p.running { "运行中" } else { "已停止" },
                            p.running,
                        )),
                )
        }))
}

fn disk_panel(m: &MonitorSnapshot) -> impl IntoElement {
    let tag = format!("{} 个分区", m.disks.len());
    panel_shell()
        .child(panel_head("磁盘挂载", &tag))
        .children(m.disks.iter().map(|d| {
            div()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_2))
                .border_b_1()
                .border_color(rgb(theme::border_soft()))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(theme::SPACE_2))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::text()))
                                .child(d.device.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(format!("{}%", d.percent)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .min_w_0()
                        .text_color(rgb(theme::text_faint()))
                        .child(div().flex_1().min_w_0().truncate().child(d.mount.clone()))
                        .child(div().flex_none().child(d.usage.clone())),
                )
                .child(widgets::progress_bar(
                    d.percent,
                    Level::from_percent(d.percent),
                    true,
                ))
        }))
}

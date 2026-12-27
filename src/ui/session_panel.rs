//! 左侧主机列表：按分组展示可连接主机，底部「新建连接」按钮，卡片宽度可拖拽终端左缘调整。
//! 点击主机 = 在当前会话内复用/打开终端连接并聚焦（1 会话 = 1 终端，不额外追加终端）；无会话时自动新建会话。

use gpui::{
    AnyElement, Context, IntoElement, MouseButton, MouseDownEvent, div, prelude::*, px, rgb,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::model::{Host, HostGroup};
use crate::theme;
use crate::ui::text_input;
use crate::ui::widgets::{self, Tone};

pub fn render(
    app: &StarsTermAiApp,
    width: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let active_host_id = app.active_host_id();
    let search_text = app.host_search.read(cx).text();
    let query = search_text.trim().to_lowercase();
    let searching = !query.is_empty();
    let search_focus = app.host_search.read(cx).handle();

    let tokens: Vec<&str> = query.split_whitespace().filter(|t| !t.is_empty()).collect();
    let host_matches = |h: &Host, group_name: &str| -> bool {
        if tokens.is_empty() {
            return true;
        }
        let addr = h.addr.to_lowercase();
        let alias = h.alias.to_lowercase();
        let user = h.username.to_lowercase();
        let group = group_name.to_lowercase();
        let path_forms = format!("{group}/{alias} {group}/{addr}");
        tokens.iter().all(|t| {
            addr.contains(t)
                || alias.contains(t)
                || user.contains(t)
                || group.contains(t)
                || path_forms.contains(t)
        })
    };
    let mut blocks: Vec<AnyElement> = Vec::new();
    let mut total_matches = 0usize;
    for (idx, group) in app.groups.iter().enumerate() {
        let hosts: Vec<&Host> = group
            .hosts
            .iter()
            .filter(|h| host_matches(h, &group.name))
            .collect();
        if searching && hosts.is_empty() {
            continue;
        }
        total_matches += hosts.len();
        let collapsed = !searching && app.collapsed_groups.contains(&group.name);
        blocks.push(
            group_block(idx, group, &hosts, collapsed, active_host_id, app, cx).into_any_element(),
        );
    }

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
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .h(px(theme::PANEL_HEADER_H))
                .px(px(theme::SPACE_4))
                .bg(theme::panel_header_bg())
                .rounded_t(px((theme::radius_card() - 1.).max(0.)))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .child(div().text_color(rgb(theme::text_faint())).child("主机列表")),
        )
        .child(
            div()
                .flex_none()
                .px(px(theme::SPACE_3))
                .pt(px(theme::SPACE_2))
                .pb(px(theme::SPACE_1))
                .child(
                    text_input::field_shell(("host-search", 0u64), &search_focus, false)
                        .gap(px(theme::SPACE_2))
                        .overflow_hidden()
                        .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                            if this.host_search.read(cx).handle().is_focused(window) {
                                window.blur(cx);
                            }
                        }))
                        .child(widgets::icon(
                            icon::SEARCH,
                            theme::ICON_SM,
                            theme::text_faint(),
                        ))
                        .child(div().flex_1().min_w_0().child(app.host_search.clone()))
                        .when(!search_text.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .text_size(px(theme::TEXT_MICRO))
                                    .line_height(px(theme::LINE_MICRO))
                                    .text_color(rgb(theme::text_faint()))
                                    .child(format!("{} 台", total_matches)),
                            )
                        })
                        .when(!search_text.is_empty(), |el| {
                            el.child(widgets::icon_button(
                                "host-search-clear",
                                icon::X,
                                12.,
                                theme::text_faint(),
                                cx.listener(|this, _, _, cx| {
                                    this.host_search
                                        .update(cx, |input, cx| input.set_text_silent("", cx));
                                }),
                            ))
                        }),
                ),
        )
        .child(
            div()
                .id("session-tree")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(theme::SPACE_3))
                .children(blocks)
                .when(searching && total_matches == 0, |el| {
                    el.child(
                        div()
                            .flex()
                            .justify_center()
                            .py(px(theme::SPACE_5))
                            .px(px(theme::SPACE_2))
                            .text_size(px(theme::TEXT_LABEL))
                            .line_height(px(theme::LINE_LABEL))
                            .text_color(rgb(theme::text_faint()))
                            .child("未找到匹配的主机"),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .p(px(theme::SPACE_3))
                .border_t_1()
                .border_color(rgb(theme::border_soft()))
                .child(widgets::button_with_icon(
                    "new-terminal",
                    (icon::PLUS, theme::text()),
                    "新建连接",
                    Tone::Neutral,
                    true,
                    true,
                    cx.listener(|this, _, window, cx| this.new_terminal(window, cx)),
                )),
        )
}

fn group_block(
    idx: usize,
    group: &HostGroup,
    hosts: &[&Host],
    collapsed: bool,
    active_host_id: Option<u64>,
    app: &StarsTermAiApp,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    if !collapsed {
        for host in hosts {
            let opened = app
                .sessions
                .iter()
                .filter(|s| s.terminals.iter().any(|t| t.host_id == host.id))
                .count();
            rows.push(
                host_row(host, active_host_id == Some(host.id), opened, cx).into_any_element(),
            );
        }
    }
    let group_name = group.name.clone();
    let toggle_name = group.name.clone();
    let menu_name = group.name.clone();
    let chevron = if collapsed {
        icon::CHEVRON_RIGHT
    } else {
        icon::CHEVRON_DOWN
    };
    // 分组图标：服务器堆叠（与右侧「文件管理」的文件夹图标区分），统一使用主题色
    let group_color = theme::accent();

    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(theme::SPACE_1))
        .mt(px(2.))
        .child(
            div()
                .id(("group-head", idx))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(theme::SPACE_1))
                .pl(px(2.))
                .pr(px(2.))
                .py(px(theme::SPACE_1))
                .rounded(px(theme::radius_ctrl()))
                .cursor_pointer()
                .hover(|s| s.bg(theme::row_hover_bg()))
                // 点分组标题：展开 / 隐藏该分组下的主机
                .on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_group(toggle_name.clone(), cx)),
                )
                // 右键分组标题：分组菜单（新建连接 / 重命名 / 删除）
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_group_menu(
                            menu_name.clone(),
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            cx,
                        );
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_1))
                        .min_w_0()
                        .child(widgets::icon(chevron, theme::ICON_SM, theme::text_faint()))
                        .child(widgets::icon(icon::SERVER, theme::ICON_MD, group_color))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::TEXT_LABEL))
                                .line_height(px(theme::LINE_LABEL))
                                .text_color(rgb(theme::text_muted()))
                                .child(group.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .flex_none()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(20.))
                                .min_w(px(20.))
                                .justify_center()
                                .px(px(4.))
                                .rounded_full()
                                .bg(rgb(theme::accent_wash()))
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::accent()))
                                .child(hosts.len().to_string()),
                        )
                        .child(
                            div()
                                .id(("group-add", idx))
                                .group(format!("group-add-{idx}"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .flex_none()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    // 不让点「＋」冒泡成折叠 / 展开
                                    cx.stop_propagation();
                                    this.open_new_connection_in_group(
                                        group_name.clone(),
                                        window,
                                        cx,
                                    )
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(24.))
                                        .rounded(px(theme::radius_ctrl()))
                                        .group_hover(format!("group-add-{idx}"), |s| {
                                            s.bg(crate::ui::titlebar::caption_hover_bg())
                                        })
                                        .child(
                                            gpui::svg()
                                                .path(icon::PLUS)
                                                .size(px(12.))
                                                .flex_none()
                                                .text_color(rgb(theme::text_faint()))
                                                .group_hover(format!("group-add-{idx}"), |s| {
                                                    s.text_color(rgb(theme::text()))
                                                }),
                                        ),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .children(rows),
        )
}

fn host_row(
    host: &Host,
    selected: bool,
    opened_sessions: usize,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    // 在线状态点始终用绿/灰表达，选中态用浅底色 + 左侧强调条，不覆盖状态语义。
    let dot_color = if host.is_online() {
        theme::green()
    } else {
        theme::dot_idle()
    };
    let has_alias = !host.alias.trim().is_empty();
    let primary = if has_alias {
        host.alias.clone()
    } else {
        host.addr.clone()
    };
    let host_id = host.id;

    div()
        .id(("host-row", host.id))
        .relative()
        .flex()
        .items_start()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .rounded(px(theme::radius_ctrl()))
        .cursor_pointer()
        .text_size(px(theme::TEXT_BODY))
        .line_height(px(theme::LINE_BODY))
        .when(selected, |el| el.bg(rgb(theme::accent_wash())))
        .when(!selected, |el| {
            el.text_color(rgb(theme::text()))
                .hover(|s| s.bg(theme::row_hover_bg()))
        })
        .on_click(cx.listener(move |this, _, window, cx| this.open_host(host_id, window, cx)))
        // 右键主机：打开连接菜单（在新会话中打开 / 编辑 / 复制配置 / 复制地址 / 关闭该主机的所有终端 / 删除）
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_host_menu(
                    host_id,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    cx,
                );
            }),
        )
        // 选中态左侧强调条（宽度不占布局）
        .when(selected, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(6.))
                    .bottom(px(6.))
                    .w(px(2.))
                    .rounded(px(theme::radius_micro()))
                    .bg(rgb(theme::accent())),
            )
        })
        .child(
            div()
                .size(px(6.))
                .mt(px(6.5))
                .flex_none()
                .rounded_full()
                .bg(rgb(dot_color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(selected, |el| {
                            el.text_color(rgb(theme::accent()))
                                .font_weight(gpui::FontWeight::MEDIUM)
                        })
                        .child(primary),
                )
                .when(has_alias, |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .child(host.addr.clone()),
                    )
                }),
        )
        // 已打开会话标识：同一主机在多少个会话中打开
        .when(opened_sessions > 0, |el| {
            el.child(
                div()
                    .flex_none()
                    .mt(px(2.))
                    .px(px(theme::SPACE_1))
                    .rounded(px(theme::radius_ctrl()))
                    .text_size(px(theme::TEXT_MICRO))
                    .line_height(px(theme::LINE_MICRO))
                    .text_color(rgb(theme::accent()))
                    .bg(rgb(theme::accent_wash()))
                    .child(format!("● {opened_sessions}")),
            )
        })
}

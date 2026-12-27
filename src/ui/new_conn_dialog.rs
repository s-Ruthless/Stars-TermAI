//! 「新建连接」弹窗：分组下拉（浮层，不撑高弹窗）+ 主机地址 / 端口 / 登录账户 / 密码 / 备注名。
//! 字段级校验、测试连接、粘贴 user@host:port 自动拆分；提交后按当前会话状态复用或新建会话页签。
//!
//! 外壳保留手写（W1 方案 B）：本弹窗需要 400px 紧凑宽度、分组下拉就地跟随表单布局滚动，
//! 以及 Esc 先清焦点再关闭 / Enter 在输入法组合态拦截提交的特殊键盘语义；迁移到统一 shell
//! 会引入宽度档位错配与下拉定位回归。Esc / Enter / 打开时聚焦主机地址三项语义已与 shell 对齐。

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, KeyDownEvent, MouseButton, div, prelude::*, px,
    rgb, rgba,
};

use crate::app::{ConnFormError, StarsTermAiApp};
use crate::assets::icon;
use crate::theme;
use crate::ui::text_input::field_shell;
use crate::ui::widgets::{self, Tone};

/// 主机地址格式校验：支持 IPv4 / IPv6 / 域名（字母、数字、`.`、`-`、`_`，最长 253）。
pub fn validate_host_addr(input: &str) -> Result<(), String> {
    let addr = input.trim();
    if addr.is_empty() {
        return Err("请填写主机地址".to_string());
    }
    if addr.parse::<std::net::Ipv4Addr>().is_ok() || addr.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(());
    }
    if addr.len() > 253 {
        return Err("主机地址格式不正确（支持 IPv4 / IPv6 / 域名）".to_string());
    }
    let trimmed = addr.trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("主机地址格式不正确（支持 IPv4 / IPv6 / 域名）".to_string());
    }
    let valid = trimmed.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    });
    // 全是数字和点的写法（如 999.999.999.999）是非法 IPv4，不能放行成域名。
    let all_numeric_labels = trimmed
        .split('.')
        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()));
    if valid && !all_numeric_labels {
        Ok(())
    } else {
        Err("主机地址格式不正确（支持 IPv4 / IPv6 / 域名）".to_string())
    }
}

/// 解析粘贴的 SSH 目标：`user@host:port` / `user@host` / `host:port` / `[ipv6]:port` / `user@[ipv6]:port`。
/// 裸 IPv6（含多个冒号但无方括号）不做拆分，返回 None；普通 IP/域名返回 None。
pub fn parse_ssh_target(input: &str) -> Option<(Option<String>, String, Option<u16>)> {
    let s = input.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let (user, rest) = match s.split_once('@') {
        Some((u, r)) => {
            if u.is_empty() || r.is_empty() || r.contains('@') {
                return None;
            }
            (Some(u.to_string()), r)
        }
        None => (None, s),
    };
    // 仅当存在 @ 或显式端口/方括号形式时才视为可拆分目标。
    if user.is_none() && !s.contains(':') {
        return None;
    }
    let (host, port) = if let Some(after_open) = rest.strip_prefix('[') {
        let close = after_open.find(']')?;
        let host = &after_open[..close];
        if host.is_empty() || host.parse::<std::net::Ipv6Addr>().is_err() {
            return None;
        }
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let p = tail.strip_prefix(':')?;
            let val = p.parse::<u16>().ok()?;
            if val == 0 {
                return None;
            }
            Some(val)
        };
        (host.to_string(), port)
    } else if rest.matches(':').count() == 1 {
        let (host, p) = rest.split_once(':')?;
        if host.is_empty() {
            return None;
        }
        let val = p.parse::<u16>().ok()?;
        if val == 0 {
            return None;
        }
        (host.to_string(), Some(val))
    } else if rest.contains(':') {
        // 裸 IPv6 或多个冒号：不拆端口，也不当作可粘贴拆分目标。
        return None;
    } else {
        (rest.to_string(), None)
    };
    if host.is_empty() || validate_host_addr(&host).is_err() {
        return None;
    }
    Some((user, host, port))
}

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let editing = app.conn_dialog_edit.is_some();
    let error = app.new_conn_error.clone();
    let field_error = |pick: fn(&ConnFormError) -> Option<&String>| -> Option<String> {
        error.as_ref().and_then(pick).cloned()
    };
    let group_err = field_error(|e| match e {
        ConnFormError::Group(m) => Some(m),
        _ => None,
    });
    let addr_err = field_error(|e| match e {
        ConnFormError::Addr(m) => Some(m),
        _ => None,
    });
    let port_err = field_error(|e| match e {
        ConnFormError::Port(m) => Some(m),
        _ => None,
    });
    let user_err = field_error(|e| match e {
        ConnFormError::User(m) => Some(m),
        _ => None,
    });
    let pass_err = field_error(|e| match e {
        ConnFormError::Pass(m) => Some(m),
        _ => None,
    });
    let general_err: Option<String> = None;

    let addr_focus = app.new_conn_addr.read(cx).handle();
    let port_focus = app.new_conn_port.read(cx).handle();
    let user_focus = app.new_conn_user.read(cx).handle();
    let pass_focus = app.new_conn_pass.read(cx).handle();
    let alias_focus = app.new_conn_alias.read(cx).handle();

    let form = div()
        .id("nc-form-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .track_scroll(&app.new_conn_scroll)
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_2))
                .child(labeled_error(
                    "分组",
                    false,
                    group_field(app, group_err.is_some(), cx),
                    group_err,
                    None,
                )),
        )
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(theme::SPACE_2))
                .child(
                    div().flex_1().min_w_0().child(labeled_error(
                        "主机地址",
                        true,
                        field_shell(("nc-field-addr", 0u64), &addr_focus, addr_err.is_some())
                            .child(app.new_conn_addr.clone()),
                        addr_err,
                        None,
                    )),
                )
                .child(
                    div().w(px(84.)).flex_none().child(labeled_error(
                        "端口",
                        false,
                        field_shell(("nc-field-port", 0u64), &port_focus, port_err.is_some())
                            .child(app.new_conn_port.clone()),
                        port_err,
                        None,
                    )),
                ),
        )
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(theme::SPACE_2))
                .child(
                    div().flex_1().min_w_0().child(labeled_error(
                        "登录账户",
                        true,
                        field_shell(("nc-field-user", 0u64), &user_focus, user_err.is_some())
                            .child(app.new_conn_user.clone()),
                        user_err,
                        None,
                    )),
                )
                .child(
                    div().flex_1().min_w_0().child(labeled_error(
                        "密码",
                        true,
                        field_shell(("nc-field-pass", 0u64), &pass_focus, pass_err.is_some())
                            .gap(px(theme::SPACE_1))
                            .child(div().flex_1().min_w_0().child(app.new_conn_pass.clone()))
                            .child(password_eye_button(app.new_conn_pass_visible, cx)),
                        pass_err,
                        Some("用 Windows DPAPI 加密保存在本机"),
                    )),
                ),
        )
        .child(labeled_error(
            "备注名",
            false,
            field_shell(("nc-field-alias", 0u64), &alias_focus, false)
                .child(app.new_conn_alias.clone()),
            None,
            None,
        ))
        // 测试连接进度 / 结果条：成功后变绿、失败变红；修改表单或关闭弹窗即消失。
        .when(app.new_conn_testing, |el| {
            el.child(status_banner(
                theme::text_muted(),
                theme::bg(),
                "正在测试连接…",
            ))
        })
        .when_some(
            app.new_conn_test_result
                .as_ref()
                .filter(|_| !app.new_conn_testing),
            |el, (ok, msg)| {
                let (fg, bg) = if *ok {
                    (theme::green(), theme::green_wash())
                } else {
                    (theme::red(), theme::red_wash())
                };
                el.child(status_banner(fg, bg, msg))
            },
        )
        .when_some(general_err, |el, msg| {
            el.child(status_banner(theme::red(), theme::red_wash(), &msg))
        });

    let card = div()
        .id("nc-card")
        .relative()
        .w(px(400.))
        .max_w(gpui::relative(0.94))
        .max_h(gpui::relative(0.88))
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_card()))
        .overflow_hidden()
        // 弹窗快捷键：Esc 先收起下拉再关闭弹窗；Enter 提交（输入法组合态 / 下拉展开时拦截）。
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    if this.new_conn_group_open {
                        this.close_new_conn_group_dropdown(cx);
                    } else {
                        window.blur(cx);
                        this.close_new_connection(cx);
                    }
                }
                "enter" => {
                    if this.new_conn_group_open {
                        cx.stop_propagation();
                        this.close_new_conn_group_dropdown(cx);
                        return;
                    }
                    if this.new_conn_is_composing(cx) {
                        return;
                    }
                    cx.stop_propagation();
                    this.submit_new_connection(window, cx);
                }
                _ => {}
            }
        }))
        // 点卡片内部：若下拉展开则先收起下拉；同时拦住冒泡，避免触发遮罩的「关闭弹窗」
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_new_conn_group_dropdown(cx);
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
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
                        .child(if editing { "编辑连接" } else { "新建连接" }),
                )
                .child(widgets::icon_button(
                    "nc-close",
                    icon::X,
                    12.,
                    theme::text_faint(),
                    cx.listener(|this, _, _, cx| this.close_new_connection(cx)),
                )),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(form)
                .child(crate::ui::widgets::scroll_thumb(
                    app.new_conn_scroll.clone(),
                    crate::ui::widgets::ScrollAxis::Vertical,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(theme::SPACE_2))
                .px(px(theme::SPACE_4))
                .py(px(theme::SPACE_3))
                .border_t_1()
                .border_color(rgb(theme::border_soft()))
                .child(if app.new_conn_testing {
                    widgets::button_disabled("nc-test", "测试中…", false).into_any_element()
                } else {
                    widgets::button(
                        "nc-test",
                        "测试连接",
                        Tone::Neutral,
                        false,
                        cx.listener(|this, _, window, cx| this.test_new_connection(window, cx)),
                    )
                    .into_any_element()
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .child(widgets::button(
                            "nc-cancel",
                            "取消",
                            Tone::Neutral,
                            false,
                            cx.listener(|this, _, _, cx| this.close_new_connection(cx)),
                        ))
                        .child(widgets::button(
                            "nc-submit",
                            if editing { "保存" } else { "连接" },
                            Tone::Primary,
                            false,
                            cx.listener(|this, _, window, cx| {
                                this.submit_new_connection(window, cx)
                            }),
                        )),
                ),
        )
        // 分组下拉已嵌入表单布局中，随表单一起绘制
        ;

    div()
        .id("nc-mask")
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000052))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                // 下拉展开时点遮罩：只收起下拉，不关闭弹窗
                if this.new_conn_group_open {
                    this.close_new_conn_group_dropdown(cx);
                } else {
                    this.close_new_connection(cx);
                }
                cx.stop_propagation();
            }),
        )
        .child(card)
}

fn status_banner(fg: u32, bg: u32, msg: &str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .rounded(px(theme::radius_ctrl()))
        .bg(rgb(bg))
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .text_color(rgb(fg))
        .child(msg.to_string())
}

/// 密码框右侧的小眼睛按钮：点击在密文 / 明文之间切换；明文时切换为带斜线的眼睛并高亮。
fn password_eye_button(visible: bool, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let icon_path = if visible { icon::EYE_OFF } else { icon::EYE };
    let icon_color = if visible {
        theme::accent()
    } else {
        theme::text_faint()
    };
    let hover_color = if visible {
        theme::accent_hover()
    } else {
        theme::text()
    };
    div()
        .id("nc-pass-toggle")
        .group("nc-pass-toggle")
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::radius_micro()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::bg())))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_new_conn_pass_visible(cx)))
        .child(
            gpui::svg()
                .path(icon_path)
                .size(px(15.))
                .flex_none()
                .text_color(rgb(icon_color))
                .group_hover("nc-pass-toggle", move |s| s.text_color(rgb(hover_color))),
        )
}

/// 分组字段：下拉选择已有分组，或切到输入新分组名。
fn group_field(
    app: &StarsTermAiApp,
    invalid: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    if app.new_conn_group_new {
        let group_focus = app.new_conn_group.read(cx).handle();
        return div()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_2))
            .child(
                field_shell(("nc-field-group", 0u64), &group_focus, invalid)
                    .child(app.new_conn_group.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .child("提交后将在左侧新建该分组"),
                    )
                    .child(
                        div()
                            .id("nc-back-existing")
                            .cursor_pointer()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::accent()))
                            .hover(|s| s.text_color(rgb(theme::accent_hover())))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.back_to_existing_groups(cx)),
                            )
                            .child("← 选择已有分组"),
                    ),
            )
            .into_any_element();
    }

    let selected = app.new_conn_group_pick.clone();
    let open = app.new_conn_group_open;
    // 分组为可选项：没选时显示「未分组（默认）」，提交后归入「未分组」
    let placeholder = selected.is_empty();
    let display = if placeholder {
        "未分组（默认）".to_string()
    } else {
        selected
    };
    let border_color = if invalid {
        theme::tint(theme::red(), 0x88)
    } else if open {
        rgb(theme::accent())
    } else {
        rgb(theme::border())
    };
    let chevron = if open {
        icon::CHEVRON_UP
    } else {
        icon::CHEVRON_DOWN
    };

    let select = div()
        .id("nc-group-select")
        .flex()
        .items_center()
        .justify_between()
        .h(px(34.))
        .w_full()
        .px(px(theme::SPACE_3))
        .rounded(px(theme::radius_ctrl()))
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(border_color)
        .cursor_pointer()
        // 点选择框自身不触发卡片的「点其他区域收起下拉」
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_new_conn_group_dropdown(cx)))
        .child(
            div()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .text_color(rgb(if placeholder {
                    theme::text_faint()
                } else {
                    theme::text()
                }))
                .child(display),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .when(!placeholder, |el| {
                    el.child(
                        div()
                            .id("nc-group-clear")
                            .px(px(theme::SPACE_1))
                            .rounded(px(theme::radius_micro()))
                            .cursor_pointer()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .hover(|s| s.text_color(rgb(theme::accent())))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_new_conn_group(String::new(), cx)
                            }))
                            .child("清除"),
                    )
                })
                .child(widgets::icon(chevron, theme::ICON_SM, theme::text_faint())),
        );

    // 下拉浮层锚定在选择框下方：不占正常布局高度，弹窗高度与后续字段位置保持不变。
    div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .child(select)
        .when(open, |el| {
            el.child(
                div()
                    .absolute()
                    .top(px(38.))
                    .left(px(0.))
                    .right(px(0.))
                    .child(gpui::deferred(dropdown_panel(app, cx)).with_priority(1)),
            )
        })
        .into_any_element()
}

/// 下拉面板：已有分组列表 + 底部「新建分组…」，作为浮层绘制在选择框下方的其他字段之上。
fn dropdown_panel(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let selected = app.new_conn_group_pick.clone();
    let mut options: Vec<AnyElement> = Vec::new();
    // 下拉只列真实存在的分组（「未分组」是未选择时的隐式归属，不作为一个选项）
    for (option_idx, group) in app.groups.iter().filter(|g| g.name != "未分组").enumerate() {
        options.push(
            group_option(
                option_idx,
                &group.name,
                selected == group.name,
                group.hosts.len(),
                cx,
            )
            .into_any_element(),
        );
    }
    options.push(new_group_option(cx).into_any_element());

    div()
        .id("nc-group-options")
        .w_full()
        .flex()
        .flex_col()
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(rgb(theme::border_soft()))
        .rounded(px(theme::radius_ctrl()))
        .overflow_hidden()
        .shadow(theme::shadow_pop())
        // 下拉区域内的鼠标按下不冒泡到卡片（否则选项还没点到就被收起）
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .w_full()
                .max_h(px(168.))
                .child(
                    div()
                        .id("nc-group-option-list")
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_h(px(168.))
                        .overflow_y_scroll()
                        .track_scroll(&app.new_conn_group_scroll)
                        .children(options),
                )
                .child(crate::ui::widgets::scroll_thumb(
                    app.new_conn_group_scroll.clone(),
                    crate::ui::widgets::ScrollAxis::Vertical,
                )),
        )
        .into_any_element()
}

fn group_option(
    idx: usize,
    name: &str,
    selected: bool,
    host_count: usize,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let group = name.to_string();
    div()
        .id(("nc-group-option", idx))
        .flex()
        .items_center()
        .justify_between()
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .cursor_pointer()
        .when(selected, |el| el.bg(rgb(theme::accent_wash())))
        .when(!selected, |el| el.hover(|s| s.bg(rgb(theme::row_hover()))))
        .on_click(cx.listener(move |this, _, _, cx| this.pick_new_conn_group(group.clone(), cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(widgets::icon(
                    icon::SERVER,
                    theme::ICON_SM,
                    theme::folder_yellow(),
                ))
                .child(
                    div()
                        .text_size(px(theme::TEXT_BODY))
                        .line_height(px(theme::LINE_BODY))
                        .text_color(rgb(if selected {
                            theme::accent()
                        } else {
                            theme::text()
                        }))
                        .child(name.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child(format!("{host_count} 台")),
        )
}

fn new_group_option(cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    div()
        .id("nc-group-new")
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .border_t_1()
        .border_color(rgb(theme::border_soft()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::row_hover())))
        .on_click(cx.listener(|this, _, window, cx| this.start_new_group(window, cx)))
        .child(widgets::icon(icon::PLUS, theme::ICON_SM, theme::accent()))
        .child(
            div()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .text_color(rgb(theme::accent()))
                .child("新建分组…"),
        )
}

fn labeled_error(
    label: &'static str,
    required: bool,
    child: impl IntoElement,
    error: Option<String>,
    hint: Option<&'static str>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_1))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_1))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(theme::text_muted()))
                .child(label)
                .when(required, |el| {
                    el.child(div().text_color(rgb(theme::red())).child("*"))
                }),
        )
        .child(child)
        .when_some(error, |el, msg| {
            el.child(
                div()
                    .text_size(px(theme::TEXT_MICRO))
                    .line_height(px(theme::LINE_MICRO))
                    .text_color(rgb(theme::red()))
                    .child(msg),
            )
        })
        .when_some(hint, |el, text| {
            el.child(
                div()
                    .text_size(px(theme::TEXT_MICRO))
                    .line_height(px(theme::LINE_MICRO))
                    .text_color(rgb(theme::text_faint()))
                    .child(text),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_host_addr_accepts_ipv4_ipv6_and_domain() {
        assert!(validate_host_addr("192.168.1.10").is_ok());
        assert!(validate_host_addr("2001:db8::1").is_ok());
        assert!(validate_host_addr("example.com").is_ok());
        assert!(validate_host_addr("prod-db_01.internal").is_ok());
        assert!(validate_host_addr("localhost").is_ok());
    }

    #[test]
    fn validate_host_addr_rejects_invalid_input() {
        assert!(validate_host_addr("").is_err());
        assert!(validate_host_addr("   ").is_err());
        assert!(validate_host_addr("bad host").is_err());
        assert!(validate_host_addr("999.999.999.999").is_err());
        assert!(validate_host_addr("-bad.example.com").is_err());
        assert!(validate_host_addr("http://example.com").is_err());
        assert!(validate_host_addr(&"a".repeat(254)).is_err());
    }

    #[test]
    fn parse_ssh_target_splits_user_host_port() {
        assert_eq!(
            parse_ssh_target("root@192.168.1.10:2222"),
            Some((Some("root".into()), "192.168.1.10".into(), Some(2222)))
        );
        assert_eq!(
            parse_ssh_target(" admin@example.com "),
            Some((Some("admin".into()), "example.com".into(), None))
        );
        assert_eq!(
            parse_ssh_target("10.0.0.1:22"),
            Some((None, "10.0.0.1".into(), Some(22)))
        );
        assert_eq!(
            parse_ssh_target("[2001:db8::1]:2200"),
            Some((None, "2001:db8::1".into(), Some(2200)))
        );
        assert_eq!(
            parse_ssh_target("boris@[2001:db8::1]"),
            Some((Some("boris".into()), "2001:db8::1".into(), None))
        );
    }

    #[test]
    fn parse_ssh_target_ignores_plain_and_ipv6_without_brackets() {
        assert_eq!(parse_ssh_target("192.168.1.10"), None);
        assert_eq!(parse_ssh_target("example.com"), None);
        assert_eq!(parse_ssh_target("2001:db8::1"), None);
        assert_eq!(parse_ssh_target("root@"), None);
        assert_eq!(parse_ssh_target("@host"), None);
        assert_eq!(parse_ssh_target("host:99999"), None);
        assert_eq!(parse_ssh_target("host:abc"), None);
        assert_eq!(parse_ssh_target("root@host:0"), None);
        assert_eq!(parse_ssh_target(""), None);
    }
}

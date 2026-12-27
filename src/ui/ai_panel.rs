//! 右侧 AI 运维助手面板：对话记录（用户气泡 / AI 气泡 + 命令确认卡片）+ 底部输入区。
//!
//! AI 给出的每条命令默认以卡片形式呈现，由用户点「确认执行」或「拒绝」；
//! 输入区可选「请求批准 / 完全允许」权限模式：「完全允许」时命令自动执行并记入审计日志，
//! 执行结果会回传模型继续分析并自动执行下一步，直到模型给出最终结论或达到单轮步数上限。

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, KeyDownEvent, MouseButton, div, prelude::*, px,
    rgb,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::model::{
    AiApprovalMode, AiAttachment, ChatMessage, ChatRole, CommandCard, CommandState,
};
use crate::theme;
use crate::ui::widgets::{self, Tone};

pub fn render(
    app: &StarsTermAiApp,
    ai_focused: bool,
    panel_w: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    // 随面板拖拽宽度自适应消息气泡最大宽度，宽面板下不至于只占左侧一小条。
    let bubble_max_w = (panel_w - 48.).clamp(220., 420.);
    let messages: Vec<AnyElement> = app
        .active_ai_messages()
        .iter()
        .enumerate()
        .map(|(idx, msg)| message_view(idx, msg, bubble_max_w, cx))
        .collect();
    let empty = messages.is_empty();
    let has_session = app.session().is_some();

    div()
        .id("ai-panel")
        .relative()
        .w(px(panel_w))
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
        // 点 AI 面板里除权限按钮/下拉之外的位置时收起权限下拉
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.close_ai_approval_menu(cx)),
        )
        .child(head(app, panel_w, cx))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("ai-chat")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&app.chat_scroll)
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(theme::SPACE_3))
                        .p(px(theme::SPACE_4))
                .when(empty, |el| {
                    let tip = if !has_session {
                        "当前没有会话，无法发送。请在左侧点击主机打开终端后再使用 AI 运维助手；每个会话拥有独立的 AI 对话记录。"
                    } else if app.ai.is_configured() {
                        if app.ai_approval == AiApprovalMode::FullAccess {
                            "输入运维问题或排障指令，AI 会结合当前主机信息与终端最近输出给出建议；终端右键「添加到 AI 对话」可先附上选中内容再提问。当前为「完全允许」：AI 给出的命令会自动执行，执行结果会回传 AI 继续分析，直到任务完成（单轮最多自动执行 8 步）。"
                        } else {
                            "输入运维问题或排障指令，AI 会结合当前主机信息与终端最近输出给出建议；终端右键「添加到 AI 对话」可先附上选中内容再提问。涉及的命令需你确认后才会执行。"
                        }
                    } else {
                        "尚未配置 AI 模型接口：点击右上角「设置」填写 OpenAI 兼容接口地址、模型名称与 API Key 后即可使用。"
                    };
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(theme::SPACE_3))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_LABEL))
                                    .line_height(px(theme::LINE_LABEL))
                                    .text_color(rgb(theme::text_muted()))
                                    .child(tip),
                            )
                            // 空态快捷提问：没有对话记录且已有会话时一键发送常见运维问题
                            .when(has_session && !app.active_ai_busy(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(theme::SPACE_2))
                                        .children(
                                            [
                                                "检查磁盘空间和占用最大的目录",
                                                "检查系统服务和最近异常日志",
                                                "分析当前主机内存与负载情况",
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(idx, text)| {
                                                widgets::button(
                                                    ("ai-quick-prompt", idx),
                                                    text,
                                                    Tone::Neutral,
                                                    true,
                                                    cx.listener(move |this, _, window, cx| {
                                                        this.send_ai_quick(text, window, cx)
                                                    }),
                                                )
                                                .into_any_element()
                                            })
                                            .collect::<Vec<_>>(),
                                        ),
                                )
                            }),
                    )
                })
                .children(messages),
                )
                .child(widgets::scroll_thumb(
                    app.chat_scroll.clone(),
                    widgets::ScrollAxis::Vertical,
                )),
        )
        .child(input_area(app, ai_focused, cx))
}

fn head(app: &StarsTermAiApp, panel_w: f32, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let (badge_text, badge_color, badge_wash) = if app.ai.is_configured() {
        (app.ai.model.clone(), theme::accent(), theme::accent_wash())
    } else {
        (
            "未配置".to_string(),
            theme::text_muted(),
            theme::neutral_wash(),
        )
    };
    // 模型徽标最大宽度随面板宽度收缩：300px 时约 90px，给标题、设置按钮与关闭按钮留足空间。
    let badge_max_w = (panel_w - 210.).clamp(56., 110.);
    let badge = div()
        .id("ai-model-badge")
        .min_w_0()
        .max_w(px(badge_max_w))
        .truncate()
        .px(px(theme::SPACE_2))
        .py(px(2.))
        .rounded_full()
        .bg(rgb(badge_wash))
        .text_color(rgb(badge_color))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .child(badge_text)
        .into_any_element();
    let actions: AnyElement = if panel_w < 340. {
        widgets::icon_button(
            "ai-settings",
            icon::SETTINGS,
            14.,
            theme::text_muted(),
            cx.listener(|this, _, window, cx| this.open_ai_settings(window, cx)),
        )
        .into_any_element()
    } else {
        widgets::button(
            "ai-settings",
            "设置",
            Tone::Ghost,
            true,
            cx.listener(|this, _, window, cx| this.open_ai_settings(window, cx)),
        )
        .into_any_element()
    };

    crate::ui::right_dock::panel_header(
        "AI 运维助手",
        Some(badge),
        Some(actions),
        cx.listener(|this, _, _, cx| this.close_right_panel(cx)),
    )
}

/// 把 AI 文本按基础 Markdown 子集渲染：保留换行，围栏代码块用等宽字体 + 深色底。
fn render_ai_text(text: &str) -> AnyElement {
    let mut blocks: Vec<AnyElement> = Vec::new();
    let mut code_lines: Vec<String> = Vec::new();
    let mut in_code = false;
    let flush_code = |code_lines: &mut Vec<String>, blocks: &mut Vec<AnyElement>| {
        if code_lines.is_empty() {
            return;
        }
        let lines = std::mem::take(code_lines);
        blocks.push(
            div()
                .w_full()
                .min_w_0()
                .bg(rgb(theme::code_card_bg()))
                .border_1()
                .border_color(rgb(theme::border_soft()))
                .rounded(px(theme::radius_ctrl()))
                .px(px(theme::SPACE_2))
                .py(px(theme::SPACE_2))
                .flex()
                .flex_col()
                .font(theme::mono_font())
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_CODE))
                .text_color(rgb(theme::code_card_text()))
                .children(
                    lines
                        .into_iter()
                        .map(|line| {
                            div()
                                .child(if line.is_empty() {
                                    " ".to_string()
                                } else {
                                    line
                                })
                                .into_any_element()
                        })
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
        );
    };
    for line in text.split('\n') {
        if line.trim_start().starts_with("```") {
            if in_code {
                flush_code(&mut code_lines, &mut blocks);
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_lines.push(line.to_string());
        } else {
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .child(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line.to_string()
                    })
                    .into_any_element(),
            );
        }
    }
    if in_code {
        flush_code(&mut code_lines, &mut blocks);
    }
    if blocks.is_empty() {
        blocks.push(div().child(" ").into_any_element());
    }
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .children(blocks)
        .into_any_element()
}

fn message_view(
    idx: usize,
    msg: &ChatMessage,
    max_w: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    match msg.role {
        ChatRole::User => div()
            .self_end()
            .max_w(px(max_w))
            .flex()
            .flex_col()
            .items_end()
            .gap(px(theme::SPACE_1))
            .children(
                msg.attachments
                    .iter()
                    .map(context_attachment_card)
                    .collect::<Vec<_>>(),
            )
            .child(
                div()
                    // 用户消息用浅强调底 + 描边，避免整块深紫气泡在长对话里过于抢眼
                    .bg(rgb(theme::accent_wash()))
                    .border_1()
                    .border_color(theme::tint(theme::accent(), 0x55))
                    .text_color(rgb(theme::text()))
                    .px(px(theme::SPACE_3))
                    .py(px(theme::SPACE_2))
                    .rounded(px(theme::radius_card()))
                    .text_size(px(theme::TEXT_BODY))
                    .line_height(px(theme::LINE_BODY))
                    .child(render_ai_text(&msg.text)),
            )
            .into_any_element(),
        ChatRole::Ai => {
            let copy_text = msg.text.clone();
            div()
                .self_start()
                .max_w(px(max_w))
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::accent()))
                                .child("AI 助手"),
                        )
                        .child(widgets::button(
                            ("ai-copy-reply", idx),
                            "复制",
                            Tone::Ghost,
                            true,
                            cx.listener(move |this, _, _, cx| {
                                this.copy_ai_text(copy_text.clone(), cx)
                            }),
                        )),
                )
                .child(
                    div()
                        .bg(rgb(theme::bg()))
                        .rounded(px(theme::radius_card()))
                        .px(px(theme::SPACE_3))
                        .py(px(theme::SPACE_3))
                        .flex()
                        .flex_col()
                        .text_size(px(theme::TEXT_BODY))
                        .line_height(px(theme::LINE_BODY))
                        .text_color(rgb(theme::text()))
                        .child(render_ai_text(&msg.text))
                        .when_some(msg.command.as_ref(), |el, cmd| {
                            el.child(command_card(cmd, cx))
                        }),
                )
                .into_any_element()
        }
    }
}

fn command_card(cmd: &CommandCard, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let action_id = cmd.action_id;
    let risk = cmd.risk;
    let (risk_color, risk_bg) = match risk {
        crate::ai::RiskLevel::Low => (theme::green(), theme::green_wash()),
        crate::ai::RiskLevel::Medium => (theme::orange(), theme::neutral_wash()),
        crate::ai::RiskLevel::High => (theme::red(), theme::red_wash()),
        crate::ai::RiskLevel::Catastrophic => (theme::red(), theme::red_wash()),
    };
    let catastrophic = risk == crate::ai::RiskLevel::Catastrophic;
    let copy_command = cmd.command.clone();
    div()
        .mt(px(2.))
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .child(
            div()
                .bg(rgb(theme::code_card_bg()))
                .rounded(px(theme::radius_ctrl()))
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_3))
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .child(
                            div()
                                .px(px(theme::SPACE_2))
                                .py(px(1.))
                                .rounded(px(theme::radius_micro()))
                                .bg(rgb(risk_bg))
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_CAPTION))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(risk_color))
                                .child(risk.label()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_CAPTION))
                                .text_color(rgb(theme::text_faint()))
                                .child("AI 建议执行"),
                        )
                        .child(div().flex_1())
                        .child(widgets::button(
                            ("ai-copy-command", action_id),
                            "复制",
                            Tone::Ghost,
                            true,
                            cx.listener(move |this, _, _, cx| {
                                this.copy_ai_text(copy_command.clone(), cx)
                            }),
                        )),
                )
                .child(
                    div()
                        .font(theme::mono_font())
                        .text_size(px(theme::TEXT_LABEL))
                        .line_height(px(theme::LINE_BODY))
                        .text_color(if catastrophic {
                            rgb(theme::red())
                        } else {
                            rgb(theme::code_card_text())
                        })
                        .child(cmd.command.clone()),
                )
                .when(risk.blocks_auto(), |el| {
                    el.child(
                        div()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::red()))
                            .child(if catastrophic {
                                "极高风险命令：不会自动执行，请核对目标与参数后手动确认"
                            } else {
                                "高风险命令：即使开启「完全允许」也不会自动执行，需手动确认"
                            }),
                    )
                }),
        )
        .child(match cmd.state {
            CommandState::Pending => div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(widgets::button(
                    ("ai-confirm", action_id),
                    if catastrophic {
                        "确认执行极高风险命令"
                    } else {
                        "确认执行"
                    },
                    Tone::Primary,
                    true,
                    cx.listener(move |this, _, window, cx| {
                        this.approve_command(action_id, window, cx)
                    }),
                ))
                .child(widgets::button(
                    ("ai-reject", action_id),
                    "拒绝",
                    Tone::Neutral,
                    true,
                    cx.listener(move |this, _, _, cx| this.reject_command(action_id, cx)),
                ))
                .into_any_element(),
            CommandState::Confirmed => div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::green()))
                .child("已确认执行")
                .into_any_element(),
            CommandState::AutoApproved => div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::green()))
                .child("完全允许 · 已自动执行，结果回传 AI 继续分析")
                .into_any_element(),
            CommandState::Rejected => div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child("已拒绝")
                .into_any_element(),
            CommandState::Unavailable => div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::red()))
                .child("原终端连接已关闭，无法执行")
                .into_any_element(),
        })
}

/// 已随用户消息发送的上下文附件（展示在用户气泡上方，标明来源与行数）。
fn context_attachment_card(a: &AiAttachment) -> impl IntoElement {
    let preview = a.preview();
    let preview_text = if preview.is_empty() {
        "（无可预览内容）".to_string()
    } else {
        preview
    };
    div()
        .w_full()
        .min_w_0()
        .bg(rgb(theme::bg()))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_ctrl()))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_1))
                .child(
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::accent()))
                        .child(format!("{} · {} 行", a.source, a.lines)),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child("上下文"),
                ),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_muted()))
                .child(preview_text),
        )
}

/// 输入区上方待发送的上下文附件芯片：来源 · 行数 + 单行预览 + 右侧 × 移除。
fn pending_attachment_chip(a: &AiAttachment, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let aid = a.id;
    let preview = a.preview();
    let preview_text = if preview.is_empty() {
        "（无可预览内容）".to_string()
    } else {
        preview
    };
    div()
        .id(("ai-att-chip", aid))
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .px(px(theme::SPACE_2))
        .py(px(theme::SPACE_2))
        .rounded(px(theme::radius_ctrl()))
        .bg(rgb(theme::accent_wash_soft()))
        .border_1()
        .border_color(rgb(theme::border()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_1))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::accent()))
                                .child(format!("{} · {} 行", a.source, a.lines)),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::text_faint()))
                                .child("待发送"),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_muted()))
                        .child(preview_text),
                ),
        )
        .child(
            div()
                .id(("ai-att-remove", aid))
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .text_size(px(14.))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .hover(|s| s.bg(rgb(theme::bg())).text_color(rgb(theme::text())))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_ai_attachment(aid, cx)))
                .child("×"),
        )
        .into_any_element()
}

/// 发送按钮左侧的权限选择器：当前模式 + 下拉箭头，点开选择「请求批准 / 完全允许」。
fn approval_selector(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> impl IntoElement {
    let mode = app.ai_approval;
    let full = mode == AiApprovalMode::FullAccess;
    let open = app.ai_approval_menu_open;
    let (text_color, border_color, bg_color) = if full {
        (
            theme::orange(),
            theme::tint(theme::orange(), 0x66),
            theme::tint(theme::orange(), 0x14),
        )
    } else {
        (theme::text(), rgb(theme::border()), rgb(theme::surface()))
    };
    let menu = if open {
        Some(approval_menu(mode, cx))
    } else {
        None
    };
    div()
        .id("ai-approval-wrap")
        .relative()
        .flex_none()
        .child(
            div()
                .id("ai-approval-toggle")
                .flex()
                .items_center()
                .gap(px(theme::SPACE_1))
                .h(px(28.))
                .px(px(theme::SPACE_2))
                .rounded(px(theme::radius_ctrl()))
                .bg(bg_color)
                .border_1()
                .border_color(border_color)
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(text_color))
                .hover(|s| s.bg(rgb(theme::bg())))
                // 点按钮自身不触发外层面板的「点其他区域收起菜单」
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_ai_approval_menu(cx)))
                .child(mode.label())
                .child(widgets::icon(
                    if open {
                        icon::CHEVRON_UP
                    } else {
                        icon::CHEVRON_DOWN
                    },
                    11.,
                    text_color,
                )),
        )
        .when_some(menu, |el, menu| el.child(menu))
}

/// 权限下拉浮层：锚定在权限按钮上方、右对齐，不撑高面板布局；盖在输入区之上绘制。
fn approval_menu(current: AiApprovalMode, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    for (idx, mode) in AiApprovalMode::ALL.into_iter().enumerate() {
        let selected = mode == current;
        let accent = if mode == AiApprovalMode::FullAccess {
            theme::orange()
        } else {
            theme::accent()
        };
        rows.push(
            div()
                .id(("ai-approval-option", idx))
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_2))
                .cursor_pointer()
                .when(selected, |el| el.bg(theme::tint(accent, 0x14)))
                .when(!selected, |el| el.hover(|s| s.bg(rgb(theme::row_hover()))))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_ai_approval(mode, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_LABEL))
                                .line_height(px(theme::LINE_LABEL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(if selected { accent } else { theme::text() }))
                                .child(mode.label()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::text_faint()))
                                .child(mode.description()),
                        ),
                )
                .when(selected, |el| {
                    el.child(
                        div()
                            .flex_none()
                            .text_size(px(theme::TEXT_LABEL))
                            .line_height(px(theme::LINE_LABEL))
                            .text_color(rgb(accent))
                            .child("✓"),
                    )
                })
                .into_any_element(),
        );
    }

    div()
        .id("ai-approval-menu")
        .absolute()
        .right(px(0.))
        .bottom(px(32.))
        .w(px(190.))
        .flex()
        .flex_col()
        .py(px(theme::SPACE_1))
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_ctrl()))
        .overflow_hidden()
        // 菜单内部按下不冒泡到面板/根节点，否则选项还没点到菜单就被收起
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .children(rows)
        .into_any_element()
}

fn input_area(
    app: &StarsTermAiApp,
    ai_focused: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let border_color = if ai_focused {
        theme::accent()
    } else {
        theme::border()
    };
    let busy = app.active_ai_busy();
    let has_session = app.session().is_some();
    let pending: Vec<AiAttachment> = app.active_ai_attachments().to_vec();
    let input_lines = app.ai_input.read(cx).text().split('\n').count();
    let input_h = (input_lines.clamp(3, 6) as f32) * 22.0;
    div()
        .flex_none()
        .border_t_1()
        .border_color(rgb(theme::border_soft()))
        .p(px(theme::SPACE_3))
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .when(!pending.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE_2))
                    .children(
                        pending
                            .iter()
                            .map(|a| pending_attachment_chip(a, cx))
                            .collect::<Vec<_>>(),
                    ),
            )
        })
        .child(
            div()
                .id("ai-input-shell")
                .h(px(input_h))
                .w_full()
                .px(px(theme::SPACE_3))
                .py(px(theme::SPACE_3))
                .bg(rgb(theme::surface()))
                .border_1()
                .border_color(rgb(border_color))
                .rounded(px(theme::radius_ctrl()))
                .overflow_y_scroll()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .text_color(rgb(theme::text()))
                // Enter 发送、Shift+Enter 换行：TextInput 在回车提交模式下不消费 Enter，冒泡到这里发送
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let ks = &event.keystroke;
                    if ks.key.eq_ignore_ascii_case("enter") && !ks.modifiers.shift {
                        cx.stop_propagation();
                        this.send_ai(window, cx);
                    }
                }))
                .child(app.ai_input.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(app.ai_approval.footer_hint()),
                )
                .child(approval_selector(app, cx))
                .child(if has_session && busy {
                    widgets::button(
                        "ai-stop",
                        "停止",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.stop_ai(cx)),
                    )
                    .into_any_element()
                } else if has_session {
                    widgets::button(
                        "ai-send",
                        "发送",
                        Tone::Primary,
                        true,
                        cx.listener(|this, _, window, cx| this.send_ai(window, cx)),
                    )
                    .into_any_element()
                } else {
                    // 当前没有会话时禁止发送：按钮置灰且不响应点击 / 回车发送会被 send_ai 拦截
                    widgets::button_disabled("ai-send", "发送", true).into_any_element()
                }),
        )
}

//! 右侧 AI 运维助手面板：对话记录（用户气泡 / AI 气泡 + 命令确认卡片）+ 底部输入区。
//!
//! AI 给出的每条命令默认以卡片形式呈现，由用户点「确认执行」或「拒绝」；
//! 输入区可选「请求批准 / 完全允许」权限模式：「完全允许」时命令自动执行并记入审计日志，
//! 执行结果会回传模型继续分析并自动执行下一步，直到模型给出最终结论或达到单轮步数上限。

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, TextAlign, TextRun, Window, WrappedLine, div,
    fill, point, prelude::*, px, rgb, size,
};

use crate::app::{AiTextSelection, StarsTermAiApp};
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
    window: &mut Window,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    // 随面板拖拽宽度自适应消息气泡最大宽度，宽面板下不至于只占左侧一小条。
    let bubble_max_w = (panel_w - 48.).clamp(220., 420.);
    let active_session_id = app.active_session;
    let selected = app.ai_text_selection.clone();
    let output_focus = app.ai_output_focus.clone();
    let messages: Vec<AnyElement> = app
        .active_ai_messages()
        .iter()
        .enumerate()
        .map(|(idx, msg)| {
            let mut msg_ctx = AiMessageCtx {
                max_w: bubble_max_w,
                session_id: active_session_id,
                selection: selected.clone(),
                focus: output_focus.clone(),
                window: &mut *window,
            };
            message_view(idx, msg, &mut msg_ctx, cx)
        })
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
        // 拖选 AI 输出后在面板任意位置松开鼠标都结束拖选，避免移出文本块后仍处于拖选态。
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.ai_selecting {
                    this.ai_selecting = false;
                    cx.notify();
                }
            }),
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
                        "尚未配置 AI 模型接口：打开右下角「设置」→「AI 助手」，填写接口地址、模型名称与 API Key 后即可使用。"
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
    // 模型徽标最大宽度随面板宽度收缩，给标题、关闭按钮留足空间。
    let badge_max_w = (panel_w - 150.).clamp(56., 140.);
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
    crate::ui::right_dock::panel_header(
        "AI 运维助手",
        Some(badge),
        None,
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

/// AI 输出文本的排版缓存：按实际内容宽度换行后的各行布局 + 每行在原文中的字节偏移。
struct AiTextLayout {
    lines: Vec<WrappedLine>,
    line_offsets: Vec<usize>,
    line_height: Pixels,
    total_height: Pixels,
    width: Pixels,
    text_len: usize,
}

fn build_ai_text_layout(text: &str, wrap_width: f32, window: &Window) -> AiTextLayout {
    let font_size = px(theme::TEXT_BODY);
    let line_height = px(theme::LINE_BODY);
    let shared: gpui::SharedString = text.to_string().into();
    let run = TextRun {
        len: shared.len(),
        font: theme::ui_font(),
        color: rgb(theme::text()).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let lines: Vec<WrappedLine> = window
        .text_system()
        .shape_text(
            shared,
            font_size,
            &[run],
            Some(px(wrap_width.max(60.))),
            None,
        )
        .map(|v| v.into_iter().collect())
        .unwrap_or_default();
    let mut line_offsets = Vec::with_capacity(lines.len());
    let mut offset = 0usize;
    for line in text.split('\n') {
        line_offsets.push(offset);
        offset += line.len() + 1;
    }
    let mut total_height = px(0.);
    let mut width = px(1.);
    for line in &lines {
        let lh = line.size(line_height).height;
        total_height += lh;
        width = width.max(line.width());
    }
    if lines.is_empty() {
        total_height = line_height;
    }
    AiTextLayout {
        lines,
        line_offsets,
        line_height,
        total_height,
        width,
        text_len: text.len(),
    }
}

fn ai_hit_index(layout: &AiTextLayout, bounds: Bounds<Pixels>, position: Point<Pixels>) -> usize {
    let x = position.x - bounds.left();
    let y = position.y - bounds.top();
    if y < px(0.) {
        return 0;
    }
    let mut top = px(0.);
    let lh = layout.line_height;
    for (i, line) in layout.lines.iter().enumerate() {
        let h = line.size(lh).height;
        if y < top + h || i + 1 == layout.lines.len() {
            let base = layout.line_offsets.get(i).copied().unwrap_or(0);
            let local_y = (y - top).clamp(px(0.), (h - px(0.01)).max(px(0.)));
            let idx = match line.closest_index_for_position(point(x, local_y), lh) {
                Ok(idx) | Err(idx) => idx,
            };
            return (base + idx.min(line.len())).min(layout.text_len);
        }
        top += h;
    }
    layout.text_len
}

fn paint_ai_selection(
    layout: &AiTextLayout,
    selection: Range<usize>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let lh = layout.line_height;
    let color = theme::tint(theme::accent(), 0x48);
    let mut top = px(0.);
    for (i, line) in layout.lines.iter().enumerate() {
        let base = layout.line_offsets.get(i).copied().unwrap_or(0);
        let len = line.len();
        let line_end = base + len;
        let range_start = selection.start.max(base);
        let range_end = selection.end.min(line_end);
        let covers_newline =
            i + 1 < layout.lines.len() && selection.start <= line_end && selection.end > line_end;
        if range_start < range_end || covers_newline {
            let a = range_start.saturating_sub(base).min(len);
            let b = if covers_newline {
                len
            } else {
                range_end.saturating_sub(base).min(len)
            };
            let boundaries = line.wrap_boundaries();
            let mut row_start = 0usize;
            for k in 0..=boundaries.len() {
                let row_end = if k < boundaries.len() {
                    let wb = &boundaries[k];
                    line.runs()
                        .get(wb.run_ix)
                        .and_then(|run| run.glyphs.get(wb.glyph_ix))
                        .map(|glyph| glyph.index)
                        .unwrap_or(len)
                } else {
                    len
                };
                let s = a.max(row_start);
                let e = b.min(row_end);
                if s < e {
                    let row_start_x = line.unwrapped_layout.x_for_index(row_start);
                    let xs = line.unwrapped_layout.x_for_index(s) - row_start_x;
                    let xe = line.unwrapped_layout.x_for_index(e) - row_start_x;
                    let rect = Bounds::new(
                        point(
                            bounds.left() + xs.max(px(0.)),
                            bounds.top() + top + lh * (k as f32),
                        ),
                        size((xe - xs).max(px(2.)), lh),
                    );
                    window.paint_quad(fill(rect, color));
                }
                row_start = row_end;
            }
        }
        top += line.size(lh).height;
    }
}

/// 可鼠标拖选复制的 AI 输出文本块：拖选高亮，Ctrl+C / 右键复制选区，Ctrl+A 全选。
/// 渲染一条 AI 消息所需的共享上下文（避免参数列表过长）。
struct AiMessageCtx<'a> {
    max_w: f32,
    session_id: u64,
    selection: Option<AiTextSelection>,
    focus: gpui::FocusHandle,
    window: &'a mut Window,
}

fn selectable_ai_reply(
    idx: usize,
    text: &str,
    ctx: &mut AiMessageCtx<'_>,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let max_w = ctx.max_w;
    let session_id = ctx.session_id;
    let focus = ctx.focus.clone();
    let selected_range = ctx
        .selection
        .as_ref()
        .filter(|sel| sel.session_id == session_id && sel.message_idx == idx)
        .map(AiTextSelection::range)
        .filter(|range| !range.is_empty());
    let window = &mut *ctx.window;
    let content_w = (max_w - theme::SPACE_3 * 2.).max(120.);
    let layout = Rc::new(build_ai_text_layout(text, content_w, window));
    let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

    let paint_layout = layout.clone();
    let prepaint_bounds = bounds_cell.clone();
    let canvas = gpui::canvas(
        move |bounds, _window, _cx| {
            prepaint_bounds.set(Some(bounds));
        },
        move |bounds, _, window, cx| {
            if let Some(range) = selected_range.clone() {
                paint_ai_selection(&paint_layout, range, bounds, window);
            }
            let lh = paint_layout.line_height;
            let mut top = px(0.);
            for line in &paint_layout.lines {
                let h = line.size(lh).height;
                let origin = point(bounds.left(), bounds.top() + top);
                let line_bounds =
                    Bounds::new(origin, size(bounds.size.width.max(paint_layout.width), h));
                let _ = line.paint(origin, lh, TextAlign::Left, Some(line_bounds), window, cx);
                top += h;
            }
        },
    )
    .w(layout.width)
    .h(layout.total_height);

    let down_layout = layout.clone();
    let down_bounds = bounds_cell.clone();
    let move_layout = layout.clone();
    let move_bounds = bounds_cell.clone();
    div()
        .id(("ai-selectable-output", idx))
        .w(layout.width)
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                window.focus(&this.ai_output_focus, cx);
                if let Some(bounds) = down_bounds.get() {
                    let hit = ai_hit_index(&down_layout, bounds, ev.position);
                    this.ai_selecting = true;
                    this.ai_text_selection = Some(AiTextSelection {
                        session_id,
                        message_idx: idx,
                        anchor: hit,
                        cursor: hit,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
            if !this.ai_selecting {
                return;
            }
            let Some(bounds) = move_bounds.get() else {
                return;
            };
            let hit = ai_hit_index(&move_layout, bounds, ev.position);
            if let Some(sel) = this.ai_text_selection.as_mut()
                && sel.session_id == session_id
                && sel.message_idx == idx
                && sel.cursor != hit
            {
                sel.cursor = hit;
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.ai_selecting {
                    this.ai_selecting = false;
                    cx.notify();
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                if this.copy_ai_selection(cx) {
                    cx.stop_propagation();
                }
            }),
        )
        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
            let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
            let key = ev.keystroke.key.to_lowercase();
            if ctrl && key == "c" {
                this.copy_ai_selection(cx);
                cx.stop_propagation();
            } else if ctrl && key == "a" {
                this.select_all_ai_message(idx, cx);
                cx.stop_propagation();
            }
        }))
        .child(canvas)
        .into_any_element()
}

fn message_view(
    idx: usize,
    msg: &ChatMessage,
    ctx: &mut AiMessageCtx<'_>,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let max_w = ctx.max_w;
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
            let reply = selectable_ai_reply(idx, &msg.text, ctx, cx);
            div()
                .self_start()
                .max_w(px(max_w))
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_1))
                .child(
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::accent()))
                        .child("AI 助手"),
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
                        .child(reply)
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
    let input_h = app.ai_input_height.clamp(72., 420.);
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
        // 输入框顶部拖动条：按住向上拖动放大输入区域。
        .child(
            div()
                .id("ai-input-resize-handle")
                .group("ai-input-resize-handle")
                .w_full()
                .h(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_row_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                        this.ai_input_drag = Some((f32::from(ev.position.y), this.ai_input_height));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(32.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(theme::border()))
                        .group_hover("ai-input-resize-handle", |s| s.bg(rgb(theme::accent()))),
                ),
        )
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
                .overflow_hidden()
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

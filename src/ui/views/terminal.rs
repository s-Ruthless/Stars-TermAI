//! 终端视图：按行渲染远端 PTY 输出（流式 ANSI 解析后的行缓冲）。
//! 支持按实测字宽/行高虚拟化、软换行 / 横向滚动、字符级选区、搜索高亮与输入法组合文本。

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, ElementInputHandler, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, ScrollEvent, div, img, point, prelude::*, px, rgb,
};

use crate::app::StarsTermAiApp;
use crate::config::CursorStyle;
use crate::model::{ConnState, TerminalConn};
use crate::protocol::vte::{CharStyle, LineKind, TermColor, TerminalLine};
use crate::theme;

const VIRTUAL_OVERSCAN: usize = 6;
const FALLBACK_VIEWPORT_H: f32 = 640.0;
const FALLBACK_VIEWPORT_W: f32 = 900.0;
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 14.0;
/// 关闭自动换行时告知远端 PTY 的超宽列数，避免 readline 按可视宽度折行后再回写。
const UNWRAPPED_PTY_COLS: u32 = 1000;

/// 行高估算（滚动定位等无法访问 TextSystem 的场景）；缩放比例 clamp 在 0.9–1.4。
pub fn line_height(settings: &crate::config::Settings) -> f32 {
    let size = settings.terminal_font_size as f32;
    (size + 9.0) * settings.terminal_line_height_scale.clamp(0.9, 1.4)
}

/// 终端字符单元格尺寸（宽、行高），优先使用字体系统实测 'm' advance 与升降部度量。
fn terminal_metrics(cx: &Context<StarsTermAiApp>, app: &StarsTermAiApp) -> (f32, f32) {
    let font_size = app.settings.terminal_font_size as f32;
    let font = theme::mono_font();
    let ts = cx.text_system();
    let font_id = ts.resolve_font(&font);
    let measured_w = ts
        .advance(font_id, px(font_size), 'm')
        .map(|s| f32::from(s.width))
        .unwrap_or(font_size * 0.6);
    let char_w = if measured_w.is_finite() && measured_w > 2.0 {
        measured_w
    } else {
        (font_size * 0.6).max(6.0)
    };
    let asc = f32::from(ts.ascent(font_id, px(font_size)));
    let desc = f32::from(ts.descent(font_id, px(font_size)));
    let base_h = if asc + desc > font_size * 0.5 {
        (asc + desc + 4.0).max(font_size + 4.0)
    } else {
        font_size + 9.0
    };
    let line_h = (base_h * app.settings.terminal_line_height_scale.clamp(0.9, 1.4)).max(12.0);
    (char_w, line_h)
}

#[derive(Clone)]
struct VisualRow {
    logical: usize,
    start: usize,
    end: usize,
    cont: bool,
}

fn char_cols(ch: char) -> usize {
    let c = ch as u32;
    if (0x1100..=0x115F).contains(&c)
        || (0x2E80..=0xA4CF).contains(&c)
        || (0xAC00..=0xD7A3).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFE30..=0xFE6F).contains(&c)
        || (0xFF00..=0xFF60).contains(&c)
        || (0xFFE0..=0xFFE6).contains(&c)
        || (0x20000..=0x3FFFD).contains(&c)
    {
        2
    } else {
        1
    }
}

fn visual_rows_for_line(
    idx: usize,
    text: &str,
    soft_wrap: bool,
    wrap_cols: usize,
    out: &mut Vec<VisualRow>,
) {
    if !soft_wrap || wrap_cols < 8 {
        out.push(VisualRow {
            logical: idx,
            start: 0,
            end: text.chars().count(),
            cont: false,
        });
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        out.push(VisualRow {
            logical: idx,
            start: 0,
            end: 0,
            cont: false,
        });
        return;
    }
    let mut pos = 0usize;
    let mut first = true;
    while pos < chars.len() {
        let cap = if first {
            wrap_cols
        } else {
            wrap_cols.saturating_sub(2).max(4)
        };
        let start = pos;
        let mut used = 0usize;
        while pos < chars.len() {
            let w = char_cols(chars[pos]);
            if used > 0 && used + w > cap {
                break;
            }
            used += w;
            pos += 1;
        }
        out.push(VisualRow {
            logical: idx,
            start,
            end: pos,
            cont: !first,
        });
        first = false;
    }
}

type SelPoint = (usize, Option<usize>);
type SelRange = (SelPoint, SelPoint);

fn selection_points(app: &StarsTermAiApp, conn_id: u64) -> Option<SelRange> {
    let sel = app.term_selection.as_ref()?;
    if sel.conn_id != conn_id {
        return None;
    }
    let a = (sel.anchor, sel.anchor_col);
    let b = (sel.focus, sel.focus_col);
    let ka = (a.0, a.1.unwrap_or(usize::MAX));
    let kb = (b.0, b.1.unwrap_or(usize::MAX));
    if ka <= kb { Some((a, b)) } else { Some((b, a)) }
}

fn row_selection_cols(
    sel: Option<SelRange>,
    row: &VisualRow,
    line_len: usize,
) -> Option<(usize, usize)> {
    let ((sl, sc), (el, ec)) = sel?;
    if row.logical < sl || row.logical > el {
        return None;
    }
    let s = if row.logical == sl {
        sc.unwrap_or(0)
    } else {
        0
    };
    let e = if row.logical == el {
        ec.unwrap_or(line_len).min(line_len)
    } else {
        line_len
    };
    let lo = s.max(row.start);
    let hi = e.min(row.end);
    if lo < hi { Some((lo, hi)) } else { None }
}

fn find_hits(line: &str, query_lower: &str) -> Vec<(usize, usize)> {
    if query_lower.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = line.chars().collect();
    let q: Vec<char> = query_lower.chars().collect();
    let mut out = Vec::new();
    if q.is_empty() || chars.len() < q.len() {
        return out;
    }
    let mut i = 0;
    while i + q.len() <= chars.len() {
        let mut ok = true;
        for (k, qc) in q.iter().enumerate() {
            let lc = chars[i + k].to_lowercase().next().unwrap_or(chars[i + k]);
            if lc != *qc {
                ok = false;
                break;
            }
        }
        if ok {
            out.push((i, i + q.len()));
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

fn line_styles(line: &TerminalLine) -> Vec<CharStyle> {
    let mut styles = Vec::new();
    for span in &line.spans {
        for _ in span.text.chars() {
            styles.push(span.style);
        }
    }
    let total = line.text.chars().count();
    if styles.len() < total {
        styles.resize(total, CharStyle::default());
    }
    styles
}

fn ansi_hex(color: TermColor, fallback: u32) -> u32 {
    const BASE16_DARK: [u32; 16] = [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x0FA8CD, 0xE5E5E5, 0x666666,
        0xF14C4C, 0x23D18B, 0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xFFFFFF,
    ];
    const BASE16_LIGHT: [u32; 16] = [
        0x1F2328, 0xCF222E, 0x116329, 0x9A6700, 0x0550AE, 0x8250DF, 0x1B7C83, 0x6E7781, 0x57606A,
        0xA40E26, 0x1A7F37, 0x7D4E00, 0x0969DA, 0xA475F9, 0x3192AA, 0x24292F,
    ];
    let base16: &[u32; 16] = if theme::terminal_follows_ui() {
        &BASE16_LIGHT
    } else {
        &BASE16_DARK
    };
    match color {
        TermColor::Default => fallback,
        TermColor::Indexed(i) if i < 16 => base16[i as usize],
        TermColor::Indexed(i) if i < 232 => {
            let n = i - 16;
            let levels = [0u32, 95, 135, 175, 215, 255];
            let r = levels[(n / 36) as usize];
            let g = levels[((n / 6) % 6) as usize];
            let b = levels[(n % 6) as usize];
            (r << 16) | (g << 8) | b
        }
        TermColor::Indexed(i) => {
            let v = 8u32 + (i as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
        TermColor::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
    }
}

fn line_text_color(kind: LineKind) -> u32 {
    match kind {
        LineKind::Banner => theme::term_muted(),
        LineKind::Command => theme::term_prompt(),
        LineKind::Output => theme::term_out(),
        LineKind::Error => theme::term_err(),
    }
}

/// 把视觉行 [start,end) 的字符按 ANSI 样式、选区、搜索命中切成同色 run 渲染。
fn render_row_content(
    chars: &[char],
    styles: &[CharStyle],
    row: &VisualRow,
    fallback: u32,
    sel_range: Option<(usize, usize)>,
    hits: &[(usize, usize)],
    active_hit: bool,
) -> Vec<AnyElement> {
    struct Run {
        text: String,
        fg: u32,
        bg: Option<u32>,
        bold: bool,
        underline: bool,
    }
    let mut runs: Vec<Run> = Vec::new();
    for (idx, &ch) in chars
        .iter()
        .enumerate()
        .take(row.end.min(chars.len()))
        .skip(row.start.min(chars.len()))
    {
        let st = styles.get(idx).copied().unwrap_or_default();
        let mut fg = ansi_hex(st.fg, fallback);
        let mut bg = match st.bg {
            TermColor::Default => None,
            other => Some(ansi_hex(other, theme::term_bg())),
        };
        if st.inverse {
            let inv_fg = bg.unwrap_or(theme::term_bg());
            bg = Some(fg);
            fg = inv_fg;
        }
        let in_hit = hits.iter().any(|(s, e)| idx >= *s && idx < *e);
        let in_sel = sel_range.is_some_and(|(s, e)| idx >= s && idx < e);
        if in_hit {
            bg = Some(if active_hit {
                theme::search_hit_active()
            } else {
                theme::search_hit()
            });
        } else if in_sel {
            bg = Some(theme::term_selection());
        }
        if let Some(last) = runs.last_mut()
            && last.fg == fg
            && last.bg == bg
            && last.bold == st.bold
            && last.underline == st.underline
        {
            last.text.push(ch);
        } else {
            runs.push(Run {
                text: ch.to_string(),
                fg,
                bg,
                bold: st.bold,
                underline: st.underline,
            });
        }
    }
    if runs.is_empty() {
        return vec![div().child(" ").into_any_element()];
    }
    runs.into_iter()
        .map(|r| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(rgb(r.fg))
                .when_some(r.bg, |el, c| el.bg(rgb(c)))
                .when(r.bold, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(r.underline, |el| el.underline())
                .child(r.text)
                .into_any_element()
        })
        .collect()
}

/// 光标尺寸与形状：(宽, 高, 是否下划线样式, 行高)。
fn cursor_dims(
    font_size: f32,
    cell_w: f32,
    line_h: f32,
    style: CursorStyle,
) -> (f32, f32, bool, f32) {
    match style {
        CursorStyle::Block => (cell_w, font_size + 2.0, false, line_h),
        CursorStyle::Bar => (2.0, font_size + 2.0, false, line_h),
        CursorStyle::Underline => (cell_w, 2.0, true, line_h),
    }
}

#[allow(clippy::too_many_arguments)]
fn visual_row_view(
    conn_id: u64,
    line: &TerminalLine,
    row: &VisualRow,
    selected: Option<(usize, usize)>,
    hits: &[(usize, usize)],
    active_hit: bool,
    char_w: f32,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let color = line_text_color(line.kind);
    let chars: Vec<char> = line.text.chars().collect();
    let styles = line_styles(line);
    let row_start = row.start;
    let row_end = row.end;
    let logical = row.logical;
    let cont = row.cont;
    let content = render_row_content(&chars, &styles, row, color, selected, hits, active_hit);
    let pick = move |this: &mut StarsTermAiApp,
                     ev: &MouseDownEvent,
                     col: Option<usize>,
                     cx: &mut Context<StarsTermAiApp>| {
        let c = col.unwrap_or_else(|| {
            let left = f32::from(this.terminal_scroll.bounds().origin.x) + PAD_X;
            let scroll_x = -f32::from(this.terminal_scroll.offset().x);
            let rel = (f32::from(ev.position.x) - left - scroll_x) / char_w.max(1.0);
            let c = row_start + rel.floor().max(0.0) as usize;
            c.clamp(row_start, row_end)
        });
        this.start_terminal_selection_at(conn_id, logical, Some(c), cx);
    };
    let mut el = div()
        .id(("term-line", logical as u64 * 4096 + row_start as u64))
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .whitespace_nowrap()
        .text_color(rgb(color))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                window.focus(&this.terminal_focus, cx);
                pick(this, ev, None, cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                let left = f32::from(this.terminal_scroll.bounds().origin.x) + PAD_X;
                let scroll_x = -f32::from(this.terminal_scroll.offset().x);
                let rel = (f32::from(ev.position.x) - left - scroll_x) / char_w.max(1.0);
                let c = (row_start + rel.floor().max(0.0) as usize).clamp(row_start, row_end);
                this.extend_terminal_selection_at(conn_id, logical, Some(c), cx);
            }
        }));
    if cont {
        el = el.child(div().flex_none().w(px(char_w * 2.0)).child(""));
    }
    el = el.children(content);
    if cont {
        el = el.child(
            div()
                .absolute()
                .top(px(0.))
                .right(px(4.))
                .w(px(8.))
                .h_full()
                .bg(rgb(theme::text_faint()))
                .opacity(0.35),
        );
    }
    el.into_any_element()
}

/// 终端横向滚动条几何信息：(视口宽度, 最大横向偏移, 轨道长度, 滑块长度)。
fn hscroll_geometry(app: &StarsTermAiApp) -> Option<(f32, f32, f32, f32)> {
    let max_x = f32::from(app.terminal_scroll.max_offset().x);
    let viewport = f32::from(app.terminal_scroll.bounds().size.width);
    if max_x <= 0.5 || viewport <= 1.0 {
        return None;
    }
    let track = (viewport - theme::SCROLLBAR_INSET * 2.0).max(1.0);
    let content = viewport + max_x;
    let thumb = (track * viewport / content).clamp(theme::SCROLLBAR_MIN_THUMB.min(track), track);
    Some((viewport, max_x, track, thumb))
}

/// 设置终端横向滚动位置（像素，0 = 最左，max_x = 最右），保留纵向偏移。
fn set_terminal_scroll_x(app: &mut StarsTermAiApp, offset_x: f32) {
    let max_x = f32::from(app.terminal_scroll.max_offset().x).max(0.0);
    let x = offset_x.clamp(0.0, max_x);
    let y = app.terminal_scroll.offset().y;
    app.terminal_scroll.set_offset(point(px(-x), y));
}

/// 按住底部横向滑块拖动时，根据鼠标横向位移更新滚动偏移。
fn update_hscroll_drag(this: &mut StarsTermAiApp, mouse_x: f32, cx: &mut Context<StarsTermAiApp>) {
    let Some((start_x, start_offset)) = this.terminal_hscroll_drag else {
        return;
    };
    let Some((_, max_x, track, thumb)) = hscroll_geometry(this) else {
        return;
    };
    let travel = (track - thumb).max(1.0);
    let next = start_offset + (mouse_x - start_x) * max_x / travel;
    set_terminal_scroll_x(this, next);
    cx.notify();
}

pub fn render(
    app: &StarsTermAiApp,
    tab: &TerminalConn,
    cx: &mut Context<StarsTermAiApp>,
) -> impl IntoElement {
    let font_size = app.settings.terminal_font_size as f32;
    let (char_w, line_height) = terminal_metrics(cx, app);
    let cursor_style = app.settings.cursor_style;
    let soft_wrap = app.settings.terminal_soft_wrap;
    let selection = selection_points(app, tab.id);

    let viewport_w = {
        let w = f32::from(app.terminal_scroll.bounds().size.width);
        if w > 40.0 { w } else { FALLBACK_VIEWPORT_W }
    };
    let wrap_cols = ((viewport_w - PAD_X * 2.0) / char_w.max(1.0))
        .floor()
        .max(0.0) as usize;
    let total_rows = tab.terminal.display_line_count();
    let completed = tab.terminal.lines.len();
    let search_query = if app.terminal_search_open {
        app.terminal_search_input
            .read(cx)
            .text()
            .trim()
            .to_lowercase()
    } else {
        String::new()
    };
    let active_match = app
        .terminal_search_matches
        .get(if app.terminal_search_matches.is_empty() {
            0
        } else {
            app.terminal_search_index % app.terminal_search_matches.len()
        })
        .copied();

    // 构建视觉行（逻辑行 → 1..N 条换行后的显示行）
    let mut visuals: Vec<VisualRow> = Vec::with_capacity(total_rows);
    let mut max_cols = 0usize;
    for idx in 0..total_rows {
        let text = tab.terminal.line_text(idx);
        max_cols = max_cols.max(text.chars().map(char_cols).sum());
        visual_rows_for_line(idx, &text, soft_wrap, wrap_cols, &mut visuals);
    }
    let total_visual = visuals.len();

    let viewport_h = {
        let h = f32::from(app.terminal_scroll.bounds().size.height);
        if h > 1.0 { h } else { FALLBACK_VIEWPORT_H }
    };
    let scroll_y = (-f32::from(app.terminal_scroll.offset().y)).max(0.0);
    let first_visible = ((scroll_y - PAD_Y).max(0.0) / line_height).floor() as usize;
    let first = first_visible
        .saturating_sub(VIRTUAL_OVERSCAN)
        .min(total_visual.saturating_sub(1));
    let rows_in_view = (viewport_h / line_height).ceil() as usize + VIRTUAL_OVERSCAN * 2 + 2;
    let end = (first + rows_in_view).min(total_visual);

    let mut rows: Vec<AnyElement> = Vec::with_capacity(end.saturating_sub(first) + 2);
    if first > 0 {
        rows.push(
            div()
                .flex_none()
                .h(px(first as f32 * line_height))
                .into_any_element(),
        );
    }
    let cursor_dims = cursor_dims(font_size, char_w, line_height, cursor_style);
    let comp = app.terminal_composition.as_deref();

    for vrow in &visuals[first..end] {
        let logical = vrow.logical;
        let line_len = if logical < completed {
            tab.terminal.lines[logical].text.chars().count()
        } else {
            tab.terminal.current_text().chars().count()
        };
        let sel_cols = row_selection_cols(selection, vrow, line_len);
        if logical < completed {
            let line = &tab.terminal.lines[logical];
            let hits = if search_query.is_empty() {
                Vec::new()
            } else {
                find_hits(&line.text, &search_query)
            };
            rows.push(visual_row_view(
                tab.id,
                line,
                vrow,
                sel_cols,
                &hits,
                active_match == Some(logical),
                char_w,
                cx,
            ));
        } else {
            let current_text = tab.terminal.current_text();
            let before_chars = tab.terminal.current_parts().0.chars().count();
            let is_last_visual = visuals
                .iter()
                .rev()
                .find(|v| v.logical == logical)
                .map(|v| v.start == vrow.start)
                .unwrap_or(true);
            let cursor_here =
                before_chars >= vrow.start && before_chars <= vrow.end && is_last_visual;
            if is_last_visual {
                // 在最后一条视觉行按光标前后拆分渲染，保证光标位置准确。
                let chars: Vec<char> = current_text.chars().collect();
                let s = vrow.start.min(chars.len());
                let e = vrow.end.min(chars.len());
                let before_end = before_chars.clamp(s, e);
                let before_slice: String = chars[s..before_end].iter().collect();
                let after_slice: String = chars[before_end..e].iter().collect();
                let show_cursor = tab.state == ConnState::Connected
                    && tab.terminal.cursor_visible()
                    && cursor_here;
                let (w, h, underline, line_h) = cursor_dims;
                let tab_id = tab.id;
                let vrow_start = vrow.start;
                let vrow_end = vrow.end;
                let mut el = div()
                    .id((
                        "term-current-line",
                        logical as u64 * 4096 + vrow.start as u64,
                    ))
                    .relative()
                    .flex()
                    .flex_none()
                    .w_full()
                    .items_center()
                    .whitespace_nowrap()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.terminal_focus, cx);
                            let left = f32::from(this.terminal_scroll.bounds().origin.x) + PAD_X;
                            let scroll_x = -f32::from(this.terminal_scroll.offset().x);
                            let rel =
                                (f32::from(ev.position.x) - left - scroll_x) / char_w.max(1.0);
                            let c = (vrow_start + rel.floor().max(0.0) as usize)
                                .clamp(vrow_start, vrow_end);
                            this.start_terminal_selection_at(tab_id, logical, Some(c), cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            let left = f32::from(this.terminal_scroll.bounds().origin.x) + PAD_X;
                            let scroll_x = -f32::from(this.terminal_scroll.offset().x);
                            let rel =
                                (f32::from(ev.position.x) - left - scroll_x) / char_w.max(1.0);
                            let c = (vrow_start + rel.floor().max(0.0) as usize)
                                .clamp(vrow_start, vrow_end);
                            this.extend_terminal_selection_at(tab_id, logical, Some(c), cx);
                        }
                    }));
                if vrow.cont {
                    el = el.child(div().flex_none().w(px(char_w * 2.0)));
                }
                let _ = (s, e);
                el = el.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(rgb(theme::term_text()))
                        .when(sel_cols.is_some(), |d| d.bg(rgb(theme::term_selection())))
                        .child(before_slice),
                );
                if show_cursor {
                    let bar = div()
                        .flex_none()
                        .w(px(w))
                        .h(px(h))
                        .bg(rgb(theme::term_text()))
                        .opacity(if app.cursor_blink_on { 1.0 } else { 0.0 });
                    if underline {
                        el = el.child(
                            div()
                                .flex_none()
                                .mx(px(0.5))
                                .h(px(line_h))
                                .flex()
                                .items_end()
                                .child(bar),
                        );
                    } else {
                        el = el.child(div().flex_none().mx(px(0.5)).child(bar));
                    }
                }
                if let Some(comp_text) = comp {
                    el = el.child(
                        div()
                            .flex_none()
                            .px(px(2.))
                            .border_b_1()
                            .border_color(rgb(theme::accent()))
                            .text_color(rgb(theme::accent()))
                            .child(comp_text.to_string()),
                    );
                }
                el = el.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(rgb(theme::term_text()))
                        .child(after_slice),
                );
                rows.push(el.into_any_element());
            } else {
                // 续行（非光标所在视觉行）按普通只读文本渲染，支持拖选。
                let tmp = TerminalLine {
                    kind: LineKind::Output,
                    text: current_text.clone(),
                    spans: Vec::new(),
                };
                rows.push(visual_row_view(
                    tab.id,
                    &tmp,
                    vrow,
                    sel_cols,
                    &[],
                    false,
                    char_w,
                    cx,
                ));
            }
        }
    }
    if end < total_visual {
        rows.push(
            div()
                .flex_none()
                .h(px((total_visual - end) as f32 * line_height))
                .into_any_element(),
        );
    }

    let hint = match tab.state {
        ConnState::Connecting => Some(("正在连接远端主机…".to_string(), theme::term_out())),
        ConnState::Disconnected => Some((
            "连接已断开 · 点击左侧主机重新打开终端；仍可拖选后右键复制".to_string(),
            theme::term_err(),
        )),
        ConnState::Connected => None,
    };
    let conn_id = tab.id;
    let bg_image = {
        let path = app.settings.app_background_image.trim();
        if path.is_empty() || !std::path::Path::new(path).is_file() {
            None
        } else {
            Some(PathBuf::from(path))
        }
    };

    let term_radius = (theme::radius_card() - 1.0).max(0.0);
    let mut canvas = div()
        .id("terminal-canvas")
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(theme::term_bg()))
        .rounded(px(term_radius));
    if let Some(path) = bg_image {
        canvas = canvas
            .child(
                div().absolute().top(px(0.)).left(px(0.)).size_full().child(
                    img(path)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .rounded(px(term_radius)),
                ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .bg(theme::term_background_mask())
                    .rounded(px(term_radius)),
            );
    }

    let weak = cx.weak_entity();
    let prepaint_listener = move |bounds: Vec<gpui::Bounds<gpui::Pixels>>,
                                  _window: &mut gpui::Window,
                                  cx: &mut gpui::App| {
        let Some(viewport) = bounds.first() else {
            return;
        };
        let width = f32::from(viewport.size.width);
        let height = f32::from(viewport.size.height);
        if width < 40.0 || height < 40.0 {
            return;
        }
        let raw_cols =
            (((width - PAD_X * 2.0) / char_w.max(1.0)).floor() as i64).clamp(20, 400) as u32;
        // 关闭自动换行时给远端 PTY 一个很宽的列数，避免 readline 在可视宽度处自行折行、
        // 再用 \r 回写导致单行缓冲光标错位和字符残留；超出视口的部分由本地横向滚动查看。
        let cols = if soft_wrap {
            raw_cols
        } else {
            UNWRAPPED_PTY_COLS
        };
        let rows = (((height - PAD_Y * 2.0) / line_height).floor() as i64).clamp(5, 200) as u32;
        let _ = weak.update(cx, |this, cx| {
            this.request_terminal_resize(conn_id, cols, rows, cx);
            if soft_wrap {
                return;
            }
            let Some((before, after)) = this.find_conn(conn_id).map(|c| c.terminal.current_parts())
            else {
                return;
            };
            let cursor_chars = before.chars().count();
            let total_chars = cursor_chars + after.chars().count();
            let key = (conn_id, cursor_chars, total_chars);
            if this.terminal_scroll_follow == Some(key) {
                return;
            }
            this.terminal_scroll_follow = Some(key);
            let max_x = f32::from(this.terminal_scroll.max_offset().x);
            if max_x <= 0.5 {
                return;
            }
            let cols_before: usize = before.chars().map(char_cols).sum();
            let cursor_x = PAD_X + cols_before as f32 * char_w + char_w;
            let cur = this.terminal_scroll.offset();
            let scroll_x = (-f32::from(cur.x)).clamp(0.0, max_x);
            let visible_left = scroll_x + PAD_X;
            let visible_right = scroll_x + width - PAD_X;
            let mut next_x = scroll_x;
            if cursor_x > visible_right {
                next_x = cursor_x - width + PAD_X + char_w;
            } else if cursor_x < visible_left {
                next_x = cursor_x - PAD_X - char_w;
            }
            next_x = next_x.clamp(0.0, max_x);
            if (next_x - scroll_x).abs() > 0.5 {
                this.terminal_scroll.set_offset(point(px(-next_x), cur.y));
                cx.notify();
            }
        });
    };

    let search_bar: Option<AnyElement> = if app.terminal_search_open {
        let (current, total) = app.terminal_search_position();
        let counter = if total > 0 {
            format!("{current}/{total}")
        } else {
            "0/0".to_string()
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(theme::SPACE_1))
                .h(px(28.))
                .px(px(theme::SPACE_1))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let key = event.keystroke.key.to_lowercase();
                    if key == "enter" {
                        if event.keystroke.modifiers.shift {
                            this.terminal_search_prev(cx);
                        } else {
                            this.terminal_search_next(cx);
                        }
                        cx.stop_propagation();
                    } else if key == "escape" {
                        this.close_terminal_search(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(div().w(px(200.)).child(app.terminal_search_input.clone()))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(42.))
                        .text_size(px(theme::TEXT_LABEL))
                        .text_color(rgb(theme::text_muted()))
                        .child(counter),
                )
                .child(
                    div()
                        .id("terminal-search-prev")
                        .flex_none()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius_micro()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::row_hover())))
                        .on_click(cx.listener(|this, _, _, cx| this.terminal_search_prev(cx)))
                        .child(crate::ui::widgets::icon(
                            crate::assets::icon::CHEVRON_UP,
                            theme::ICON_SM,
                            theme::text_muted(),
                        )),
                )
                .child(
                    div()
                        .id("terminal-search-next")
                        .flex_none()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius_micro()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::row_hover())))
                        .on_click(cx.listener(|this, _, _, cx| this.terminal_search_next(cx)))
                        .child(crate::ui::widgets::icon(
                            crate::assets::icon::CHEVRON_DOWN,
                            theme::ICON_SM,
                            theme::text_muted(),
                        )),
                )
                .child(
                    div()
                        .id("terminal-search-close")
                        .flex_none()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius_micro()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::row_hover())))
                        .on_click(cx.listener(|this, _, _, cx| this.close_terminal_search(cx)))
                        .child(crate::ui::widgets::icon(
                            crate::assets::icon::X,
                            theme::ICON_SM,
                            theme::text_muted(),
                        )),
                )
                .into_any_element(),
        )
    } else {
        None
    };

    // 输入法注册：隐藏画布铺满滚动区，向 GPUI 注册终端焦点对应的 EntityInputHandler
    let input_entity = cx.entity();
    let input_canvas = gpui::canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _prepaint, window, cx| {
            let focus = input_entity.read(cx).terminal_focus.clone();
            input_entity.update(cx, |this, _| {
                this.terminal_input_bounds = Some(bounds);
            });
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, input_entity.clone()),
                cx,
            );
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full();

    // 自动换行开关：浅/深色界面通用的半透明胶囊样式，不使用终端深色底块；
    // 开启时用强调色浅底 + 描边，关闭时用中性半透明底 + 描边，背景图模式下自然透出底图。
    let wrap_on = app.settings.terminal_soft_wrap;
    let wrap_label = if wrap_on {
        "自动换行：开"
    } else {
        "自动换行：关"
    };
    let min_content_w = if soft_wrap {
        0.0
    } else {
        max_cols as f32 * char_w + PAD_X * 2.0
    };

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p(px(theme::SPACE_3))
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .on_children_prepainted(prepaint_listener)
        .when_some(search_bar, |el, bar| el.child(bar))
        .track_focus(&app.terminal_focus)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.on_terminal_key(event, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                window.focus(&this.terminal_focus, cx);
                this.clear_terminal_selection(cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.focus(&this.terminal_focus, cx);
                this.open_terminal_menu(
                    conn_id,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    cx,
                );
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.finish_terminal_selection(cx)),
        )
        .child(
            canvas.child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            if this.terminal_hscroll_drag.is_some() {
                                update_hscroll_drag(this, f32::from(ev.position.x), cx);
                            }
                        } else if this.terminal_hscroll_drag.take().is_some() {
                            // 鼠标已松开但没收到 up（例如在窗口外松开）时，一旦出现无按键移动立即解除拖动。
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.terminal_hscroll_drag.take().is_some() {
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        div()
                            .id("terminal-scroll")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex_col()
                            .overflow_y_scroll()
                            .when(!soft_wrap, |el| el.overflow_x_scroll())
                            .track_scroll(&app.terminal_scroll)
                            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                                // 关闭自动换行时，Shift + 滚轮把纵向滚轮量转为横向滚动。
                                // GPUI 默认滚动监听先于自定义监听执行，这里把默认带走的纵向位移还原。
                                if !this.settings.terminal_soft_wrap && ev.modifiers.shift {
                                    let Some((_, max_x, _, _)) = hscroll_geometry(this) else {
                                        cx.notify();
                                        return;
                                    };
                                    let dy = f32::from(ev.delta.pixel_delta(px(line_height)).y);
                                    let cur = this.terminal_scroll.offset();
                                    let max_y = f32::from(this.terminal_scroll.max_offset().y);
                                    let restored_y = (f32::from(cur.y) - dy).clamp(-max_y, 0.0);
                                    let next_x = -(f32::from(cur.x) + dy).clamp(-max_x, 0.0);
                                    this.terminal_scroll
                                        .set_offset(point(px(next_x), px(restored_y)));
                                }
                                cx.notify();
                            }))
                            .font(theme::mono_font())
                            .text_size(px(font_size))
                            .line_height(px(line_height))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_none()
                                    .when(soft_wrap, |el| el.w_full())
                                    .when(!soft_wrap, |el| el.min_w(px(min_content_w)))
                                    .px(px(PAD_X))
                                    .py(px(PAD_Y))
                                    .children(rows),
                            )
                            .child(input_canvas),
                    )
                    .child(crate::ui::widgets::scroll_thumb(
                        app.terminal_scroll.clone(),
                        crate::ui::widgets::ScrollAxis::Vertical,
                    ))
                    .when(!soft_wrap, |el| {
                        el.child(
                            div()
                                .id("terminal-hscroll-hit")
                                .absolute()
                                .left(px(0.))
                                .right(px(0.))
                                .bottom(px(0.))
                                .h(px(
                                    theme::SCROLLBAR_STRONG_WIDTH + theme::SCROLLBAR_INSET * 2.0
                                ))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                        // 阻止冒泡会跳过外层终端的聚焦处理，这里手动把焦点还给终端，
                                        // 避免点击/拖动横向滚动条后继续输入无效。
                                        window.focus(&this.terminal_focus, cx);
                                        let Some((_, max_x, track, thumb)) = hscroll_geometry(this)
                                        else {
                                            return;
                                        };
                                        cx.stop_propagation();
                                        let b = this.terminal_scroll.bounds();
                                        let track_left =
                                            f32::from(b.left()) + theme::SCROLLBAR_INSET;
                                        let cur = (-f32::from(this.terminal_scroll.offset().x))
                                            .clamp(0.0, max_x);
                                        let thumb_w = thumb.min(track);
                                        let travel = (track - thumb_w).max(1.0);
                                        let thumb_x =
                                            track_left + travel * (cur / max_x.max(0.001));
                                        let mx = f32::from(ev.position.x);
                                        let mut offset = cur;
                                        if mx < thumb_x || mx > thumb_x + thumb_w {
                                            let ratio = ((mx - track_left - thumb_w / 2.0)
                                                / travel)
                                                .clamp(0.0, 1.0);
                                            offset = max_x * ratio;
                                            set_terminal_scroll_x(this, offset);
                                        }
                                        this.terminal_hscroll_drag = Some((mx, offset));
                                        cx.notify();
                                    }),
                                )
                                .child(crate::ui::widgets::scroll_thumb_strong(
                                    app.terminal_scroll.clone(),
                                    crate::ui::widgets::ScrollAxis::Horizontal,
                                )),
                        )
                    }),
            ),
        )
        // 底部提示行始终占固定高度：连接中提示“正在连接…”后切换为已连接时隐藏文字，
        // 但布局高度不变，避免打开新会话连接完成瞬间终端画布高度跳变抖动。
        .child(
            div()
                .flex_none()
                .w_full()
                .min_w_0()
                .h(px(theme::LINE_CAPTION))
                .px(px(theme::SPACE_1))
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .when_some(hint, |el, (text, color)| {
                            el.truncate().text_color(rgb(color)).child(text)
                        }),
                )
                .child(
                    div()
                        .id("terminal-wrap-toggle")
                        .flex_none()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .px(px(theme::SPACE_2))
                        .rounded_full()
                        .border_1()
                        .border_color(if wrap_on {
                            theme::tint(theme::accent(), 0x66)
                        } else {
                            theme::tint(theme::border(), 0xCC)
                        })
                        .bg(if wrap_on {
                            theme::tint(theme::accent(), 0x22)
                        } else {
                            theme::tint(theme::text_muted(), 0x12)
                        })
                        .text_color(if wrap_on {
                            rgb(theme::accent())
                        } else {
                            rgb(theme::text_muted())
                        })
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_CAPTION))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                let next = !this.settings.terminal_soft_wrap;
                                this.terminal_hscroll_drag = None;
                                this.terminal_scroll_follow = None;
                                this.change_settings(cx, |s| s.terminal_soft_wrap = next);
                                if next {
                                    let y = this.terminal_scroll.offset().y;
                                    this.terminal_scroll.set_offset(point(px(0.), y));
                                }
                                this.status = if next {
                                    "终端自动换行已开启".to_string()
                                } else {
                                    "终端自动换行已关闭，可横向滚动查看长行".to_string()
                                };
                                cx.notify();
                            }),
                        )
                        .child(wrap_label),
                ),
        )
}

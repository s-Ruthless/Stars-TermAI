//! 单行文本输入框（自绘）。
//!
//! GPUI 0.3 没有现成的输入控件，这里按官方 `examples/input.rs` 的思路裁出最小可用版本：
//! 只保留单行编辑需要的 caret 定位、退格/删除、左右移动、全选、粘贴，走
//! `EntityInputHandler` + `ElementInputHandler`，所以中文输入法（IME）可以正常候选与上屏。
//!
//! 样式由调用方包一层容器负责，这里只画文字、选区与光标。

use std::ops::Range;

use gpui::{
    App, BorderStyle, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId, IntoElement,
    KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, Render, ShapedLine, SharedString, Style, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, canvas, div, fill, point, prelude::*, px,
    quad, relative, rgb, size,
};

use crate::theme;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Copy,
    ]
);

/// app 启动时调用一次：把编辑按键绑到 TextInput 上下文
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("cmd-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
    ]);
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// 单行输入框的水平滚动偏移（文字超出输入框宽度时让光标保持可见）
    last_scroll_x: Pixels,
    /// 密文输入：显示为圆点，不参与 IME 组合
    masked: bool,
    /// 鼠标拖选：按下时的锚点，拖动时以它为起点扩选
    select_anchor: usize,
    selecting: bool,
    /// 多行代码框：Enter 换行、上下键按行移动、按行绘制
    multiline: bool,
    /// 回车提交模式（AI 输入框）：Enter 不插入换行、不拦截，交给外层输入区处理发送；Shift+Enter 仍换行
    submit_on_enter: bool,
    /// 多行绘制结果（行起始字节、行结束字节、该行排版），用于点击定位与光标滚动
    last_rows: Vec<(usize, usize, ShapedLine)>,
    last_line_height: Pixels,
    /// 多行输入框当前滚动的首行下标（跟随光标，保证粘贴/输入后的光标始终可见）
    scroll_row: usize,
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>, value: &str) -> Self {
        let len = value.len();
        Self {
            focus_handle: cx.focus_handle(),
            content: value.to_string().into(),
            placeholder: placeholder.into(),
            selected_range: len..len,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            last_scroll_x: px(0.),
            masked: false,
            select_anchor: 0,
            selecting: false,
            multiline: false,
            submit_on_enter: false,
            last_rows: Vec::new(),
            last_line_height: px(18.),
            scroll_row: 0,
        }
    }

    /// 密码框：内容以圆点显示，适合密码 / 私钥口令这类不该明文露出的字段
    pub fn secret(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        value: &str,
    ) -> Self {
        let mut input = Self::new(cx, placeholder, value);
        input.masked = true;
        input
    }

    /// 多行代码框：等宽、可换行，用于站点级 nginx 配置这类多行文本
    pub fn code(cx: &mut Context<Self>, placeholder: impl Into<SharedString>, value: &str) -> Self {
        let mut input = Self::new(cx, placeholder, value);
        input.multiline = true;
        input
    }

    /// 运行时切换明文 / 密文（眼睛按钮用），不需要 window
    pub fn set_masked(&mut self, masked: bool) {
        self.masked = masked;
    }

    /// 开启「Enter 提交、Shift+Enter 换行」：Enter 不插入换行也不拦截事件，由外层输入区监听并发送。
    pub fn set_submit_on_enter(&mut self, submit: bool) {
        self.submit_on_enter = submit;
    }

    pub fn text(&self) -> String {
        self.content.to_string()
    }

    /// 当前是否处于中文输入法组合态（有 marked range），用于弹窗在 IME 选词确认时拦截回车提交。
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// 不依赖 window 的回填（选完目录后直接改内容）
    pub fn set_text_silent(&mut self, value: &str, cx: &mut Context<Self>) {
        self.content = value.to_string().into();
        let len = self.content.len();
        self.selected_range = len..len;
        self.select_anchor = len;
        self.marked_range = None;
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if offset < self.selected_range.start {
            self.selected_range = offset..self.selected_range.start;
        } else {
            self.selected_range = self.selected_range.start..offset;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            self.move_to(prev, window, cx);
        } else {
            let start = self.selected_range.start;
            self.move_to(start, window, cx);
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            self.move_to(next, window, cx);
        } else {
            let end = self.selected_range.end;
            self.move_to(end, window, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let prev = self.previous_boundary(self.cursor_offset());
        self.select_to(prev, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.next_boundary(self.cursor_offset());
        self.select_to(next, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.content.len();
        self.move_to(len, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if prev == self.cursor_offset() {
                return;
            }
            self.selected_range = prev..self.cursor_offset();
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if next == self.cursor_offset() {
                return;
            }
            self.selected_range = self.cursor_offset()..next;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        // 阻止事件继续传递到 on_key_down，避免 Ctrl+V 被 action 和按键监听各粘贴一次。
        cx.stop_propagation();
        self.paste_now(window, cx);
    }

    /// Ctrl+C：有选区复制选区，没选区复制整行（路径这类单值字段更顺手）
    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let text = if self.selected_range.is_empty() {
            self.content.to_string()
        } else {
            self.content[self.selected_range.clone()].to_string()
        };
        if !text.is_empty() {
            set_clipboard(&text);
        }
        cx.notify();
    }

    /// Ctrl+V 直接接管：Windows 上系统把粘贴当输入事件投递，不保证命中 Paste action
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let paste_combo =
            (ks.modifiers.control || ks.modifiers.platform) && ks.key.eq_ignore_ascii_case("v");
        if paste_combo {
            cx.stop_propagation();
            self.paste_now(window, cx);
            return;
        }
        if self.multiline {
            match ks.key.as_str() {
                "enter" => {
                    let submit =
                        self.submit_on_enter && !ks.modifiers.shift && self.marked_range.is_none();
                    if submit {
                        // 不插入换行、不 stop_propagation：让事件冒泡给外层 AI 输入区执行发送
                    } else {
                        cx.stop_propagation();
                        self.replace_text_in_range(None, "\n", window, cx);
                    }
                }
                "up" => {
                    cx.stop_propagation();
                    self.move_vertical(-1, window, cx);
                }
                "down" => {
                    cx.stop_propagation();
                    self.move_vertical(1, window, cx);
                }
                _ => {}
            }
        }
    }

    /// 多行框：取某一字节位置所在行的区间
    fn line_bounds_at(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.content.len());
        let start = self.content[..offset]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let end = self.content[offset..]
            .find('\n')
            .map(|i| offset + i)
            .unwrap_or(self.content.len());
        (start, end)
    }

    /// 多行框：上下键按目标行的同一列移动
    fn move_vertical(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let (start, end) = self.line_bounds_at(cursor);
        let col = self.content[start..cursor].chars().count();
        let target_start = if delta < 0 {
            if start == 0 {
                return;
            }
            self.line_bounds_at(start - 1).0
        } else {
            if end >= self.content.len() {
                return;
            }
            end + 1
        };
        let (t_start, t_end) = self.line_bounds_at(target_start);
        let mut idx = t_start;
        for (n, (i, ch)) in self.content[t_start..t_end].char_indices().enumerate() {
            if n >= col {
                break;
            }
            idx = t_start + i + ch.len_utf8();
        }
        self.move_to(idx, window, cx);
    }

    /// Ctrl+V 走这里：Windows 上系统把粘贴作为输入事件投递，不一定会命中 Paste action
    fn paste_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .or_else(clipboard_fallback);
        if let Some(text) = text {
            // 单行输入框把换行折叠成空格；多行框原样保留
            let text = if self.multiline {
                text.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                text.replace(['\r', '\n'], " ")
            };
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();
        if let Some(index) = self.index_for_point(event.position) {
            self.selected_range = index..index;
            self.select_anchor = index;
            self.selecting = true;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    /// 按住左键拖动：以按下点为锚点做区间选择（鼠标能像输入框那样选中路径）
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(index) = self.index_for_point(event.position) {
            let (start, end) = if index < self.select_anchor {
                (index, self.select_anchor)
            } else {
                (self.select_anchor, index)
            };
            self.selected_range = start..end;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }

    fn index_for_point(&self, position: Point<Pixels>) -> Option<usize> {
        let bounds = self.last_bounds?;
        if self.multiline {
            if self.last_rows.is_empty() || self.last_line_height <= px(0.) {
                return None;
            }
            let local = bounds.localize(&position)?;
            let clicked_row = ((local.y / self.last_line_height).max(0.) as usize)
                .saturating_add(self.scroll_row);
            let row = clicked_row.min(self.last_rows.len() - 1);
            let (row_start, _, line) = &self.last_rows[row];
            let idx = line.closest_index_for_x(local.x);
            return Some((row_start + idx).min(self.content.len()));
        }
        let local = bounds.localize(&position)?;
        if self.masked {
            // 密文态排版的是圆点串：把圆点字节下标换算回原文的字符边界，
            // 这样点击密码框任意位置都能把光标放到对应字符处。
            let line = self.last_layout.as_ref()?;
            let bullet_bytes = line.closest_index_for_x(local.x);
            let char_idx = bullet_bytes / '•'.len_utf8();
            return Some(
                self.content
                    .char_indices()
                    .nth(char_idx)
                    .map(|(offset, _)| offset)
                    .unwrap_or(self.content.len()),
            );
        }
        let line = self.last_layout.as_ref()?;
        if line.text != self.content {
            return None;
        }
        let idx = line.closest_index_for_x(local.x + self.last_scroll_x);
        Some(idx)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .char_indices()
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn cursor_offset(&self) -> usize {
        self.selected_range.end
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .char_indices()
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// 焦点句柄（S1）：输入框外壳画焦点环时要用，调用方不必 import `Focusable` trait。
    pub fn handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());
        actual_range.replace(self.range_to_utf16(&(start..end)));
        Some(self.content[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());

        self.content = (self.content[0..start].to_owned() + new_text + &self.content[end..]).into();
        self.selected_range = start + new_text.len()..start + new_text.len();
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());

        self.content = (self.content[0..start].to_owned() + new_text + &self.content[end..]).into();
        self.marked_range = if new_text.is_empty() {
            None
        } else {
            Some(start..start + new_text.len())
        };
        let insertion_start_utf16 = self.offset_to_utf16(start);
        let inserted_len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + sel.start.min(inserted_len_utf16)
                        ..insertion_start_utf16 + sel.end.min(inserted_len_utf16)),
                )
            })
            .unwrap_or(start + new_text.len()..start + new_text.len());

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        if line.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + line.x_for_index(range.start) - self.last_scroll_x,
                bounds.top(),
            ),
            point(
                bounds.left() + line.x_for_index(range.end) - self.last_scroll_x,
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.index_for_point(point)?;
        Some(self.offset_to_utf16(index))
    }
}

struct TextElement {
    input: gpui::Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    rows: Vec<(usize, usize, ShapedLine)>,
    scroll_row: usize,
    visible_rows: usize,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    scroll_x: Pixels,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let multiline = self.input.read(cx).multiline;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = if multiline {
            relative(1.).into()
        } else {
            window.line_height().into()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (content, masked, multiline, selected_range, cursor, prior_scroll_row) = {
            let input = self.input.read(cx);
            (
                input.content.clone(),
                input.masked,
                input.multiline,
                input.selected_range.clone(),
                input.cursor_offset(),
                input.scroll_row,
            )
        };
        let style = window.text_style();

        // 密文框：内容按字符数换成圆点。圆点「•」在 UTF-8 中占 3 字节，
        // 这里要把原文的字节下标转换成像素串（display_text）的字节下标，
        // 否则 x_for_index 会把「字符数」当字节位置，光标、选区都会偏到前面。
        const MASK_CHAR_BYTES: usize = '•'.len_utf8();
        let view_index = |byte: usize| {
            if masked {
                content[..byte.min(content.len())].chars().count() * MASK_CHAR_BYTES
            } else {
                byte
            }
        };

        let (placeholder, marked_range_snapshot) = {
            let input = self.input.read(cx);
            (input.placeholder.clone(), input.marked_range.clone())
        };
        let (display_text, text_color) = if content.is_empty() {
            (placeholder, rgb(theme::text_faint()).into())
        } else if masked {
            (
                SharedString::from("•".repeat(content.chars().count())),
                style.color,
            )
        } else {
            (content.clone(), style.color)
        };

        // 多行输入框：逐逻辑行排版并按可用宽度软换行；内容超过可视高度时跟随光标滚动。
        if multiline && !masked {
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_h = window.line_height();
            let font = style.font();
            let max_w = bounds.size.width.max(px(40.));
            let shape_piece = |text: &str| -> ShapedLine {
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: text_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window.text_system().shape_line(
                    SharedString::from(text.to_string()),
                    font_size,
                    &[run],
                    None,
                )
            };

            let mut spans: Vec<(usize, usize)> = Vec::new();
            let mut row_start = 0usize;
            for (i, ch) in display_text.char_indices() {
                if ch == '\n' {
                    spans.push((row_start, i));
                    row_start = i + 1;
                }
            }
            spans.push((row_start, display_text.len()));

            let mut shaped: Vec<(usize, usize, ShapedLine)> = Vec::new();
            for (a, b) in spans {
                let logical = &display_text[a..b];
                if logical.is_empty() {
                    shaped.push((a, b, shape_piece("")));
                    continue;
                }
                let mut off = 0usize;
                while off < logical.len() {
                    let rest = &logical[off..];
                    let full = shape_piece(rest);
                    if full.width() <= max_w {
                        shaped.push((a + off, a + off + rest.len(), full));
                        break;
                    }
                    // 二分查找能放进一行的最大字符边界；至少放一个字符，避免死循环。
                    let boundaries: Vec<usize> = rest
                        .char_indices()
                        .map(|(i, ch)| i + ch.len_utf8())
                        .collect();
                    let mut lo = 0usize;
                    let mut hi = boundaries.len();
                    while lo < hi {
                        let mid = (lo + hi) / 2;
                        if full.x_for_index(boundaries[mid]) <= max_w {
                            lo = mid + 1;
                        } else {
                            hi = mid;
                        }
                    }
                    let take = if lo == 0 {
                        boundaries[0]
                    } else {
                        boundaries[lo - 1]
                    };
                    let piece = shape_piece(&rest[..take]);
                    shaped.push((a + off, a + off + take, piece));
                    off += take;
                }
            }

            let mut cursor_row = shaped.len().saturating_sub(1);
            for (i, (a, b, _)) in shaped.iter().enumerate() {
                let at_wrap_boundary = cursor == *b
                    && shaped
                        .get(i + 1)
                        .is_some_and(|(next_a, _, _)| *next_a == *b);
                let belongs = cursor >= *a && (cursor < *b || (cursor == *b && !at_wrap_boundary));
                if belongs {
                    cursor_row = i;
                    break;
                }
            }
            let visible_rows = ((bounds.size.height / line_h).floor() as usize).max(1);
            let max_scroll = shaped.len().saturating_sub(visible_rows);
            let mut scroll_row = prior_scroll_row.min(max_scroll);
            if cursor_row < scroll_row {
                scroll_row = cursor_row;
            } else if cursor_row >= scroll_row + visible_rows {
                scroll_row = cursor_row + 1 - visible_rows;
            }
            scroll_row = scroll_row.min(max_scroll);

            let (row_a, row_line) = (&shaped[cursor_row].0, &shaped[cursor_row].2);
            let caret_x =
                row_line.x_for_index(cursor.saturating_sub(*row_a).min(row_line.text.len()));
            let cursor_y = line_h * cursor_row.saturating_sub(scroll_row) as f32;
            let cursor_quad = fill(
                Bounds::new(
                    point(bounds.left() + caret_x, bounds.top() + cursor_y + px(2.)),
                    size(px(1.5), line_h - px(4.)),
                ),
                rgb(theme::accent()),
            );

            let mut selections: Vec<PaintQuad> = Vec::new();
            if !selected_range.is_empty() {
                for (i, (a, b, line)) in shaped.iter().enumerate() {
                    if i < scroll_row || i >= scroll_row + visible_rows {
                        continue;
                    }
                    let lo = selected_range.start.max(*a).min(*b);
                    let hi = selected_range.end.max(*a).min(*b);
                    if lo < hi {
                        let y = line_h * (i - scroll_row) as f32;
                        selections.push(fill(
                            Bounds::from_corners(
                                point(
                                    bounds.left() + line.x_for_index(lo - a),
                                    bounds.top() + y + px(2.),
                                ),
                                point(
                                    bounds.left() + line.x_for_index(hi - a),
                                    bounds.top() + y + line_h - px(2.),
                                ),
                            ),
                            theme::tint(theme::accent(), 0x40),
                        ));
                    }
                }
            }

            self.input
                .update(cx, |input, _| input.scroll_row = scroll_row);
            return PrepaintState {
                line: None,
                rows: shaped,
                scroll_row,
                visible_rows,
                cursor: Some(cursor_quad),
                selections,
                scroll_x: px(0.),
            };
        }

        let base_run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let marked_run = if masked {
            None
        } else {
            marked_range_snapshot.as_ref()
        };
        let runs = if let Some(marked) = marked_run {
            vec![
                TextRun {
                    len: marked.start,
                    ..base_run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(base_run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..base_run.clone()
                },
                TextRun {
                    len: display_text.len() - marked.end,
                    ..base_run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![base_run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let caret_x = line.x_for_index(view_index(cursor));
        // 文字超出输入框时向左滚动，让光标始终留在输入框内
        let max_caret_x = (bounds.size.width - px(4.)).max(px(0.));
        let scroll_x = if caret_x > max_caret_x {
            caret_x - max_caret_x
        } else {
            px(0.)
        };
        let cursor_x = caret_x - scroll_x;
        let (selection, cursor_quad) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x, bounds.top() + px(3.)),
                        size(px(1.5), bounds.bottom() - bounds.top() - px(6.)),
                    ),
                    rgb(theme::accent()),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(view_index(selected_range.start))
                                - scroll_x,
                            bounds.top() + px(3.),
                        ),
                        point(
                            bounds.left() + line.x_for_index(view_index(selected_range.end))
                                - scroll_x,
                            bounds.bottom() - px(3.),
                        ),
                    ),
                    theme::tint(theme::accent(), 0x40),
                )),
                None,
            )
        };

        PrepaintState {
            line: Some(line),
            rows: Vec::new(),
            scroll_row: 0,
            visible_rows: 1,
            cursor: cursor_quad,
            selections: selection.into_iter().collect(),
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        for quad in prepaint.selections.drain(..) {
            window.paint_quad(quad);
        }

        let line_h = window.line_height();
        let scroll_x = prepaint.scroll_x;
        if let Some(line) = prepaint.line.take() {
            line.paint(
                point(bounds.origin.x - scroll_x, bounds.origin.y),
                line_h,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
            self.input.update(cx, |input, _| {
                input.last_layout = Some(line);
                input.last_bounds = Some(bounds);
                input.last_scroll_x = scroll_x;
            });
        } else {
            let rows = std::mem::take(&mut prepaint.rows);
            let scroll_row = prepaint.scroll_row;
            let visible_rows = prepaint.visible_rows;
            for (i, (_, _, line)) in rows.iter().enumerate() {
                if i < scroll_row || i >= scroll_row + visible_rows {
                    continue;
                }
                let y = line_h * (i - scroll_row) as f32;
                line.paint(
                    bounds.origin + point(px(0.), y),
                    line_h,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            }
            self.input.update(cx, |input, _| {
                input.last_rows = rows;
                input.last_bounds = Some(bounds);
                input.last_line_height = line_h;
                input.last_scroll_x = px(0.);
            });
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let multiline = self.multiline;
        div()
            .w_full()
            .when(multiline, |el| el.h_full().items_start())
            .when(!multiline, |el| el.h(px(18.)).items_center())
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .text_size(px(theme::TEXT_BODY))
            .text_color(rgb(theme::text()))
            .child(TextElement { input: cx.entity() })
    }
}

/// 焦点环：铺满外壳的一层绝对定位 canvas，只在真实焦点落在这个输入框上时才画焦点态
///
/// S1 采用方案 (A)：GPUI 0.3 没有 box_shadow / focus_ring（`box_shadow`、`rounded_full`
/// 均未提供），`border_2` 加外环又会让内容内缩 2px 跳动。上一版把焦点态做成了
/// `field_shell(id, focused, invalid)` 的布尔参数，但各视图 render 只有
/// `(&AppModel, &mut Context<AppModel>)`、拿不到 `Window`，全库 10 处调用只能恒传 false，
/// 那套「描边 0xCC + 底色 0x0C + 左侧 2px 指示条」从来没被真实焦点触发过（死代码）。
///
/// 现在改成在外壳内部直接读 `FocusHandle::is_focused(window)`：canvas 的 paint 每帧都会跑，
/// 焦点变化本身就会走 `Window::refresh()` 全量重绘，所以描边只随真实焦点出现/消失，
/// 既不需要 notify 循环，也不用每帧额外重绘；三层绘制都压在原有外壳描边上，不改盒子尺寸。
fn focus_ring(focus: &FocusHandle, radius: f32, indicator: bool) -> impl IntoElement {
    let focus = focus.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            if !focus.is_focused(window) {
                return;
            }
            // 底色淡淡青蓝 + 1px 青蓝描边：只覆盖外壳那 1px，盒子尺寸不变
            window.paint_quad(quad(
                bounds,
                px(radius),
                theme::tint(theme::accent(), 0x0C),
                px(1.),
                theme::tint(theme::accent(), 0xCC),
                BorderStyle::default(),
            ));
            if indicator {
                // 左侧 2px 青蓝指示条：贴着描边内侧画，不占布局
                window.paint_quad(fill(
                    Bounds::new(bounds.origin + point(px(0.), px(4.)), size(px(2.), px(24.))),
                    theme::tint(theme::accent(), 0xB0),
                ));
            }
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full()
}

/// 输入框外壳：深空玻璃底 + 细描边，聚焦时描边转青蓝
///
/// 焦点态（S1）：不再由调用方传布尔，改由 `focus_ring` 读真实焦点，
/// 所以 `focus` 传的是输入框实体的 `FocusHandle`（调用点写法 `&input.read(cx).handle()`）。
/// 键盘 Tab 或点击进入才有描边、失焦即消失，全库不会出现常亮焦点框。
///
/// `invalid`（M1.1）：该字段校验没过时，描边改走 `tint(RED,0x88)` + 极淡红底，
/// 与字段下方 components::error_banner 的底色/描边同一语义；仍只占 1px，不改盒子尺寸。
/// 出错时不挂焦点环（S2）：红框与青蓝指示条是两套语义，invalid 优先，
/// 不会再叠出「红框 + 青蓝竖条」。
pub fn field_shell(
    id: impl Into<ElementId>,
    focus: &FocusHandle,
    invalid: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(34.))
        .w_full()
        .relative()
        .px(px(theme::SPACE_3))
        .flex()
        .items_center()
        .rounded(px(theme::radius_ctrl()))
        .bg(if invalid {
            theme::tint(theme::red(), 0x0C)
        } else {
            rgb(theme::surface())
        })
        .border_1()
        .border_color(if invalid {
            theme::tint(theme::red(), 0x88)
        } else {
            rgb(theme::border())
        })
        .overflow_hidden()
        // 焦点环放在最前面，绘制顺序在输入文字之下（只染底与描边，不压字）
        .when(!invalid, |el| {
            el.child(focus_ring(focus, theme::radius_ctrl(), true))
        })
}

/// gpui 的剪贴板通道在部分 Windows 环境下读不到内容，这里直接走 Win32 兜底，
/// 否则「粘贴私钥路径 / 粘贴密码」会静默无反应。
/// 终端粘贴等非输入框场景直接读取系统剪贴板文本时的 Win32 兜底。
pub fn clipboard_text_fallback() -> Option<String> {
    clipboard_fallback()
}

#[cfg(windows)]
fn clipboard_fallback() -> Option<String> {
    use std::ffi::c_void;
    use std::ptr;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
    }

    const CF_UNICODETEXT: u32 = 13;

    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let text = if handle.is_null() {
            None
        } else {
            let wide = GlobalLock(handle) as *const u16;
            let mut out = String::new();
            if !wide.is_null() {
                let mut i = 0usize;
                while *wide.add(i) != 0 {
                    out.push(char::from_u32(*wide.add(i) as u32).unwrap_or(' '));
                    i += 1;
                }
                GlobalUnlock(handle);
            }
            if out.is_empty() { None } else { Some(out) }
        };
        CloseClipboard();
        text
    }
}

#[cfg(not(windows))]
fn clipboard_fallback() -> Option<String> {
    None
}

/// 写剪贴板：gpui 的通道在部分 Windows 环境下同样不可靠，这里用 Win32 兜底。
pub fn set_clipboard(text: &str) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::ptr;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn OpenClipboard(owner: *mut c_void) -> i32;
            fn CloseClipboard() -> i32;
            fn EmptyClipboard() -> i32;
            fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
            fn GlobalLock(mem: *mut c_void) -> *mut c_void;
            fn GlobalUnlock(mem: *mut c_void) -> i32;
        }

        const CF_UNICODETEXT: u32 = 13;
        const GMEM_MOVEABLE: u32 = 0x0002;

        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !mem.is_null() {
                let dst = GlobalLock(mem);
                if !dst.is_null() {
                    std::ptr::copy_nonoverlapping(
                        wide.as_ptr() as *const u8,
                        dst as *mut u8,
                        bytes,
                    );
                    GlobalUnlock(mem);
                    SetClipboardData(CF_UNICODETEXT, mem);
                }
            }
            CloseClipboard();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = text;
    }
}

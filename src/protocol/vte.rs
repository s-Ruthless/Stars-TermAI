//! 终端仿真（VTE）模块：流式解析 SSH PTY 字节流，维护可滚动的屏幕行缓冲。
//!
//! PTY 输出里夹带 ANSI 转义序列（颜色、清屏、光标移动、备用屏等），这里实现行式终端仿真：
//! 支持 ANSI SGR 颜色/粗体/下划线/反显、span 保留、行尾空格不裁剪、`2J` 保留回滚、
//! `3J` 清空回滚以及备用屏（进入保存主屏、退出恢复，不写入滚动历史）。

use std::collections::VecDeque;

/// 保留的最大滚动行数，超出后丢弃最旧的行。
const MAX_LINES: usize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    /// 登录横幅 / 本地状态提示
    Banner,
    /// 本地回显的命令行（AI 确认执行等）
    Command,
    /// 终端输出
    Output,
    /// 错误输出
    Error,
}

/// ANSI 颜色：默认 / 256 色索引 / 24 位真彩色。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TermColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// 单字符显示样式。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CharStyle {
    pub fg: TermColor,
    pub bg: TermColor,
    pub bold: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    style: CharStyle,
}

/// 一段同样式的文本；UI 按 `fg/bg/bold/underline/inverse` 着色渲染。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AnsiSpan {
    pub text: String,
    pub style: CharStyle,
}

#[derive(Clone)]
pub struct TerminalLine {
    pub kind: LineKind,
    pub text: String,
    pub spans: Vec<AnsiSpan>,
}

#[derive(Clone, Debug, Default)]
enum ParseState {
    #[default]
    Ground,
    Esc,
    Csi(String),
    Osc,
    OscEsc,
    Charset,
}

/// 备用屏进入时保存的主屏内容。
#[derive(Clone)]
struct SavedMainScreen {
    lines: VecDeque<TerminalLine>,
    current: Vec<Cell>,
    cursor: usize,
}

/// 一个终端连接的屏幕缓冲：已完成的行 + 正在编辑的当前行。
#[derive(Clone)]
pub struct TerminalBuffer {
    pub lines: VecDeque<TerminalLine>,
    current: Vec<Cell>,
    cursor: usize,
    current_style: CharStyle,
    pending_utf8: Vec<u8>,
    state: ParseState,
    /// 光标可见性（CSI ?25 h/l）；默认可见。
    cursor_visible: bool,
    /// 是否处于备用屏；备用屏内容不写入滚动历史。
    alt_screen: bool,
    main_screen: Option<SavedMainScreen>,
}

impl TerminalBuffer {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            current: Vec::new(),
            cursor: 0,
            current_style: CharStyle::default(),
            pending_utf8: Vec::new(),
            state: ParseState::Ground,
            cursor_visible: true,
            alt_screen: false,
            main_screen: None,
        }
    }

    /// 清空本地终端记录：已输出行、当前输入行与解析状态全部复位，不断开远端连接。
    #[cfg(test)]
    pub fn clear(&mut self) {
        self.lines.clear();
        self.current.clear();
        self.cursor = 0;
        self.current_style = CharStyle::default();
        self.pending_utf8.clear();
        self.state = ParseState::Ground;
        self.cursor_visible = true;
        self.alt_screen = false;
        self.main_screen = None;
    }

    /// 仅清空回滚历史（已输出行），保留当前输入行（提示符 + 已输入内容）与光标状态。
    /// 清屏同时丢弃备用屏状态与主屏快照：若正在备用屏（如 vim），只清备用屏内容并立即退出备用屏，
    /// 主屏旧快照同步置空，保证退出备用屏后历史不会复现。
    pub fn clear_scrollback(&mut self) {
        self.lines.clear();
        if self.alt_screen {
            self.current.clear();
            self.alt_screen = false;
            self.cursor = 0;
        }
        self.main_screen = None;
        self.pending_utf8.clear();
        self.state = ParseState::Ground;
    }

    pub fn banner(&mut self, text: impl Into<String>) {
        self.push_plain(LineKind::Banner, text.into());
    }

    pub fn output(&mut self, line: impl Into<String>) {
        self.push_plain(LineKind::Output, line.into());
    }

    pub fn error(&mut self, line: impl Into<String>) {
        self.push_plain(LineKind::Error, line.into());
    }

    /// 本地回显一条命令行（提示符 + 命令）。
    pub fn command_line(&mut self, prompt: &str, command: &str) {
        let text = if prompt.is_empty() {
            command.to_string()
        } else {
            format!("{prompt} {command}")
        };
        self.push_plain(LineKind::Command, text);
    }

    /// 追加一段多行输出（按行拆分）。
    pub fn output_block(&mut self, text: &str) {
        for line in text.split('\n') {
            self.output(line.trim_end_matches('\r'));
        }
    }

    /// 当前输入行的（光标前文本, 光标后文本），用于在正确位置画光标块。
    pub fn current_parts(&self) -> (String, String) {
        let cur = self.cursor.min(self.current.len());
        let before: String = self.current[..cur].iter().map(|c| c.ch).collect();
        let after: String = self.current[cur..].iter().map(|c| c.ch).collect();
        (before, after)
    }

    pub fn current_text(&self) -> String {
        self.current.iter().map(|c| c.ch).collect()
    }

    /// 光标是否应由终端序列控制显示（CSI ?25 l 隐藏）。
    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    /// 是否处于备用屏（测试与调试用）。
    #[cfg(test)]
    pub fn is_alt_screen(&self) -> bool {
        self.alt_screen
    }

    /// 终端可显示 / 可复制的总行数：已完成行 + 当前输入行。
    pub fn display_line_count(&self) -> usize {
        self.lines.len() + 1
    }

    /// 终端全部文本（已完成行 + 当前输入行，按换行拼接）。
    pub fn full_text(&self) -> String {
        let mut out: Vec<String> = self.lines.iter().map(|l| l.text.clone()).collect();
        out.push(self.current_text());
        out.join("\n")
    }

    /// 取指定显示行的文本（不含换行；含当前输入行）。
    pub fn line_text(&self, idx: usize) -> String {
        if idx < self.lines.len() {
            self.lines[idx].text.clone()
        } else if idx == self.lines.len() {
            self.current_text()
        } else {
            String::new()
        }
    }

    /// 字符粒度选区文本：起止为 (行号, 列字符下标)；`None` 表示整行边界。
    pub fn text_in_selection(
        &self,
        start: (usize, Option<usize>),
        end: (usize, Option<usize>),
    ) -> String {
        let total = self.display_line_count();
        let lo = start.0.min(total.saturating_sub(1));
        let hi = end.0.min(total.saturating_sub(1));
        let mut out = Vec::new();
        for idx in lo..=hi {
            let chars: Vec<char> = self.line_text(idx).chars().collect();
            let s = if idx == lo {
                start.1.unwrap_or(0).min(chars.len())
            } else {
                0
            };
            let e = if idx == hi {
                end.1.unwrap_or(chars.len()).min(chars.len())
            } else {
                chars.len()
            };
            out.push(chars[s.min(e)..e.max(s)].iter().collect::<String>());
        }
        out.join("\n")
    }

    /// 取 [start, end] 闭区间行范围的文本（越界自动收敛；含当前输入行）。
    pub fn text_in_line_range(&self, start: usize, end: usize) -> String {
        let total = self.display_line_count();
        let lo = start.min(total - 1);
        let hi = end.min(total - 1).max(lo);
        let mut out: Vec<String> = self
            .lines
            .iter()
            .skip(lo)
            .take((hi + 1).min(self.lines.len()).saturating_sub(lo))
            .map(|l| l.text.clone())
            .collect();
        if hi >= self.lines.len() {
            out.push(self.current_text());
        }
        out.join("\n")
    }

    /// 最近 n 行纯文本（供 AI 上下文使用）。
    pub fn tail_text(&self, n: usize) -> String {
        let mut out: Vec<String> = self
            .lines
            .iter()
            .rev()
            .take(n)
            .map(|l| l.text.clone())
            .collect();
        out.reverse();
        let cur = self.current_text();
        if !cur.trim().is_empty() {
            out.push(cur);
        }
        out.join("\n")
    }

    fn push_plain(&mut self, kind: LineKind, text: String) {
        let spans = if text.is_empty() {
            Vec::new()
        } else {
            vec![AnsiSpan {
                text: text.clone(),
                style: CharStyle::default(),
            }]
        };
        self.push_line(TerminalLine { kind, text, spans });
    }

    fn push_line(&mut self, line: TerminalLine) {
        self.lines.push_back(line);
        self.trim_lines();
    }

    fn trim_lines(&mut self) {
        // 用 VecDeque 头部弹出淘汰最旧行，避免满缓冲后每行 drain 搬移整个 Vec。
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }

    /// 喂入一段 PTY 字节流（UTF-8 解码 + ANSI 解析）。
    pub fn feed(&mut self, bytes: &[u8]) {
        self.pending_utf8.extend_from_slice(bytes);
        for ch in self.drain_utf8() {
            self.consume(ch);
        }
    }

    fn drain_utf8(&mut self) -> Vec<char> {
        let mut out = Vec::new();
        loop {
            match std::str::from_utf8(&self.pending_utf8) {
                Ok(text) => {
                    out.extend(text.chars());
                    self.pending_utf8.clear();
                    break;
                }
                Err(err) => {
                    let valid = err.valid_up_to();
                    if valid > 0 {
                        let text =
                            String::from_utf8_lossy(&self.pending_utf8[..valid]).into_owned();
                        self.pending_utf8.drain(..valid);
                        out.extend(text.chars());
                        continue;
                    }
                    match err.error_len() {
                        // 不完整的 UTF-8 序列：保留等待后续字节
                        None => break,
                        Some(bad) => {
                            self.pending_utf8.drain(..bad);
                            out.push('\u{FFFD}');
                        }
                    }
                }
            }
        }
        out
    }

    fn consume(&mut self, ch: char) {
        match std::mem::take(&mut self.state) {
            ParseState::Ground => match ch {
                '\x1b' => self.state = ParseState::Esc,
                '\r' => self.cursor = 0,
                '\n' => self.newline(),
                '\x08' => {
                    self.cursor = self.cursor.saturating_sub(1);
                }
                '\t' => {
                    let next = (self.cursor / 8 + 1) * 8;
                    while self.cursor < next {
                        self.put_char(' ');
                    }
                }
                c if c < ' ' => {}
                c => self.put_char(c),
            },
            ParseState::Esc => match ch {
                '[' => self.state = ParseState::Csi(String::new()),
                ']' => self.state = ParseState::Osc,
                '(' | ')' | '*' | '+' => self.state = ParseState::Charset,
                _ => self.state = ParseState::Ground,
            },
            ParseState::Csi(mut buf) => {
                if ('@'..='~').contains(&ch) {
                    self.handle_csi(&buf, ch);
                    self.state = ParseState::Ground;
                } else if ch == '\x1b' {
                    self.state = ParseState::Esc;
                } else {
                    if buf.len() < 64 {
                        buf.push(ch);
                    }
                    self.state = ParseState::Csi(buf);
                }
            }
            ParseState::Osc => match ch {
                '\x07' => self.state = ParseState::Ground,
                '\x1b' => self.state = ParseState::OscEsc,
                _ => self.state = ParseState::Osc,
            },
            ParseState::OscEsc => {
                if ch == '\\' {
                    self.state = ParseState::Ground;
                } else {
                    self.state = ParseState::Osc;
                }
            }
            ParseState::Charset => self.state = ParseState::Ground,
        }
    }

    fn newline(&mut self) {
        let text: String = self.current.iter().map(|c| c.ch).collect();
        let spans = cells_to_spans(&self.current);
        let kind = LineKind::Output;
        // 行尾空格不裁剪：保持与远端屏幕内容一致，复制/选择时按实际显示内容输出。
        self.push_line(TerminalLine { kind, text, spans });
        self.current.clear();
        self.cursor = 0;
    }

    fn put_char(&mut self, c: char) {
        if self.cursor > self.current.len() {
            let pad = self.cursor - self.current.len();
            for _ in 0..pad {
                self.current.push(Cell {
                    ch: ' ',
                    style: self.current_style,
                });
            }
        }
        let cell = Cell {
            ch: c,
            style: self.current_style,
        };
        if self.cursor == self.current.len() {
            self.current.push(cell);
        } else {
            self.current[self.cursor] = cell;
        }
        self.cursor += 1;
    }

    fn csi_arg(params: &str, default: usize) -> usize {
        let first = params
            .trim_start_matches('?')
            .split(';')
            .next()
            .unwrap_or("");
        first
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(default)
    }

    fn enter_alt_screen(&mut self) {
        if self.alt_screen {
            return;
        }
        let saved = SavedMainScreen {
            lines: std::mem::take(&mut self.lines),
            current: std::mem::take(&mut self.current),
            cursor: self.cursor,
        };
        self.main_screen = Some(saved);
        self.cursor = 0;
        self.alt_screen = true;
    }

    fn leave_alt_screen(&mut self) {
        if !self.alt_screen {
            return;
        }
        self.alt_screen = false;
        if let Some(saved) = self.main_screen.take() {
            self.lines = saved.lines;
            self.current = saved.current;
            self.cursor = saved.cursor;
        } else {
            self.lines.clear();
            self.current.clear();
            self.cursor = 0;
        }
    }

    fn apply_sgr(&mut self, params: &str) {
        let parts: Vec<usize> = if params.trim().is_empty() {
            vec![0]
        } else {
            params
                .split(';')
                .map(|p| p.parse::<usize>().unwrap_or(0))
                .collect()
        };
        let mut i = 0usize;
        while i < parts.len() {
            let code = parts[i];
            match code {
                0 => self.current_style = CharStyle::default(),
                1 => self.current_style.bold = true,
                4 => self.current_style.underline = true,
                7 => self.current_style.inverse = true,
                22 => self.current_style.bold = false,
                24 => self.current_style.underline = false,
                27 => self.current_style.inverse = false,
                30..=37 => {
                    self.current_style.fg = TermColor::Indexed((code - 30) as u8);
                }
                39 => self.current_style.fg = TermColor::Default,
                40..=47 => {
                    self.current_style.bg = TermColor::Indexed((code - 40) as u8);
                }
                49 => self.current_style.bg = TermColor::Default,
                90..=97 => {
                    self.current_style.fg = TermColor::Indexed((code - 90 + 8) as u8);
                }
                100..=107 => {
                    self.current_style.bg = TermColor::Indexed((code - 100 + 8) as u8);
                }
                38 | 48 => {
                    let is_fg = code == 38;
                    let color = match parts.get(i + 1).copied() {
                        Some(5) => {
                            let idx = parts.get(i + 2).copied().unwrap_or(0).min(255) as u8;
                            i += 2;
                            Some(TermColor::Indexed(idx))
                        }
                        Some(2) => {
                            let r = parts.get(i + 2).copied().unwrap_or(0).min(255) as u8;
                            let g = parts.get(i + 3).copied().unwrap_or(0).min(255) as u8;
                            let b = parts.get(i + 4).copied().unwrap_or(0).min(255) as u8;
                            i += 4;
                            Some(TermColor::Rgb(r, g, b))
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        if is_fg {
                            self.current_style.fg = color;
                        } else {
                            self.current_style.bg = color;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn handle_csi(&mut self, params: &str, final_ch: char) {
        if let Some(private) = params.strip_prefix('?') {
            let setting = match final_ch {
                'h' => Some(true),
                'l' => Some(false),
                _ => None,
            };
            if let Some(set) = setting {
                for code in private.split(';').filter_map(|p| p.parse::<u32>().ok()) {
                    match code {
                        25 => self.cursor_visible = set,
                        47 | 1047 | 1049 => {
                            if set {
                                self.enter_alt_screen();
                            } else {
                                self.leave_alt_screen();
                            }
                        }
                        _ => {}
                    }
                }
            }
            return;
        }
        match final_ch {
            'm' => self.apply_sgr(params),
            'K' => {
                let mode = params
                    .split(';')
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                match mode {
                    0 => {
                        let cur = self.cursor.min(self.current.len());
                        self.current.truncate(cur);
                    }
                    1 => {
                        let end = self.cursor.min(self.current.len());
                        for cell in self.current.iter_mut().take(end) {
                            cell.ch = ' ';
                        }
                    }
                    _ => self.current.clear(),
                }
            }
            'J' => {
                let mode = params
                    .split(';')
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                match mode {
                    // 0：清除光标到当前行尾
                    0 => {
                        let cur = self.cursor.min(self.current.len());
                        self.current.truncate(cur);
                    }
                    // 1：清除当前行首到光标
                    1 => {
                        let end = self.cursor.min(self.current.len());
                        for cell in self.current.iter_mut().take(end) {
                            cell.ch = ' ';
                        }
                    }
                    // 2：清当前屏幕但保留回滚历史（回滚行仍在 lines 中）
                    2 => {
                        self.current.clear();
                        self.cursor = 0;
                    }
                    // 3：清空回滚历史
                    3 => {
                        self.lines.clear();
                    }
                    _ => {}
                }
            }
            'H' | 'f' => {
                // 光标定位：行式缓冲只回当前行行首
                self.cursor = 0;
            }
            'G' => {
                let col = Self::csi_arg(params, 1) - 1;
                self.cursor = col.min(self.current.len());
            }
            'C' => {
                let n = Self::csi_arg(params, 1);
                self.cursor = (self.cursor + n).min(self.current.len());
            }
            'D' => {
                let n = Self::csi_arg(params, 1);
                self.cursor = self.cursor.saturating_sub(n);
            }
            'P' => {
                let n = Self::csi_arg(params, 1);
                let cur = self.cursor.min(self.current.len());
                let end = (cur + n).min(self.current.len());
                self.current.drain(cur..end);
            }
            '@' => {
                let n = Self::csi_arg(params, 1);
                let cur = self.cursor.min(self.current.len());
                for _ in 0..n {
                    self.current.insert(
                        cur,
                        Cell {
                            ch: ' ',
                            style: self.current_style,
                        },
                    );
                }
            }
            'X' => {
                let n = Self::csi_arg(params, 1);
                let cur = self.cursor.min(self.current.len());
                let end = (cur + n).min(self.current.len());
                for cell in self.current.iter_mut().take(end).skip(cur) {
                    cell.ch = ' ';
                }
            }
            _ => {}
        }
    }
}

/// 把带样式的字符格按连续同样式合并成 span。
fn cells_to_spans(cells: &[Cell]) -> Vec<AnsiSpan> {
    let mut spans: Vec<AnsiSpan> = Vec::new();
    for cell in cells {
        if let Some(last) = spans.last_mut()
            && last.style == cell.style
        {
            last.text.push(cell.ch);
            continue;
        }
        spans.push(AnsiSpan {
            text: cell.ch.to_string(),
            style: cell.style,
        });
    }
    spans
}

impl Default for TerminalBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(buf: &TerminalBuffer) -> Vec<String> {
        buf.lines.iter().map(|l| l.text.clone()).collect()
    }

    #[test]
    fn copies_line_range_and_full_text() {
        let mut buf = TerminalBuffer::new();
        buf.output("line1");
        buf.output("line2");
        buf.feed(b"echo hi");
        assert_eq!(buf.display_line_count(), 3);
        assert_eq!(buf.text_in_line_range(0, 0), "line1");
        assert_eq!(buf.text_in_line_range(1, 2), "line2\necho hi");
        assert_eq!(buf.text_in_line_range(2, 9), "echo hi");
        assert_eq!(buf.full_text(), "line1\nline2\necho hi");
    }

    #[test]
    fn parses_crlf_output_and_ansi_colors() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b[32mhello\x1b[0m\r\nworld\r\n");
        assert_eq!(text_of(&buf), vec!["hello", "world"]);
        assert_eq!(buf.current_text(), "");
        assert_eq!(buf.lines[0].spans.len(), 1);
        assert_eq!(buf.lines[0].spans[0].style.fg, TermColor::Indexed(2));
        assert_eq!(buf.lines[1].spans[0].style.fg, TermColor::Default);
    }

    #[test]
    fn sgr_span_styles_and_256_rgb_colors() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b[1;31mred\x1b[0m \x1b[38;5;196mx\x1b[48;2;1;2;3my\x1b[4;7mz\x1b[0m\r\n");
        let spans = &buf.lines[0].spans;
        assert_eq!(buf.lines[0].text, "red xyz");
        assert_eq!(spans[0].text, "red");
        assert!(spans[0].style.bold);
        assert_eq!(spans[0].style.fg, TermColor::Indexed(1));
        assert_eq!(spans[1].text, " ");
        assert_eq!(spans[2].text, "x");
        assert_eq!(spans[2].style.fg, TermColor::Indexed(196));
        assert_eq!(spans[3].text, "y");
        assert_eq!(spans[3].style.bg, TermColor::Rgb(1, 2, 3));
        assert_eq!(spans[4].text, "z");
        assert!(spans[4].style.underline);
        assert!(spans[4].style.inverse);
    }

    #[test]
    fn preserves_trailing_spaces() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"foo   \r\n");
        assert_eq!(buf.lines[0].text, "foo   ");
    }

    #[test]
    fn handles_cr_overwrite_and_backspace() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"50%\r49%");
        assert_eq!(buf.current_text(), "49%");
        buf.feed(b"\x08\x08\x08\x08done");
        assert_eq!(buf.current_text(), "done");
    }

    #[test]
    fn clears_screen_on_esc_2j_and_clears_scrollback_on_3j() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"old line\r\n\x1b[H\x1b[2J\x1b[3J$ ");
        assert!(buf.lines.is_empty());
        assert_eq!(buf.current_text(), "$ ");
    }

    #[test]
    fn erase_screen_2j_keeps_scrollback() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"old line\r\npartial\x1b[2Jnew line");
        assert_eq!(text_of(&buf), vec!["old line"]);
        assert_eq!(buf.current_text(), "new line");
    }

    #[test]
    fn alternate_screen_restores_main_and_does_not_pollute_history() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"main1\r\nmain2\r\n");
        buf.feed(b"\x1b[?1049h");
        assert!(buf.is_alt_screen());
        assert!(buf.lines.is_empty());
        buf.feed(b"vim screen\r\n~");
        assert_eq!(text_of(&buf), vec!["vim screen"]);
        buf.feed(b"\x1b[?1049l");
        assert!(!buf.is_alt_screen());
        assert_eq!(text_of(&buf), vec!["main1", "main2"]);
        assert_eq!(buf.current_text(), "");
        assert_eq!(buf.full_text(), "main1\nmain2\n");
    }

    #[test]
    fn cursor_visibility_can_be_toggled() {
        let mut buf = TerminalBuffer::new();
        assert!(buf.cursor_visible());
        buf.feed(b"\x1b[?25l");
        assert!(!buf.cursor_visible());
        buf.feed(b"\x1b[?25h");
        assert!(buf.cursor_visible());
    }

    #[test]
    fn splits_multibyte_utf8_across_chunks() {
        let mut buf = TerminalBuffer::new();
        let bytes = "中文输出\r\n".as_bytes();
        buf.feed(&bytes[..2]);
        buf.feed(&bytes[2..5]);
        buf.feed(&bytes[5..]);
        assert_eq!(text_of(&buf), vec!["中文输出"]);
    }

    #[test]
    fn clear_scrollback_while_in_alt_screen_clears_snapshot_and_exits_alt_screen() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"main history\r\nsecond line\r\n");
        buf.feed(b"\x1b[?1049h");
        assert!(buf.is_alt_screen());
        buf.feed(b"vim screen\r\n");
        buf.clear_scrollback();
        assert!(!buf.is_alt_screen());
        assert!(buf.lines.is_empty());
        assert_eq!(buf.current_text(), "");
        // 即使远端再发送退出备用屏序列，也不得恢复清屏前的主屏历史。
        buf.feed(b"\x1b[?1049l");
        assert!(!buf.is_alt_screen());
        assert!(buf.lines.is_empty());
        assert_eq!(buf.full_text(), "");
    }

    #[test]
    fn clear_resets_lines_current_input_and_parser_state() {
        let mut buf = TerminalBuffer::new();
        buf.output("line1");
        buf.error("line2");
        buf.feed(b"echo partial");
        buf.feed(b"\x1b[31");
        buf.clear();
        assert!(buf.lines.is_empty());
        assert_eq!(buf.display_line_count(), 1);
        assert_eq!(buf.current_text(), "");
        assert_eq!(buf.full_text(), "");
        // 清空后之前残留的半截 ANSI 序列不应影响新输出
        buf.feed(b"\x1b[32mok\x1b[0m\r\n");
        assert_eq!(text_of(&buf), vec!["ok"]);
    }
}

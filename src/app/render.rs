//! 由 `app.rs` 机械拆分的渲染辅助与 Render 实现。
use super::state::*;
use super::*;

/// 把 GPUI 按键翻译成终端输入字节序列。
pub(crate) fn key_to_bytes(event: &KeyDownEvent) -> Vec<u8> {
    let ks = &event.keystroke;
    let key = ks.key.as_str();
    let ctrl = ks.modifiers.control || ks.modifiers.platform;
    let alt = ks.modifiers.alt;
    let shift = ks.modifiers.shift;

    // Shift+Tab 反向制表符（xterm: CSI Z）
    if key == "tab" && shift {
        return b"\x1b[Z".to_vec();
    }
    // Ctrl+方向键 / Home / End / Delete：xterm 修饰键序列（;5）
    if ctrl {
        let modified: Option<&[u8]> = match key {
            "up" => Some(b"\x1b[1;5A"),
            "down" => Some(b"\x1b[1;5B"),
            "right" => Some(b"\x1b[1;5C"),
            "left" => Some(b"\x1b[1;5D"),
            "home" => Some(b"\x1b[1;5H"),
            "end" => Some(b"\x1b[1;5F"),
            "delete" => Some(b"\x1b[3;5~"),
            _ => None,
        };
        if let Some(bytes) = modified {
            return bytes.to_vec();
        }
    }
    // 功能键 F1–F12（xterm 序列）
    let function_keys: Option<&[u8]> = match key {
        "f1" => Some(b"\x1bOP"),
        "f2" => Some(b"\x1bOQ"),
        "f3" => Some(b"\x1bOR"),
        "f4" => Some(b"\x1bOS"),
        "f5" => Some(b"\x1b[15~"),
        "f6" => Some(b"\x1b[17~"),
        "f7" => Some(b"\x1b[18~"),
        "f8" => Some(b"\x1b[19~"),
        "f9" => Some(b"\x1b[20~"),
        "f10" => Some(b"\x1b[21~"),
        "f11" => Some(b"\x1b[23~"),
        "f12" => Some(b"\x1b[24~"),
        _ => None,
    };
    if let Some(bytes) = function_keys {
        return bytes.to_vec();
    }

    let special: Option<&[u8]> = match key {
        "enter" => Some(b"\r"),
        "backspace" => Some(b"\x7f"),
        "tab" => Some(b"\t"),
        "escape" => Some(b"\x1b"),
        "up" => Some(b"\x1b[A"),
        "down" => Some(b"\x1b[B"),
        "right" => Some(b"\x1b[C"),
        "left" => Some(b"\x1b[D"),
        "home" => Some(b"\x1b[H"),
        "end" => Some(b"\x1b[F"),
        "delete" => Some(b"\x1b[3~"),
        "pageup" => Some(b"\x1b[5~"),
        "pagedown" => Some(b"\x1b[6~"),
        "insert" => Some(b"\x1b[2~"),
        _ => None,
    };
    if let Some(bytes) = special {
        if alt && key != "escape" {
            let mut out = vec![0x1b];
            out.extend_from_slice(bytes);
            return out;
        }
        return bytes.to_vec();
    }
    if ctrl {
        if key.len() == 1 {
            let ch = key.as_bytes()[0].to_ascii_lowercase();
            if ch.is_ascii_lowercase() {
                return vec![ch & 0x1f];
            }
            match ch {
                b'@' | b' ' | b'2' => return vec![0],
                b'[' | b'3' => return vec![0x1b],
                b'\\' | b'4' => return vec![0x1c],
                b']' | b'5' => return vec![0x1d],
                b'^' | b'6' => return vec![0x1e],
                b'_' | b'-' | b'7' => return vec![0x1f],
                _ => {}
            }
        }
        return Vec::new();
    }
    if let Some(ch) = ks.key_char.as_deref().filter(|s| !s.is_empty()) {
        let mut out = Vec::new();
        if alt {
            out.push(0x1b);
        }
        out.extend_from_slice(ch.as_bytes());
        return out;
    }
    if key.len() == 1 {
        let mut out = Vec::new();
        if alt {
            out.push(0x1b);
        }
        out.extend_from_slice(key.as_bytes());
        return out;
    }
    Vec::new()
}

/// 启动期配置/审计警告横幅（可关闭）。
fn warning_banner_view(message: &str, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_3))
        .mx(px(theme::SPACE_3))
        .mt(px(theme::SPACE_2))
        .px(px(theme::SPACE_3))
        .py(px(theme::SPACE_2))
        .rounded(px(theme::radius_ctrl()))
        .bg(theme::panel_bg(0xEE))
        .border_1()
        .border_color(rgb(theme::orange()))
        .text_size(px(theme::TEXT_LABEL))
        .line_height(px(theme::LINE_LABEL))
        .text_color(rgb(theme::text()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(message.to_string()),
        )
        .child(crate::ui::widgets::button(
            "warning-banner-dismiss",
            "关闭",
            crate::ui::widgets::Tone::Ghost,
            true,
            cx.listener(|this, _, _, cx| this.dismiss_warning_banner(cx)),
        ))
        .into_any_element()
}

/// 多行粘贴确认弹窗：展示行数 / 字符数与内容预览，确认后才发给远端 shell。
fn paste_confirm_overlay(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let Some((text, _conn_id)) = app.paste_pending.as_ref() else {
        return div().into_any_element();
    };
    let total_lines = text.trim_end_matches('\r').matches('\r').count() + 1;
    let chars = text.chars().count();
    let preview_lines: Vec<String> = text
        .split('\r')
        .take(8)
        .map(|line| {
            let shown: String = line.chars().take(120).collect();
            shown
        })
        .collect();
    let preview = if total_lines > preview_lines.len() {
        format!(
            "{}\n…（其余 {} 行已省略）",
            preview_lines.join("\n"),
            total_lines - preview_lines.len()
        )
    } else {
        preview_lines.join("\n")
    };
    let body = div()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_3))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_4))
        .child(
            div()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(theme::text_muted()))
                .child(format!(
                    "剪贴板包含 {total_lines} 行、{chars} 个字符；确认后会直接发送到当前远端终端。"
                )),
        )
        .child(
            div()
                .id("paste-preview-scroll")
                .min_h(px(160.))
                .max_h(px(300.))
                .overflow_y_scroll()
                .p(px(theme::SPACE_3))
                .rounded(px(theme::radius_micro()))
                .bg(rgb(theme::bg()))
                .border_1()
                .border_color(rgb(theme::border()))
                .font(theme::mono_font())
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .whitespace_normal()
                .child(preview),
        )
        .into_any_element();

    let footer = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(crate::ui::widgets::button(
            "paste-confirm-cancel",
            "取消",
            crate::ui::widgets::Tone::Neutral,
            false,
            cx.listener(|this, _, _, cx| this.cancel_paste_pending(cx)),
        ))
        .child(crate::ui::widgets::button(
            "paste-confirm-ok",
            "确认粘贴",
            crate::ui::widgets::Tone::Primary,
            false,
            cx.listener(|this, _, _, cx| this.confirm_paste_pending(cx)),
        ))
        .into_any_element();

    let weak = cx.weak_entity();
    let on_close = std::rc::Rc::new({
        let weak = weak.clone();
        move |_w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.cancel_paste_pending(cx));
        }
    });
    let on_enter = std::rc::Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak.update(cx, |this, cx| this.confirm_paste_pending(cx));
    });
    crate::ui::dialog::shell(
        "paste-confirm",
        "确认粘贴多行内容",
        None,
        crate::ui::dialog::DialogSize::Md,
        body,
        footer,
        Some(on_close),
        Some(on_enter),
        crate::ui::dialog::ShellOptions {
            scroll: Some(app.dialog_body_scroll.clone()),
            ..Default::default()
        },
        cx,
    )
}
fn empty_session_hint(has_session: bool) -> AnyElement {
    if has_session {
        ui::widgets::empty_state_panel(
            crate::assets::icon::SERVER,
            "当前会话没有打开的终端",
            "点击左侧主机，在当前会话内打开终端连接",
        )
    } else {
        ui::widgets::empty_state_panel(
            crate::assets::icon::SERVER,
            "暂无会话",
            "点击左侧主机打开终端后，会自动新建会话",
        )
    }
}

/// 分栏宽度拖拽手柄：贴在卡片左缘外侧的 12px 留白里，悬停出现细长强调色竖条，可左右拖动。
fn resize_handle(
    id: &'static str,
    kind: ResizeKind,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    div()
        .id(id)
        .group(id)
        .absolute()
        .left(px(-12.))
        .top(px(0.))
        .h_full()
        .w(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_col_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, _window, cx| {
                if ev.click_count >= 2 {
                    this.reset_panel_width(kind, cx);
                    cx.stop_propagation();
                    return;
                }
                this.begin_panel_resize(kind, f32::from(ev.position.x), cx);
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .w(px(2.))
                .h(px(44.))
                .rounded_full()
                .bg(theme::tint(theme::border(), 0x00))
                .group_hover(id, |s| s.w(px(3.)).bg(rgb(theme::accent()))),
        )
        .into_any_element()
}

impl Render for StarsTermAiApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_ai_input_session(cx);
        // 记录当前窗口逻辑宽度：窗口缩放 / 最大化 / 还原后据此收敛左右面板实际宽度，
        // 不覆盖用户拖拽保存的偏好宽度，窗口拉大时自动恢复。
        self.window_w = f32::from(window.viewport_size().width);
        let eff_left = self.effective_left_panel_w();
        let eff_right = self.effective_right_panel_w();
        let maximized = window.is_maximized();
        let ai_focused = self.ai_input.read(cx).handle().is_focused(window);

        // 中间主区始终显示终端（没有连接时给出提示）；外层 relative 容器承载左缘宽度拖拽手柄。
        let active_tab = self.active_conn();
        let center_view: AnyElement = match active_tab {
            Some(tab) => ui::views::terminal::render(self, tab, cx).into_any_element(),
            None => empty_session_hint(!self.sessions.is_empty()).into_any_element(),
        };

        let center = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme::panel_bg(0xDB))
            .border_1()
            .border_color(rgb(theme::border()))
            .rounded(px(theme::radius_card()))
            .shadow(theme::shadow_card())
            .overflow_hidden()
            .child(ui::tab_bar::render(self, cx).into_any_element())
            .child(center_view);

        let center_wrap = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(center)
            .child(resize_handle(
                "resize-left-handle",
                ResizeKind::LeftPanel,
                cx,
            ));

        // 右侧展开面板（AI 助手 / 状态监控 / 文件管理）：默认全部收起，由最右侧竖向导航切换。
        let right_panel: Option<AnyElement> = match self.right_panel {
            Some(RightPanel::Ai) => Some(
                ui::ai_panel::render(self, ai_focused, eff_right, window, cx).into_any_element(),
            ),
            Some(panel @ (RightPanel::Monitor | RightPanel::Files)) => Some(
                ui::right_dock::render_data_panel(self, active_tab, panel, eff_right, cx)
                    .into_any_element(),
            ),
            None => None,
        };

        let right_dock = div()
            .flex_none()
            .h_full()
            .flex()
            .pt(px(ui::right_dock::DOCK_TOP))
            .pb(px(theme::SPACE_3))
            .pr(px(theme::SPACE_3))
            .gap(px(theme::SPACE_3))
            .when_some(right_panel, |el, panel| {
                el.child(
                    div()
                        .relative()
                        .h_full()
                        .flex_none()
                        .flex()
                        .child(panel)
                        .child(resize_handle(
                            "resize-right-handle",
                            ResizeKind::RightPanel,
                            cx,
                        )),
                )
            })
            .child(ui::right_dock::render_rail(self, cx).into_any_element());

        let body = div()
            .id("body")
            .flex_1()
            .min_h_0()
            .flex()
            // 分栏宽度拖拽：按下手柄后在整个主体区域跟随鼠标横向移动，松开左键结束。
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                if this.resize_drag.is_some() {
                    this.update_panel_resize(f32::from(ev.position.x), cx);
                }
                if let Some((start_y, start_h)) = this.ai_input_drag {
                    let delta = start_y - f32::from(ev.position.y);
                    this.ai_input_height = (start_h + delta).clamp(72., 420.);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.ai_input_drag.take().is_some() {
                        cx.notify();
                    }
                    this.end_panel_resize(cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .gap(px(theme::SPACE_3))
                    .pl(px(theme::SPACE_3))
                    .pr(px(theme::SPACE_3))
                    .pb(px(theme::SPACE_3))
                    .pt(px(theme::SPACE_3))
                    .child(ui::session_panel::render(self, eff_left, cx).into_any_element())
                    .child(center_wrap),
            )
            .child(right_dock);

        let app_bg: Option<PathBuf> = {
            let path = self.settings.app_background_image.trim();
            if path.is_empty() || !Path::new(path).is_file() {
                None
            } else {
                Some(PathBuf::from(path))
            }
        };
        let warning_banner = self.warning_banner.clone();
        let has_paste_pending = self.paste_pending.is_some();

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::bg()))
            .text_color(rgb(theme::text()))
            .font(theme::ui_font())
            .text_size(px(theme::TEXT_BODY))
            .line_height(px(theme::LINE_BODY))
            .overflow_hidden()
            // 全局背景图：铺满整窗（ObjectFit::Cover），再叠加主题蒙层；路径失效时自动忽略不崩溃。
            .when_some(app_bg, |el, path| {
                el.child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .size_full()
                        .child(img(path).size_full().object_fit(ObjectFit::Cover)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .size_full()
                        .bg(theme::app_background_mask()),
                )
            })
            // 左键点到 AI 权限下拉之外的任何区域都先收起它（输入框/下拉自身会拦截冒泡）
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_ai_approval_menu(cx)),
            )
            .child(ui::titlebar::render(self, maximized, cx).into_any_element())
            .when_some(warning_banner, |el, msg| {
                el.child(warning_banner_view(&msg, cx))
            })
            .child(body)
            .child(ui::status_bar::render(self, cx).into_any_element())
            .when(self.new_conn_open, |el| {
                el.child(ui::new_conn_dialog::render(self, cx).into_any_element())
            })
            .when(self.rename_group.is_some(), |el| {
                el.child(ui::rename_group_dialog::render(self, cx).into_any_element())
            })
            .when(self.rename_session.is_some(), |el| {
                el.child(ui::rename_session_dialog::render(self, cx).into_any_element())
            })
            .when(self.folder_dialog.is_some(), |el| {
                el.child(ui::new_folder_dialog::render(self, cx).into_any_element())
            })
            .when(self.ai_settings_open, |el| {
                el.child(ui::ai_settings_dialog::render(self, cx).into_any_element())
            })
            .when(self.settings_open, |el| {
                el.child(ui::settings_dialog::render(self, cx).into_any_element())
            })
            .when(self.backup_dialog.is_some(), |el| {
                el.child(ui::backup_dialog::render(self, cx).into_any_element())
            })
            .when(self.update_dialog.is_some(), |el| {
                el.child(ui::update_dialog::render(self, cx).into_any_element())
            })
            .when(self.confirm.is_some(), |el| {
                el.child(ui::confirm_dialog::render(self, cx).into_any_element())
            })
            .when(self.audit_dialog_open, |el| {
                el.child(ui::audit_dialog::render(self, cx).into_any_element())
            })
            .when(has_paste_pending, |el| {
                el.child(paste_confirm_overlay(self, cx))
            })
            .when(self.context_menu.is_some(), |el| {
                el.child(ui::context_menu::render(self, window, cx).into_any_element())
            })
            .when_some(self.caption_tip, |el, button| {
                el.child(ui::titlebar::render_tip(button, maximized).into_any_element())
            })
            .when(self.session_new_tip, |el| {
                let panel_w = self.right_panel.map(|_| eff_right);
                el.child(ui::tab_bar::render_new_session_tip(panel_w).into_any_element())
            })
            .when_some(self.rail_tip, |el, panel| {
                el.child(ui::right_dock::render_tip(panel).into_any_element())
            })
            .when(self.rail_settings_hover && !self.settings_open, |el| {
                el.child(ui::right_dock::render_settings_tip().into_any_element())
            })
    }
}

//! 通用设置弹窗：左侧分类导航 + 右侧设置分组卡片。
//!
//! 所有控件均为真实交互：修改后立即生效（主题、终端字体/字号/光标、刷新间隔等）、
//! 自动写入 config.json，并在下次启动时恢复。

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ScrollHandle, SharedString, div, prelude::*, px, rgb,
};

use crate::app::StarsTermAiApp;
use crate::assets::icon;
use crate::config::{AccentColor, DateTimeFormat, ThemeMode};
use crate::model::AiApprovalMode;
use crate::theme;
use crate::ui::text_input::field_shell;
use crate::ui::widgets::{self, Tone};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsTab {
    General,
    Appearance,
    Terminal,
    Ai,
    System,
    Shortcuts,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 7] = [
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Terminal,
        SettingsTab::Ai,
        SettingsTab::System,
        SettingsTab::Shortcuts,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "通用",
            SettingsTab::Appearance => "外观",
            SettingsTab::Terminal => "终端",
            SettingsTab::Ai => "AI 助手",
            SettingsTab::System => "系统",
            SettingsTab::Shortcuts => "快捷键",
            SettingsTab::About => "关于",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::General => "启动行为、关闭确认与界面语言等基础偏好",
            SettingsTab::Appearance => "主题模式与强调色等视觉样式",
            SettingsTab::Terminal => "终端字体、光标与复制粘贴交互",
            SettingsTab::Ai => "模型接口配置与命令执行默认权限",
            SettingsTab::System => "状态监控刷新、连接超时、背景图与本地数据选项",
            SettingsTab::Shortcuts => "全局与终端快捷键速查（只读）",
            SettingsTab::About => "版本信息与运行环境",
        }
    }
}

/// 设置弹窗里可展开的下拉选择框。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsDropdown {
    TerminalFont,
    TerminalFontSize,
}

/// 下拉选项回调：接收应用状态、选项下标与上下文。
type PickCallback = Rc<dyn Fn(&mut StarsTermAiApp, usize, &mut Context<StarsTermAiApp>)>;

pub fn render(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    let active = app.settings_tab;
    let dropdown = dropdown_panel(app, active, cx);
    // 卡片 bounds 探针：记录设置主体区域在窗口中的实际位置与尺寸（窗口缩放 / 压缩时同步更新），
    // 用于把选择框的窗口坐标换算为容器坐标，让下拉浮层在卡片级精准定位。
    let weak_card = cx.weak_entity();
    let card_probe = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, _, cx| {
            let rect = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            let _ = weak_card.update(cx, |app, cx| {
                if app.settings_card_bounds != Some(rect) {
                    app.settings_card_bounds = Some(rect);
                    cx.notify();
                }
            });
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full();

    let body = div()
        .id("settings-body")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .child(card_probe)
        // 点内容区空白处或其它控件：先收起已展开的下拉；同时拦住冒泡。
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_settings_dropdown(cx);
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(sidebar(active, cx))
                .child(content(app, active, cx)),
        )
        .child(footer())
        // 下拉浮层最后绘制（位于弹窗内容上方），不占布局高度。
        .when_some(dropdown, |el, panel| el.child(panel))
        .into_any_element();

    let weak_close = cx.weak_entity();
    let on_close = Rc::new(move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak_close.update(cx, |this, cx| {
            if this.settings_dropdown.is_some() {
                this.close_settings_dropdown(cx);
            } else {
                this.close_settings_dialog(cx);
            }
        });
    });
    let weak_move = cx.weak_entity();
    let on_mask_mouse_move = Rc::new(
        move |ev: &MouseMoveEvent, _w: &mut gpui::Window, cx: &mut gpui::App| {
            let x = f32::from(ev.position.x);
            let _ = weak_move.update(cx, |this, cx| {
                // 拖动背景透明度滑轨时，整个遮罩层（覆盖全窗）跟随鼠标更新，移出滑轨也不中断。
                if this.bg_slider_dragging {
                    this.update_bg_transparency_from_x(x, false, cx);
                }
            });
        },
    );
    let weak_up = cx.weak_entity();
    let on_mask_mouse_up = Rc::new(
        move |_ev: &gpui::MouseUpEvent, _w: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak_up.update(cx, |this, cx| this.finish_bg_slider_drag(cx));
        },
    );

    crate::ui::dialog::shell(
        "settings",
        "设置",
        Some("Stars TermAI · 偏好与系统配置".to_string()),
        crate::ui::dialog::DialogSize::Lg,
        body,
        div().into_any_element(),
        Some(on_close),
        None,
        crate::ui::dialog::ShellOptions {
            min_height: None,
            fixed_height: Some(660.),
            on_mask_mouse_move: Some(on_mask_mouse_move),
            on_mask_mouse_up: Some(on_mask_mouse_up),
            hide_footer: true,
            scroll: None,
            compact_header: true,
            header_close_x: true,
        },
        cx,
    )
}
fn sidebar(active: SettingsTab, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    div()
        .w(px(174.))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(theme::SPACE_3))
        .bg(rgb(theme::bg()))
        .border_r_1()
        .border_color(rgb(theme::border_soft()))
        .child(
            div()
                .flex_none()
                .px(px(theme::SPACE_2))
                .pt(px(2.))
                .pb(px(theme::SPACE_2))
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child("设置分类"),
        )
        .children(SettingsTab::ALL.iter().enumerate().map(|(idx, tab)| {
            let tab = *tab;
            let selected = tab == active;
            div()
                .id(("settings-tab", idx as u64))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(theme::SPACE_2))
                .h(px(34.))
                .px(px(theme::SPACE_3))
                .rounded(px(theme::radius_ctrl()))
                .cursor_pointer()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .when(selected, |el| {
                    el.bg(rgb(theme::accent_wash()))
                        .text_color(rgb(theme::accent()))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!selected, |el| {
                    el.text_color(rgb(theme::text_muted()))
                        .hover(|s| s.bg(rgb(theme::row_hover())).text_color(rgb(theme::text())))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.pick_settings_tab(tab, cx)))
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(if selected {
                            theme::accent()
                        } else {
                            theme::dot_idle()
                        })),
                )
                .child(tab.label())
        }))
        // 侧边栏最下方：一键恢复全部设置为默认值
        .child(div().flex_1())
        .child(widgets::button_with_icon(
            "settings-reset-defaults",
            (icon::RESTORE, theme::text_muted()),
            "恢复默认设置",
            Tone::Neutral,
            true,
            true,
            cx.listener(|this, _, _, cx| this.request_reset_settings(cx)),
        ))
        .into_any_element()
}

fn content(
    app: &StarsTermAiApp,
    active: SettingsTab,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let body: Vec<AnyElement> = match active {
        SettingsTab::General => general_tab(app, cx),
        SettingsTab::Appearance => appearance_tab(app, cx),
        SettingsTab::Terminal => terminal_tab(app, cx),
        SettingsTab::Ai => ai_tab(app, cx),
        SettingsTab::System => system_tab(app, cx),
        SettingsTab::Shortcuts => shortcuts_tab(),
        SettingsTab::About => about_tab(app, cx),
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(
            div()
                .id("settings-content-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .gap(px(theme::SPACE_3))
                .p(px(theme::SPACE_5))
                .overflow_y_scroll()
                .track_scroll(&app.settings_content_scroll)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_TITLE))
                                .line_height(px(theme::LINE_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(active.label()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_MICRO))
                                .line_height(px(theme::LINE_MICRO))
                                .text_color(rgb(theme::text_faint()))
                                .child(active.subtitle()),
                        ),
                )
                .children(body),
        )
        .child(widgets::scroll_thumb(
            app.settings_content_scroll.clone(),
            widgets::ScrollAxis::Vertical,
        ))
        .into_any_element()
}

fn footer() -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .h(px(56.))
        .px(px(theme::SPACE_4))
        .border_t_1()
        .border_color(rgb(theme::border_soft()))
        .child(
            div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(rgb(theme::green())),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child("更改立即生效并自动保存到本地配置"),
        )
        .into_any_element()
}

// ---------------------------------------------------------------- 各分类界面

fn general_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let s = &app.settings;
    let date_opts = DateTimeFormat::ALL.map(|v| v.label());
    let date_selected = DateTimeFormat::ALL
        .iter()
        .position(|v| *v == s.date_time_format)
        .unwrap_or(0);
    vec![
        group(
            "启动与关闭",
            vec![
                row(
                    "启动时恢复上次会话",
                    "打开应用时自动恢复上次未关闭的会话与终端连接",
                    toggle(
                        "set-restore-sessions",
                        s.restore_sessions,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| s.restore_sessions = !s.restore_sessions)
                        },
                    ),
                ),
                row(
                    "关闭含活动终端的会话前确认",
                    "避免误关闭仍处于连接或正在执行命令的会话",
                    toggle(
                        "set-confirm-close",
                        s.confirm_close_active,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| {
                                s.confirm_close_active = !s.confirm_close_active
                            })
                        },
                    ),
                ),
            ],
        ),
        group(
            "语言与格式",
            vec![
                row(
                    "界面语言",
                    "当前仅提供简体中文界面",
                    badge(s.language.label()),
                ),
                row(
                    "日期与时间格式",
                    "状态栏时钟与审计日志时间使用的格式",
                    segmented(
                        "set-date-format",
                        &date_opts,
                        date_selected,
                        cx,
                        |this, idx, cx| {
                            this.change_settings(cx, |s| {
                                s.date_time_format = DateTimeFormat::ALL[idx]
                            })
                        },
                    ),
                ),
            ],
        ),
    ]
}

fn appearance_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let s = &app.settings;

    let theme_cards = ThemeMode::ALL
        .iter()
        .enumerate()
        .map(|(idx, mode)| theme_card(idx, mode.label(), *mode, s.theme_mode == *mode, cx))
        .collect::<Vec<_>>();

    let swatches = AccentColor::ALL
        .iter()
        .enumerate()
        .map(|(idx, color)| swatch(idx, *color, s.accent == *color, cx))
        .collect::<Vec<_>>();

    vec![
        group(
            "主题模式",
            vec![row(
                "外观模式",
                "切换浅色、深色或跟随系统主题，立即生效",
                div()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_2))
                    .children(theme_cards)
                    .into_any_element(),
            )],
        ),
        group(
            "界面细节",
            vec![row(
                "强调色",
                "用于选中态、主要按钮与焦点描边",
                div()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_2))
                    .children(swatches)
                    .into_any_element(),
            )],
        ),
    ]
}

fn terminal_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let s = &app.settings;
    let font_open = app.settings_dropdown == Some(SettingsDropdown::TerminalFont);
    let size_open = app.settings_dropdown == Some(SettingsDropdown::TerminalFontSize);
    let cursor_opts = crate::config::CursorStyle::ALL.map(|v| v.label());
    let cursor_selected = crate::config::CursorStyle::ALL
        .iter()
        .position(|v| *v == s.cursor_style)
        .unwrap_or(0);
    let font_desc = format!(
        "本机已安装 {} 种等宽字体，中文自动回退到界面字体",
        app.installed_mono_fonts.len()
    );
    // 锚点探针：记录终端字体 / 字号选择框在窗口中的实际 bounds，供卡片级下拉浮层定位
    // （内容滚动、窗口缩放或卡片被 max_h 压缩后仍紧贴控件）。
    let weak_font = cx.weak_entity();
    let font_probe = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, _, cx| {
            let rect = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            let _ = weak_font.update(cx, |app, cx| {
                if app.settings_font_anchor != Some(rect) {
                    app.settings_font_anchor = Some(rect);
                    cx.notify();
                }
            });
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full();
    let weak_size = cx.weak_entity();
    let size_probe = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, _, cx| {
            let rect = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            let _ = weak_size.update(cx, |app, cx| {
                if app.settings_size_anchor != Some(rect) {
                    app.settings_size_anchor = Some(rect);
                    cx.notify();
                }
            });
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full();
    vec![
        group(
            "终端显示",
            vec![
                row(
                    "终端字体",
                    font_desc,
                    div()
                        .relative()
                        .w(px(200.))
                        .h(px(30.))
                        .child(select_button(
                            "set-term-font",
                            s.terminal_font.clone(),
                            font_open,
                            200.,
                            cx,
                            |this, cx| {
                                this.toggle_settings_dropdown(SettingsDropdown::TerminalFont, cx)
                            },
                        ))
                        .child(font_probe)
                        .into_any_element(),
                ),
                row(
                    "字号",
                    "终端画布文字大小（单位 px）",
                    div()
                        .relative()
                        .w(px(96.))
                        .h(px(30.))
                        .child(select_button(
                            "set-term-size",
                            format!("{} px", s.terminal_font_size),
                            size_open,
                            96.,
                            cx,
                            |this, cx| {
                                this.toggle_settings_dropdown(
                                    SettingsDropdown::TerminalFontSize,
                                    cx,
                                )
                            },
                        ))
                        .child(size_probe)
                        .into_any_element(),
                ),
                row(
                    "光标样式",
                    "终端当前输入位置的光标形状",
                    segmented(
                        "set-cursor-style",
                        &cursor_opts,
                        cursor_selected,
                        cx,
                        |this, idx, cx| {
                            this.change_settings(cx, |s| {
                                s.cursor_style = crate::config::CursorStyle::ALL[idx]
                            })
                        },
                    ),
                ),
            ],
        ),
        group(
            "换行与配色",
            vec![
                row(
                    "自动换行",
                    "长行按当前窗口宽度折行显示；关闭后可横向滚动查看",
                    toggle(
                        "set-term-soft-wrap",
                        s.terminal_soft_wrap,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| {
                                s.terminal_soft_wrap = !s.terminal_soft_wrap
                            })
                        },
                    ),
                ),
                row(
                    "行高",
                    "终端文字行间距（实测字体行高 × 比例）",
                    segmented(
                        "set-term-line-height",
                        &["紧凑", "标准", "宽松"],
                        if s.terminal_line_height_scale < 0.97 {
                            0
                        } else if s.terminal_line_height_scale > 1.08 {
                            2
                        } else {
                            1
                        },
                        cx,
                        |this, idx, cx| {
                            let scale = match idx {
                                0 => 0.9,
                                2 => 1.2,
                                _ => 1.0,
                            };
                            this.change_settings(cx, |s| s.terminal_line_height_scale = scale);
                        },
                    ),
                ),
                row(
                    "终端配色跟随界面",
                    "开启后在浅色界面使用浅底 ANSI 调色板，深色界面仍用内置配色",
                    toggle(
                        "set-term-palette-follow",
                        s.terminal_palette_follow_ui,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| {
                                s.terminal_palette_follow_ui = !s.terminal_palette_follow_ui
                            })
                        },
                    ),
                ),
            ],
        ),
        group(
            "终端交互",
            vec![
                row(
                    "复制选中后清除选区",
                    "复制完成后取消高亮，恢复 Ctrl+C 发送中断",
                    toggle(
                        "set-copy-clears",
                        s.copy_clears_selection,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| {
                                s.copy_clears_selection = !s.copy_clears_selection
                            })
                        },
                    ),
                ),
                row(
                    "粘贴时转换换行符",
                    "将剪贴板中的 LF / CRLF 统一转换为终端回车",
                    toggle(
                        "set-paste-newline",
                        s.paste_normalize_newlines,
                        cx,
                        |this, cx| {
                            this.change_settings(cx, |s| {
                                s.paste_normalize_newlines = !s.paste_normalize_newlines
                            })
                        },
                    ),
                ),
            ],
        ),
    ]
}

fn ai_field_row(
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    focus: &gpui::FocusHandle,
    input: gpui::Entity<crate::ui::text_input::TextInput>,
    invalid: bool,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_3))
        .child(
            div()
                .text_size(px(theme::TEXT_BODY))
                .line_height(px(theme::LINE_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text()))
                .child(label),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::text_faint()))
                .child(hint),
        )
        .child(field_shell(id, focus, invalid).child(input))
        .into_any_element()
}

fn ai_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let endpoint_focus = app.ai_endpoint_input.read(cx).handle();
    let model_focus = app.ai_model_input.read(cx).handle();
    let key_focus = app.ai_key_input.read(cx).handle();
    let error = app.ai_settings_error.clone();
    let test_status = app.ai_test_status.clone();
    let testing = app.ai_testing;
    let invalid = error.is_some();
    let default_mode = app.settings.ai_default_approval;
    let mode_idx = AiApprovalMode::ALL
        .iter()
        .position(|m| *m == default_mode)
        .unwrap_or(0);

    let mut action_row = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_3))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_2))
                .child(widgets::button(
                    "settings-ai-test",
                    if testing {
                        "测试中…"
                    } else {
                        "测试连接"
                    },
                    Tone::Neutral,
                    !testing,
                    cx.listener(|this, _, _, cx| this.test_ai_settings(cx)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child("修改后立即生效并自动保存"),
                ),
        );
    if let Some(msg) = error {
        action_row = action_row.child(
            div()
                .w_full()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(theme::red()))
                .child(msg),
        );
    } else if let Some((ok, msg)) = test_status {
        let color = if ok { theme::accent() } else { theme::red() };
        action_row = action_row.child(
            div()
                .w_full()
                .text_size(px(theme::TEXT_MICRO))
                .line_height(px(theme::LINE_MICRO))
                .text_color(rgb(color))
                .child(msg),
        );
    }

    vec![
        group(
            "模型接口",
            vec![
                ai_field_row(
                    "settings-ai-endpoint",
                    "接口地址",
                    "OpenAI 兼容 API 地址，例如 https://api.example.com/v1",
                    &endpoint_focus,
                    app.ai_endpoint_input.clone(),
                    invalid,
                ),
                ai_field_row(
                    "settings-ai-model",
                    "模型名称",
                    "填写服务端要求的 model 名称",
                    &model_focus,
                    app.ai_model_input.clone(),
                    invalid,
                ),
                ai_field_row(
                    "settings-ai-key",
                    "API Key",
                    "仅保存在本机配置中（DPAPI 加密），不会随界面展示泄露",
                    &key_focus,
                    app.ai_key_input.clone(),
                    false,
                ),
                action_row.into_any_element(),
            ],
        ),
        group(
            "命令执行权限",
            vec![row(
                "默认权限",
                "启动时应用的默认模式；此处修改会立即同步到当前 AI 助手",
                segmented(
                    "set-ai-default-approval",
                    &AiApprovalMode::ALL.map(|m| m.label()),
                    mode_idx,
                    cx,
                    |this, idx, cx| {
                        let Some(mode) = AiApprovalMode::ALL.get(idx).copied() else {
                            return;
                        };
                        this.ai_approval = mode;
                        this.change_settings(cx, |s| s.ai_default_approval = mode);
                    },
                ),
            )],
        ),
    ]
}

fn system_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let s = &app.settings;
    let monitor_opts = ["1 秒", "2 秒", "5 秒", "10 秒"];
    let monitor_values = [1u64, 2, 5, 10];
    let monitor_selected = monitor_values
        .iter()
        .position(|v| *v == s.monitor_interval_secs)
        .unwrap_or(1);
    let timeout_opts = ["5 秒", "10 秒", "15 秒", "30 秒"];
    let timeout_values = [5u64, 10, 15, 30];
    let timeout_selected = timeout_values
        .iter()
        .position(|v| *v == s.ssh_timeout_secs)
        .unwrap_or(1);
    let cmd_opts = ["15 秒", "30 秒", "60 秒", "120 秒", "300 秒"];
    let cmd_values = [15u64, 30, 60, 120, 300];
    let cmd_selected = cmd_values
        .iter()
        .position(|v| *v == s.command_timeout_secs)
        .unwrap_or(1);
    let audit_opts = ["100 条", "200 条", "500 条", "1000 条"];
    let audit_values = [100usize, 200, 500, 1000];
    let audit_selected = audit_values
        .iter()
        .position(|v| *v == s.audit_limit)
        .unwrap_or(2);
    let config_desc = "%APPDATA%\\StarsTermAI\\config.json（DPAPI 加密）".to_string();
    let bg_path = s.app_background_image.trim();
    let transparency = s.app_background_transparency.min(100);
    let bg_desc: String = if bg_path.is_empty() {
        "未设置 · 选择本地图片作为整个软件窗口的背景（同时应用于终端画布）".to_string()
    } else {
        let name = std::path::Path::new(bg_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(bg_path);
        format!("当前背景：{name}（同时应用于终端画布）")
    };
    let bg_control = div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(widgets::button_with_icon(
            "set-app-bg-pick",
            (icon::FOLDER, theme::text_muted()),
            "选择图片",
            Tone::Neutral,
            true,
            false,
            cx.listener(|this, _, _, cx| this.pick_app_background(cx)),
        ))
        .when(!bg_path.is_empty(), |el| {
            el.child(widgets::button(
                "set-app-bg-clear",
                "清除",
                Tone::Ghost,
                true,
                cx.listener(|this, _, _, cx| this.clear_app_background(cx)),
            ))
        })
        .into_any_element();
    let update_configured = crate::update::is_configured();
    let update_desc = if update_configured {
        "启动时自动检查新版本，发现更新后在底部状态栏显示提示"
    } else {
        "未配置更新源（src/update.rs 的 Release API 或 STARS_TERMAI_UPDATE_URL 为空），自动检查更新不可用"
    };
    let auto_update_control = if update_configured {
        toggle("set-auto-update", s.auto_check_update, cx, |this, cx| {
            this.change_settings(cx, |s| s.auto_check_update = !s.auto_check_update)
        })
    } else {
        toggle_disabled("set-auto-update", s.auto_check_update)
    };

    vec![
        group(
            "连接与监控",
            vec![
                row(
                    "状态监控刷新间隔",
                    "自动采集远端主机指标的周期（仅状态监控面板展开时刷新）",
                    segmented(
                        "set-monitor-interval",
                        &monitor_opts,
                        monitor_selected,
                        cx,
                        move |this, idx, cx| {
                            this.change_settings(cx, |s| {
                                s.monitor_interval_secs = monitor_values[idx]
                            })
                        },
                    ),
                ),
                row(
                    "SSH 连接超时",
                    "建立新连接时的最大等待时间",
                    segmented(
                        "set-ssh-timeout",
                        &timeout_opts,
                        timeout_selected,
                        cx,
                        move |this, idx, cx| {
                            this.change_settings(cx, |s| s.ssh_timeout_secs = timeout_values[idx])
                        },
                    ),
                ),
                row(
                    "AI 命令执行超时",
                    "单条远端命令最长执行时间（5–600 秒），超时会中断读取并返回已收集输出",
                    segmented(
                        "set-command-timeout",
                        &cmd_opts,
                        cmd_selected,
                        cx,
                        move |this, idx, cx| {
                            this.change_settings(cx, |s| s.command_timeout_secs = cmd_values[idx])
                        },
                    ),
                ),
            ],
        ),
        group(
            "界面背景",
            vec![
                row("背景图", bg_desc, bg_control),
                row(
                    "背景透明度",
                    "拖动滑轨调节背景透出程度：0% 遮罩最浓（接近不透明），100% 完全透明（背景完全透出，终端背景与界面面板同步生效）",
                    transparency_slider(transparency, cx),
                ),
            ],
        ),
        group(
            "本地数据与审计",
            vec![
                row(
                    "审计日志保留条数",
                    "持久化到 %APPDATA%\\StarsTermAI\\audit.jsonl，启动时自动加载最近记录",
                    segmented(
                        "set-audit-limit",
                        &audit_opts,
                        audit_selected,
                        cx,
                        move |this, idx, cx| {
                            this.change_settings(cx, |s| s.audit_limit = audit_values[idx])
                        },
                    ),
                ),
                row(
                    "审计日志",
                    format!(
                        "已记录 {} 条 · 可查看最近 200 条并复制或导出 JSONL/TXT",
                        app.audit.len()
                    ),
                    widgets::button(
                        "settings-open-audit",
                        "查看审计日志",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.open_audit_dialog(cx)),
                    )
                    .into_any_element(),
                ),
                row(
                    "已信任主机密钥",
                    "首次连接自动记录主机公钥指纹（TOFU），不一致时拒绝连接",
                    widgets::button(
                        "settings-clear-known-hosts",
                        "清空已信任主机密钥",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.request_clear_known_hosts(cx)),
                    )
                    .into_any_element(),
                ),
                row(
                    "运行日志",
                    "记录启动、配置、SSH 连接、AI 与传输失败等关键事件，不含密码与完整终端输出，保留最近 7 天",
                    widgets::button(
                        "settings-open-log-dir",
                        "打开日志目录",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.open_log_dir(cx)),
                    )
                    .into_any_element(),
                ),
                row(
                    "配置文件位置",
                    config_desc,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_2))
                        .child(badge("本地文件"))
                        .child(widgets::button(
                            "settings-open-config-dir",
                            "打开目录",
                            Tone::Neutral,
                            true,
                            cx.listener(|this, _, _, cx| this.open_config_dir(cx)),
                        ))
                        .into_any_element(),
                ),
                row("自动检查更新", update_desc, auto_update_control),
            ],
        ),
        group(
            "配置备份",
            vec![row(
                "导出与导入配置",
                "备份主机分组、连接、AI 配置与全部设置。默认不导出密码和 API Key，也可选择包含本机加密凭据；导入前会自动备份当前配置。",
                div()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_2))
                    .child(widgets::button(
                        "settings-export-config",
                        "导出配置",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.open_backup_export_dialog(cx)),
                    ))
                    .child(widgets::button(
                        "settings-import-config",
                        "导入配置",
                        Tone::Neutral,
                        true,
                        cx.listener(|this, _, _, cx| this.pick_backup_import_file(cx)),
                    ))
                    .into_any_element(),
            )],
        ),
    ]
}

fn shortcuts_tab() -> Vec<AnyElement> {
    let items: [(&str, &str); 10] = [
        (
            "Ctrl + T / Ctrl + Shift + T",
            "新建会话（新会话承接当前服务器）",
        ),
        (
            "Ctrl + Tab / Ctrl + Shift + Tab",
            "切换到下一个 / 上一个会话页签",
        ),
        (
            "Ctrl + Shift + 1 / 2 / 3",
            "开关 AI 助手 / 状态监控 / 文件管理面板",
        ),
        (
            "Ctrl + Shift + F",
            "打开终端内容搜索，F3 / Shift+F3 跳转匹配",
        ),
        (
            "Ctrl + = / Ctrl + - / Ctrl + 0",
            "即时放大 / 缩小 / 恢复终端字号",
        ),
        (
            "Ctrl + Shift + C 或 Ctrl + C",
            "复制终端选中内容（有选区时 Ctrl+C 优先复制）",
        ),
        ("Ctrl + Shift + V 或 Ctrl + V", "粘贴系统剪贴板到终端"),
        ("Ctrl + Shift + A", "全选终端内容"),
        ("鼠标中键点击页签", "关闭该会话页签"),
        (
            "↑ / ↓ / Enter / Delete / F2",
            "主机列表与文件列表的键盘导航（Delete 删除、F2 重命名）",
        ),
    ];
    vec![group(
        "快捷键速查",
        items
            .iter()
            .map(|(key, desc)| row(key, *desc, div().child("").into_any_element()))
            .collect(),
    )]
}

fn about_tab(app: &StarsTermAiApp, cx: &mut Context<StarsTermAiApp>) -> Vec<AnyElement> {
    let update_desc: String = app
        .update_status
        .clone()
        .unwrap_or_else(|| "检查 Gitee 发布的最新版本并与当前版本比较".to_string());
    let update_control: AnyElement = if app.checking_update {
        widgets::button_disabled("settings-check-update", "正在检查…", true).into_any_element()
    } else {
        widgets::button(
            "settings-check-update",
            "立即检查",
            Tone::Neutral,
            true,
            cx.listener(|this, _, _, cx| this.check_update(true, cx)),
        )
        .into_any_element()
    };
    vec![
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE_4))
            .p(px(theme::SPACE_4))
            .rounded(px(theme::radius_card()))
            .border_1()
            .border_color(rgb(theme::border()))
            .bg(rgb(theme::bg()))
            .child(
                div()
                    .size(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::radius_ctrl() + 2.))
                    .bg(rgb(theme::accent_wash()))
                    .child(widgets::icon(
                        icon::SPARKLES,
                        theme::ICON_LG,
                        theme::accent(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE_1))
                    .child(
                        div()
                            .text_size(px(theme::TEXT_TITLE))
                            .line_height(px(theme::LINE_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Stars TermAI"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_muted()))
                            .child(format!(
                                "版本 v{} · 智能运维终端（Rust + GPUI 0.3）",
                                env!("CARGO_PKG_VERSION")
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT_MICRO))
                            .line_height(px(theme::LINE_MICRO))
                            .text_color(rgb(theme::text_faint()))
                            .child("多会话 SSH 终端 · 主机状态监控 · SFTP 文件管理 · AI 运维助手"),
                    ),
            )
            .into_any_element(),
        group(
            "版本信息",
            vec![
                row(
                    "应用版本",
                    "Stars TermAI 桌面端",
                    badge(env!("CARGO_PKG_VERSION")),
                ),
                row(
                    "运行平台",
                    "当前系统与界面框架",
                    badge("Windows · GPUI 0.3"),
                ),
                row(
                    "配置存储",
                    "config.json（密码与 Key 加密保存）",
                    badge("config.json"),
                ),
                row("检查更新", update_desc, update_control),
            ],
        ),
    ]
}

// ---------------------------------------------------------------- 复用组件

fn group(title: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_card()))
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(theme::SPACE_4))
                .bg(rgb(theme::bg()))
                .border_b_1()
                .border_color(rgb(theme::border_soft()))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text_muted()))
                .child(title),
        )
        .children(rows.into_iter().enumerate().map(|(idx, row)| {
            div()
                .when(idx > 0, |el| {
                    el.border_t_1().border_color(rgb(theme::border_soft()))
                })
                .child(row)
        }))
        .into_any_element()
}

/// 背景透明度滑轨：支持点击设定与按住拖动，数值 0–100 实时预览、松手持久化。
fn transparency_slider(value: u8, cx: &mut Context<StarsTermAiApp>) -> AnyElement {
    const TRACK_W: f32 = 180.;
    const KNOB: f32 = 14.;
    let ratio = value.min(100) as f32 / 100.;
    let weak = cx.weak_entity();
    div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_2))
        .child(
            div()
                .relative()
                .w(px(TRACK_W))
                .h(px(20.))
                .on_children_prepainted(
                    move |bounds: Vec<gpui::Bounds<gpui::Pixels>>,
                          _window: &mut gpui::Window,
                          cx: &mut gpui::App| {
                        if let Some(b) = bounds.first() {
                            let left = f32::from(b.origin.x);
                            let width = f32::from(b.size.width);
                            let _ = weak.update(cx, |app, _| {
                                app.bg_slider_track = Some((left, width));
                            });
                        }
                    },
                )
                .child(
                    div()
                        .id("set-app-bg-opacity-track")
                        .relative()
                        .w_full()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                this.bg_slider_dragging = true;
                                this.update_bg_transparency_from_x(
                                    f32::from(ev.position.x),
                                    false,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(theme::border())),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(8.))
                                .h(px(4.))
                                .w(px(TRACK_W * ratio))
                                .rounded_full()
                                .bg(rgb(theme::accent())),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px((TRACK_W - KNOB) * ratio))
                                .top(px(3.))
                                .size(px(KNOB))
                                .rounded_full()
                                .bg(rgb(theme::surface()))
                                .border_1()
                                .border_color(rgb(theme::accent())),
                        ),
                ),
        )
        .child(
            div()
                .w(px(38.))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::text()))
                .child(format!("{value}%")),
        )
        .into_any_element()
}

fn row(label: &'static str, desc: impl Into<SharedString>, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(theme::SPACE_4))
        .min_h(px(48.))
        .px(px(theme::SPACE_4))
        .py(px(theme::SPACE_2))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(theme::TEXT_BODY))
                        .line_height(px(theme::LINE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::text()))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_MICRO))
                        .line_height(px(theme::LINE_MICRO))
                        .text_color(rgb(theme::text_faint()))
                        .child(desc.into()),
                ),
        )
        .child(div().flex_none().flex().items_center().child(control))
        .into_any_element()
}

fn toggle<F>(
    id: &'static str,
    on: bool,
    cx: &mut Context<StarsTermAiApp>,
    on_click: F,
) -> AnyElement
where
    F: Fn(&mut StarsTermAiApp, &mut Context<StarsTermAiApp>) + 'static,
{
    let track = div()
        .id(id)
        .cursor_pointer()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(2.))
        .rounded_full()
        .when(on, |el| el.bg(rgb(theme::accent())))
        .when(!on, |el| el.bg(rgb(theme::bar_track())))
        .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)));
    let knob = div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .bg(rgb(theme::surface()));
    if on {
        track.child(div().flex_1()).child(knob).into_any_element()
    } else {
        track.child(knob).child(div().flex_1()).into_any_element()
    }
}

/// 不可点击的置灰开关：用于未配置更新源等暂不可用的设置项。
fn toggle_disabled(id: &'static str, on: bool) -> AnyElement {
    let track = div()
        .id(id)
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(2.))
        .rounded_full()
        .bg(rgb(theme::bar_track()))
        .opacity(0.6);
    let knob = div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .bg(rgb(theme::surface()));
    if on {
        track.child(div().flex_1()).child(knob).into_any_element()
    } else {
        track.child(knob).child(div().flex_1()).into_any_element()
    }
}

/// 下拉选择框（收起态）：右侧带 chevron，点击展开选项浮层。
fn select_button<F>(
    id: &'static str,
    value: String,
    open: bool,
    width: f32,
    cx: &mut Context<StarsTermAiApp>,
    on_toggle: F,
) -> AnyElement
where
    F: Fn(&mut StarsTermAiApp, &mut Context<StarsTermAiApp>) + 'static,
{
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(theme::SPACE_2))
        .h(px(30.))
        .w(px(width))
        .pl(px(theme::SPACE_3))
        .pr(px(theme::SPACE_2))
        .rounded(px(theme::radius_micro()))
        .border_1()
        .border_color(rgb(if open {
            theme::accent()
        } else {
            theme::border()
        }))
        .bg(rgb(if open {
            theme::accent_wash_soft()
        } else {
            theme::surface()
        }))
        .cursor_pointer()
        // 点选择框自身不触发卡片的「点其他区域收起下拉」，由 on_click 切换展开 / 收起。
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |this, _, _, cx| on_toggle(this, cx)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(theme::text()))
                .child(value),
        )
        .child(widgets::icon(
            if open {
                icon::CHEVRON_UP
            } else {
                icon::CHEVRON_DOWN
            },
            12.,
            theme::text_faint(),
        ))
        .into_any_element()
}

/// 终端字体 / 字号的下拉选项浮层：渲染在卡片级、位于弹窗内容之上，不占布局高度。
/// 位置由选择框探针 bounds 与卡片 bounds 实时换算，内容滚动或卡片压缩后仍紧贴控件下方，
/// 下方空间不足时自动向上翻转。
fn dropdown_panel(
    app: &StarsTermAiApp,
    active: SettingsTab,
    cx: &mut Context<StarsTermAiApp>,
) -> Option<AnyElement> {
    if active != SettingsTab::Terminal {
        return None;
    }
    let dropdown = app.settings_dropdown?;
    let card = app.settings_card_bounds?;
    let anchor = match dropdown {
        SettingsDropdown::TerminalFont => app.settings_font_anchor?,
        SettingsDropdown::TerminalFontSize => app.settings_size_anchor?,
    };
    let (options, selected, id_prefix, on_pick, scroll): (
        Vec<String>,
        usize,
        &'static str,
        PickCallback,
        bool,
    ) = match dropdown {
        SettingsDropdown::TerminalFont => {
            let mut options = app.installed_mono_fonts.clone();
            if !options
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&app.settings.terminal_font))
            {
                options.insert(0, app.settings.terminal_font.clone());
            }
            let selected = options
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&app.settings.terminal_font))
                .unwrap_or(0);
            let pick_options = Rc::new(options.clone());
            let on_pick = Rc::new(
                move |this: &mut StarsTermAiApp, idx: usize, cx: &mut Context<StarsTermAiApp>| {
                    let Some(name) = pick_options.get(idx).cloned() else {
                        return;
                    };
                    this.settings_dropdown = None;
                    this.change_settings(cx, |s| s.terminal_font = name);
                },
            );
            (options, selected, "set-term-font-opt", on_pick, true)
        }
        SettingsDropdown::TerminalFontSize => {
            let sizes = [12u8, 13, 14, 15, 16];
            let options: Vec<String> = sizes.iter().map(|v| format!("{v} px")).collect();
            let selected = sizes
                .iter()
                .position(|v| *v == app.settings.terminal_font_size)
                .unwrap_or(1);
            let on_pick = Rc::new(
                |this: &mut StarsTermAiApp, idx: usize, cx: &mut Context<StarsTermAiApp>| {
                    this.settings_dropdown = None;
                    this.change_settings(cx, |s| s.terminal_font_size = 12 + idx as u8);
                },
            );
            (options, selected, "set-term-size-opt", on_pick, false)
        }
    };

    let (card_x, card_y, card_w, card_h) = card;
    let (ax, ay, aw, ah) = anchor;
    let natural_h = options.len() as f32 * 31.0 + 8.0;
    let panel_h = if scroll {
        natural_h.min(338.0)
    } else {
        natural_h
    };
    let below = ay - card_y + ah + 4.0;
    let above = ay - card_y - 4.0;
    let top = if below + panel_h > card_h && above >= panel_h {
        above - panel_h
    } else {
        below.min((card_h - panel_h).max(4.0)).max(4.0)
    };
    let left = (ax - card_x).clamp(0.0, (card_w - aw).max(0.0));
    Some(dropdown_menu(
        (top, left, aw),
        id_prefix,
        &options,
        selected,
        cx,
        on_pick,
        if scroll {
            Some(&app.settings_font_scroll)
        } else {
            None
        },
    ))
}

fn dropdown_menu(
    geometry: (f32, f32, f32),
    id_prefix: &'static str,
    options: &[String],
    selected: usize,
    cx: &mut Context<StarsTermAiApp>,
    on_pick: PickCallback,
    scroll: Option<&ScrollHandle>,
) -> AnyElement {
    let (top, left, width) = geometry;
    let panel = div()
        .id(id_prefix)
        // 浮层遮挡下层设置内容：滚轮只滚动下拉列表，不会同时带动背后的设置页导致界面抖动。
        .occlude()
        .absolute()
        .top(px(top))
        .left(px(left))
        .w(px(width))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(theme::SPACE_1))
        .bg(rgb(theme::surface()))
        .border_1()
        .border_color(rgb(theme::border()))
        .rounded(px(theme::radius_ctrl()))
        .overflow_hidden()
        .shadow(theme::shadow_pop())
        // 下拉区域内的鼠标按下不冒泡到卡片（否则选项还没点到就被收起）。
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .children(options.iter().enumerate().map(|(idx, label)| {
            let is_selected = idx == selected;
            let cb = on_pick.clone();
            div()
                .id((id_prefix, idx as u64))
                .flex_none()
                .h(px(30.))
                .px(px(theme::SPACE_2))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(theme::SPACE_2))
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .when(is_selected, |el| {
                    el.bg(rgb(theme::accent_wash()))
                        .text_color(rgb(theme::accent()))
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!is_selected, |el| {
                    el.text_color(rgb(theme::text()))
                        .hover(|s| s.bg(rgb(theme::row_hover())))
                })
                .on_click(cx.listener(move |this, _, _, cx| cb(this, idx, cx)))
                .child(div().min_w_0().flex_1().truncate().child(label.clone()))
                .when(is_selected, |el| {
                    el.child(
                        div()
                            .flex_none()
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(theme::accent())),
                    )
                })
        }));
    if let Some(handle) = scroll {
        // 字体较多时限制最大高度并支持滚轮滚动。
        panel
            .max_h(px(330.))
            .overflow_y_scroll()
            .track_scroll(handle)
            .into_any_element()
    } else {
        panel.into_any_element()
    }
}

fn segmented<F>(
    id_prefix: &'static str,
    options: &[&'static str],
    active: usize,
    cx: &mut Context<StarsTermAiApp>,
    on_pick: F,
) -> AnyElement
where
    F: Fn(&mut StarsTermAiApp, usize, &mut Context<StarsTermAiApp>) + 'static,
{
    let on_pick: PickCallback = Rc::new(on_pick);
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(theme::radius_ctrl()))
        .bg(rgb(theme::neutral_wash()))
        .children(options.iter().enumerate().map(|(idx, label)| {
            let selected = idx == active;
            let cb = on_pick.clone();
            div()
                .id((id_prefix, idx as u64))
                .h(px(24.))
                .px(px(theme::SPACE_2))
                .flex()
                .items_center()
                .rounded(px(theme::radius_micro()))
                .cursor_pointer()
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .when(selected, |el| {
                    el.bg(rgb(theme::surface()))
                        .text_color(rgb(theme::text()))
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!selected, |el| {
                    el.text_color(rgb(theme::text_muted()))
                        .hover(|s| s.text_color(rgb(theme::text())))
                })
                .on_click(cx.listener(move |this, _, _, cx| cb(this, idx, cx)))
                .child(*label)
        }))
        .into_any_element()
}

fn theme_card(
    idx: usize,
    label: &'static str,
    mode: ThemeMode,
    active: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    let variant = match mode {
        ThemeMode::Light => 0u8,
        ThemeMode::Dark => 1,
        ThemeMode::FollowSystem => 2,
    };
    let dark = variant == 1;
    let preview_bg = match variant {
        0 => 0xF4F5F7,
        1 => 0x1E1F22,
        _ => 0xD9DEE8,
    };
    let side_bg = if dark { 0x3A3D45 } else { 0xFFFFFF };
    let main_bg = if dark { 0x2A2D33 } else { 0xFFFFFF };
    div()
        .id(("theme-card", idx as u64))
        .cursor_pointer()
        .w(px(108.))
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_2))
        .p(px(theme::SPACE_2))
        .rounded(px(theme::radius_ctrl() + 1.))
        .border_1()
        .border_color(rgb(if active {
            theme::accent()
        } else {
            theme::border()
        }))
        .bg(rgb(if active {
            theme::accent_wash_soft()
        } else {
            theme::surface()
        }))
        .on_click(
            cx.listener(move |this, _, _, cx| this.change_settings(cx, |s| s.theme_mode = mode)),
        )
        .child(
            div()
                .h(px(36.))
                .w_full()
                .flex()
                .gap(px(theme::SPACE_1))
                .p(px(theme::SPACE_1))
                .rounded(px(theme::radius_micro()))
                .bg(rgb(preview_bg))
                .child(
                    div()
                        .w(px(12.))
                        .h_full()
                        .rounded(px(theme::radius_micro()))
                        .bg(rgb(side_bg)),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .rounded(px(theme::radius_micro()))
                        .bg(rgb(main_bg)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_1))
                .text_size(px(theme::TEXT_LABEL))
                .line_height(px(theme::LINE_LABEL))
                .text_color(rgb(if active {
                    theme::accent()
                } else {
                    theme::text_muted()
                }))
                .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
                .child(label),
        )
        .into_any_element()
}

fn swatch(
    idx: usize,
    color: AccentColor,
    active: bool,
    cx: &mut Context<StarsTermAiApp>,
) -> AnyElement {
    div()
        .id(("accent-swatch", idx as u64))
        .cursor_pointer()
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(if active {
            theme::accent()
        } else {
            theme::border_soft()
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.change_settings(cx, |s| s.accent = color)))
        .child(div().size(px(18.)).rounded_full().bg(rgb(color.hex())))
        .into_any_element()
}

fn badge(text: impl Into<SharedString>) -> AnyElement {
    div()
        .h(px(26.))
        .px(px(theme::SPACE_2))
        .flex()
        .items_center()
        .rounded(px(theme::radius_micro()))
        .bg(rgb(theme::neutral_wash()))
        .text_size(px(theme::TEXT_MICRO))
        .line_height(px(theme::LINE_MICRO))
        .text_color(rgb(theme::text_muted()))
        .child(text.into())
        .into_any_element()
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod app;
mod assets;
mod backup;
mod blocking;
mod config;
mod log;
mod model;
mod protocol;
mod theme;
mod time_util;
mod ui;
mod update;
mod win_frame;

use app::StarsTermAiApp;
use gpui::{
    App, Pixels, Size, TextRenderingMode, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowOptions, prelude::*, px, size,
};
use gpui_platform::application;

#[cfg(test)]
use config::WindowState;

/// 2K/4K 适配后的初始窗口尺寸上限（逻辑像素）；实际尺寸按主屏工作区比例自适应。
/// 宽度收紧到约 1360 上限，避免在 1080p 屏上默认窗口横向铺得过宽、三栏留白失衡。
const PREFERRED_MAX: (f32, f32) = (1360., 1020.);
const MIN_SIZE: (f32, f32) = (1180., 680.);
/// 初始宽度 / 高度占主屏可用工作区的比例：宽度 0.68、高度 0.80。
const INITIAL_WIDTH_RATIO: f32 = 0.68;
const INITIAL_HEIGHT_RATIO: f32 = 0.80;

/// 按主屏工作区计算初始窗口与最小窗口尺寸（逻辑像素）：
/// 期望宽 = clamp(visible_w*0.68, 1180, 1360)，再取 min(期望宽, visible_w*0.92).max(320)；
/// 期望高 = clamp(visible_h*0.80, 680, 1020)，再取 min(期望高, visible_h*0.92).max(240)；
/// 最小尺寸不超过初始尺寸。
fn adaptive_window_sizes(avail_w: f32, avail_h: f32) -> ((f32, f32), (f32, f32)) {
    let has_w = avail_w.is_finite() && avail_w > 0.;
    let has_h = avail_h.is_finite() && avail_h > 0.;
    let width = if has_w {
        (avail_w * INITIAL_WIDTH_RATIO)
            .clamp(MIN_SIZE.0, PREFERRED_MAX.0)
            .min(avail_w * 0.92)
            .max(320.)
    } else {
        PREFERRED_MAX.0
    };
    let height = if has_h {
        (avail_h * INITIAL_HEIGHT_RATIO)
            .clamp(MIN_SIZE.1, PREFERRED_MAX.1)
            .min(avail_h * 0.92)
            .max(240.)
    } else {
        PREFERRED_MAX.1
    };
    let initial = (width, height);
    let minimum = (MIN_SIZE.0.min(width), MIN_SIZE.1.min(height));
    (initial, minimum)
}

fn window_sizes(cx: &App) -> (Size<Pixels>, Size<Pixels>) {
    let (mut width, mut height) = (PREFERRED_MAX.0, PREFERRED_MAX.1);
    if let Some(display) = cx.primary_display() {
        let visible = display.visible_bounds().size;
        let (initial, _) =
            adaptive_window_sizes(f32::from(visible.width), f32::from(visible.height));
        width = initial.0;
        height = initial.1;
    }
    let initial = size(px(width), px(height));
    let minimum = size(px(MIN_SIZE.0.min(width)), px(MIN_SIZE.1.min(height)));
    (initial, minimum)
}

/// 把持久化的窗口状态解析为启动 bounds：若记录仍与某个显示器工作区有足够重叠，
/// 则恢复位置/逻辑尺寸/最大化状态（并收敛到该工作区内），否则返回 None 由调用方居中回退。
#[cfg(test)]
fn restored_window_bounds(
    state: &WindowState,
    work_areas: &[(f32, f32, f32, f32)],
    min_size: (f32, f32),
) -> Option<(f32, f32, f32, f32, bool)> {
    let (x, y, w, h) = (state.x?, state.y?, state.width?, state.height?);
    if ![x, y, w, h].iter().all(|v| v.is_finite()) || w < 320. || h < 240. {
        return None;
    }
    let mut best: Option<((f32, f32, f32, f32), f32)> = None;
    for &(ax, ay, aw, ah) in work_areas {
        if ![ax, ay, aw, ah].iter().all(|v| v.is_finite()) || aw <= 0. || ah <= 0. {
            continue;
        }
        let left = x.max(ax);
        let right = (x + w).min(ax + aw);
        let top = y.max(ay);
        let bottom = (y + h).min(ay + ah);
        let iw = (right - left).max(0.);
        let ih = (bottom - top).max(0.);
        let overlap = iw * ih;
        if best.as_ref().map(|(_, a)| overlap > *a).unwrap_or(true) {
            best = Some(((ax, ay, aw, ah), overlap));
        }
    }
    let (area, overlap) = best?;
    // 至少四分之一窗口面积仍在某块工作区内才视为可恢复，避免恢复到已拔掉的显示器上。
    if overlap < w * h * 0.25 {
        return None;
    }
    let (ax, ay, aw, ah) = area;
    let w = w.max(min_size.0).min(aw);
    let h = h.max(min_size.1).min(ah);
    let x = x.clamp(ax, (ax + aw - w).max(ax));
    let y = y.clamp(ay, (ay + ah - h).max(ay));
    Some((x, y, w, h, state.maximized))
}

fn main() {
    log::init();
    log::info(
        "app",
        format!("启动 Stars TermAI v{}", env!("CARGO_PKG_VERSION")),
    );
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error("panic", format!("{info}"));
        default_hook(info);
    }));
    application()
        .with_assets(assets::Assets)
        .run(|cx: &mut App| {
            theme::init_fonts(cx);
            ui::text_input::bind_keys(cx);
            cx.set_text_rendering_mode(TextRenderingMode::Subpixel);
            let (initial_size, min_size) = window_sizes(cx);
            // 启动始终按主屏工作区自适应计算默认尺寸并居中，不恢复上次保存的窗口大小/位置，
            // 避免旧的窄窗口状态让首次打开看起来偏小、三栏被挤压。
            let bounds = WindowBounds::centered(None, initial_size, cx);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Stars TermAI".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Opaque,
                window_bounds: Some(bounds),
                window_min_size: Some(min_size),
                ..Default::default()
            };

            cx.open_window(options, |window, cx| {
                let app = cx.new(|cx| StarsTermAiApp::new(window, cx));
                let app_handle = app.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    let mut allow = true;
                    app_handle.update(cx, |app, cx| {
                        // 关闭前记录正常窗口 bounds / 最大化状态并持久化，供下次启动恢复。
                        app.capture_and_persist_window(window);
                        allow = app.check_close_request(cx);
                    });
                    allow
                });
                app
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn adaptive_window_sizes_scale_for_common_work_areas() {
        let (i, m) = adaptive_window_sizes(1920., 1080.);
        assert!(approx(i.0, 1305.6) && approx(i.1, 864.));
        assert!(approx(m.0, 1180.) && approx(m.1, 680.));

        let (i, m) = adaptive_window_sizes(2560., 1440.);
        assert!(approx(i.0, 1360.) && approx(i.1, 1020.));
        assert!(approx(m.0, 1180.) && approx(m.1, 680.));

        let (i, m) = adaptive_window_sizes(3840., 2160.);
        assert!(approx(i.0, 1360.) && approx(i.1, 1020.));
        assert!(approx(m.0, 1180.) && approx(m.1, 680.));
    }

    #[test]
    fn adaptive_window_sizes_cap_to_small_work_areas() {
        let (i, m) = adaptive_window_sizes(1366., 768.);
        assert!(approx(i.0, 1180.) && approx(i.1, 680.));
        assert!(approx(m.0, 1180.) && approx(m.1, 680.));

        let (i, m) = adaptive_window_sizes(1005., 565.);
        assert!(approx(i.0, 924.6) && approx(i.1, 519.8));
        assert!(approx(m.0, 924.6) && approx(m.1, 519.8));
    }

    #[test]
    fn restore_window_bounds_inside_work_area_and_maximized_flag() {
        let area = [(0., 0., 1920., 1040.)];
        let state = WindowState {
            x: Some(100.),
            y: Some(80.),
            width: Some(1600.),
            height: Some(900.),
            maximized: true,
        };
        let (x, y, w, h, max) = restored_window_bounds(&state, &area, (1180., 680.)).unwrap();
        assert!(approx(x, 100.) && approx(y, 80.) && approx(w, 1600.) && approx(h, 900.));
        assert!(max);
    }

    #[test]
    fn restore_window_bounds_rejects_disconnected_monitor() {
        let area = [(0., 0., 1920., 1040.)];
        let state = WindowState {
            x: Some(2500.),
            y: Some(100.),
            width: Some(1400.),
            height: Some(900.),
            maximized: false,
        };
        assert!(restored_window_bounds(&state, &area, (1180., 680.)).is_none());
        let empty = WindowState::default();
        assert!(restored_window_bounds(&empty, &area, (1180., 680.)).is_none());
    }

    #[test]
    fn restore_window_bounds_clamps_into_smaller_work_area() {
        let area = [(0., 0., 1280., 720.)];
        let state = WindowState {
            x: Some(100.),
            y: Some(50.),
            width: Some(2000.),
            height: Some(1100.),
            maximized: false,
        };
        let (x, y, w, h, _) = restored_window_bounds(&state, &area, (1100., 650.)).unwrap();
        assert!(approx(w, 1280.) && approx(h, 720.));
        assert!(approx(x, 0.) && approx(y, 0.));
    }
}

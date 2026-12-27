//! 标题栏左上角 Logo：直接使用与任务栏 app.ico 同源的 `logo.svg`，
//! 按当前窗口 DPI 以目标物理像素尺寸栅格化，并以 1:1 像素映射居中绘制。
//!
//! GPUI 0.3 的图片元素统一走线性采样；若把固定分辨率位图缩小绘制，
//! 多缩放比例下会产生插值发虚。这里按 `逻辑尺寸 × scale_factor` 生成
//! 物理像素纹理，再对齐到设备像素网格绘制，使每个纹理像素恰好对应
//! 一个屏幕像素，从根本上避免缩放插值。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    App, Bounds, Corners, DevicePixels, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, RenderImage, Style, SvgSize, Window, point, px, relative, size,
};

use crate::assets::icon;

/// 当前窗口 DPI 下按物理像素缓存已栅格化的 Logo。
/// 键为 Logo 的目标物理边长（像素）；窗口在不同缩放比例的显示器间移动时按需重新生成。
fn logo_cache() -> &'static Mutex<HashMap<u32, Arc<RenderImage>>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, Arc<RenderImage>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 资源解析/栅格化失败只记录一次日志，后续帧不再重复刷日志，绘制层使用空占位。
fn warn_logo_failure_once(reason: &str) {
    static LOGGED: OnceLock<()> = OnceLock::new();
    LOGGED.get_or_init(|| {
        crate::log::warn(
            "ui",
            format!("标题栏 Logo 资源解析或栅格化失败，当前使用空占位绘制：{reason}"),
        );
    });
}

fn rasterized_logo(physical_size: u32, cx: &App) -> Option<Arc<RenderImage>> {
    let mut cache = logo_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(image) = cache.get(&physical_size) {
        return Some(image.clone());
    }

    let renderer = cx.svg_renderer();
    let parsed = match renderer.parse_svg(icon::LOGO_SVG) {
        Ok(parsed) => parsed,
        Err(err) => {
            warn_logo_failure_once(&format!("parse_svg: {err:?}"));
            return None;
        }
    };
    let side = DevicePixels(physical_size as i32);
    let image = match renderer.render_parsed(&parsed, SvgSize::ExactSize(size(side, side))) {
        Ok(image) => image,
        Err(err) => {
            warn_logo_failure_once(&format!("render_parsed: {err:?}"));
            return None;
        }
    };
    cache.insert(physical_size, image.clone());
    Some(image)
}

/// 标题栏 Logo：填满父容器（24 × 24 逻辑像素），在容器内按设备像素居中绘制。
pub fn titlebar_logo() -> TitlebarLogo {
    TitlebarLogo
}

pub struct TitlebarLogo;

impl Element for TitlebarLogo {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((dest, physical)) = logo_placement(bounds, window.scale_factor()) else {
            return;
        };
        let Some(image) = rasterized_logo(physical, cx) else {
            return;
        };

        let _ = window.paint_image(dest, dest, Corners::default(), image, 0, false);
    }
}

/// 计算 Logo 在当前缩放比例下的绘制矩形（逻辑像素）与目标物理边长（像素）。
///
/// 逻辑尺寸 × scale_factor 向下取整得到物理边长，在容器内居中后对齐到
/// 设备像素网格；标准缩放（100%/125%/150%/175%/200%…）下绘制矩形与
/// 24 × 24 容器重合，且物理边长与纹理边长严格相等，达到 1:1 映射。
fn logo_placement(bounds: Bounds<Pixels>, scale: f32) -> Option<(Bounds<Pixels>, u32)> {
    if scale <= 0. || !scale.is_finite() {
        return None;
    }
    let logical_side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
    if logical_side <= 0. {
        return None;
    }

    let physical = ((logical_side * scale + 1e-2).floor()).max(1.0) as u32;
    let center_x = (f32::from(bounds.left()) + f32::from(bounds.right())) * 0.5 * scale;
    let center_y = (f32::from(bounds.top()) + f32::from(bounds.bottom())) * 0.5 * scale;
    let left = (center_x - physical as f32 * 0.5).round() as i32;
    let top = (center_y - physical as f32 * 0.5).round() as i32;
    let side = px(physical as f32 / scale);
    Some((
        Bounds::new(
            point(px(left as f32 / scale), px(top as f32 / scale)),
            size(side, side),
        ),
        physical,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::SvgRenderer;
    use std::sync::Arc;

    fn container() -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(6.)), size(px(24.), px(24.)))
    }

    fn device_rect(bounds: Bounds<Pixels>, scale: f32) -> (i32, i32, i32) {
        let left = (f32::from(bounds.left()) * scale).round() as i32;
        let top = (f32::from(bounds.top()) * scale).round() as i32;
        let width = ((f32::from(bounds.right()) - f32::from(bounds.left())) * scale).round() as i32;
        (left, top, width)
    }

    #[test]
    fn placement_matches_container_1_to_1_at_standard_scales() {
        let container_bounds = container();
        let (container_left, container_top, container_width) = device_rect(container_bounds, 1.0);
        for (scale, expected_px) in [
            (1.0_f32, 24_u32),
            (1.25, 30),
            (1.5, 36),
            (1.75, 42),
            (2.0, 48),
            (2.25, 54),
            (2.5, 60),
        ] {
            let (dest, physical) = logo_placement(container_bounds, scale).unwrap();
            assert_eq!(physical, expected_px, "scale {scale}");
            let (left, top, width) = device_rect(dest, scale);
            assert_eq!(
                width, expected_px as i32,
                "drawn width matches texture at scale {scale}"
            );
            let expected_left = (container_left as f32 * scale).round() as i32;
            let expected_top = (container_top as f32 * scale).round() as i32;
            assert_eq!(
                (left, top),
                (expected_left, expected_top),
                "aligned at scale {scale}"
            );
            assert!(container_width > 0);
        }
    }

    #[test]
    fn placement_stays_centered_inside_container_at_custom_scale() {
        let container_bounds = container();
        let scale = 1.37_f32;
        let (dest, physical) = logo_placement(container_bounds, scale).unwrap();
        let container_px = (24.0 * scale).floor() as i32;
        assert_eq!(physical as i32, container_px);
        let left = (f32::from(dest.left()) * scale).round() as i32;
        let right = (f32::from(dest.right()) * scale).round() as i32;
        let container_left = (f32::from(container_bounds.left()) * scale).round() as i32;
        let container_right = (f32::from(container_bounds.right()) * scale).round() as i32;
        assert_eq!(right - left, container_px);
        assert!(left >= container_left && right <= container_right);
        assert!((left - container_left) <= 1 && (container_right - right) <= 1);
    }

    #[test]
    fn svg_rasterizes_at_exact_physical_sizes_with_colors() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let parsed = renderer.parse_svg(icon::LOGO_SVG).unwrap();
        for n in [24_u32, 30, 36, 42, 48, 54, 60] {
            let side = DevicePixels(n as i32);
            let image = renderer
                .render_parsed(&parsed, SvgSize::ExactSize(size(side, side)))
                .unwrap();
            assert_eq!(image.size(0), size(side, side), "size {n}");
            let bytes = image.as_bytes(0).unwrap();
            let px_at = |x: usize, y: usize| {
                let i = (y * n as usize + x) * 4;
                [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
            };
            // 圆角外透明、中心暗色背景不透明、星形为白色、光标为浅蓝色（BGRA）。
            assert_eq!(px_at(0, 0)[3], 0, "corner transparent at {n}");
            let bg = px_at(n as usize / 2, n as usize / 2);
            assert_eq!(bg[3], 255, "background opaque at {n}");
            let star_x = ((28.0 / 64.0) * n as f32).floor() as usize;
            let star_y = ((24.5 / 64.0) * n as f32).floor() as usize;
            let star = px_at(star_x, star_y);
            assert!(
                star[0] > 240 && star[1] > 240 && star[2] > 240,
                "star white at {n}: {star:?}"
            );
            let cursor_x = ((39.0 / 64.0) * n as f32).floor() as usize;
            let cursor_y = ((55.8 / 64.0) * n as f32).floor() as usize;
            let cursor = px_at(cursor_x, cursor_y);
            assert!(
                cursor[0] > 230 && cursor[1] > 180 && cursor[2] < 180,
                "cursor blue at {n}: {cursor:?}"
            );
        }
    }
}

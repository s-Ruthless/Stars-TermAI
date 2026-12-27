//! 设计令牌：运行时主题（浅色 / 深色 / 跟随系统）、强调色、圆角与终端字体。
//!
//! 界面绘制时通过 `theme::bg()` 等取值函数读取当前调色板；配置文件或设置弹窗修改外观后
//! 调用 [`apply_settings`] 立即重建调色板，下一帧渲染即生效。

use std::sync::{OnceLock, RwLock, RwLockReadGuard};

use gpui::{
    App, BoxShadow, Font, FontFallbacks, FontWeight, Rgba, TextSystem, font, hsla, px, rgb, rgba,
};

use crate::config::{AccentColor, Settings, ThemeMode};

// ---------------- 字号 / 行高（与主题无关的排版令牌） ----------------

pub const TEXT_MICRO: f32 = 11.;
pub const TEXT_LABEL: f32 = 12.;
pub const TEXT_BODY: f32 = 13.;
pub const TEXT_TITLE: f32 = 14.;
pub const TEXT_HEADING: f32 = 18.;

pub const LINE_MICRO: f32 = 16.;
pub const LINE_CAPTION: f32 = 14.;
pub const LINE_LABEL: f32 = 18.;
pub const LINE_CODE: f32 = 19.;
pub const LINE_BODY: f32 = 20.;
pub const LINE_TITLE: f32 = 20.;
pub const LINE_HEADING: f32 = 26.;

// ---------------- 间距 / 图标尺寸令牌 ----------------

/// 面板标题栏统一高度（左侧主机面板 / 右侧数据面板共用）。
pub const PANEL_HEADER_H: f32 = 34.;

pub const SPACE_1: f32 = 4.;
pub const SPACE_2: f32 = 8.;
pub const SPACE_3: f32 = 12.;
pub const SPACE_4: f32 = 16.;
pub const SPACE_5: f32 = 24.;

pub const ICON_SM: f32 = 12.;
pub const ICON_MD: f32 = 14.;
pub const ICON_LG: f32 = 16.;

/// 全局滚动条令牌：轨道透明，仅绘制细圆角滑块（颜色取 `border()`）。
pub const SCROLLBAR_WIDTH: f32 = 8.;
pub const SCROLLBAR_RADIUS: f32 = 4.;
pub const SCROLLBAR_MIN_THUMB: f32 = 24.;
/// 滑块与滚动区边缘的留白。
pub const SCROLLBAR_INSET: f32 = 2.;

// ---------------- 字体 ----------------

pub const FONT_UI: &str = "Segoe UI";

/// UI 字体优选序列：苹方 → MiSans → 鸿蒙 Sans → 思源黑体 → 微软雅黑。
const UI_FONT_CANDIDATES: &[&str] = &[
    "PingFang SC",
    "苹方-简",
    "MiSans",
    "HarmonyOS Sans SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "Microsoft YaHei UI",
    "微软雅黑",
];

/// 等宽字体回退顺序（用户选择的字体缺失时依次回退）。
const MONO_FONT_CANDIDATES: &[&str] = &["Cascadia Mono", "Consolas", "Courier New"];

static UI_FAMILY: OnceLock<&'static str> = OnceLock::new();

/// 给一个十六进制色加上透明度（例如 `tint(accent(), 0x22)`）。
pub fn tint(hex: u32, alpha: u8) -> Rgba {
    rgba((hex << 8) | alpha as u32)
}

/// 启动时调用一次：按系统已安装字体确定全局 UI 字体族。
pub fn init_fonts(cx: &App) {
    let available = cx.text_system().all_font_names();
    let family = UI_FONT_CANDIDATES
        .iter()
        .copied()
        .find(|candidate| {
            available
                .iter()
                .any(|name| name.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or(FONT_UI);
    let _ = UI_FAMILY.set(family);
}

/// 枚举本机已安装的等宽字体族：逐个测量宽度差异明显的拉丁字符的 advance，
/// 只有宽度一致（真正等宽）的字体才会进入列表；按名称不区分大小写排序。
pub fn installed_mono_fonts(cx: &App) -> Vec<String> {
    let ts = cx.text_system();
    let mut names: Vec<String> = ts
        .all_font_names()
        .into_iter()
        .filter(|name| is_monospace_font(ts, name))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

fn is_monospace_font(ts: &TextSystem, name: &str) -> bool {
    let lower = name.to_lowercase();
    // 跳过图标 / 符号字体，避免把等宽符号字体当成终端字体。
    if [
        "symbol",
        "wingdings",
        "webdings",
        "marlett",
        "mdl2",
        "fluent icon",
        "segoe ui icon",
        "hololens",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword))
    {
        return false;
    }
    let font_id = ts.resolve_font(&font(name));
    let probe = |ch: char| -> Option<f32> {
        ts.advance(font_id, px(16.), ch)
            .ok()
            .map(|size| f32::from(size.width))
    };
    let Some(base) = probe('i') else {
        return false;
    };
    if base <= 0.0 {
        return false;
    }
    ['l', 'm', 'W', '0', '@']
        .iter()
        .all(|ch| probe(*ch).map(|w| (w - base).abs() < 0.05).unwrap_or(false))
}

fn ui_family() -> &'static str {
    UI_FAMILY.get().copied().unwrap_or(FONT_UI)
}

/// 界面字体：中文回退链跟随所选字族，避免落到宋体；默认中等字重让小字号更清晰。
pub fn ui_font() -> Font {
    let mut font = with_cjk_fallback(ui_family());
    font.weight = FontWeight::MEDIUM;
    font
}

/// 终端等宽字体：使用设置中选择的字体族，中文回退到当前 UI 字体族，缺失时回退到其它等宽字体。
pub fn mono_font() -> Font {
    let family = runtime().mono_family.clone();
    with_mono_fallback(&family)
}

fn with_cjk_fallback(family: &str) -> Font {
    let mut font = font(family);
    font.fallbacks = Some(FontFallbacks::from_fonts(
        UI_FONT_CANDIDATES
            .iter()
            .copied()
            .filter(|candidate| *candidate != family)
            .map(str::to_string)
            .collect(),
    ));
    font
}

fn with_mono_fallback(family: &str) -> Font {
    let mut font = font(family);
    let mut fallbacks: Vec<String> = MONO_FONT_CANDIDATES
        .iter()
        .copied()
        .filter(|candidate| !candidate.eq_ignore_ascii_case(family))
        .map(str::to_string)
        .collect();
    for candidate in UI_FONT_CANDIDATES {
        if !candidate.eq_ignore_ascii_case(family) {
            fallbacks.push((*candidate).to_string());
        }
    }
    font.fallbacks = Some(FontFallbacks::from_fonts(fallbacks));
    font
}

// ---------------- 调色板 ----------------

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    surface: u32,
    row_hover: u32,
    accent: u32,
    accent_hover: u32,
    accent_wash: u32,
    accent_wash_soft: u32,
    on_accent: u32,
    tab_strip: u32,
    tab_text_muted: u32,
    border: u32,
    border_soft: u32,
    bar_track: u32,
    text: u32,
    text_muted: u32,
    text_faint: u32,
    green: u32,
    green_wash: u32,
    orange: u32,
    red: u32,
    danger_solid_hover: u32,
    inverse_text: u32,
    tooltip_bg: u32,
    tooltip_text: u32,
    search_hit: u32,
    search_hit_active: u32,
    red_wash: u32,
    neutral_wash: u32,
    folder_yellow: u32,
    dot_idle: u32,
    term_bg: u32,
    term_text: u32,
    term_prompt: u32,
    term_out: u32,
    term_muted: u32,
    term_err: u32,
    term_selection: u32,
}

#[derive(Clone)]
struct RuntimeTheme {
    palette: Palette,
    dark: bool,
    radius: f32,
    radius_ctrl: f32,
    mono_family: String,
    /// 是否启用了有效的全局背景图（路径存在且是文件）。
    app_background: bool,
    /// 背景透明度 0–100（0 不透明，100 完全透明）。
    app_bg_transparency: u8,
    /// 终端配色是否跟随界面明暗。
    term_follow_ui: bool,
}

static RUNTIME: OnceLock<RwLock<RuntimeTheme>> = OnceLock::new();

fn runtime() -> RwLockReadGuard<'static, RuntimeTheme> {
    RUNTIME
        .get_or_init(|| RwLock::new(build_runtime(&Settings::default())))
        .read()
        .unwrap_or_else(|e| e.into_inner())
}

/// 根据设置重建运行时主题（颜色、圆角、终端字体）。
pub fn apply_settings(settings: &Settings) {
    let next = build_runtime(settings);
    let lock = RUNTIME.get_or_init(|| RwLock::new(next.clone()));
    *lock.write().unwrap_or_else(|e| e.into_inner()) = next;
}

fn build_runtime(settings: &Settings) -> RuntimeTheme {
    let dark = match settings.theme_mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::FollowSystem => system_prefers_dark(),
    };
    let mut palette = build_palette(dark, settings.accent);
    let term_follow_ui = settings.terminal_palette_follow_ui;
    if term_follow_ui && !dark {
        // 「跟随界面」且浅色模式：终端底色/前景使用界面 surface/text，16 色表另行切换浅底版本。
        palette.term_bg = palette.surface;
        palette.term_text = palette.text;
        palette.term_out = palette.text;
        palette.term_muted = palette.text_muted;
    }
    // 圆角统一为固定值：卡片 10 / 控件 8（不再作为可配置项）。
    let (radius, radius_ctrl) = (10.0, 8.0);
    let mono_family = if settings.terminal_font.trim().is_empty() {
        "Cascadia Mono".to_string()
    } else {
        settings.terminal_font.trim().to_string()
    };
    let app_background = {
        let path = settings.app_background_image.trim();
        !path.is_empty() && std::path::Path::new(path).is_file()
    };
    let app_bg_transparency = settings.app_background_transparency.min(100);
    RuntimeTheme {
        palette,
        dark,
        radius,
        radius_ctrl,
        mono_family,
        app_background,
        app_bg_transparency,
        term_follow_ui,
    }
}

/// 危险操作实底（红色）与悬停态：确认弹窗等破坏性动作统一使用。
pub fn danger_solid() -> u32 {
    runtime().palette.red
}

pub fn danger_solid_hover() -> u32 {
    runtime().palette.danger_solid_hover
}

/// 反向表面的高对比文字。
pub fn inverse_text() -> u32 {
    runtime().palette.inverse_text
}

/// 提示气泡底色/文字：与 hover 背景配合保持浅/深模式一致的对比度。
pub fn tooltip_bg() -> u32 {
    runtime().palette.tooltip_bg
}

pub fn tooltip_text() -> u32 {
    runtime().palette.tooltip_text
}

/// 搜索命中行与当前命中行的底色。
pub fn search_hit() -> u32 {
    runtime().palette.search_hit
}

pub fn search_hit_active() -> u32 {
    runtime().palette.search_hit_active
}

/// 终端是否启用跟随界面的浅色 ANSI 配色（仅「跟随界面」且当前为浅色时生效）。
pub fn terminal_follows_ui() -> bool {
    let rt = runtime();
    rt.term_follow_ui && !rt.dark
}

/// AI 面板代码块/命令卡片底色：跟随「终端配色」设置，浅色跟随界面时改用界面表面底色。
pub fn code_card_bg() -> u32 {
    if terminal_follows_ui() {
        bg()
    } else {
        term_bg()
    }
}

/// AI 面板代码块/命令卡片正文颜色，与 [`code_card_bg`] 成对使用。
pub fn code_card_text() -> u32 {
    if terminal_follows_ui() {
        text()
    } else {
        term_text()
    }
}
/// 面板背景：没有全局背景图时保持不透明主题表面色；有背景图时按透明度设置降低不透明度，
/// 让整窗背景图透出，同时保留最低可读性底色（下限约 53% 不透明）。
pub fn panel_bg(alpha: u8) -> Rgba {
    let rt = runtime();
    if rt.app_background {
        let base = alpha as u32;
        let floor = 0x88u32;
        let k = 100 - rt.app_bg_transparency as u32;
        let effective = if base > floor {
            floor + (base - floor) * k / 100
        } else {
            base
        };
        rgba((rt.palette.surface << 8) | effective.min(255))
    } else {
        rgb(rt.palette.surface)
    }
}

/// 列表行 / 导航按钮的悬停背景：没有背景图时使用主题 row_hover 实色；
/// 启用自定义背景图后改用半透明前景色叠加（浅色叠深、深色叠亮），
/// 避免纯白/浅图背景把行悬停色“冲白”导致看不见悬停效果。
pub fn row_hover_bg() -> Rgba {
    let rt = runtime();
    if rt.app_background {
        if rt.dark {
            rgba(0xFFFFFF22)
        } else {
            rgba(0x0F172A14)
        }
    } else {
        rgb(rt.palette.row_hover)
    }
}

/// 卡片头部背景：没有背景图时返回不透明 tab_strip；启用背景图后按透明度设置返回半透明 tab_strip，
/// 避免头部变成不透明硬矩形色块，与半透明卡片割裂。
pub fn panel_header_bg() -> Rgba {
    let rt = runtime();
    if rt.app_background {
        let base = 0xE6u32;
        let floor = 0x88u32;
        let k = 100 - rt.app_bg_transparency as u32;
        let effective = if base > floor {
            floor + (base - floor) * k / 100
        } else {
            base
        };
        rgba((rt.palette.tab_strip << 8) | effective.min(255))
    } else {
        rgb(rt.palette.tab_strip)
    }
}

/// 激活页签底色：无背景图时为不透明 surface；启用全局背景图后复用 `panel_bg` 的半透明混算，
/// 让激活页签与半透明卡片/页签条保持同一透明度体系，而不是实心色块。
pub fn tab_active_bg() -> Rgba {
    panel_bg(0xE6)
}

/// 全局背景图之上的半透明遮罩色：透明度越高遮罩越淡，100 时完全透明。
pub fn app_background_mask() -> Rgba {
    let rt = runtime();
    let alpha = ((100 - rt.app_bg_transparency as u32) * 255 / 100).min(255);
    if rt.dark {
        rgba((0x0B1220 << 8) | alpha)
    } else {
        rgba((0xF4F5F7 << 8) | alpha)
    }
}

/// 终端画布叠加在背景图之上的暗色遮罩（复用系统背景透明度，最大不透明度 80%）。
pub fn term_background_mask() -> Rgba {
    let rt = runtime();
    let alpha = ((100 - rt.app_bg_transparency as u32) * 0xCC / 100).min(255);
    rgba((0x0B1220 << 8) | alpha)
}

/// 终端内悬浮控件（如“自动换行”开关）底色：无背景图时实底 term_bg；
/// 启用背景图时与终端遮罩一样按系统背景透明度降低不透明度，避免出现不透明黑块。
pub fn term_control_bg() -> Rgba {
    let rt = runtime();
    if rt.app_background {
        let alpha = ((100 - rt.app_bg_transparency as u32) * 0xCC / 100).min(255);
        rgba((rt.palette.term_bg << 8) | alpha)
    } else {
        rgb(rt.palette.term_bg)
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| -> u32 {
        let av = ((a >> shift) & 0xFF) as f32;
        let bv = ((b >> shift) & 0xFF) as f32;
        ((av * t + bv * (1.0 - t)).round().clamp(0.0, 255.0) as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn relative_luminance(hex: u32) -> f32 {
    let channel = |shift: u32| -> f32 {
        let v = ((hex >> shift) & 0xFF) as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

pub(crate) fn contrast_ratio(a: u32, b: u32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// 强调色按钮前景：在白色与深色之间选择对比度更高的一侧，保证各主题色下正文 ≥ 4.5:1。
fn best_on_accent(accent: u32) -> u32 {
    let light = 0xFFFFFF;
    let dark = 0x0F1115;
    if contrast_ratio(accent, light) >= contrast_ratio(accent, dark) {
        light
    } else {
        dark
    }
}

fn build_palette(dark: bool, accent_color: AccentColor) -> Palette {
    let base = accent_color.hex();
    if dark {
        let surface = 0x171A21;
        let accent = mix(base, 0xFFFFFF, 0.72);
        Palette {
            bg: 0x0F1115,
            surface,
            row_hover: 0x212631,
            accent,
            accent_hover: mix(base, 0xFFFFFF, 0.58),
            accent_wash: mix(base, surface, 0.26),
            accent_wash_soft: mix(base, surface, 0.13),
            on_accent: best_on_accent(accent),
            tab_strip: 0x13161B,
            tab_text_muted: 0x9BA7B8,
            border: 0x333A47,
            border_soft: 0x272D39,
            bar_track: 0x2A3340,
            text: 0xE7EAF0,
            text_muted: 0xA6AFBD,
            text_faint: 0x8A94A6,
            green: 0x4ADE80,
            green_wash: 0x133A26,
            orange: 0xF59E0B,
            red: 0xF87171,
            danger_solid_hover: 0xDC2626,
            inverse_text: 0xFFFFFF,
            tooltip_bg: 0x111827,
            tooltip_text: 0xFFFFFF,
            search_hit: 0x4A3F1D,
            search_hit_active: 0x6B5A24,
            red_wash: 0x3D1C20,
            neutral_wash: 0x242A34,
            folder_yellow: 0xEAB308,
            dot_idle: 0x4B5563,
            term_bg: 0x16181D,
            term_text: 0xE6E8EB,
            term_prompt: 0x7EE2A8,
            term_out: 0xB9BEC7,
            term_muted: 0x8A9099,
            term_err: 0xF87171,
            term_selection: 0x264F78,
        }
    } else {
        Palette {
            bg: 0xF4F5F7,
            surface: 0xFFFFFF,
            row_hover: 0xF4F5F7,
            accent: base,
            accent_hover: mix(base, 0x000000, 0.86),
            accent_wash: mix(base, 0xFFFFFF, 0.13),
            accent_wash_soft: mix(base, 0xFFFFFF, 0.06),
            on_accent: best_on_accent(base),
            tab_strip: 0xF4F5F7,
            tab_text_muted: 0x4B5563,
            border: 0xE2E4E9,
            border_soft: 0xEBEDF1,
            bar_track: 0xE5E9EF,
            text: 0x1F2329,
            text_muted: 0x5F6670,
            text_faint: 0x6B717B,
            green: 0x16A34A,
            green_wash: 0xE7F6EC,
            orange: 0xEA8600,
            red: 0xDC2626,
            danger_solid_hover: 0xB91C1C,
            inverse_text: 0xFFFFFF,
            tooltip_bg: 0x1F2937,
            tooltip_text: 0xFFFFFF,
            search_hit: 0xFFF3C4,
            search_hit_active: 0xFFE08A,
            red_wash: 0xFEE2E2,
            neutral_wash: 0xF0F1F4,
            folder_yellow: 0xEAB308,
            dot_idle: 0xCBD2DC,
            term_bg: 0x1E1F22,
            term_text: 0xE6E8EB,
            term_prompt: 0x7EE2A8,
            term_out: 0xB9BEC7,
            term_muted: 0x8A9099,
            term_err: 0xF87171,
            term_selection: 0x264F78,
        }
    }
}

/// Windows 系统是否处于深色模式（读取「个性化 → 颜色 → 应用模式」）。
#[cfg(windows)]
pub fn system_prefers_dark() -> bool {
    use std::ffi::c_void;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: *mut c_void,
            lpsubkey: *const u16,
            lpvalue: *const u16,
            dwflags: u32,
            pdwtype: *mut u32,
            pvdata: *mut c_void,
            pcbdata: *mut u32,
        ) -> i32;
    }

    const HKEY_CURRENT_USER: *mut c_void = 0x80000001u32 as usize as *mut c_void;
    const RRF_RT_REG_DWORD: u32 = 0x10;

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = "AppsUseLightTheme"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    rc == 0 && value == 0
}

#[cfg(not(windows))]
pub fn system_prefers_dark() -> bool {
    false
}

/// 当前实际生效的是否为深色主题（跟随系统时返回解析后的结果）。
pub fn is_dark() -> bool {
    runtime().dark
}

/// 卡片圆角（10px）。
pub fn radius_card() -> f32 {
    runtime().radius
}

/// 三级阴影：卡片轻浮起 / 气泡弹层 / 模态弹窗。
fn shadow_alpha(light: f32, dark: f32) -> f32 {
    if runtime().dark { dark } else { light }
}

pub fn shadow_card() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., shadow_alpha(0.05, 0.12)))
            .blur_radius(px(2.)),
    ]
}

pub fn shadow_pop() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(4.), hsla(0., 0., 0., shadow_alpha(0.16, 0.36)))
            .blur_radius(px(12.)),
    ]
}

pub fn shadow_modal() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(12.), hsla(0., 0., 0., shadow_alpha(0.28, 0.48)))
            .blur_radius(px(32.)),
    ]
}

/// 控件圆角（8px）。
pub fn radius_ctrl() -> f32 {
    runtime().radius_ctrl
}

/// 小徽标 / 行内标签圆角（6px）。
pub fn radius_micro() -> f32 {
    6.0
}

// ---------------- 颜色取值（宏生成同名小写函数） ----------------

macro_rules! color_getters {
    ($($name:ident),* $(,)?) => {
        $(
            pub fn $name() -> u32 {
                runtime().palette.$name
            }
        )*
    };
}

color_getters!(
    bg,
    surface,
    row_hover,
    accent,
    accent_hover,
    accent_wash,
    accent_wash_soft,
    on_accent,
    tab_text_muted,
    border,
    border_soft,
    bar_track,
    text,
    text_muted,
    text_faint,
    green,
    green_wash,
    orange,
    red,
    red_wash,
    neutral_wash,
    folder_yellow,
    dot_idle,
    term_bg,
    term_text,
    term_prompt,
    term_out,
    term_muted,
    term_err,
    term_selection,
);

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 串行化会修改全局运行时主题的测试，避免并行竞态。
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn dark_and_light_palettes_resolve() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let light = build_runtime(&Settings {
            theme_mode: ThemeMode::Light,
            ..Default::default()
        });
        assert!(!light.dark);
        assert_eq!(light.palette.bg, 0xF4F5F7);

        let dark = build_runtime(&Settings {
            theme_mode: ThemeMode::Dark,
            ..Default::default()
        });
        assert!(dark.dark);
        assert_ne!(dark.palette.bg, light.palette.bg);
        assert_ne!(dark.palette.text, light.palette.text);
    }

    #[test]
    fn accent_and_radius_follow_settings() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let s = Settings {
            accent: AccentColor::Purple,
            ..Default::default()
        };
        let blue = build_runtime(&Settings::default());
        let purple = build_runtime(&s);
        assert_eq!(purple.palette.accent, 0x7C3AED);
        assert_ne!(purple.palette.accent_wash, blue.palette.accent_wash);
        assert_eq!(purple.radius, 10.0);
        assert_eq!(purple.radius_ctrl, 8.0);
    }

    #[test]
    fn apply_settings_updates_live_runtime() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let s = Settings {
            theme_mode: ThemeMode::Dark,
            accent: AccentColor::Orange,
            terminal_font: "Consolas".into(),
            ..Default::default()
        };
        apply_settings(&s);
        assert!(is_dark());
        assert_eq!(accent(), mix(AccentColor::Orange.hex(), 0xFFFFFF, 0.72));
        assert_eq!(radius_card(), 10.0);
        assert_eq!(radius_ctrl(), 8.0);
        assert_eq!(runtime().mono_family, "Consolas");

        let s = Settings {
            theme_mode: ThemeMode::Light,
            accent: AccentColor::Blue,
            terminal_font: "Consolas".into(),
            ..Default::default()
        };
        apply_settings(&s);
        assert!(!is_dark());
        assert_eq!(accent(), AccentColor::Blue.hex());
        assert_eq!(radius_card(), 10.0);
        assert_eq!(radius_ctrl(), 8.0);
    }

    #[test]
    fn accent_button_text_contrast_meets_aa_in_both_modes() {
        for accent_color in AccentColor::ALL {
            for dark in [false, true] {
                let palette = build_palette(dark, accent_color);
                let ratio = contrast_ratio(palette.accent, palette.on_accent);
                assert!(
                    ratio >= 4.5,
                    "accent {accent_color:?} dark={dark} contrast {ratio:.2} < 4.5"
                );
            }
        }
    }
}

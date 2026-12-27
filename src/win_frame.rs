use gpui::Window;
use std::sync::atomic::{AtomicBool, Ordering};
static SYSTEM_THEME_CHANGED: AtomicBool = AtomicBool::new(false);

/// 取出并清除「系统浅色/深色主题已变化」标记（由窗口过程收到 WM_SETTINGCHANGE 时置位）。
pub fn take_theme_change() -> bool {
    SYSTEM_THEME_CHANGED.swap(false, Ordering::Relaxed)
}

/// 让主窗口真正无边框：客户区铺满整个窗口矩形，去掉系统画在左/右/下的非客户区细边框，
/// 同时保留 WS_THICKFRAME 窗口样式，由 DWM 继续提供窗口外侧投影与系统缩放行为。
/// 最大化时窗口矩形会比工作区每边大出一个边框厚度，这里等量内缩客户区避免内容被裁。
#[cfg(windows)]
pub fn install_window_frame(window: &Window) {
    platform::install(window);
}

#[cfg(not(windows))]
pub fn install_window_frame(_window: &Window) {}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct NcCalcSizeParams {
        rgrc: [Rect; 3],
        lparam: *mut c_void,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Margins {
        left: i32,
        right: i32,
        top: i32,
        bottom: i32,
    }

    const GWLP_WNDPROC: i32 = -4;
    const WM_SIZE: u32 = 0x0005;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WM_NCHITTEST: u32 = 0x0084;
    const SM_CXSIZEFRAME: i32 = 32;
    const SM_CYSIZEFRAME: i32 = 33;
    const SM_CXPADDEDBORDER: i32 = 92;
    const HTCLIENT: u32 = 1;
    const HTLEFT: u32 = 10;
    const HTRIGHT: u32 = 11;
    const HTTOPLEFT: u32 = 13;
    const HTTOPRIGHT: u32 = 14;
    const HTBOTTOM: u32 = 15;
    const HTBOTTOMLEFT: u32 = 16;
    const HTBOTTOMRIGHT: u32 = 17;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    static OLD_WNDPROC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static INSTALLED_HWND: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CallWindowProcW(
            prev: *mut c_void,
            hwnd: *mut c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn IsZoomed(hwnd: *mut c_void) -> i32;
        fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        fn SetWindowPos(
            hwnd: *mut c_void,
            after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn ScreenToClient(hwnd: *mut c_void, point: *mut Point) -> i32;
        fn GetClientRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
    }

    #[cfg(target_pointer_width = "64")]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmExtendFrameIntoClientArea(hwnd: *mut c_void, margins: *const Margins) -> i32;
    }

    #[cfg(target_pointer_width = "32")]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
    }

    unsafe fn set_wndproc(hwnd: *mut c_void, new_proc: *mut c_void) -> *mut c_void {
        #[cfg(target_pointer_width = "64")]
        let old = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, new_proc as isize) };
        #[cfg(target_pointer_width = "32")]
        let old = unsafe { SetWindowLongW(hwnd, GWLP_WNDPROC, new_proc as isize) };
        old as *mut c_void
    }

    fn frame_thickness(hwnd: *mut c_void) -> (i32, i32) {
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            let padding = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let fx = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + padding;
            let fy = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + padding;
            (fx.max(1), fy.max(1))
        }
    }

    fn set_extended_frame(hwnd: *mut c_void, thickness: i32) {
        // 拖动缩放时 WM_SIZE 会反复触发，厚度没变就不重复调用 DWM。
        static LAST_THICKNESS: AtomicI32 = AtomicI32::new(i32::MIN);
        if LAST_THICKNESS.swap(thickness, Ordering::Relaxed) == thickness {
            return;
        }
        let margins = Margins {
            left: thickness,
            right: thickness,
            top: thickness,
            bottom: thickness,
        };
        unsafe {
            DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }

    pub fn install(window: &gpui::Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as *mut c_void;
        if INSTALLED_HWND.load(Ordering::Relaxed) == hwnd {
            return;
        }
        unsafe {
            let old = set_wndproc(hwnd, frameless_wndproc as *mut c_void);
            if old.is_null() || old == frameless_wndproc as *mut c_void {
                return;
            }
            OLD_WNDPROC.store(old, Ordering::Relaxed);
            INSTALLED_HWND.store(hwnd, Ordering::Relaxed);
            // 客户区铺满整个窗口后 DWM 会认为窗口没有边框而不再投影；
            // 给 DWM 扩展 1px 不可见帧，重新开启窗口外侧的柔和阴影（最大化时在 WM_SIZE 里关掉）。
            set_extended_frame(hwnd, 1);
            // 让系统重新计算一次客户区，把原先保留的左/右/下边框区域并入客户区。
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    unsafe extern "system" fn frameless_wndproc(
        hwnd: *mut c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match msg {
            WM_NCCALCSIZE if wparam != 0 => {
                if unsafe { IsZoomed(hwnd) } != 0 {
                    let (fx, fy) = frame_thickness(hwnd);
                    let params = unsafe { &mut *(lparam as *mut NcCalcSizeParams) };
                    params.rgrc[0].left += fx;
                    params.rgrc[0].right -= fx;
                    params.rgrc[0].top += fy;
                    params.rgrc[0].bottom -= fy;
                }
                0
            }
            WM_NCHITTEST => {
                let old = OLD_WNDPROC.load(Ordering::Relaxed);
                if old.is_null() {
                    return HTCLIENT as isize;
                }
                if unsafe { IsZoomed(hwnd) } != 0 {
                    return unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) };
                }
                let (fx, fy) = frame_thickness(hwnd);
                let mut pt = Point {
                    x: ((lparam & 0xffff) as i16) as i32,
                    y: (((lparam >> 16) & 0xffff) as i16) as i32,
                };
                let mut rect = Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                unsafe {
                    ScreenToClient(hwnd, &mut pt);
                    GetClientRect(hwnd, &mut rect);
                }
                if pt.x < 0 || pt.y < 0 || pt.x >= rect.right || pt.y >= rect.bottom {
                    return unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) };
                }
                let left = pt.x < fx;
                let right = pt.x >= rect.right - fx;
                let top = pt.y < fy;
                let bottom = pt.y >= rect.bottom - fy;
                // 上方两个角优先于 GPUI 的顶部边缘判定，保证角落也能斜向缩放。
                if top && left {
                    return HTTOPLEFT as isize;
                }
                if top && right {
                    return HTTOPRIGHT as isize;
                }
                // 标题栏拖拽区等 GPUI 已给出非 HTCLIENT 结论时直接沿用。
                let base = unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) };
                if base != HTCLIENT as isize {
                    return base;
                }
                let hit = match (left, right, bottom) {
                    (true, _, true) => HTBOTTOMLEFT,
                    (_, true, true) => HTBOTTOMRIGHT,
                    (true, _, _) => HTLEFT,
                    (_, true, _) => HTRIGHT,
                    (_, _, true) => HTBOTTOM,
                    _ => return base,
                };
                hit as isize
            }
            WM_SETTINGCHANGE => {
                // lParam 指向 "ImmersiveColorSet" 表示系统浅色/深色主题或强调色变化。
                if lparam != 0 {
                    let p = lparam as *const u16;
                    let mut buf = [0u16; 32];
                    let mut len = 0usize;
                    while len < buf.len() - 1 {
                        let ch = unsafe { *p.add(len) };
                        if ch == 0 {
                            break;
                        }
                        buf[len] = ch;
                        len += 1;
                    }
                    let name = String::from_utf16_lossy(&buf[..len]);
                    if name.eq_ignore_ascii_case("ImmersiveColorSet") {
                        super::SYSTEM_THEME_CHANGED.store(true, Ordering::Relaxed);
                    }
                }
                let old = OLD_WNDPROC.load(Ordering::Relaxed);
                if old.is_null() {
                    0
                } else {
                    unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) }
                }
            }
            WM_SIZE => {
                let old = OLD_WNDPROC.load(Ordering::Relaxed);
                let result = if old.is_null() {
                    0
                } else {
                    unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) }
                };
                // 最大化时窗口矩形比工作区每边大出一个边框厚度，客户区已内缩回工作区，
                // 这圈非客户区若继续保留 DWM 扩展帧会被渲染成玻璃高光描边，所以最大化时关掉，
                // 还原回普通窗口时再打开以恢复窗口阴影。
                let thickness = if wparam == 0 && unsafe { IsZoomed(hwnd) } == 0 {
                    1
                } else {
                    0
                };
                set_extended_frame(hwnd, thickness);
                result
            }
            _ => {
                let old = OLD_WNDPROC.load(Ordering::Relaxed);
                if old.is_null() {
                    return 0;
                }
                unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) }
            }
        }
    }
}

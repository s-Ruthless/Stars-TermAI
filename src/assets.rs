//! 内嵌 SVG 图标资源：编译时打包，运行时通过 GPUI 的 AssetSource 读取。

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// 图标路径常量（相对 `assets/`）。
pub mod icon {
    pub const X: &str = "icons/x.svg";
    pub const SUN: &str = "icons/sun.svg";
    pub const MOON: &str = "icons/moon.svg";
    pub const MINUS: &str = "icons/minus.svg";
    pub const SQUARE: &str = "icons/square.svg";
    pub const RESTORE: &str = "icons/restore.svg";
    pub const PLUS: &str = "icons/plus.svg";
    pub const FOLDER: &str = "icons/folder.svg";
    pub const FOLDER_PLUS: &str = "icons/folder-plus.svg";
    /// 主机分组图标：服务器堆叠（与右侧「文件管理」文件夹图标区分）
    pub const SERVER: &str = "icons/server.svg";
    pub const FILE_TEXT: &str = "icons/file-text.svg";
    pub const ARROW_RIGHT: &str = "icons/arrow-right.svg";
    pub const ARROW_LEFT: &str = "icons/arrow-left.svg";
    pub const ARROW_UP: &str = "icons/arrow-up.svg";
    pub const ARROW_DOWN: &str = "icons/arrow-down.svg";
    pub const REFRESH: &str = "icons/refresh.svg";
    pub const SEARCH: &str = "icons/search.svg";
    pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
    pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
    pub const CHEVRON_UP: &str = "icons/chevron-up.svg";
    pub const SPARKLES: &str = "icons/sparkles.svg";
    pub const ACTIVITY: &str = "icons/activity.svg";
    /// 右侧导航栏底部通用设置入口
    pub const SETTINGS: &str = "icons/settings.svg";
    /// 密码框小眼睛：显示密码（眼睛睁开）
    pub const EYE: &str = "icons/eye.svg";
    /// 密码框小眼睛：隐藏密码（眼睛加斜线）
    pub const EYE_OFF: &str = "icons/eye_off.svg";
    /// 与任务栏 app.ico 同源的矢量 Logo（标题栏运行时按当前 DPI 直接栅格化）。
    pub const LOGO: &str = "icons/logo.svg";
    /// logo.svg 的原始字节，供标题栏按设备像素尺寸重新栅格化，避免固定分辨率位图缩放导致发虚。
    pub const LOGO_SVG: &[u8] = include_bytes!("../assets/icons/logo.svg");
    pub const TAB_TAIL_LEFT: &str = "icons/tab_tail_left.svg";
    pub const TAB_TAIL_RIGHT: &str = "icons/tab_tail_right.svg";
}

const FILES: &[(&str, &[u8])] = &[
    ("icons/x.svg", include_bytes!("../assets/icons/x.svg")),
    (icon::SUN, include_bytes!("../assets/icons/sun.svg")),
    (icon::MOON, include_bytes!("../assets/icons/moon.svg")),
    (
        "icons/minus.svg",
        include_bytes!("../assets/icons/minus.svg"),
    ),
    (
        "icons/square.svg",
        include_bytes!("../assets/icons/square.svg"),
    ),
    (
        "icons/restore.svg",
        include_bytes!("../assets/icons/restore.svg"),
    ),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    (
        "icons/folder.svg",
        include_bytes!("../assets/icons/folder.svg"),
    ),
    (
        "icons/folder-plus.svg",
        include_bytes!("../assets/icons/folder-plus.svg"),
    ),
    (icon::SERVER, include_bytes!("../assets/icons/server.svg")),
    (
        "icons/file-text.svg",
        include_bytes!("../assets/icons/file-text.svg"),
    ),
    (
        "icons/arrow-right.svg",
        include_bytes!("../assets/icons/arrow-right.svg"),
    ),
    (
        "icons/arrow-left.svg",
        include_bytes!("../assets/icons/arrow-left.svg"),
    ),
    (
        "icons/arrow-up.svg",
        include_bytes!("../assets/icons/arrow-up.svg"),
    ),
    (
        "icons/arrow-down.svg",
        include_bytes!("../assets/icons/arrow-down.svg"),
    ),
    (
        "icons/refresh.svg",
        include_bytes!("../assets/icons/refresh.svg"),
    ),
    (icon::SEARCH, include_bytes!("../assets/icons/search.svg")),
    (
        "icons/chevron-down.svg",
        include_bytes!("../assets/icons/chevron-down.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/chevron-up.svg",
        include_bytes!("../assets/icons/chevron-up.svg"),
    ),
    (
        "icons/sparkles.svg",
        include_bytes!("../assets/icons/sparkles.svg"),
    ),
    (
        "icons/activity.svg",
        include_bytes!("../assets/icons/activity.svg"),
    ),
    (
        icon::SETTINGS,
        include_bytes!("../assets/icons/settings.svg"),
    ),
    (icon::EYE, include_bytes!("../assets/icons/eye.svg")),
    (icon::EYE_OFF, include_bytes!("../assets/icons/eye_off.svg")),
    (icon::LOGO, icon::LOGO_SVG),
    (
        "icons/tab_tail_left.svg",
        include_bytes!("../assets/icons/tab_tail_left.svg"),
    ),
    (
        "icons/tab_tail_right.svg",
        include_bytes!("../assets/icons/tab_tail_right.svg"),
    ),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

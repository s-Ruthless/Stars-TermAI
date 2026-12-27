//! 由 `ai/mod.rs` 机械拆分（仅移动，不改行为）。
use super::*;

/// 本地时间（系统当前时区）：(年, 月, 日, 时, 分, 秒)。
pub(crate) fn local_datetime_parts() -> (i64, u32, u32, u32, u32, u32) {
    time_util::now_local_parts()
}

/// 读取 Windows 当前用户的区域格式字符串（短日期 / 时间格式 / 上下午标记）。
#[cfg(windows)]
pub(crate) fn locale_info(lctype: u32) -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocaleInfoW(locale: u32, lctype: u32, lp_lc_data: *mut u16, cch_data: i32) -> i32;
    }
    const LOCALE_USER_DEFAULT: u32 = 0x400;
    let mut buf = [0u16; 128];
    let n = unsafe {
        GetLocaleInfoW(
            LOCALE_USER_DEFAULT,
            lctype,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if n <= 0 {
        return None;
    }
    let len = (n as usize).saturating_sub(1).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    let text = text.trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

#[cfg(not(windows))]
pub(crate) fn locale_info(_lctype: u32) -> Option<String> {
    None
}

pub(crate) const LOCALE_SSHORTDATE: u32 = 0x1F;
pub(crate) const LOCALE_STIMEFORMAT: u32 = 0x1003;
pub(crate) const LOCALE_S1159: u32 = 0x28;
pub(crate) const LOCALE_S2359: u32 = 0x29;

pub(crate) fn format_hour(hour: u32, twelve: bool, pad: bool) -> String {
    let value = if twelve {
        let h = hour % 12;
        if h == 0 { 12 } else { h }
    } else {
        hour
    };
    if pad {
        format!("{value:02}")
    } else {
        format!("{value}")
    }
}

/// 按 Windows 日期格式图片输出日期（yyyy / yy / M / MM / d / dd，单引号内为字面量）。
pub(crate) fn apply_date_picture(picture: &str, year: i64, month: u32, day: u32) -> String {
    let chars: Vec<char> = picture.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == '\\' {
            if i + 1 < chars.len() {
                out.push(chars[i + 1]);
            }
            i += 2;
            continue;
        }
        let run = |ch: char| {
            let mut n = 0;
            while i + n < chars.len() && chars[i + n] == ch {
                n += 1;
            }
            n
        };
        match c {
            'y' => {
                let n = run('y');
                if n >= 3 {
                    out.push_str(&format!("{year:04}"));
                } else if n == 2 {
                    out.push_str(&format!("{:02}", year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{year}"));
                }
                i += n;
            }
            'M' => {
                let n = run('M');
                if n >= 2 {
                    out.push_str(&format!("{month:02}"));
                } else {
                    out.push_str(&format!("{month}"));
                }
                i += n;
            }
            'd' => {
                let n = run('d');
                if n >= 2 {
                    out.push_str(&format!("{day:02}"));
                } else {
                    out.push_str(&format!("{day}"));
                }
                i += n;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// 按 Windows 时间格式图片输出时间（H/HH/h/hh/m/mm/s/ss/t/tt）。
pub(crate) fn apply_time_picture(
    picture: &str,
    hour: u32,
    minute: u32,
    second: u32,
    am: &str,
    pm: &str,
) -> String {
    let chars: Vec<char> = picture.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == '\\' {
            if i + 1 < chars.len() {
                out.push(chars[i + 1]);
            }
            i += 2;
            continue;
        }
        let run = |ch: char| {
            let mut n = 0;
            while i + n < chars.len() && chars[i + n] == ch {
                n += 1;
            }
            n
        };
        match c {
            'h' => {
                let n = run('h');
                out.push_str(&format_hour(hour, true, n >= 2));
                i += n;
            }
            'H' => {
                let n = run('H');
                out.push_str(&format_hour(hour, false, n >= 2));
                i += n;
            }
            'm' => {
                let n = run('m');
                if n >= 2 {
                    out.push_str(&format!("{minute:02}"));
                } else {
                    out.push_str(&format!("{minute}"));
                }
                i += n;
            }
            's' => {
                let n = run('s');
                if n >= 2 {
                    out.push_str(&format!("{second:02}"));
                } else {
                    out.push_str(&format!("{second}"));
                }
                i += n;
            }
            't' => {
                let n = run('t');
                let marker = if hour < 12 { am } else { pm };
                if n >= 2 {
                    out.push_str(marker);
                } else {
                    out.push_str(
                        marker
                            .chars()
                            .next()
                            .map(|c| c.to_string())
                            .unwrap_or_default()
                            .as_str(),
                    );
                }
                i += n;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// 当前时间（按设置格式）：仅时间部分，用于审计记录。
pub fn format_time(fmt: DateTimeFormat) -> String {
    let (_, _, _, hour, minute, second) = local_datetime_parts();
    match fmt {
        DateTimeFormat::Hour24 => format!("{hour:02}:{minute:02}:{second:02}"),
        DateTimeFormat::Hour12 => {
            let h = if hour % 12 == 0 { 12 } else { hour % 12 };
            let suffix = if hour < 12 { "AM" } else { "PM" };
            format!("{h:02}:{minute:02}:{second:02} {suffix}")
        }
        DateTimeFormat::FollowSystem => {
            let Some(pattern) = locale_info(LOCALE_STIMEFORMAT) else {
                return format!("{hour:02}:{minute:02}:{second:02}");
            };
            let am = locale_info(LOCALE_S1159).unwrap_or_else(|| "AM".to_string());
            let pm = locale_info(LOCALE_S2359).unwrap_or_else(|| "PM".to_string());
            let am = if am.contains('%') {
                "AM".to_string()
            } else {
                am
            };
            let pm = if pm.contains('%') {
                "PM".to_string()
            } else {
                pm
            };
            apply_time_picture(&pattern, hour, minute, second, &am, &pm)
        }
    }
}

/// 当前日期与时间（按设置格式），用于状态栏时钟。
pub fn format_datetime(fmt: DateTimeFormat) -> String {
    let (year, month, day, hour, minute, second) = local_datetime_parts();
    let date = match fmt {
        DateTimeFormat::FollowSystem => locale_info(LOCALE_SSHORTDATE)
            .map(|p| apply_date_picture(&p, year, month, day))
            .unwrap_or_else(|| format!("{year:04}-{month:02}-{day:02}")),
        _ => format!("{year:04}-{month:02}-{day:02}"),
    };
    let time = match fmt {
        DateTimeFormat::Hour24 => format!("{hour:02}:{minute:02}:{second:02}"),
        DateTimeFormat::Hour12 => {
            let h = if hour % 12 == 0 { 12 } else { hour % 12 };
            let suffix = if hour < 12 { "AM" } else { "PM" };
            format!("{h:02}:{minute:02}:{second:02} {suffix}")
        }
        DateTimeFormat::FollowSystem => format_time(DateTimeFormat::FollowSystem),
    };
    format!("{date} {time}")
}

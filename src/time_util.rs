//! 跨平台本地时间辅助：不写死 UTC+8。
//! Windows 下通过系统时区 API（GetTimeZoneInformation + SystemTimeToTzSpecificLocalTime）
//! 把 Unix 时间戳转换为系统当前时区的本地日期时间；其它平台回退到 UTC。

/// 本地日期时间：(年, 月, 日, 时, 分, 秒)。
pub fn unix_to_local_parts(unix_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    #[cfg(windows)]
    {
        if let Some(parts) = windows_unix_to_local_parts(unix_secs) {
            return parts;
        }
    }
    unix_to_utc_parts(unix_secs)
}

/// 当前本地日期时间：(年, 月, 日, 时, 分, 秒)。
pub fn now_local_parts() -> (i64, u32, u32, u32, u32, u32) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    unix_to_local_parts(secs)
}

/// 当前本地时间 HH:MM:SS（24 小时制），用于采集时间兜底。
pub fn now_hms() -> String {
    let (_, _, _, h, m, s) = now_local_parts();
    format!("{h:02}:{m:02}:{s:02}")
}

/// 把 Unix 秒转成结构化的公历 UTC 日期时间（Howard Hinnant civil_from_days 算法）。
pub fn unix_to_utc_parts(unix_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let second = (rem % 60) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as u32, d as u32, hour, minute, second)
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
#[repr(C)]
struct TimeZoneInformation {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SystemTime,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SystemTime,
    daylight_bias: i32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTimeZoneInformation(lp_time_zone_information: *mut TimeZoneInformation) -> u32;
    fn SystemTimeToTzSpecificLocalTime(
        lp_time_zone_information: *const TimeZoneInformation,
        lp_universal_time: *const SystemTime,
        lp_local_time: *mut SystemTime,
    ) -> i32;
}

#[cfg(windows)]
fn windows_unix_to_local_parts(unix_secs: i64) -> Option<(i64, u32, u32, u32, u32, u32)> {
    let (year, month, day, hour, minute, second) = unix_to_utc_parts(unix_secs);
    if !(1601..=9999).contains(&year) {
        return None;
    }
    let utc = SystemTime {
        year: year as u16,
        month: month as u16,
        day_of_week: 0,
        day: day as u16,
        hour: hour as u16,
        minute: minute as u16,
        second: second as u16,
        milliseconds: 0,
    };
    let mut local = SystemTime::default();
    // SAFETY: tzi 是合法的可写结构体指针；utc 为按值构造的有效 SYSTEMTIME；
    // 返回值非 0 表示转换成功，失败时退回 UTC 结果，不读取未初始化数据。
    let ok = unsafe {
        let mut tzi: TimeZoneInformation = std::mem::zeroed();
        let _ = GetTimeZoneInformation(&mut tzi);
        SystemTimeToTzSpecificLocalTime(&tzi, &utc, &mut local)
    };
    if ok == 0 || local.year == 0 || local.month == 0 || local.day == 0 {
        return None;
    }
    Some((
        local.year as i64,
        local.month as u32,
        local.day as u32,
        local.hour as u32,
        local.minute as u32,
        local.second as u32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_parts_handle_epoch_and_leap_day() {
        assert_eq!(unix_to_utc_parts(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(unix_to_utc_parts(951_782_400), (2000, 2, 29, 0, 0, 0));
    }

    #[test]
    fn local_parts_are_plausible() {
        let (y, m, d, h, min, s) = now_local_parts();
        assert!(y >= 2020);
        assert!((1..=12).contains(&m));
        assert!((1..=31).contains(&d));
        assert!(h < 24 && min < 60 && s < 60);
        let hms = now_hms();
        assert_eq!(hms.len(), 8);
        assert_eq!(hms.matches(':').count(), 2);
    }
}

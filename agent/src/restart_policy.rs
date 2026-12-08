//! Restart policy and local wall-clock scheduling.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

const CRASH_WINDOW: Duration = Duration::from_secs(10 * 60);
const CRASH_LIMIT: usize = 3;
pub const RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RestartPolicy {
    pub auto_restart: bool,
    pub daily_restart: Option<String>,
}

/// Parse exactly HH:MM, without accepting Unicode digits or single-digit fields.
pub fn parse_time(value: &str) -> Option<u16> {
    let bytes = value.as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || ![bytes[0], bytes[1], bytes[3], bytes[4]]
            .iter()
            .all(u8::is_ascii_digit)
    {
        return None;
    }
    let hour = u16::from(bytes[0] - b'0') * 10 + u16::from(bytes[1] - b'0');
    let minute = u16::from(bytes[3] - b'0') * 10 + u16::from(bytes[4] - b'0');
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// Count crashes in the rolling window, including the one just observed.
pub fn record_crash(crashes: &mut VecDeque<Instant>, now: Instant) -> bool {
    while crashes
        .front()
        .is_some_and(|at| now.duration_since(*at) >= CRASH_WINDOW)
    {
        crashes.pop_front();
    }
    crashes.push_back(now);
    crashes.len() < CRASH_LIMIT
}

/// Local date (YYYYMMDD) and minute of day; the date prevents repeat restarts in the
/// same minute, including when daylight saving time moves the clock backwards.
#[derive(Clone, Copy)]
pub struct LocalMinute {
    pub date: u32,
    pub minute: u16,
}

#[cfg(windows)]
pub fn local_minute() -> Option<LocalMinute> {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let mut time = SYSTEMTIME::default();
    // SAFETY: GetLocalTime initializes the writable SYSTEMTIME for the current host time zone.
    unsafe { GetLocalTime(&mut time) };
    Some(LocalMinute {
        date: u32::from(time.wYear) * 10000 + u32::from(time.wMonth) * 100 + u32::from(time.wDay),
        minute: time.wHour * 60 + time.wMinute,
    })
}

#[cfg(unix)]
pub fn local_minute() -> Option<LocalMinute> {
    // SAFETY: time accepts a null result pointer; localtime_r writes to our own tm.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut time = std::mem::MaybeUninit::<libc::tm>::uninit();
        if now == -1 || libc::localtime_r(&now, time.as_mut_ptr()).is_null() {
            return None;
        }
        let time = time.assume_init();
        Some(LocalMinute {
            date: ((time.tm_year + 1900) * 10000 + (time.tm_mon + 1) * 100 + time.tm_mday) as u32,
            minute: (time.tm_hour * 60 + time.tm_min) as u16,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_strictly_24_hour_hh_mm() {
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("23:59"), Some(1439));
        for bad in [
            "24:00",
            "12:60",
            "1:00",
            "12:0",
            "12-00",
            " 12:00",
            "12:00\n",
            "１２:００",
        ] {
            assert_eq!(parse_time(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn third_crash_in_ten_minutes_disables_retry() {
        let now = Instant::now();
        let mut crashes = VecDeque::new();
        assert!(record_crash(&mut crashes, now));
        assert!(record_crash(&mut crashes, now + Duration::from_secs(10)));
        assert!(!record_crash(&mut crashes, now + Duration::from_secs(599)));

        crashes.clear();
        assert!(record_crash(&mut crashes, now));
        assert!(record_crash(&mut crashes, now + Duration::from_secs(10)));
        assert!(record_crash(&mut crashes, now + CRASH_WINDOW));
        assert!(!record_crash(
            &mut crashes,
            now + CRASH_WINDOW + Duration::from_secs(1)
        ));
    }
}

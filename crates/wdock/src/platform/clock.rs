//! The clocks timers run on, and local time conversion.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

use crate::model::timers::{Now, Zone};

/// 1601 to 1970 in milliseconds.
const EPOCH: i64 = 11_644_473_600_000;

pub const ZONE: Zone = Zone { to_local, to_unix };

/// `GetTickCount64` includes time spent asleep and ignores clock changes.
pub fn now() -> Now {
    Now { tick: unsafe { GetTickCount64() } as i64, unix: from_filetime(unsafe { GetSystemTimeAsFileTime() }) }
}

fn from_filetime(time: FILETIME) -> i64 {
    ((u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)) / 10_000) as i64 - EPOCH
}

/// Runs `convert` on `ms` as calendar fields; `ms` unchanged when Windows refuses.
fn through(ms: i64, convert: impl Fn(&SYSTEMTIME, &mut SYSTEMTIME) -> windows::core::Result<()>) -> i64 {
    let ticks = (ms + EPOCH).max(0) as u64 * 10_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let run = || -> windows::core::Result<i64> {
        let (mut from, mut to, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
        unsafe { FileTimeToSystemTime(&file, &mut from)? };
        convert(&from, &mut to)?;
        unsafe { SystemTimeToFileTime(&to, &mut out)? };
        Ok(from_filetime(out))
    };
    run().unwrap_or(ms)
}

fn to_local(unix: i64) -> i64 {
    through(unix, |from, to| unsafe { SystemTimeToTzSpecificLocalTime(None, from, to) })
}

fn to_unix(local: i64) -> i64 {
    through(local, |from, to| unsafe { TzSpecificLocalTimeToSystemTime(None, from, to) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_agree_with_std_and_local_time_converts_back() {
        let now = now();
        let std = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        assert!((std - now.unix).abs() < 1000);
        // Midday, clear of any daylight-saving change.
        let noon = now.unix.div_euclid(86_400_000) * 86_400_000 + 43_200_000;
        assert_eq!(to_unix(to_local(noon)), noon);
        assert!((to_local(noon) - noon).abs() <= 14 * 3_600_000);
    }
}

//! Local date and time: the clock on the wrist menu, notification times, log and
//! backup file names. Windows gives the local time (time zone and daylight saving);
//! elsewhere it is UTC.

use std::time::{SystemTime, UNIX_EPOCH};

/// A moment, with the local calendar time it was then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    /// Milliseconds since 1970-01-01 00:00 UTC.
    pub unix_ms: i64,
    pub year: i32,
    /// 1..=12
    pub month: u32,
    /// 1..=31
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub milli: u32,
    /// 0 = Monday .. 6 = Sunday.
    pub weekday: u32,
}

impl LocalTime {
    /// Current Unix time in milliseconds, without local timezone conversion.
    pub fn now_unix_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    pub fn now() -> Self {
        Self::at_unix_ms(Self::now_unix_ms())
    }

    /// Brings an earlier `now` up to `unix_ms`. Within a second only the milliseconds move;
    /// the time zone, which is slow to ask for, matters for each new second only.
    pub fn move_to(&mut self, unix_ms: i64) {
        if unix_ms.div_euclid(1000) == self.unix_ms.div_euclid(1000) {
            (self.unix_ms, self.milli) = (unix_ms, unix_ms.rem_euclid(1000) as u32);
        } else {
            *self = Self::at_unix_ms(unix_ms);
        }
    }

    /// The local time at `unix_ms`.
    pub fn at_unix_ms(unix_ms: i64) -> Self {
        os::local(unix_ms).unwrap_or_else(|| Self::utc(unix_ms))
    }

    /// The UTC time at `unix_ms`.
    pub fn utc(unix_ms: i64) -> Self {
        let days = unix_ms.div_euclid(86_400_000);
        let rest = unix_ms.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        Self {
            unix_ms,
            year,
            month,
            day,
            hour: (rest / 3_600_000) as u32,
            minute: (rest / 60_000 % 60) as u32,
            second: (rest / 1000 % 60) as u32,
            milli: (rest % 1000) as u32,
            // 1970-01-01 was a Thursday.
            weekday: (days + 3).rem_euclid(7) as u32,
        }
    }

    /// A fixed calendar time (taken as UTC), for pictures and tests.
    pub fn fixed(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        let days = days_from_civil(year, month, day);
        Self::utc(days * 86_400_000 + (hour as i64 * 3600 + minute as i64 * 60 + second as i64) * 1000)
    }

    pub fn timestamp_millis(&self) -> i64 {
        self.unix_ms
    }


    /// strftime-like: `%Y %m %d %H %M %S %I %p %a %.3f %%`; anything else is kept as
    /// it is.
    pub fn format(&self, pattern: &str) -> String {
        const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let mut out = String::with_capacity(pattern.len() + 8);
        let mut chars = pattern.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('Y') => out.push_str(&format!("{:04}", self.year)),
                Some('m') => out.push_str(&format!("{:02}", self.month)),
                Some('d') => out.push_str(&format!("{:02}", self.day)),
                Some('H') => out.push_str(&format!("{:02}", self.hour)),
                Some('M') => out.push_str(&format!("{:02}", self.minute)),
                Some('S') => out.push_str(&format!("{:02}", self.second)),
                Some('I') => out.push_str(&format!("{:02}", if self.hour % 12 == 0 { 12 } else { self.hour % 12 })),
                Some('p') => out.push_str(if self.hour < 12 { "AM" } else { "PM" }),
                Some('a') => out.push_str(DAYS[self.weekday as usize % 7]),
                Some('%') => out.push('%'),
                Some('.') if chars.peek() == Some(&'3') => {
                    chars.next();
                    if chars.peek() == Some(&'f') {
                        chars.next();
                        out.push_str(&format!(".{:03}", self.milli));
                    } else {
                        out.push_str("%.3");
                    }
                }
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        }
        out
    }
}

/// (year, month, day) of a day counted from 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + i64::from(m <= 2)) as i32, m as u32, d as u32)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(windows)]
mod os {
    use super::LocalTime;

    #[repr(C)]
    #[derive(Default)]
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

    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToSystemTime(file_time: *const u64, system_time: *mut SystemTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(zone: *const u8, utc: *const SystemTime, local: *mut SystemTime) -> i32;
    }

    pub fn local(unix_ms: i64) -> Option<LocalTime> {
        // FILETIME: 100 ns units since 1601-01-01.
        let ft = u64::try_from(unix_ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?).ok()?;
        let mut utc = SystemTime::default();
        let mut loc = SystemTime::default();
        unsafe {
            if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0 {
                return None;
            }
        }
        Some(LocalTime {
            unix_ms,
            year: loc.year as i32,
            month: loc.month as u32,
            day: loc.day as u32,
            hour: loc.hour as u32,
            minute: loc.minute as u32,
            second: loc.second as u32,
            milli: loc.milliseconds as u32,
            // Windows counts from Sunday.
            weekday: (loc.day_of_week as u32 + 6) % 7,
        })
    }
}

#[cfg(not(windows))]
mod os {
    pub fn local(_unix_ms: i64) -> Option<super::LocalTime> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_on_gives_the_same_as_asking_anew() {
        let start = 1_767_193_199_400;
        let mut t = LocalTime::at_unix_ms(start);
        // Within the second, over its end, far ahead, and back (the clock was set).
        for ms in [start + 1, start + 599, start + 600, start + 86_400_000, start - 1, -1500, -1400] {
            t.move_to(ms);
            assert_eq!(format!("{t:?}"), format!("{:?}", LocalTime::at_unix_ms(ms)));
        }
    }

    #[test]
    fn calendar_and_format() {
        let t = LocalTime::fixed(2026, 12, 17, 21, 30, 5);
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (2026, 12, 17, 21, 30, 5));
        // 2026-12-17 is a Thursday.
        assert_eq!(t.weekday, 3);
        assert_eq!(t.format("%Y%m%d-%H%M%S"), "20261217-213005");
        assert_eq!(t.format("%I:%M %p %a %%"), "09:30 PM Thu %");
        assert_eq!(LocalTime::utc(t.unix_ms + 7).format("%H:%M:%S%.3f"), "21:30:05.007");
        assert_eq!(LocalTime::utc(0).format("%Y-%m-%d"), "1970-01-01");
        assert_eq!(LocalTime::fixed(2024, 2, 29, 0, 0, 0).format("%m/%d"), "02/29");
        for d in [-1000i64, 0, 59, 60, 365 * 400, 20_000] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
    }

    #[test]
    fn twelve_hour_clock_and_meridiem_boundaries() {
        let cases = [
            (0, 0, "00:00 12:00 AM"),
            (1, 5, "01:05 01:05 AM"),
            (11, 59, "11:59 11:59 AM"),
            (12, 0, "12:00 12:00 PM"),
            (13, 0, "13:00 01:00 PM"),
            (23, 59, "23:59 11:59 PM"),
        ];
        for (h, m, expected) in cases {
            let t = LocalTime::fixed(2026, 6, 1, h, m, 0);
            assert_eq!(t.format("%H:%M %I:%M %p"), expected);
        }
    }

    #[test]
    fn format_keeps_unknown_and_partial_specifiers() {
        let t = LocalTime::utc(LocalTime::fixed(2026, 12, 17, 9, 5, 3).unix_ms + 42);
        assert_eq!(t.format("abc%"), "abc%");
        assert_eq!(t.format("%Q %z"), "%Q %z");
        assert_eq!(t.format("%.3"), "%.3");
        assert_eq!(t.format("%.3x"), "%.3x");
        assert_eq!(t.format("%.3%H"), "%.309");
        assert_eq!(t.format("%.4f"), "%.4f");
        assert_eq!(t.format("%%Y %%.3f"), "%Y %.3f");
    }

    #[test]
    fn pre_epoch_timestamps_and_full_weekday_cycle() {
        let before = LocalTime::utc(-1);
        assert_eq!(
            (before.year, before.month, before.day, before.hour, before.minute, before.second, before.milli, before.weekday),
            (1969, 12, 31, 23, 59, 59, 999, 2)
        );
        assert_eq!(before.format("%Y-%m-%d %H:%M:%S%.3f %a"), "1969-12-31 23:59:59.999 Wed");
        assert_eq!(LocalTime::utc(-86_400_000).format("%Y-%m-%d %H:%M:%S%.3f %a"), "1969-12-31 00:00:00.000 Wed");

        let expected = [(3, "Thu"), (4, "Fri"), (5, "Sat"), (6, "Sun"), (0, "Mon"), (1, "Tue"), (2, "Wed")];
        for (i, (wd, name)) in expected.into_iter().enumerate() {
            let t = LocalTime::utc(i as i64 * 86_400_000);
            assert_eq!((t.weekday, t.format("%a").as_str()), (wd, name));
        }
    }

    #[test]
    fn gregorian_century_leap_year_boundaries() {
        const DAY_MS: i64 = 86_400_000;
        let feb28_1900 = LocalTime::fixed(1900, 2, 28, 12, 0, 0);
        assert_eq!(LocalTime::utc(feb28_1900.unix_ms + DAY_MS).format("%Y-%m-%d"), "1900-03-01");

        let feb28_2000 = LocalTime::fixed(2000, 2, 28, 12, 0, 0);
        assert_eq!(LocalTime::utc(feb28_2000.unix_ms + DAY_MS).format("%Y-%m-%d"), "2000-02-29");
        assert_eq!(LocalTime::utc(feb28_2000.unix_ms + 2 * DAY_MS).format("%Y-%m-%d"), "2000-03-01");

        let feb28_2100 = LocalTime::fixed(2100, 2, 28, 12, 0, 0);
        assert_eq!(LocalTime::utc(feb28_2100.unix_ms + DAY_MS).format("%Y-%m-%d"), "2100-03-01");
    }
}

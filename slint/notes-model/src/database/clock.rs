//! Dates as `YYYYMMDD` numbers, and times on the user's clock.

use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

/// Minutes that the user's clock is ahead of UTC.
static OFFSET: AtomicI32 = AtomicI32::new(0);

/// Minutes that the user's clock is ahead of UTC. The app says so when it starts.
pub fn set_offset(minutes: i32) {
    OFFSET.store(minutes.clamp(-1440, 1440), Ordering::Relaxed);
}

/// Milliseconds since 1970, UTC.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(0)
}

pub fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01. The well-known calculation by Howard Hinnant.
fn day_number(date: i32) -> i64 {
    let (year, month, day) = (date / 10_000, date / 100 % 100, date % 100);
    let year = i64::from(if month <= 2 { year - 1 } else { year });
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = i64::from((153 * ((month + 9) % 12) + 2) / 5 + day - 1);
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn from_day_number(days: i64) -> i32 {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    (year * 10_000 + month * 100 + day) as i32
}

/// A real date, some days later or earlier.
pub fn add_days(date: i32, days: i32) -> i32 {
    from_day_number(day_number(date) + i64::from(days))
}

/// Days from `from` to `to`.
pub fn days_between(from: i32, to: i32) -> i64 {
    day_number(to) - day_number(from)
}

/// Monday is 0.
pub fn weekday(date: i32) -> i32 {
    (day_number(date) + 3).rem_euclid(7) as i32
}

pub fn offset() -> i64 {
    i64::from(OFFSET.load(Ordering::Relaxed))
}

fn local_minutes(time: i64) -> i64 {
    time.div_euclid(60_000) + i64::from(OFFSET.load(Ordering::Relaxed))
}

/// The day of a time on the user's clock, or 0 for no time.
pub fn date_of(time: i64) -> i32 {
    // Up to the year 9999. A page file can say anything.
    if !(1..253_402_214_400_000).contains(&time) {
        return 0;
    }
    from_day_number(local_minutes(time).div_euclid(1440))
}

/// `2026-12-26 14:05`
pub fn show(time: i64) -> String {
    let date = date_of(time);
    if date == 0 {
        return String::new();
    }
    let minutes = local_minutes(time).rem_euclid(1440);
    format!("{} {:02}:{:02}", super::format_date(date), minutes / 60, minutes % 60)
}

/// The day and the minute of the day on the user's clock.
pub fn day_and_minute(time: i64) -> (i32, i32) {
    (date_of(time), local_minutes(time).rem_euclid(1440) as i32)
}

/// The week of the year as ISO 8601 counts it: week 1 has the first Thursday.
pub fn week_number(date: i32) -> i32 {
    let thursday = add_days(date, 3 - weekday(date));
    (days_between(thursday / 10_000 * 10_000 + 101, thursday) / 7) as i32 + 1
}

pub fn today() -> i32 {
    date_of(now())
}

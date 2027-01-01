//! Syncing for the notes app: see DESIGN.md. No screen code and nothing of one system only.

#[cfg(not(target_family = "wasm"))]
pub mod client;
#[cfg(not(target_family = "wasm"))]
pub mod engine;
pub mod files;
#[cfg(not(target_family = "wasm"))]
pub mod folder;
mod keyed;
pub mod merge;
mod order;
pub mod plain;
pub mod proto;
pub mod text;

pub use notes_model::library::{is_uid, new_uid};
pub use proto::{Key, Kind};

/// A random whole number below a billion, for the ids inside a database.
pub fn random_number() -> i64 {
    let part = u64::from_str_radix(&new_uid()[..15], 16).unwrap_or(0);
    (part % 999_999_999) as i64 + 1
}

/// Seconds since 1970 as "2026-12-26 17:05", UTC.
pub fn when(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let left = seconds.rem_euclid(86_400);
    // The common way to turn a count of days into a date: years that start in March, in groups
    // of 400.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day = shifted.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let in_year = day - (365 * year + year / 4 - year / 100);
    let part = (5 * in_year + 2) / 153;
    let month = if part < 10 { part + 3 } else { part - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let date = in_year - (153 * part + 2) / 5 + 1;
    format!("{year:04}-{month:02}-{date:02} {:02}:{:02}", left / 3600, left / 60 % 60)
}

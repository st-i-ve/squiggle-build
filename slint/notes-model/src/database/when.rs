//! What a date cell holds: a day, perhaps a time, an end and a reminder.
//!
//! A day alone is stored as `"2026-12-26"`. With more it is an object:
//! `{ "date": "2026-12-26", "time": "14:05", "end": "2026-12-28", "end-time": "16:00", "remind": 30 }`,
//! where `remind` is in minutes before. Without a time, a reminder counts from 9 in the morning.

use serde_json::{Map, Value, json};

use super::{clock, format_date, parse_date};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct When {
    /// `YYYYMMDD`
    pub day: i32,
    /// Minutes since midnight.
    pub time: Option<i32>,
    /// 0: there is none.
    pub end: i32,
    pub end_time: Option<i32>,
    pub remind: Option<i32>,
    rest: Map<String, Value>,
}

/// `14:05`, `9:30`, `2:05 pm` or `7pm`, in minutes since midnight.
pub fn parse_time(text: &str) -> Option<i32> {
    let text = text.trim().to_lowercase();
    let (digits, half) = match (text.strip_suffix("am"), text.strip_suffix("pm")) {
        (Some(rest), _) => (rest.trim(), Some(0)),
        (_, Some(rest)) => (rest.trim(), Some(12)),
        _ => (text.as_str(), None),
    };
    let (hour, minute) = match digits.split_once(':') {
        // Seconds, as other programs write them, are left out.
        Some((hour, rest)) => (hour, rest.split(':').next().unwrap_or("")),
        None if half.is_some() => (digits, "0"),
        None => return None,
    };
    let (hour, minute) = (hour.parse::<i32>().ok()?, minute.parse::<i32>().ok()?);
    let hour = match half {
        Some(half) if (1..=12).contains(&hour) => hour % 12 + half,
        Some(_) => return None,
        None => hour,
    };
    ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some(hour * 60 + minute)
}

pub fn show_time(minutes: i32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

impl When {
    pub fn on(day: i32) -> When {
        When { day, ..When::default() }
    }

    pub fn read(value: &Value) -> Option<When> {
        if let Value::String(text) = value {
            return parse_date(text).map(When::on);
        }
        let mut rest = value.as_object()?.clone();
        let mut take = |key: &str| match rest.remove(key) {
            Some(Value::String(text)) => text,
            _ => String::new(),
        };
        let day = parse_date(&take("date"))?;
        let end = parse_date(&take("end")).filter(|end| *end >= day).unwrap_or(0);
        let (time, end_time) = (parse_time(&take("time")), parse_time(&take("end-time")));
        let remind = rest.remove("remind").and_then(|n| n.as_i64()).and_then(|n| i32::try_from(n).ok());
        Some(When { day, time, end, end_time, remind, rest })
    }

    pub fn to_value(&self) -> Value {
        let mut map = self.rest.clone();
        if self.end > 0 {
            map.insert("end".into(), json!(format_date(self.end)));
        }
        for (key, time) in [("time", self.time), ("end-time", self.end_time)] {
            if let Some(time) = time {
                map.insert(key.into(), json!(show_time(time)));
            }
        }
        if let Some(remind) = self.remind {
            map.insert("remind".into(), json!(remind));
        }
        if map.is_empty() {
            return json!(format_date(self.day));
        }
        map.insert("date".into(), json!(format_date(self.day)));
        Value::Object(map)
    }

    /// As an object even if it is only a day, to tell it from text.
    pub fn to_value_full(&self) -> Value {
        match self.to_value() {
            Value::String(day) => json!({ "date": day }),
            other => other,
        }
    }

    /// The last day, which may be the only one.
    pub fn last(&self) -> i32 {
        self.end.max(self.day)
    }

    /// `2026-12-26 14:05 → 2026-12-28`
    pub fn text(&self) -> String {
        self.written(format_date, show_time)
    }

    pub fn written(&self, day: impl Fn(i32) -> String, time: impl Fn(i32) -> String) -> String {
        let mut out = day(self.day);
        if let Some(minutes) = self.time {
            out = format!("{out} {}", time(minutes));
        }
        match (self.end > 0 && self.end != self.day, self.end_time) {
            (true, Some(minutes)) => format!("{out} → {} {}", day(self.end), time(minutes)),
            (true, None) => format!("{out} → {}", day(self.end)),
            (false, Some(minutes)) if self.time.is_some() => format!("{out} → {}", time(minutes)),
            _ => out,
        }
    }

    pub fn parse(text: &str) -> Option<When> {
        let (from, to) = text.split_once('→').or_else(|| text.split_once(" to ")).unwrap_or((text, ""));
        let part = |text: &str| -> Option<(i32, Option<i32>)> {
            let text = text.trim();
            match text.split_once([' ', 'T']) {
                Some((day, time)) => Some((parse_date(day)?, Some(parse_time(time)?))),
                None => Some((parse_date(text)?, None)),
            }
        };
        let (day, time) = part(from)?;
        let mut when = When { day, time, ..When::default() };
        let to = to.trim();
        if let Some(time) = parse_time(to) {
            when.end_time = Some(time);
        } else if !to.is_empty() {
            (when.end, when.end_time) = part(to)?;
            if when.end < day {
                return None;
            }
        }
        Some(when)
    }

    /// When to remind, in milliseconds since 1970, UTC.
    pub fn reminder(&self) -> Option<i64> {
        let before = i64::from(self.remind?);
        let minutes = clock::days_between(1970_01_01, self.day) * 1440
            + i64::from(self.time.unwrap_or(540))
            - before;
        Some((minutes - clock::offset()) * 60_000)
    }
}

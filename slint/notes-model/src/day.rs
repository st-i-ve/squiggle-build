//! Days of the calendar, for the journal. No time zones: "today" comes from Windows.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub year: i32,
    /// 1 to 12.
    pub month: i32,
    pub day: i32,
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
const WEEKDAYS: [&str; 7] =
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl Day {
    pub fn new(year: i32, month: i32, day: i32) -> Option<Day> {
        let known = (1..=12).contains(&month) && (1..=9999).contains(&year);
        (known && (1..=crate::database::days_in_month(year, month)).contains(&day))
            .then_some(Day { year, month, day })
    }

    /// `YYYY-MM-DD`, as in page files.
    pub fn parse(text: &str) -> Option<Day> {
        let mut parts = text.trim().split('-').map(|part| part.parse::<i32>().ok());
        let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
        if parts.next().is_some() { None } else { Day::new(year, month, day) }
    }

    /// Days since 1 January 1970, by Howard Hinnant's well-known method.
    pub fn number(self) -> i64 {
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let month = (i64::from(self.month) + 9) % 12;
        let of_year = (153 * month + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
    }

    pub fn from_number(number: i64) -> Day {
        let number = number + 719_468;
        let era = number.div_euclid(146_097);
        let of_era = number.rem_euclid(146_097);
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let month = (5 * of_year + 2) / 153;
        let day = (of_year - (153 * month + 2) / 5 + 1) as i32;
        let month = if month < 10 { month + 3 } else { month - 9 } as i32;
        Day { year: (year + era * 400) as i32 + i32::from(month <= 2), month, day }
    }

    pub fn plus(self, days: i64) -> Day {
        Day::from_number(self.number() + days)
    }

    /// The same day some months later or earlier, or the last one of a shorter month.
    pub fn plus_months(self, months: i32) -> Day {
        let at = self.year * 12 + self.month - 1 + months;
        let (year, month) = (at.div_euclid(12).clamp(1, 9999), at.rem_euclid(12) + 1);
        let last = crate::database::days_in_month(year, month);
        Day { year, month, day: self.day.min(last) }
    }

    /// 0 is Monday.
    pub fn weekday(self) -> usize {
        (self.number() + 3).rem_euclid(7) as usize
    }

    /// "Saturday 26 December 2026"
    pub fn title(self) -> String {
        format!("{} {}", WEEKDAYS[self.weekday()], self.short())
    }

    /// "26 December 2026"
    pub fn short(self) -> String {
        format!("{} {}", self.day, self.month_title())
    }

    /// "December 2026"
    pub fn month_title(self) -> String {
        format!("{} {}", MONTHS[self.month as usize - 1], self.year)
    }

    /// Six weeks that hold the whole month. `monday`: the week starts on Monday, not Sunday.
    pub fn month_grid(self, monday: bool) -> Vec<Day> {
        let first = Day { day: 1, ..self };
        let before = if monday { first.weekday() } else { (first.weekday() + 1) % 7 };
        (0..42).map(|i| first.plus(i - before as i64)).collect()
    }
}

/// `YYYY-MM-DD`
impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

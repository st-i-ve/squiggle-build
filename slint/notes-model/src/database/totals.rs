//! What the line under a table works out for a column.

use std::collections::HashSet;

use super::{Database, Kind, Property, clock, show_number};

macro_rules! totals {
    ($($total:ident $name:literal $label:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Total { $($total),* }

        impl Total {
            pub fn name(self) -> &'static str { match self { $(Total::$total => $name),* } }
            pub fn label(self) -> &'static str { match self { $(Total::$total => $label),* } }
            pub(super) fn from_name(name: &str) -> Option<Total> {
                match name { $($name => Some(Total::$total),)* _ => None }
            }
        }
    };
}

totals! {
    Count "count" "Count",
    Filled "filled" "Filled",
    Blank "empty" "Empty",
    Unique "unique" "Unique",
    Sum "sum" "Sum",
    Average "average" "Average",
    Median "median" "Median",
    Min "min" "Min",
    Max "max" "Max",
    Range "range" "Range",
    Ticked "percent-ticked" "Ticked",
}

impl Total {
    /// What makes sense for a type, in the order of the menu.
    pub fn of(kind: Kind) -> &'static [Total] {
        use Total::*;
        match kind {
            Kind::Number | Kind::Progress | Kind::Formula | Kind::Rollup => {
                &[Count, Filled, Blank, Unique, Sum, Average, Median, Min, Max, Range]
            }
            Kind::Date | Kind::Created | Kind::Edited => {
                &[Count, Filled, Blank, Unique, Min, Max, Range]
            }
            Kind::Check => &[Count, Ticked],
            _ => &[Count, Filled, Blank, Unique],
        }
    }
}

/// Without the last digits, which are only noise from adding fractions.
fn rounded(number: f64) -> String {
    show_number((number * 1e6).round() / 1e6)
}

impl Database {
    /// For the rows at these places. Empty if there is nothing to work with.
    pub fn total(&self, property: &Property, total: Total, rows: &[usize]) -> String {
        let filled = || rows.iter().filter(|at| !self.rows[**at].is_empty(property)).count();
        let of_all = |count: usize| {
            let part = if rows.is_empty() { 0.0 } else { count as f64 * 100.0 / rows.len() as f64 };
            format!("{}%", part.round())
        };
        match total {
            Total::Count => return rows.len().to_string(),
            Total::Filled => return filled().to_string(),
            Total::Blank => return (rows.len() - filled()).to_string(),
            Total::Ticked => return of_all(filled()),
            Total::Unique => {
                let texts: HashSet<String> =
                    rows.iter().map(|at| self.rows[*at].text(property)).collect();
                return texts.iter().filter(|text| !text.is_empty()).count().to_string();
            }
            _ => {}
        }
        if property.kind.is_date() {
            let dates = || rows.iter().map(|at| self.rows[*at].date(property)).filter(|d| *d > 0);
            let (Some(min), Some(max)) = (dates().min(), dates().max()) else {
                return String::new();
            };
            return match total {
                Total::Min => super::format_date(min),
                Total::Max => super::format_date(max),
                Total::Range => match clock::days_between(min, max) {
                    1 => "1 day".to_string(),
                    days => format!("{days} days"),
                },
                _ => String::new(),
            };
        }
        let Some(answer) = self.total_of(property, total, rows) else { return String::new() };
        let sign = if property.kind == Kind::Progress { "%" } else { "" };
        format!("{}{sign}", rounded(answer))
    }

    /// The sum, average and so on of a number. `None` without any.
    pub(super) fn total_of(&self, property: &Property, total: Total, rows: &[usize]) -> Option<f64> {
        let mut numbers: Vec<f64> =
            rows.iter().filter_map(|at| self.rows[*at].number(property)).collect();
        if numbers.is_empty() {
            return None;
        }
        numbers.sort_by(f64::total_cmp);
        let count = numbers.len();
        let (min, max) = (numbers[0], numbers[count - 1]);
        let sum: f64 = numbers.iter().sum();
        Some(match total {
            Total::Sum => sum,
            Total::Average => sum / count as f64,
            Total::Median => f64::midpoint(numbers[(count - 1) / 2], numbers[count / 2]),
            Total::Min => min,
            Total::Max => max,
            _ => max - min,
        })
    }
}

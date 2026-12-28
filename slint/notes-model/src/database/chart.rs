//! The chart view: what is counted or added up for each group, and the numbers beside the lines.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{Database, Group, Kind, Total, clock, number};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Columns that stand next to each other.
    Columns,
    /// Bars from left to right, with room for long names.
    Bars,
    Line,
    Donut,
    /// One number, for all rows.
    Number,
}

const SHAPES: [(Shape, &str); 5] = [
    (Shape::Columns, "columns"),
    (Shape::Bars, "bars"),
    (Shape::Line, "line"),
    (Shape::Donut, "donut"),
    (Shape::Number, "number"),
];

/// What can be worked out from a number, in the order of the menu.
pub const TOTALS: [Total; 5] =
    [Total::Sum, Total::Average, Total::Median, Total::Min, Total::Max];

/// More than these cannot be told apart. The smallest ones become one.
const MOST: usize = 60;
const MOST_SLICES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chart {
    pub shape: Shape,
    /// The number that is shown. 0: how many rows there are.
    pub of: i32,
    pub total: Total,
}

/// One group of the chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub id: i32,
    pub name: String,
    /// The colour of the option. 0: none.
    pub tint: i32,
    /// `None` if no row has a number.
    pub value: Option<f64>,
    pub rows: usize,
}

impl Chart {
    pub(super) fn read(rest: &Map<String, Value>) -> Chart {
        let field = rest.get("chart").cloned().unwrap_or_default();
        let shape = SHAPES.iter().find(|(_, name)| field["shape"] == *name);
        let total = TOTALS.into_iter().find(|total| field["total"] == total.name());
        Chart {
            shape: shape.map_or(Shape::Columns, |(shape, _)| *shape),
            of: number(field.get("of")),
            total: total.unwrap_or(Total::Sum),
        }
    }

    pub(super) fn to_value(self) -> Value {
        let shape = SHAPES[self.shape as usize].1;
        json!({ "shape": shape, "of": self.of, "total": self.total.name() })
    }

    pub(super) fn set_shape(&mut self, number: i32) -> Option<()> {
        self.shape = SHAPES.get(usize::try_from(number).ok()?)?.0;
        Some(())
    }
}

impl Database {
    pub fn chart(&self) -> Chart {
        let chart = Chart::read(&self.view().rest);
        // The number may have been deleted, or be a text by now.
        let known = self.property(chart.of).is_some_and(|p| p.kind.can_add());
        Chart { of: if known { chart.of } else { 0 }, ..chart }
    }

    /// The groups of the chart with their values. `shown` comes from `shown_rows`.
    pub fn chart_points(&self, shown: &[usize]) -> Vec<Point> {
        let chart = self.chart();
        let groups = match chart.shape {
            Shape::Number => {
                vec![Group { id: 0, name: String::new(), tint: 0, rows: shown.to_vec() }]
            }
            _ => self.chart_groups(shown),
        };
        let point = |group: &Group| Point {
            id: group.id,
            name: group.name.clone(),
            tint: group.tint,
            value: self.chart_value(chart, &group.rows),
            rows: group.rows.len(),
        };
        let mut points: Vec<Point> = groups.iter().map(point).collect();
        if chart.shape == Shape::Donut {
            // A part of a whole cannot be less than nothing.
            points.retain(|point| point.value.is_some_and(|value| value > 0.0));
        }
        let most = if chart.shape == Shape::Donut { MOST_SLICES } else { MOST };
        if points.len() <= most || chart.shape == Shape::Line {
            return points;
        }
        let mut order: Vec<&Point> = points.iter().collect();
        order.sort_by(|a, b| b.value.unwrap_or(0.0).total_cmp(&a.value.unwrap_or(0.0)));
        let small: Vec<i32> = order[most - 1..].iter().map(|point| point.id).collect();
        let mut rows: Vec<usize> =
            groups.iter().filter(|g| small.contains(&g.id)).flat_map(|g| g.rows.clone()).collect();
        rows.sort_unstable();
        rows.dedup();
        points.retain(|point| !small.contains(&point.id));
        let name = "Other".to_string();
        points.push(point(&Group { id: -1, name, tint: 1, rows }));
        points
    }

    fn chart_groups(&self, shown: &[usize]) -> Vec<Group> {
        match self.group_property() {
            Some(property) if property.kind.is_date() => {
                // By month, with the months in between that have nothing.
                let mut months: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
                for at in shown {
                    let date = self.rows[*at].date(property);
                    if date > 0 {
                        months.entry(date / 10_000 * 12 + date / 100 % 100 - 1).or_default().push(*at);
                    }
                }
                let ends = months.keys().next().copied().zip(months.keys().last().copied());
                if let Some((first, last)) = ends.filter(|(first, last)| last - first < 240) {
                    for month in first..last {
                        months.entry(month).or_default();
                    }
                }
                let name = |month: i32| {
                    let name = clock::MONTHS[month.rem_euclid(12) as usize];
                    format!("{} {}", &name[..3], month.div_euclid(12))
                };
                let group = |(id, rows)| Group { id, name: name(id), tint: 0, rows };
                months.into_iter().map(group).collect()
            }
            Some(property) => {
                let mut groups = self.groups_of(shown.to_vec());
                if property.kind.is_number() {
                    let value = |group: &Group| {
                        group.rows.first().and_then(|at| self.rows[*at].number(property))
                    };
                    groups.sort_by(|a, b| {
                        let last = f64::INFINITY;
                        value(a).unwrap_or(last).total_cmp(&value(b).unwrap_or(last))
                    });
                }
                groups
            }
            None => self.groups_of(shown.to_vec()),
        }
    }

    fn chart_value(&self, chart: Chart, rows: &[usize]) -> Option<f64> {
        match self.property(chart.of) {
            Some(property) if chart.of > 0 => self.total_of(property, chart.total, rows),
            _ => Some(rows.len() as f64),
        }
    }

    /// The same for all rows together, as the middle of a donut says it.
    pub fn chart_points_whole(&self, shown: &[usize]) -> Option<f64> {
        self.chart_value(self.chart(), shown)
    }

    /// What the chart shows, in words.
    pub fn chart_title(&self) -> String {
        let chart = self.chart();
        let what = match self.property(chart.of) {
            Some(property) if chart.of > 0 => format!("{} of {}", chart.total.label(), property.name),
            _ => "Number of rows".to_string(),
        };
        match self.group_property().filter(|_| chart.shape != Shape::Number) {
            Some(by) if by.kind.is_date() => format!("{what} by month of {}", by.name),
            Some(by) => format!("{what} by {}", by.name),
            None => what,
        }
    }

    pub(super) fn guess_chart_group(&self) -> Option<&super::Property> {
        let of = |kind| self.properties.iter().find(|p| p.kind == kind);
        [Kind::Status, Kind::Select, Kind::Multi, Kind::Person, Kind::Check, Kind::Date, Kind::Created].into_iter().find_map(of)
    }
}

/// Round numbers from below the least value to above the greatest one, never without 0.
pub fn ticks(least: f64, most: f64, whole: bool) -> Vec<f64> {
    let (least, most) = (least.min(0.0), most.max(0.0));
    let span = if most > least { most - least } else { 1.0 };
    let rough = span / 4.0;
    let unit = 10f64.powf(rough.log10().floor());
    let mut step = unit * [1.0, 2.0, 5.0, 10.0].into_iter().find(|by| unit * by >= rough * 0.999).unwrap_or(10.0);
    if whole {
        step = step.max(1.0);
    }
    let (from, to) = ((least / step).floor() as i64, ((most / step).ceil() as i64).max(1));
    (from..=to).map(|at| at as f64 * step).collect()
}

/// "1,234.5"; at most two digits behind the point.
pub fn said(number: f64) -> String {
    let plain = ((number * 100.0).round() / 100.0 + 0.0).abs().to_string();
    let (whole, part) = plain.split_once('.').map_or((plain.as_str(), None), |(w, p)| (w, Some(p)));
    let mut out = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(part) = part {
        out.push('.');
        out.push_str(part);
    }
    if number < 0.0 && plain != "0" { format!("-{out}") } else { out }
}

/// For the numbers beside the lines: in thousands or millions when they are large.
pub fn said_short(number: f64, most: f64) -> String {
    match most.abs() {
        most if most >= 1e9 => format!("{}B", said(number / 1e9)),
        most if most >= 1e6 => format!("{}M", said(number / 1e6)),
        most if most >= 1e4 => format!("{}K", said(number / 1e3)),
        _ => said(number),
    }
}

//! Places everything in the chart view of a database. ui/database-chart.slint draws it.

use std::fmt::Write;

use notes_model::database::Database;
use notes_model::database::chart::{Point, Shape, said, said_short, ticks};

use crate::table::sync;
use crate::ui::{ChartMark, ChartTick, ChartView};

/// The title, and the room above the highest value for its number.
const TOP: f32 = 56.0;
/// Of columns and lines.
const PLOT: f32 = 240.0;
/// The names below them.
const NAMES: f32 = 34.0;
const THICK: f32 = 24.0;
const LINE: f32 = 32.0;
/// About one digit of the small numbers.
const DIGIT: f32 = 6.6;
const DONUT: f32 = 240.0;

/// The colours of options, as places in `ChartColors`: gray, red, orange and so on.
const OF_TINT: [i32; 8] = [8, 7, 1, 3, 5, 2, 0, 6];

fn color(point: &Point, place: usize, one_color: bool) -> i32 {
    match usize::try_from(point.tint).ok().and_then(|tint| tint.checked_sub(1)) {
        Some(tint) => OF_TINT.get(tint).copied().unwrap_or(8),
        None if one_color => 0,
        None => (place % 8) as i32,
    }
}

pub fn lay_out(db: &Database, shown: &[usize], width: f32, old: &ChartView) -> (ChartView, f32) {
    let chart = db.chart();
    let points = db.chart_points(shown);
    let mut out = old.clone();
    out.shape = chart.shape as i32;
    out.of = chart.of;
    out.total = chart.total.name().into();
    out.title = db.chart_title().into();
    out.whole = "".into();
    let counts = chart.of == 0;
    let value_of = |point: &Point| point.value.unwrap_or(0.0);
    let least = points.iter().map(value_of).fold(0.0, f64::min);
    let most = points.iter().map(value_of).fold(0.0, f64::max);
    let steps = ticks(least, most, counts);
    let (from, to) = (steps[0], steps[steps.len() - 1]);
    let tick_name = |step: f64| said_short(step, from.abs().max(to));
    // How far along a value is, from the lowest line to the highest one.
    let part = |value: f64| ((value - from) / (to - from)) as f32;
    let blank = |point: &Point, place: usize, one_color: bool| ChartMark {
        name: point.name.as_str().into(),
        value: point.value.map(said).unwrap_or_default().into(),
        color: color(point, place, one_color),
        below: value_of(point) < 0.0,
        ..ChartMark::default()
    };

    let mut marks: Vec<ChartMark> = Vec::new();
    let mut lines: Vec<ChartTick> = Vec::new();
    let height;
    match chart.shape {
        Shape::Columns | Shape::Line => {
            let widest = steps.iter().map(|step| tick_name(*step).chars().count()).max();
            out.left = (widest.unwrap_or(1) as f32 * DIGIT + 12.0).round();
            out.right = width;
            (out.top, out.bottom) = (TOP, TOP + PLOT);
            let y = |value: f64| (TOP + PLOT * (1.0 - part(value))).round();
            lines.extend(steps.iter().map(|s| ChartTick { at: y(*s), label: tick_name(*s).into() }));
            height = TOP + PLOT + NAMES;

            let slot = (width - out.left) / points.len().max(1) as f32;
            let line = chart.shape == Shape::Line;
            // Names that would run into each other are left out evenly.
            let longest = points.iter().map(|p| p.name.chars().count()).max().unwrap_or(0) as f32;
            let need = if line { 74.0 } else { (longest * DIGIT + 8.0).min(58.0) };
            let every = (need / slot).ceil().max(1.0) as usize;
            let highest = points.iter().map(value_of).fold(f64::MIN, f64::max);
            let first_high = points.iter().position(|point| value_of(point) == highest);
            for (i, point) in points.iter().enumerate() {
                let mut mark = blank(point, i, true);
                mark.area_x = out.left + i as f32 * slot;
                mark.area_w = slot;
                mark.named = i % every == 0;
                let value = value_of(point);
                if line {
                    mark.x = mark.area_x + slot / 2.0;
                    mark.y = y(value);
                    // The highest point and the last one say enough.
                    mark.said = point.value.is_some()
                        && (Some(i) == first_high
                            || (i + 1 == points.len()
                                && first_high.is_none_or(|high| (i - high) as f32 * slot > 80.0)));
                } else {
                    mark.w = THICK.min((slot - 2.0).max(1.0));
                    mark.x = (mark.area_x + (slot - mark.w) / 2.0).round();
                    mark.y = y(value.max(0.0));
                    mark.h = y(value.min(0.0)) - mark.y;
                    let room = mark.value.chars().count() as f32 * 7.2 + 4.0;
                    mark.said = point.value.is_some() && room <= slot;
                }
                marks.push(mark);
            }
            let (mut path, mut wash) = (String::new(), String::new());
            if line {
                // A point without a number leaves a hole in the line.
                let with_value: Vec<bool> = points.iter().map(|p| p.value.is_some()).collect();
                let mut at = 0;
                while at < marks.len() {
                    if !with_value[at] {
                        at += 1;
                        continue;
                    }
                    let end = (at..marks.len()).find(|i| !with_value[*i]).unwrap_or(marks.len());
                    let zero = y(0.0);
                    let _ = write!(wash, "M {} {zero} ", marks[at].x);
                    for (i, mark) in marks[at..end].iter().enumerate() {
                        let _ = write!(path, "{} {} {} ", if i == 0 { 'M' } else { 'L' }, mark.x, mark.y);
                        let _ = write!(wash, "L {} {} ", mark.x, mark.y);
                    }
                    let _ = write!(wash, "L {} {zero} Z ", marks[end - 1].x);
                    at = end;
                }
            }
            (out.line, out.wash) = (path.into(), wash.into());
        }
        Shape::Bars => {
            let longest = points.iter().map(|p| p.name.chars().count()).max().unwrap_or(0) as f32;
            out.left = (longest * DIGIT + 14.0).clamp(40.0, width * 0.32).round();
            // Room for the value behind the longest one, and in front of one below 0.
            let start = out.left + if from < 0.0 { 70.0 } else { 0.0 };
            out.right = (width - 70.0).max(start + 40.0);
            out.top = 36.0;
            out.bottom = out.top + points.len() as f32 * LINE;
            let room = out.right - start;
            let x = |value: f64| (start + room * part(value)).round();
            lines.extend(steps.iter().map(|s| ChartTick { at: x(*s), label: tick_name(*s).into() }));
            for (i, point) in points.iter().enumerate() {
                let mut mark = blank(point, i, true);
                let value = value_of(point);
                mark.area_x = out.top + i as f32 * LINE;
                mark.area_w = LINE;
                mark.h = 20.0;
                mark.y = mark.area_x + (LINE - mark.h) / 2.0;
                mark.x = x(value.min(0.0));
                mark.w = x(value.max(0.0)) - mark.x;
                marks.push(mark);
            }
            height = out.bottom + NAMES;
        }
        Shape::Donut => {
            let sum: f64 = points.iter().map(value_of).sum();
            // Averages do not add up to anything.
            out.whole = db.chart_points_whole(shown).map(said).unwrap_or_default().into();
            out.left = DONUT + 32.0;
            out.right = width.min(out.left + 420.0).max(out.left + 200.0);
            let list = points.len() as f32 * 28.0;
            out.top = 40.0 + ((DONUT - list) / 2.0).max(0.0);
            let mut angle = 0.0;
            for (i, point) in points.iter().enumerate() {
                let part = value_of(point) / sum;
                let mut mark = blank(point, i, false);
                mark.path = slice(angle, angle + part).into();
                mark.share = share(part).into();
                angle += part;
                marks.push(mark);
            }
            height = 40.0 + DONUT.max(list) + 16.0;
        }
        Shape::Number => {
            let whole = points.first().and_then(|point| point.value);
            out.whole = whole.map_or("No numbers".to_string(), said).into();
            height = 104.0;
        }
    }
    out.height = height;
    out.marks = sync(Some(&old.marks), marks);
    out.ticks = sync(Some(&old.ticks), lines);
    (out, height)
}

fn share(part: f64) -> String {
    let percent = part * 100.0;
    if percent > 0.0 && percent < 1.0 { "<1%".into() } else { format!("{}%", percent.round()) }
}

/// A part of a ring, from and to in turns, clockwise from the top.
fn slice(from: f64, to: f64) -> String {
    const MIDDLE: f64 = DONUT as f64 / 2.0;
    const OUTER: f64 = 116.0;
    const INNER: f64 = 72.0;
    let at = |turn: f64, radius: f64| {
        let angle = (turn - 0.25) * std::f64::consts::TAU;
        format!("{:.3} {:.3}", MIDDLE + radius * angle.cos(), MIDDLE + radius * angle.sin())
    };
    // An arc cannot end where it starts, so a whole ring is drawn as two halves.
    let half = (from + to) / 2.0;
    format!(
        "M {} A {OUTER} {OUTER} 0 0 1 {} A {OUTER} {OUTER} 0 0 1 {} L {} A {INNER} {INNER} 0 0 0 {} A {INNER} {INNER} 0 0 0 {} Z",
        at(from, OUTER), at(half, OUTER), at(to, OUTER), at(to, INNER), at(half, INNER), at(from, INNER),
    )
}

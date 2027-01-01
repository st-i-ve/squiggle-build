//! The login page's background: rows of faint drawings, or of tiles if the user turned the
//! drawings off, lit from where the logo stands. From BlendFleet's core.

use std::fmt::Write;

/// a frame, 16 by 9, and the gap to the next
const W: f32 = 64.0;
const H: f32 = 36.0;
const GAP: f32 = 7.0;
/// How many frames take turns being rendered, and how many places each has.
const SPOTS: usize = 9;
/// Shades of light; one path each is much less to draw than a shape for every frame.
const SHADES: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Art {
    /// opacity 0..1 of the accent, and the frames that have it as one path in window pixels
    pub shades: Vec<(f32, String)>,
    /// where frames are worked on, one after another
    pub spots: Vec<(f32, f32)>,
    /// with drawings: the one at each of the spots, around 0,0. The spot is then its middle.
    pub drawn: Vec<String>,
}

/// One drawing on each line, made by tools/doodles.py: only M, L and C with places of their own.
const DRAWINGS: &str = include_str!("../../assets/doodles.txt");
/// Each has this much room, and every other row stands half a place further.
const CELL: (f32, f32) = (72.0, 64.0);

/// The same every time, 0..1.
fn chance(n: f32) -> f32 {
    let v = (n * 127.1).sin() * 43758.547;
    v - v.floor()
}

/// `width` and `height` of the window; the mark's middle and size.
pub fn art(width: f32, height: f32, cx: f32, cy: f32, mark: f32) -> Art {
    let cols = (width / (W + GAP)).ceil() as usize + 1;
    let rows = (height / (H + GAP)).ceil() as usize + 1;
    let left = (width - cols as f32 * (W + GAP) + GAP) / 2.0;
    let reach = (width.min(height) * 0.62).max(230.0);
    let words = cy + mark / 2.0;
    let mut shades = vec![String::new(); SHADES + 1];
    let mut near = vec![];
    for i in 0..cols * rows {
        let (x, y) = (left + (i % cols) as f32 * (W + GAP), (i / cols) as f32 * (H + GAP) - H / 2.0);
        let (dx, dy) = (x + W / 2.0 - cx, y + H / 2.0 - cy);
        // the light falls from the upper right, so that side of the sheet is the brighter
        let far = dx.hypot(dy * 1.05) / reach - (dx - dy) / (reach * 6.0);
        // from there down there are words over the sheet, so it is fainter
        let light = (-far * far).exp() * (0.45 + 0.55 * chance(i as f32 + 1.0)) * if y + H > words { 0.5 } else { 1.0 };
        let shade = (light * SHADES as f32).round() as usize;
        if shade > 0 {
            let _ = write!(shades[shade], "M{:.1} {:.1}h{}a5 5 0 0 1 5 5v{}a5 5 0 0 1 -5 5h-{}a5 5 0 0 1 -5 -5v-{}a5 5 0 0 1 5 -5z", x + 5.0, y, W - 10.0, H - 10.0, W - 10.0, H - 10.0);
        }
        // the ones that are worked on lie round the mark, not under it
        if dx.hypot(dy) > mark * 0.68 && light > 0.2 && y > 20.0 && y + H < words && x > 0.0 && x + W < width {
            near.push((x, y));
        }
    }
    near.sort_by(|a, b| chance(a.0 * 3.0 + a.1).total_cmp(&chance(b.0 * 3.0 + b.1)));
    near.truncate(SPOTS);
    let shades = shades.into_iter().enumerate().filter(|(_, d)| !d.is_empty()).map(|(i, d)| (i as f32 / SHADES as f32, d)).collect();
    Art { shades, spots: near, drawn: Vec::new() }
}

/// A drawing turned, made smaller or larger, and moved.
fn placed(drawing: &str, x: f32, y: f32, degrees: f32, scale: f32) -> String {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mut out = String::new();
    let mut first = None;
    for word in drawing.split_ascii_whitespace() {
        let Ok(number) = word.parse::<f32>() else {
            out.push_str(word);
            continue;
        };
        match first.take() {
            None => first = Some(number),
            Some(across) => {
                let (a, b) = (across * scale, number * scale);
                let _ = write!(out, "{:.1} {:.1} ", x + a * cos - b * sin, y + a * sin + b * cos);
            }
        }
    }
    out
}

/// Drawings in place of the tiles, in the same light and with the same turns.
pub fn drawings(width: f32, height: f32, cx: f32, cy: f32, mark: f32) -> Art {
    let known: Vec<&str> = DRAWINGS.lines().filter(|line| !line.is_empty()).collect();
    let cols = (width / CELL.0).ceil() as usize + 2;
    let rows = (height / CELL.1).ceil() as usize + 1;
    let left = (width - cols as f32 * CELL.0) / 2.0;
    let reach = (width.min(height) * 0.62).max(230.0);
    let words = cy + mark / 2.0;
    let mut shades = vec![String::new(); SHADES + 1];
    let mut near = vec![];
    for i in 0..cols * rows {
        let (col, row) = (i % cols, i / cols);
        let n = i as f32;
        let x = left + (col as f32 + if row % 2 == 0 { 0.25 } else { 0.75 }) * CELL.0 + 10.0 * (chance(n * 2.0 + 5.0) - 0.5);
        let y = (row as f32 + 0.4) * CELL.1 + 10.0 * (chance(n * 3.0 + 7.0) - 0.5);
        let (dx, dy) = (x - cx, y - cy);
        let far = dx.hypot(dy * 1.05) / reach - (dx - dy) / (reach * 6.0);
        let light = (-far * far).exp() * (0.6 + 0.4 * chance(n + 1.0)) * if y + 20.0 > words { 0.45 } else { 1.0 };
        let shade = (light * SHADES as f32).round() as usize;
        // With their number of 38, the same one comes again 11 places aside in the next row.
        let drawing = known[(col * 7 + row) % known.len()];
        let (turn, scale) = (50.0 * (chance(n * 5.0 + 3.0) - 0.5), 0.92);
        // Under the logo they would show between its parts.
        let under = dx.hypot(dy) < mark * 0.5 || dy > 0.0 && dx.abs() < mark * 0.6 && y < words + 20.0;
        // And the words below it are easier to read without them.
        let under = under || y >= words && dx.abs() < 200.0 && y < words + 330.0;
        if shade > 0 && !under {
            shades[shade].push_str(&placed(drawing, x, y, turn, scale));
        }
        if dx.hypot(dy) > mark * 0.68 && light > 0.2 && y > 44.0 && y + 22.0 < words && x > 24.0 && x + 24.0 < width {
            near.push((x, y, placed(drawing, 0.0, 0.0, turn, scale)));
        }
    }
    near.sort_by(|a, b| chance(a.0 * 3.0 + a.1).total_cmp(&chance(b.0 * 3.0 + b.1)));
    near.truncate(SPOTS);
    let shades = shades.into_iter().enumerate().filter(|(_, d)| !d.is_empty()).map(|(i, d)| (i as f32 / SHADES as f32, d)).collect();
    let drawn = near.iter().map(|spot| spot.2.clone()).collect();
    Art { shades, spots: near.into_iter().map(|(x, y, _)| (x, y)).collect(), drawn }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_tiles_stay_beside_the_logo_and_in_the_window() {
        for (w, h) in [(1280.0, 800.0), (720.0, 400.0), (2560.0, 1400.0)] {
            let (cx, cy, mark) = (w / 2.0, h * 0.3, h * 0.3);
            let art = art(w, h, cx, cy, mark);
            assert!(!art.shades.is_empty() && !art.spots.is_empty());
            assert!(art.shades.iter().all(|(light, path)| (0.0..=1.0).contains(light) && path.starts_with('M')));
            for (x, y) in art.spots {
                assert!(x > 0.0 && x + W < w && y > 0.0 && y + H < h);
                assert!((x + W / 2.0 - cx).hypot(y + H / 2.0 - cy) > mark * 0.68);
            }
        }
    }

    #[test]
    fn drawings_lie_round_the_logo_and_each_spot_has_its_own() {
        let art = drawings(1280.0, 800.0, 640.0, 240.0, 240.0);
        assert!(art.shades.len() > 3 && !art.spots.is_empty());
        assert_eq!(art.spots.len(), art.drawn.len());
        for path in art.shades.iter().map(|shade| &shade.1).chain(&art.drawn) {
            assert!(path.starts_with('M') && !path.contains("NaN"));
        }
        // Faint at the edge of the window, so they do not fill it.
        let all: usize = art.shades.iter().map(|shade| shade.1.matches('M').count()).sum();
        let first = art.shades[0].0;
        assert!(all > 0 && first <= 0.2);
        assert!(drawings(0.0, 0.0, 0.0, 0.0, 0.0).spots.is_empty());
    }

    #[test]
    fn a_window_without_a_size_draws_nothing_odd() {
        let art = art(0.0, 0.0, 0.0, 0.0, 0.0);
        assert!(art.spots.is_empty());
    }
}

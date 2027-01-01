//! Diagrams from Mermaid code. The crate mermaid-rs-renderer makes an SVG of it and resvg, which
//! Slint draws its icons with, makes the picture.

use std::sync::{Arc, OnceLock};

use mermaid_rs_renderer::{LayoutConfig, RenderOptions, Theme, render_with_options};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{self, fontdb};

use crate::{MOST_PIXELS, MOST_SIDE, Order, Picture, pixels};

pub const MOST_SOURCE: usize = 20_000;
pub const MOST_LINES: usize = 600;

static FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();

/// Hands over the app's own font. Without it, diagrams have no letters.
pub fn use_fonts(files: &[&'static [u8]]) {
    let mut fonts = fontdb::Database::new();
    for file in files {
        fonts.load_font_source(fontdb::Source::Binary(Arc::new(*file)));
    }
    fonts.set_sans_serif_family("Inter");
    fonts.set_serif_family("Inter");
    fonts.set_monospace_family("Inter");
    let _ = FONTS.set(Arc::new(fonts));
}

pub fn draw(order: &Order) -> Result<Picture, String> {
    let source = order.source.trim();
    if source.is_empty() {
        return Err("Type a diagram, such as: flowchart LR; A --> B".into());
    }
    if source.len() > MOST_SOURCE || source.lines().count() > MOST_LINES {
        return Err("This diagram is too long to show".into());
    }
    let mut layout = LayoutConfig::default();
    // The other way searches the PC for fonts and may write copies of them into a cache folder.
    layout.fast_text_metrics = true;
    let options = RenderOptions { theme: theme(order), layout };
    let svg = render_with_options(&unchain(source), options).map_err(|error| {
        let message: String = error.to_string().chars().take(200).collect();
        format!("Not finished or not Mermaid: {message}")
    })?;
    svg_picture(&svg, order.scale as f32 / 100.0)
}

/// The crate loses text where one line has several arrows and one of them a label
/// (`A -->|Yes| B[Two words] --> C`). Such a line becomes one line for each arrow.
fn unchain(source: &str) -> String {
    let first = source.split_whitespace().next().unwrap_or("");
    if !["flowchart", "graph", "flowchart-elk"].contains(&first) {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len() + 64);
    for line in source.lines() {
        match split_chain(line) {
            Some(parts) => parts.iter().for_each(|part| {
                out.push_str(part);
                out.push('\n');
            }),
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// None: the crate reads this line well.
fn split_chain(line: &str) -> Option<Vec<String>> {
    let bytes = line.as_bytes();
    let is_arrow = |b: u8| matches!(b, b'-' | b'=' | b'.' | b'>');
    // Where each arrow with its label begins and ends.
    let mut arrows: Vec<(usize, usize)> = Vec::new();
    let mut labels = false;
    // An arrow with its label in the middle, such as `-- Yes -->`, that has not ended yet.
    let mut open: Option<usize> = None;
    let (mut depth, mut quoted) = (0usize, false);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            quoted = !quoted;
        } else if quoted {
        } else if matches!(b, b'[' | b'(' | b'{') {
            depth += 1;
        } else if matches!(b, b']' | b')' | b'}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && b == b';' {
            return None;
        } else if depth == 0 && line.is_char_boundary(i) {
            let rest = &line[i..];
            let starts = ["--", "==", "-."].iter().any(|arrow| rest.starts_with(arrow))
                || (open.is_some() && rest.starts_with(".-"));
            if starts {
                let mut end = i;
                while end < bytes.len() && is_arrow(bytes[end]) {
                    end += 1;
                }
                let body = &line[i..end];
                if open.is_none() && matches!(body, "--" | "==" | "-.") {
                    let head = i > 0 && matches!(bytes[i - 1], b'<');
                    open = Some(i - head as usize);
                    labels = true;
                    i = end;
                    continue;
                }
                // The round and crossed ends of `--o` and `--x`.
                if bytes.get(end).is_some_and(|b| matches!(b, b'o' | b'x'))
                    && bytes.get(end + 1).is_none_or(|b| matches!(b, b' ' | b'|'))
                {
                    end += 1;
                }
                let head = i > 0 && bytes[i - 1] == b'<';
                let start = open.take().unwrap_or(i - head as usize);
                let after = line[end..].trim_start();
                if let Some(label) = after.strip_prefix('|') {
                    let close = label.find('|')?;
                    end = line.len() - label.len() + close + 1;
                    labels = true;
                }
                arrows.push((start, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    if arrows.len() < 2 || !labels || open.is_some() {
        return None;
    }
    let mut parts = Vec::with_capacity(arrows.len());
    for (n, &(start, end)) in arrows.iter().enumerate() {
        let from = if n == 0 { 0 } else { arrows[n - 1].1 };
        let to = arrows.get(n + 1).map_or(line.len(), |next| next.0);
        let (left, right) = (line[from..start].trim(), line[end..to].trim());
        if left.is_empty() || right.is_empty() {
            return None;
        }
        parts.push(format!("{left} {} {right}", &line[start..end]));
    }
    Some(parts)
}

/// Nothing outside the text itself is read: no files, no addresses.
fn svg_picture(svg: &str, scale: f32) -> Result<Picture, String> {
    let options = usvg::Options {
        font_family: "Inter".into(),
        fontdb: FONTS.get().cloned().unwrap_or_default(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options)
        .map_err(|_| "This diagram could not be drawn".to_string())?;
    let (wide, high) = (tree.size().width(), tree.size().height());
    // A huge diagram gets fewer pixels rather than no picture.
    let most = MOST_SIDE as f32 - 1.0;
    let fits = (most / (wide * scale)).min(most / (high * scale));
    let fits = fits.min((MOST_PIXELS as f32 * 0.98 / (wide * high * scale * scale)).sqrt());
    let drawn = scale * fits.min(1.0);
    let (w, h) = pixels(wide, high, drawn)?;
    let mut map = Pixmap::new(w, h).ok_or("This diagram is too large to show")?;
    resvg::render(&tree, Transform::from_scale(drawn, drawn), &mut map.as_mut());
    Ok(Picture { rgba: map.take(), w, h, wide, high, baseline: high })
}

fn theme(order: &Order) -> Theme {
    let mut theme = if order.dark { Theme::dark() } else { Theme::modern() };
    theme.font_family = "Inter".into();
    theme.font_size = order.size as f32 / 100.0;
    // The page shows through.
    theme.background = "transparent".into();
    if !order.dark {
        return theme;
    }
    // The colours of ui/theme.slint.
    let set = |parts: &mut [&mut String], color: &str| {
        parts.iter_mut().for_each(|part| **part = color.to_string());
    };
    set(
        &mut [
            &mut theme.primary_text_color,
            &mut theme.text_color,
            &mut theme.pie_title_text_color,
            &mut theme.pie_section_text_color,
            &mut theme.pie_legend_text_color,
        ],
        "#fafafa",
    );
    set(&mut [&mut theme.primary_color, &mut theme.sequence_actor_fill], "#262626");
    set(&mut [&mut theme.secondary_color, &mut theme.sequence_activation_fill], "#303030");
    set(&mut [&mut theme.tertiary_color, &mut theme.cluster_background], "#111111");
    set(&mut [&mut theme.edge_label_background], "#181818");
    set(
        &mut [
            &mut theme.primary_border_color,
            &mut theme.sequence_actor_border,
            &mut theme.sequence_activation_border,
        ],
        "#71717a",
    );
    set(&mut [&mut theme.cluster_border, &mut theme.pie_outer_stroke_color], "#3f3f46");
    set(&mut [&mut theme.line_color, &mut theme.sequence_actor_line], "#a1a1aa");
    theme.sequence_note_fill = "#2b2412".into();
    theme.sequence_note_border = "#facc15".into();
    let pie = [
        "#2563eb", "#16a34a", "#c2410c", "#7c3aed", "#0f766e", "#b91c1c", "#a16207", "#52525b",
        "#1d4ed8", "#15803d", "#9a3412", "#6d28d9",
    ];
    theme.pie_colors = pie.map(String::from);
    theme.pie_stroke_color = "#181818".into();
    theme
}

#[cfg(test)]
mod tests {
    use super::unchain;

    #[test]
    fn chains_with_labels_are_split() {
        let split = |line: &str| {
            let all = unchain(&format!("flowchart LR\n{line}"));
            all.lines().skip(1).map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(split("A -->|No| B[Fix it] --> C"), ["A -->|No| B[Fix it]", "B[Fix it] --> C"]);
        assert_eq!(split("A -- No --> B --> C"), ["A -- No --> B", "B --> C"]);
        assert_eq!(split("A -. é .-> B ==> C"), ["A -. é .-> B", "B ==> C"]);
        assert_eq!(split("A --x|n| B <--> C"), ["A --x|n| B", "B <--> C"]);
        for same in ["A --> B --> C", "A -->|x| B", "A[a --> b --> c] -->|x| B", "A -- b", "é"] {
            assert_eq!(split(same), [same]);
        }
        assert_eq!(unchain("pie\n a --> b -->|c| d"), "pie\n a --> b -->|c| d");
    }
}

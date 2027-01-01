//! Icons of pages: a drawn icon (Penwobble) or a Lucide icon in one of ten colours, an emoji, or a
//! picture of the user's own.
//!
//! Stored as text: "drawn-rocket", "rocket", "rocket:blue", "🚀" or "picture:" and the name of a kept file. For the interface it is one number that
//! `PageIcon` in ui/page-icon.slint takes apart, so rows and tabs need only one field for it.
//! An icon is read when it is first drawn.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

use flate2::read::ZlibDecoder;
use notes_model::import::PICTURE_ICON;
use slint::{ComponentHandle, Image, Model, SharedString, VecModel};

use crate::ui::{App, PageIcons};

/// One line for each: name, words to find it by, drawing. The first one is the plain page.
/// Icons are stored by name, so the order can change.
const ICONS: &str = include_str!("../assets/page-icons.txt");
/// The drawn ones, made by tools/drawn_icons.py: names and words, and the packed drawings.
const DRAWN: &str = include_str!("../assets/drawn-icons.txt");
const DRAWN_PATHS: &[u8] = include_bytes!("../assets/drawn-icons.bin");
/// One line for each: the emoji, a space, its name.
const EMOJI: &str = include_str!("../assets/emoji.txt");

/// In the order of `PageIcon.tints`. The first eight are the colours of text.
pub const COLORS: [&str; 10] =
    ["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "brown"];

/// The same numbers as in ui/page-icon.slint.
const COLOR_STEP: i32 = 10_000;
const FIRST_EMOJI: i32 = 1_000_000;
const FIRST_PICTURE: i32 = 2_000_000;
/// The longest side of a picture that is an icon, in pixels.
pub const SIDE: u32 = 160;

struct Drawing {
    name: &'static str,
    words: &'static str,
    paths: Paths,
}

enum Paths {
    /// Lines, as SVG.
    Lines(&'static str),
    /// The outline of the lines, packed: one long path.
    Outline(&'static [u8]),
}

fn drawings() -> &'static [Drawing] {
    static ALL: OnceLock<Vec<Drawing>> = OnceLock::new();
    ALL.get_or_init(|| {
        let read = |line: &'static str| {
            let mut parts = line.splitn(3, '|');
            Some(Drawing { name: parts.next()?, words: parts.next()?, paths: Paths::Lines(parts.next()?) })
        };
        let read_drawn = |line: &'static str| {
            let mut parts = line.split('|');
            let (name, words) = (parts.next()?, parts.next()?);
            let start: usize = parts.next()?.parse().ok()?;
            let long: usize = parts.next()?.parse().ok()?;
            let paths = Paths::Outline(DRAWN_PATHS.get(start..start + long)?);
            Some(Drawing { name, words, paths })
        };
        ICONS.lines().filter_map(read).chain(DRAWN.lines().filter_map(read_drawn)).collect()
    })
}

/// The number of the first drawn icon.
fn first_drawn() -> i32 {
    static FIRST: OnceLock<i32> = OnceLock::new();
    *FIRST.get_or_init(|| {
        let is_drawn = |icon: &Drawing| matches!(icon.paths, Paths::Outline(_));
        drawings().iter().position(is_drawn).unwrap_or(drawings().len()) as i32
    })
}

fn svg(drawing: &Drawing) -> String {
    let (look, inside) = match drawing.paths {
        Paths::Lines(lines) => (
            "fill=\"none\" stroke=\"#000\" stroke-width=\"1.5\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\"",
            lines.to_string(),
        ),
        Paths::Outline(packed) => {
            let mut path = String::new();
            // It is part of the program, so it can be read; without it there is no drawing.
            let _ = ZlibDecoder::new(packed).read_to_string(&mut path);
            // A little ink round it: at the size of a row its lines would be paler than the others.
            (
                "fill=\"#000\" fill-rule=\"evenodd\" stroke=\"#000\" stroke-width=\"0.25\"",
                format!("<path d=\"{path}\"/>"),
            )
        }
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" \
         {look}>{inside}</svg>"
    )
}

struct Known {
    names: HashMap<&'static str, i32>,
    images: HashMap<i32, Image>,
    /// The bundled ones first, then others that pages use.
    emoji: Vec<SharedString>,
    emoji_at: HashMap<SharedString, i32>,
    /// The names of kept files.
    pictures: Vec<String>,
}

thread_local! {
    static KNOWN: RefCell<Option<Known>> = const { RefCell::new(None) };
}

fn known<R>(f: impl FnOnce(&mut Known) -> R) -> R {
    KNOWN.with_borrow_mut(|known| {
        f(known.get_or_insert_with(|| {
            let names = drawings().iter().enumerate().map(|(i, icon)| (icon.name, i as i32));
            let mut all = Known {
                names: names.collect(),
                images: HashMap::new(),
                emoji: Vec::new(),
                emoji_at: HashMap::new(),
                pictures: Vec::new(),
            };
            for line in EMOJI.lines() {
                all.add_emoji(line.split(' ').next().unwrap_or(line));
            }
            all
        }))
    })
}

impl Known {
    fn add_emoji(&mut self, text: &str) -> i32 {
        if let Some(at) = self.emoji_at.get(text) {
            return *at;
        }
        let at = self.emoji.len() as i32;
        self.emoji.push(text.into());
        self.emoji_at.insert(text.into(), at);
        at
    }
}

/// The folder with the kept files, once the notes are open.
static FILES: OnceLock<PathBuf> = OnceLock::new();

pub fn set_files(folder: PathBuf) {
    let _ = FILES.set(folder);
}

/// The kept file that is this icon.
pub fn file(icon: &str) -> Option<&str> {
    let file = icon.strip_prefix(PICTURE_ICON)?;
    let plain = file.contains('.') && file.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    plain.then_some(file)
}

/// Lets the user choose a picture. `done` gets its number, on the thread of the window.
pub fn choose(done: impl FnOnce(i32) + Send + 'static) {
    let Some(folder) = FILES.get() else {
        return crate::say("This session saves nothing, so it cannot keep files");
    };
    let owner = crate::media::front_window();
    crate::os::thread::spawn(move || {
        let Some(from) = crate::media::choose(owner, true) else { return };
        let small = crate::os::fs::read(from).ok().and_then(|bytes| crate::media::small(&bytes, SIDE));
        let kept = small
            .ok_or("This file is not a picture I can read")
            .and_then(|png| {
                let kept = crate::media::keep_from("icon.png", &mut png.as_slice(), folder);
                kept.map_err(|_| "The picture could not be copied")
            });
        let _ = slint::invoke_from_event_loop(move || match kept {
            Ok(kept) => done(number(&format!("{PICTURE_ICON}{}", kept.file))),
            Err(text) => crate::say(text),
        });
    });
}

/// These files were missing and are there now. Under a new number, so that whatever shows the
/// icon draws it again. Returns whether an icon is among them.
pub fn files_arrived(files: &[String]) -> bool {
    known(|known| {
        let icons: Vec<String> = files.iter().filter(|file| known.pictures.contains(file)).cloned().collect();
        known.pictures.extend(icons.iter().cloned());
        !icons.is_empty()
    })
}

/// 0, the plain page, for a name that this version does not have.
pub fn number(icon: &str) -> i32 {
    if icon.is_empty() {
        return 0;
    }
    known(|known| {
        if let Some(file) = file(icon) {
            let at = known.pictures.iter().rposition(|known| known == file).unwrap_or_else(|| {
                known.pictures.push(file.to_string());
                known.pictures.len() - 1
            });
            return FIRST_PICTURE + at as i32;
        }
        if !icon.is_ascii() {
            return FIRST_EMOJI + known.add_emoji(icon);
        }
        let (name, color) = icon.split_once([':', '#']).unwrap_or((icon, ""));
        let color = COLORS.iter().position(|known| *known == color).map_or(0, |i| i as i32 + 1);
        known.names.get(name).map_or(0, |at| at + color * COLOR_STEP)
    })
}

/// What is stored for a number. `None` for the plain page.
pub fn text(icon: i32) -> Option<String> {
    if icon <= 0 {
        return None;
    }
    if icon >= FIRST_PICTURE {
        let at = (icon - FIRST_PICTURE) as usize;
        return known(|known| known.pictures.get(at).map(|file| format!("{PICTURE_ICON}{file}")));
    }
    if icon >= FIRST_EMOJI {
        let at = (icon - FIRST_EMOJI) as usize;
        return known(|known| known.emoji.get(at).map(|text| text.to_string()));
    }
    let name = drawings().get((icon % COLOR_STEP) as usize)?.name;
    let color = (icon / COLOR_STEP) as usize;
    Some(match color.checked_sub(1).and_then(|i| COLORS.get(i)) {
        Some(color) => format!("{name}:{color}"),
        None => name.to_string(),
    })
}

fn image(icon: i32) -> Image {
    known(|known| {
        let picture = icon.checked_sub(FIRST_PICTURE).and_then(|at| known.pictures.get(usize::try_from(at).ok()?));
        let image = known.images.entry(icon).or_insert_with(|| {
            if icon >= FIRST_PICTURE {
                let path = picture.and_then(|file| Some(FILES.get()?.join(file)));
                let read = path.and_then(|path| crate::media::read_picture(&path));
                return read.map(|(pixels, _)| crate::to_image(&pixels)).unwrap_or_default();
            }
            let Some(drawing) = drawings().get(icon.max(0) as usize) else {
                return Image::default();
            };
            let svg = svg(drawing);
            Image::load_from_svg_data(svg.as_bytes()).unwrap_or_default()
        });
        image.clone()
    })
}

/// Icons whose name or words start with every word that was typed; those with the name first.
/// `kind`: 0 the drawn ones, 1 Lucide, 2 emoji.
fn search(typed: &str, kind: i32) -> Vec<i32> {
    let typed = typed.to_lowercase();
    let typed: Vec<&str> = typed.split_whitespace().collect();
    let fits = |text: &str| {
        let mut words = text.split([' ', '-', ':']);
        typed.iter().all(|typed| words.clone().any(|word| word.starts_with(typed)))
            && words.next().is_some()
    };
    let (mut found, mut more) = (Vec::new(), Vec::new());
    if kind == 2 {
        let lines = EMOJI.lines().enumerate();
        let fitting = lines.filter(|(_, line)| {
            line.split_once(' ').is_some_and(|(_, name)| fits(&name.to_lowercase()))
        });
        return fitting.map(|(i, _)| FIRST_EMOJI + i as i32).collect();
    }
    for (i, icon) in drawings().iter().enumerate() {
        if (i as i32 >= first_drawn()) != (kind == 0) {
            continue;
        }
        if fits(icon.name) {
            found.push(i as i32);
        } else if fits(icon.words) || fits(&format!("{} {}", icon.name, icon.words)) {
            more.push(i as i32);
        }
    }
    found.append(&mut more);
    found
}

pub fn connect(app: &App) {
    let icons = app.global::<PageIcons>();
    icons.on_image(image);
    icons.set_first_drawn(first_drawn());
    icons.on_emoji(|at| {
        known(|known| known.emoji.get(at.max(0) as usize).cloned().unwrap_or_default())
    });
    let found: Rc<VecModel<i32>> = Rc::default();
    icons.set_found(found.clone().into());
    let weak = app.as_weak();
    icons.on_search(move |typed, kind| {
        found.set_vec(search(&typed, kind));
        if let Some(app) = weak.upgrade() {
            app.global::<PageIcons>().set_count(found.row_count() as i32);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{COLOR_STEP, FIRST_EMOJI, number, search, text};

    #[test]
    fn icons_there_and_back() {
        for icon in ["rocket", "drawn-rocket-launch:blue", "drawn-bell", "music:blue", "star:brown", "🚀", "🫥‍🫥"] {
            assert_eq!(text(number(icon)).as_deref(), Some(icon));
        }
        assert_eq!(number("rocket#blue"), number("rocket:blue"));
        assert_eq!((number("no such icon"), text(0)), (0, None));
        assert_eq!(number("rocket:no such colour"), number("rocket"));
        assert!(number("rocket") < COLOR_STEP && number("🚀") >= FIRST_EMOJI);
        assert!(search("rock", 1).contains(&number("rocket")));
        assert!(search("rocket", 2).contains(&number("🚀")));
        assert!(search("rocket", 0).contains(&number("drawn-rocket-launch")));
        let picture = format!("picture:{}.png", "ab12".repeat(16));
        assert_eq!(text(number(&picture)).as_deref(), Some(picture.as_str()));
        assert_eq!((number("picture:../a.png"), number("picture:blue")), (0, 0));
        assert!(!search("rocket", 1).contains(&number("drawn-rocket-launch")));
    }

    #[test]
    fn every_drawn_icon_has_its_drawing() {
        let from = super::first_drawn();
        assert!(super::drawings().len() < COLOR_STEP as usize);
        let all = &super::drawings()[from as usize..];
        assert!(all.len() > 1000);
        for icon in all {
            let svg = super::svg(icon);
            assert!(icon.name.starts_with("drawn-") && icon.name.is_ascii(), "{}", icon.name);
            assert!(svg.contains("d=\"M") && svg.contains("Z\""), "{}", icon.name);
        }
    }
}

//! The rows of the "/" menu, the block menu, the language list and the page list.

use notes_model::Kind;
use notes_model::database::{ViewKind, add_days};
use notes_model::highlight::Language;

use crate::editor::PageName;
use crate::icon;

/// "@" narrows a list this long at most, so that it stays quick with thousands of pages.
const MOST_PAGES: usize = 5000;

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Kind(Kind),
    Language(Language),
    Page(u32),
    Footnote,
    /// Handled in editor/rich.rs, by name.
    Rich(&'static str),
    /// A link to a page, in the text.
    Mention(u32),
    /// The date so many days from today, in the text.
    Date(i32),
    /// A new page with what was typed as its title, and a link to it.
    NewPage,
    /// So many columns.
    Columns(usize),
    /// A database that starts with this view.
    View(ViewKind),
    /// A database for the tasks of a project.
    Tasks,
    Emoji(&'static str),
    /// A word in code, or a better one: the title.
    Word,
    /// Into the dictionary.
    Learn,
    Duplicate,
    Delete,
    Copy,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub title: String,
    pub hint: &'static str,
    /// More words to find it by, in lower case.
    words: &'static str,
    /// A place in `Icons.menu` in ui/icons.slint, or in `Icons.page` for pages. -1: none.
    pub icon: i32,
    pub act: Act,
}

/// Title, hint, other words, icon, kind.
type Row = (&'static str, &'static str, &'static str, i32, Kind);

const BLOCKS: &[Row] = &[
    ("Text", "Plain writing", "paragraph p", 0, Kind::P),
    ("Heading 1", "The largest heading", "h1 title", 1, Kind::H1),
    ("Heading 2", "A section", "h2", 2, Kind::H2),
    ("Heading 3", "A smaller section", "h3", 3, Kind::H3),
    ("Bulleted list", "A simple list", "bullet unordered ul", 7, Kind::Bullet),
    ("Numbered list", "A list that counts", "ordered ol 1.", 8, Kind::Numbered),
    ("To-do", "A box to tick", "todo task checkbox", 9, Kind::Todo),
    ("Toggle", "Hides what is inside it", "collapse fold details", 10, Kind::Toggle),
    ("Quote", "Someone else's words", "blockquote citation", 11, Kind::Quote),
    ("Callout", "A note that stands out", "info warning tip", 12, Kind::Callout),
    ("Code", "With colours for its language", "snippet pre", 13, Kind::Code),
    ("Equation", "LaTeX on a line of its own", "math formula latex tex", 26, Kind::Equation),
    ("Divider", "A line between parts", "rule separator hr", 14, Kind::Divider),
    ("Image", crate::os::here("A picture from this PC", "A picture from your device"), "photo picture", 15, Kind::Image),
    ("File", "A copy, or the pages of a PDF", "attachment upload pdf audio video music", 16, Kind::File),
    ("Bookmark", "A card with a web address", "link url web youtube github figma loom drive", 17, Kind::Bookmark),
    ("Table", "Rows and columns", "grid cells", 19, Kind::Table),
    ("Database", "Rows with properties, as table or board", "kanban board", 20, Kind::Database),
    ("Link to page", "Jumps to another page", "reference", 18, Kind::Page),
    ("Table of contents", "The headings of this page", "toc outline", icon::OUTLINE, Kind::Contents),
    ("Breadcrumb", "Where this page is", "path parents", icon::LIBRARY, Kind::Crumbs),
    ("Heading 4", "", "h4", 4, Kind::H4),
    ("Heading 5", "", "h5", 5, Kind::H5),
    ("Heading 6", "", "h6", 6, Kind::H6),
];

fn row((title, hint, words, icon, kind): Row) -> Entry {
    Entry { title: title.into(), hint, words, icon, act: Act::Kind(kind) }
}

pub fn slash() -> Vec<Entry> {
    let mut rows: Vec<Entry> = BLOCKS.iter().copied().map(row).collect();
    // Rows of one height, so every one needs its line of explanation.
    rows.iter_mut().filter(|entry| entry.hint.is_empty()).for_each(|entry| {
        entry.hint = "A small heading";
    });
    let rich = |title: &str, hint, words, icon, name| Entry {
        title: title.into(),
        hint,
        words,
        icon,
        act: Act::Rich(name),
    };
    let after = rows.iter().position(|row| row.act == Act::Kind(Kind::Equation)).unwrap_or(0) + 1;
    rows.splice(
        after..after,
        [
            rich("Equation in the line", "LaTeX between words  Ctrl+Shift+E", "math inline formula latex tex", 26, "math"),
            rich("Diagram", "Drawn from Mermaid code", "mermaid flowchart sequence chart graph", 27, "diagram"),
        ],
    );
    rows.push(rich("Linked database", "Another view of one you have", "source table board", icon::DATABASE, "linked-db"));
    rows.push(rich("Button", "Adds a copy of what is in it", "template press repeat insert", icon::CHECK, "button"));
    rows.push(rich("Whiteboard", "A new one to draw on, shown here as a card", "drawing canvas frame shapes", icon::SHAPES, "board-here"));
    rows.push(rich("Synced block", "The same in every page you paste it", "shared repeat mirror copy", icon::SYNC, "synced"));
    let folding = [
        ("Toggle heading 1", "h1 fold collapse", 1, "toggle-h1"),
        ("Toggle heading 2", "h2 fold collapse", 2, "toggle-h2"),
        ("Toggle heading 3", "h3 fold collapse", 3, "toggle-h3"),
    ];
    rows.extend(folding.map(|(title, words, icon, name)| rich(title, "Hides what is inside it", words, icon, name)));
    let columns = [("2 columns", 2), ("3 columns", 3), ("4 columns", 4)];
    rows.extend(columns.map(|(title, count)| Entry {
        title: title.into(),
        hint: "Side by side",
        words: "layout split",
        icon: icon::COLUMNS,
        act: Act::Columns(count),
    }));
    rows.push(Entry {
        title: "Footnote".into(),
        hint: "A note below the page",
        words: "reference source citation",
        icon: icon::HASH,
        act: Act::Footnote,
    });
    rows.push(Entry {
        title: "Tasks".into(),
        hint: "A project with stages of its own, as a board, a list, a calendar and a timeline",
        words: "project status kanban todo stage sprint plan",
        icon: icon::CHECK,
        act: Act::Tasks,
    });
    let views = [
        ("Table view", "Rows and columns with properties", 19, ViewKind::Table),
        ("Board view", "Cards in columns, such as to do and done", icon::COLUMNS, ViewKind::Board),
        ("Gallery view", "Cards with a cover picture", 15, ViewKind::Gallery),
        ("List view", "One quiet line for each entry", 7, ViewKind::List),
        ("Calendar view", "Entries on their days", icon::CALENDAR, ViewKind::Calendar),
        ("Timeline view", "Entries as bars from start to end", icon::CALENDAR, ViewKind::Timeline),
        ("Feed view", "One wide card under the other", 7, ViewKind::Feed),
        ("Form view", "Questions that make a row", 7, ViewKind::Form),
    ];
    rows.extend(views.map(|(title, hint, icon, kind)| Entry {
        title: title.into(),
        hint,
        words: "database grid kanban cards tasks",
        icon,
        act: Act::View(kind),
    }));
    rows
}

/// Better words for a wrong one.
pub fn spelling(better: Vec<String>) -> Vec<Entry> {
    let row = |title: String, icon, act| Entry { title, hint: "", words: "", icon, act };
    let mut rows: Vec<Entry> = better.into_iter().map(|word| row(word, -1, Act::Word)).collect();
    rows.push(row("Add to the dictionary".into(), icon::PENCIL, Act::Learn));
    rows
}

/// A row of the block menu that editor/rich.rs handles.
pub fn rich(title: &str, icon: i32, name: &'static str) -> Entry {
    Entry { title: title.into(), hint: "", words: "", icon, act: Act::Rich(name) }
}

pub fn emoji() -> Vec<Entry> {
    let entry = |(emoji, words): &(&'static str, &'static str)| Entry {
        title: format!("{emoji}  {words}"),
        hint: "",
        words,
        icon: -1,
        act: Act::Emoji(emoji),
    };
    crate::emoji::EMOJI.iter().map(entry).collect()
}

/// The colours that a whole block can have behind it.
pub fn backs() -> Vec<Entry> {
    const NAMES: [(&str, &str); 9] = [
        ("No colour", "back-0"), ("Gray", "back-1"), ("Red", "back-2"), ("Orange", "back-3"),
        ("Yellow", "back-4"), ("Green", "back-5"), ("Teal", "back-6"), ("Blue", "back-7"),
        ("Purple", "back-8"),
    ];
    NAMES.map(|(title, name)| rich(title, icon::THEME, name)).into()
}

/// What code can go on with.
pub fn words(words: Vec<String>) -> Vec<Entry> {
    let entry = |title| Entry { title, hint: "", words: "", icon: -1, act: Act::Word };
    words.into_iter().map(entry).collect()
}

/// `text`: whether the block can be turned into another kind.
pub fn block(text: bool) -> Vec<Entry> {
    let act = |title: &str, words: &'static str, icon: i32, act: Act| Entry {
        title: title.into(),
        hint: "",
        words,
        icon,
        act,
    };
    let mut rows = vec![
        act("Duplicate", "copy double", 21, Act::Duplicate),
        act("Copy text", "clipboard", 21, Act::Copy),
        act("Delete", "remove trash", 22, Act::Delete),
    ];
    if text {
        rows.extend(BLOCKS.iter().filter(|row| row.4.has_text()).map(|r| Entry {
            title: format!("Turn into {}", r.0.to_lowercase()),
            hint: "",
            ..row(*r)
        }));
    }
    rows
}

pub fn languages() -> Vec<Entry> {
    Language::all()
        .map(|language| Entry {
            title: language.label().into(),
            hint: "",
            words: language.name(),
            icon: -1,
            act: Act::Language(language),
        })
        .collect()
}

pub fn pages(pages: &[PageName]) -> Vec<Entry> {
    pages
        .iter()
        .map(|page| Entry {
            title: page.title.clone(),
            hint: "",
            words: "",
            icon: page.icon,
            act: Act::Page(page.id),
        })
        .collect()
}

/// What "@" offers: `today` is a number such as 20261226.
pub fn mentions(pages: &[PageName], today: i32) -> Vec<Entry> {
    let date = |title: &str, words: &'static str, days: i32| Entry {
        title: format!("{title}, {}", date_text(add_days(today, days))),
        hint: "",
        words,
        icon: icon::CALENDAR,
        act: Act::Date(days),
    };
    let mut rows = self::pages(pages);
    rows.iter_mut().for_each(|row| {
        if let Act::Page(id) = row.act {
            row.act = Act::Mention(id);
        }
    });
    rows.truncate(MOST_PAGES);
    rows.push(date("Today", "date now", 0));
    rows.push(date("Tomorrow", "date", 1));
    rows.push(date("Yesterday", "date", -1));
    rows.push(date("In a week", "date next week", 7));
    rows
}

pub fn new_page(title: &str) -> Entry {
    Entry {
        title: format!("New page \"{title}\""),
        hint: "",
        words: "",
        icon: icon::NEW_PAGE,
        act: Act::NewPage,
    }
}

pub fn date_text(date: i32) -> String {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let month = MONTHS[(date / 100 % 100 - 1).clamp(0, 11) as usize];
    format!("{} {month} {}", date % 100, date / 10_000)
}

/// The rows that match, those whose title starts with the filter first.
pub fn filter(rows: &[Entry], filter: &str) -> Vec<Entry> {
    let filter = filter.to_lowercase();
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for row in rows {
        let title = row.title.to_lowercase();
        if title.starts_with(&filter) {
            first.push(row.clone());
        } else if title.contains(&filter) || row.words.contains(&filter) {
            rest.push(row.clone());
        }
    }
    first.append(&mut rest);
    first
}

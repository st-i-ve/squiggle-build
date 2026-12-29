//! Lists of pages: the list of all pages with its sort order and filters, and collections, which
//! hold pages that were put in by hand and pages that fit their rules.
//!
//! `collections.json` keeps whatever this version does not know, rules included.

use serde_json::{Map, Value, json};

use crate::day::Day;
use crate::library::is_uid;

/// What the rules and the order look at.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub uid: String,
    pub title: String,
    pub tags: Vec<String>,
    /// Milliseconds since 1970. 0: not known.
    pub created: u64,
    pub edited: u64,
    /// A page of the journal.
    pub journal: bool,
    pub favourite: bool,
}

/// The clock of this PC.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub today: Day,
    /// What to add to world time to get the time here, in milliseconds.
    pub offset: i64,
}

impl Clock {
    pub fn day(&self, time: u64) -> Day {
        Day::from_number((time as i64 + self.offset).div_euclid(86_400_000))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    Text,
    Tag,
    Days,
    Date,
}

/// A field, the word for it, and its comparisons: the name on disk, the words, what it needs.
type Field = (&'static str, &'static str, &'static [(&'static str, &'static str, Needs)]);

const DATES: &[(&str, &str, Needs)] = &[
    ("last", "in the last", Needs::Days),
    ("from", "on or after", Needs::Date),
    ("before", "before", Needs::Date),
];
pub const FIELDS: &[Field] = &[
    ("title", "Title", &[
        ("has", "contains", Needs::Text),
        ("not", "does not contain", Needs::Text),
        ("starts", "starts with", Needs::Text),
    ]),
    ("tag", "Tag", &[
        ("is", "is", Needs::Tag),
        ("not", "is not", Needs::Tag),
        ("any", "is anything", Needs::Nothing),
        ("none", "is missing", Needs::Nothing),
    ]),
    ("created", "Created", DATES),
    ("edited", "Edited", DATES),
    ("journal", "Journal", &[
        ("yes", "is a journal page", Needs::Nothing),
        ("no", "is not a journal page", Needs::Nothing),
    ]),
    ("favourite", "Favourite", &[
        ("yes", "is a favourite", Needs::Nothing),
        ("no", "is not a favourite", Needs::Nothing),
    ]),
];

/// For `Needs::Days`.
pub const DAYS: &[(&str, &str)] = &[
    ("1", "day"),
    ("7", "7 days"),
    ("30", "30 days"),
    ("90", "90 days"),
    ("365", "year"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub field: String,
    pub op: String,
    pub value: String,
}

impl Rule {
    /// A new rule about `FIELDS[field]`.
    pub fn new(field: usize) -> Rule {
        let (name, _, ops) = FIELDS[field.min(FIELDS.len() - 1)];
        let mut rule = Rule { field: name.into(), op: String::new(), value: String::new() };
        rule.set_op(ops[0].0);
        rule
    }

    fn field(&self) -> Option<&'static Field> {
        FIELDS.iter().find(|(name, ..)| *name == self.field)
    }

    /// The comparisons to choose from, with their words.
    pub fn ops(&self) -> &'static [(&'static str, &'static str, Needs)] {
        self.field().map_or(&[], |field| field.2)
    }

    /// `None` for a rule of a newer version. It is kept, and left out of account.
    pub fn needs(&self) -> Option<Needs> {
        self.ops().iter().find(|(name, ..)| *name == self.op).map(|op| op.2)
    }

    /// The value stays if the new comparison can use it.
    pub fn set_op(&mut self, op: &str) {
        let before = self.needs();
        self.op = op.into();
        let now = self.needs();
        if now != before {
            self.value = if now == Some(Needs::Days) { "7".into() } else { String::new() };
        }
    }

    pub fn field_words(&self) -> &str {
        self.field().map_or(&self.field, |field| field.1)
    }

    pub fn op_words(&self) -> &str {
        self.ops().iter().find(|(name, ..)| *name == self.op).map_or(&self.op, |op| op.1)
    }

    /// `None` while the rule is not finished: it then says nothing about any page.
    pub fn fits(&self, page: &Facts, clock: &Clock) -> Option<bool> {
        let value = self.value.trim();
        if value.is_empty() && self.needs()? != Needs::Nothing {
            return None;
        }
        let date = |time: u64| -> Option<bool> {
            // Without a known time a page fits no rule about it.
            let day = (time > 0).then(|| clock.day(time));
            Some(match self.op.as_str() {
                "last" => {
                    let first = clock.today.plus(1 - value.parse::<i64>().ok()?.clamp(1, 36_500));
                    day.is_some_and(|day| day >= first)
                }
                "from" => {
                    let first = Day::parse(value)?;
                    day.is_some_and(|day| day >= first)
                }
                "before" => {
                    let end = Day::parse(value)?;
                    day.is_some_and(|day| day < end)
                }
                _ => return None,
            })
        };
        let same = |tag: &String| tag.to_lowercase() == value.to_lowercase();
        let title = || page.title.to_lowercase();
        Some(match (self.field.as_str(), self.op.as_str()) {
            ("title", "has") => title().contains(&value.to_lowercase()),
            ("title", "not") => !title().contains(&value.to_lowercase()),
            ("title", "starts") => title().starts_with(&value.to_lowercase()),
            ("tag", "is") => page.tags.iter().any(same),
            ("tag", "not") => !page.tags.iter().any(same),
            ("tag", "any") => !page.tags.is_empty(),
            ("tag", "none") => page.tags.is_empty(),
            ("created", _) => return date(page.created),
            ("edited", _) => return date(page.edited),
            ("journal", "yes") => page.journal,
            ("journal", "no") => !page.journal,
            ("favourite", "yes") => page.favourite,
            ("favourite", "no") => !page.favourite,
            _ => return None,
        })
    }
}

/// `None` if no rule is finished. `any`: one of them is enough.
pub fn fits_all(rules: &[Rule], any: bool, page: &Facts, clock: &Clock) -> Option<bool> {
    let mut answers = rules.iter().filter_map(|rule| rule.fits(page, clock)).peekable();
    answers.peek()?;
    Some(if any { answers.any(|yes| yes) } else { answers.all(|yes| yes) })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Edited,
    Created,
    Title,
}

impl Sort {
    pub const ALL: [(Sort, &'static str, &'static str); 3] = [
        (Sort::Edited, "edited", "Last edited"),
        (Sort::Created, "created", "Newest"),
        (Sort::Title, "title", "Title"),
    ];

    pub fn name(self) -> &'static str {
        Sort::ALL.iter().find(|(sort, ..)| *sort == self).map_or("", |(_, name, _)| name)
    }

    pub fn words(self) -> &'static str {
        Sort::ALL.iter().find(|(sort, ..)| *sort == self).map_or("", |(.., words)| words)
    }

    pub fn from_name(name: &str) -> Sort {
        Sort::ALL.iter().find(|(_, known, _)| *known == name).map_or(Sort::Edited, |s| s.0)
    }

    /// `turned`: the other way round.
    pub fn order(self, pages: &mut [Facts], turned: bool) {
        match self {
            Sort::Edited => pages.sort_by_key(|page| std::cmp::Reverse(page.edited)),
            Sort::Created => pages.sort_by_key(|page| std::cmp::Reverse(page.created)),
            // Pages without a title come last.
            Sort::Title => {
                pages.sort_by_cached_key(|page| (page.title.is_empty(), page.title.to_lowercase()));
            }
        }
        if turned {
            pages.reverse();
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collection {
    /// Lasting, like the uid of a page.
    pub uid: String,
    pub title: String,
    /// Put in by hand: uids.
    pub pages: Vec<String>,
    pub rules: Vec<Rule>,
    /// One fitting rule is enough.
    pub any: bool,
    /// Everything else that was in the file.
    more: Map<String, Value>,
}

impl Collection {
    pub fn new(uid: String, title: &str) -> Collection {
        Collection { uid, title: title.into(), ..Default::default() }
    }

    pub fn has(&self, page: &Facts, clock: &Clock) -> bool {
        self.pages.contains(&page.uid)
            || fits_all(&self.rules, self.any, page, clock).unwrap_or(false)
    }

    /// Puts a page in or takes it out. Returns whether it is in now.
    pub fn toggle(&mut self, uid: &str) -> bool {
        let before = self.pages.len();
        self.pages.retain(|page| page != uid);
        let add = self.pages.len() == before;
        if add {
            self.pages.push(uid.into());
        }
        add
    }

    fn to_value(&self) -> Value {
        let mut out = self.more.clone();
        out.insert("uid".into(), self.uid.clone().into());
        out.insert("title".into(), self.title.clone().into());
        out.insert("pages".into(), self.pages.clone().into());
        out.insert("rules".into(), rules_to_value(&self.rules));
        out.insert("any".into(), self.any.into());
        Value::Object(out)
    }

    fn from_value(value: &Value) -> Option<Collection> {
        let mut more = value.as_object()?.clone();
        let uid = more.remove("uid")?.as_str().filter(|uid| is_uid(uid))?.to_string();
        let title = more.remove("title").and_then(|v| Some(v.as_str()?.to_string()));
        let pages = more.remove("pages").unwrap_or_default();
        let pages = pages.as_array().into_iter().flatten().filter_map(Value::as_str);
        Some(Collection {
            uid,
            title: title.unwrap_or_default(),
            pages: pages.map(str::to_string).collect(),
            rules: rules_from_value(&more.remove("rules").unwrap_or_default()),
            any: more.remove("any") == Some(true.into()),
            more,
        })
    }
}

fn rules_to_value(rules: &[Rule]) -> Value {
    let one = |r: &Rule| json!({ "field": r.field, "op": r.op, "value": r.value });
    rules.iter().map(one).collect()
}

fn rules_from_value(value: &Value) -> Vec<Rule> {
    let text = |rule: &Value, key: &str| rule[key].as_str().unwrap_or_default().to_string();
    let list = value.as_array().into_iter().flatten();
    list.map(|rule| Rule {
        field: text(rule, "field"),
        op: text(rule, "op"),
        value: text(rule, "value"),
    })
    .collect()
}

pub fn to_json(list: &[Collection]) -> String {
    let list: Value = list.iter().map(Collection::to_value).collect();
    json!({ "version": 1, "collections": list }).to_string()
}

/// `None` if the file is damaged: then it must not be written over.
pub fn from_json(json: &str) -> Option<Vec<Collection>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let mut out: Vec<Collection> = Vec::new();
    for collection in value["collections"].as_array()?.iter().filter_map(Collection::from_value) {
        if out.iter().all(|known| known.uid != collection.uid) {
            out.push(collection);
        }
    }
    Some(out)
}

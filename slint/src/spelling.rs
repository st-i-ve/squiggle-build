//! Finds misspelled words with the checker that Windows has. Nothing leaves the PC.
//!
//! The checker lives on a thread of its own: the first question makes Windows load its lists.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use windows::Win32::Globalization::{
    GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::{HSTRING, PWSTR};

use crate::workspace::settings;

/// Texts that are remembered. A page has a few hundred.
const MOST: usize = 3000;
/// Longer than this is not something that somebody typed.
const LONGEST: usize = 20_000;

type Wrong = Rc<Vec<Range<usize>>>;

enum Job {
    Check(String),
    Suggest(String, Sender<Vec<String>>),
    Learn(String),
}

thread_local! {
    /// By text. `None`: it is being checked.
    static KNOWN: RefCell<HashMap<String, Option<Wrong>>> = RefCell::new(HashMap::new());
    static JOBS: RefCell<Option<Sender<Job>>> = const { RefCell::new(None) };
}

pub fn is_on() -> bool {
    settings::get(|s| s.on("spelling", true))
}

fn send(job: Job) -> bool {
    JOBS.with_borrow_mut(|jobs| {
        let sender = jobs.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            let _ = crate::os::thread::Builder::new().name("spelling".into()).spawn(move || work(&receiver));
            sender
        });
        sender.send(job).is_ok()
    })
}

/// The wrong words of a text, in bytes. `None`: not known yet, and it is being found out.
pub fn wrong(text: &str) -> Option<Wrong> {
    if text.len() < 2 || text.len() > LONGEST {
        return Some(Wrong::default());
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some(found) = known.get(text) {
            return found.clone();
        }
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(text.to_string(), None);
        send(Job::Check(text.to_string()));
        None
    })
}

/// Better words, the likely ones first.
pub fn suggest(word: &str) -> Vec<String> {
    let (answer, answers) = channel();
    if !send(Job::Suggest(word.to_string(), answer)) {
        return Vec::new();
    }
    // The window waits for this, so not for long.
    answers.recv_timeout(Duration::from_millis(600)).unwrap_or_default()
}

/// Into the user's own list of Windows, which other programs use too.
pub fn learn(word: &str) {
    send(Job::Learn(word.to_string()));
    KNOWN.with_borrow_mut(HashMap::clear);
}

/// The user's language, and English beside it.
fn checkers() -> Vec<ISpellChecker> {
    let mut name = [0u16; 85];
    // SAFETY: plain calls on a thread that lives as long as the objects.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let length = GetUserDefaultLocaleName(&mut name).max(1) as usize - 1;
        let own = String::from_utf16_lossy(&name[..length]);
        let factory: windows::core::Result<ISpellCheckerFactory> =
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER);
        let Ok(factory) = factory else { return Vec::new() };
        let make = |language: &str| {
            let language = HSTRING::from(language);
            let known = factory.IsSupported(&language).is_ok_and(|yes| yes.as_bool());
            known.then(|| factory.CreateSpellChecker(&language).ok()).flatten()
        };
        let mut all: Vec<ISpellChecker> = make(&own).into_iter().collect();
        if all.is_empty() || !own.starts_with("en") {
            all.extend(make("en-US"));
        }
        all
    }
}

fn work(jobs: &Receiver<Job>) {
    let checkers = checkers();
    while let Ok(job) = jobs.recv() {
        let mut done = Vec::new();
        let mut next = Some(job);
        // What waits is answered together: a page asks for all its blocks at once.
        while let Some(job) = next {
            match job {
                Job::Check(text) => {
                    let found = check(&checkers, &text);
                    done.push((text, found));
                }
                Job::Suggest(word, answer) => {
                    let _ = answer.send(suggestions(&checkers, &word));
                }
                Job::Learn(word) => {
                    let word = HSTRING::from(word);
                    // SAFETY: the word outlives the call.
                    checkers.iter().for_each(|checker| drop(unsafe { checker.Add(&word) }));
                }
            }
            next = if done.len() < 60 { jobs.try_recv().ok() } else { None };
        }
        if done.is_empty() {
            continue;
        }
        let _ = slint::invoke_from_event_loop(move || {
            let mut any = false;
            KNOWN.with_borrow_mut(|known| {
                for (text, found) in done {
                    any |= !found.is_empty();
                    known.insert(text, Some(Rc::new(found)));
                }
            });
            if any {
                crate::with_shell(|shell| shell.editor.spelled());
            }
        });
    }
}

/// Wrong is what every language calls wrong.
fn check(checkers: &[ISpellChecker], text: &str) -> Vec<Range<usize>> {
    let mut lists = checkers.iter().map(|checker| errors(checker, text));
    let Some(mut found) = lists.next() else { return Vec::new() };
    for other in lists {
        found.retain(|range| other.contains(range));
    }
    found.retain(|range| text.get(range.clone()).is_some_and(is_a_word));
    found
}

/// Names of files, codes and addresses are not for a dictionary.
fn is_a_word(word: &str) -> bool {
    word.chars().count() > 1
        && word.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'))
        && !word.chars().skip(1).any(char::is_uppercase)
}

fn errors(checker: &ISpellChecker, text: &str) -> Vec<Range<usize>> {
    // Windows counts in halves of UTF-16.
    let mut places = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        places.extend(std::iter::repeat_n(at, c.len_utf16()));
    }
    places.push(text.len());
    let mut out = Vec::new();
    // SAFETY: the text outlives the list that is made from it.
    unsafe {
        let Ok(list) = checker.Check(&HSTRING::from(text)) else { return out };
        loop {
            let mut error = None;
            if list.Next(&mut error).is_err() {
                break;
            }
            let Some(error) = error else { break };
            let (Ok(start), Ok(length)) = (error.StartIndex(), error.Length()) else { break };
            let end = (start + length) as usize;
            if let (Some(from), Some(to)) = (places.get(start as usize), places.get(end)) {
                out.push(*from..*to);
            }
        }
    }
    out
}

fn suggestions(checkers: &[ISpellChecker], word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let word = HSTRING::from(word);
    for checker in checkers {
        // SAFETY: Windows makes each text, and it is given back after it was copied.
        unsafe {
            let Ok(list) = checker.Suggest(&word) else { continue };
            for _ in 0..6 {
                let mut one = [PWSTR::null()];
                let mut count = 0;
                let _ = list.Next(&mut one, Some(&mut count));
                if count == 0 || one[0].is_null() {
                    break;
                }
                if let Ok(text) = one[0].to_string()
                    && !out.contains(&text)
                {
                    out.push(text);
                }
                CoTaskMemFree(Some(one[0].0 as *const _));
            }
        }
    }
    out.truncate(7);
    out
}

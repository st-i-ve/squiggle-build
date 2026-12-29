//! Settings, tabs and days.

use notes_model::day::Day;
use notes_model::settings::{PageWidth, Settings, Theme};
use notes_model::tabs::{Tab, Tabs, View};

fn page(id: u32) -> View {
    View::Page(id)
}

fn views(tabs: &Tabs) -> Vec<View> {
    tabs.list().iter().map(|tab| tab.view).collect()
}

fn three() -> Tabs {
    let mut tabs = Tabs::new(page(1));
    tabs.open(page(2), true);
    tabs.open(page(3), true);
    tabs
}

#[test]
fn settings_survive_damage_and_newer_versions() {
    let mut settings = Settings::from_json(r#"{"theme":7,"text-size":99,"font":"Georgia","new":[1]}"#);
    assert_eq!(settings.theme(), Theme::System);
    assert_eq!(settings.text_size(), 24.0);
    assert_eq!(settings.font(), "Georgia");
    assert_eq!(settings.page_width(), PageWidth::Normal);
    assert!(settings.set("theme", "light"));
    assert!(!settings.set("theme", "light"));
    let again = Settings::from_json(&settings.to_json());
    assert_eq!(again, settings);
    assert!(again.to_json().contains("\"new\""));
    assert_eq!(again.theme(), Theme::Light);
    assert_eq!(Settings::from_json("nonsense"), Settings::default());
}

#[test]
fn tabs_open_beside_the_one_in_front() {
    let mut tabs = Tabs::new(page(1));
    tabs.open(page(2), false);
    tabs.open(page(3), false);
    assert_eq!(views(&tabs), [page(1), page(3), page(2)]);
    assert_eq!(tabs.active(), 0);
    tabs.open(View::AllPages, true);
    assert_eq!(tabs.current().view, View::AllPages);
}

#[test]
fn closing_and_reopening() {
    let mut tabs = three();
    assert!(tabs.close(2));
    assert_eq!(tabs.current().view, page(2));
    assert!(tabs.close(0));
    assert_eq!(tabs.current().view, page(2));
    assert!(!tabs.close(0), "the last tab stays");
    assert!(tabs.reopen());
    assert_eq!((tabs.active(), tabs.current().view), (0, page(1)));
    assert!(tabs.reopen());
    assert_eq!(views(&tabs), [page(1), page(2), page(3)]);
    assert!(!tabs.reopen());
    tabs.close_others(1);
    assert_eq!(views(&tabs), [page(2)]);
    assert!(tabs.reopen());
    assert_eq!(views(&tabs), [page(1), page(2)]);
}

#[test]
fn stepping_goes_round() {
    let mut tabs = three();
    assert!(tabs.step(1));
    assert_eq!(tabs.active(), 0);
    assert!(tabs.step(-1));
    assert_eq!(tabs.active(), 2);
    assert!(!Tabs::new(page(1)).step(1));
}

#[test]
fn moving_keeps_the_same_tab_in_front() {
    for active in 0..3 {
        for from in 0..3 {
            for to in 0..3 {
                let mut tabs = three();
                tabs.pick(active);
                let front = tabs.current();
                assert_eq!(tabs.move_tab(from, to), from != to);
                assert_eq!(tabs.current(), front, "{active} {from} {to}");
            }
        }
    }
}

#[test]
fn two_pages_beside_each_other() {
    let mut tabs = Tabs::new(page(1));
    assert!(!tabs.set_side(Some(1)), "never the same page twice");
    assert!(tabs.set_side(Some(2)));
    assert!(tabs.swap());
    assert_eq!(tabs.current(), Tab { view: page(2), side: Some(1), flipped: true });
    tabs.go(page(1));
    assert_eq!((tabs.current().view, tabs.current().side), (page(1), None));
    tabs.set_side(Some(2));
    tabs.go(View::AllPages);
    assert_eq!(tabs.current().side, None);
    assert!(!tabs.swap());
}

#[test]
fn deleted_pages_leave_the_tabs() {
    let mut tabs = three();
    tabs.pick(1);
    tabs.set_side(Some(9));
    tabs.forget(|view| view == page(2) || view == page(1), page(5));
    assert_eq!(views(&tabs), [page(9), page(3)]);
    assert_eq!(tabs.current().view, page(9));
    tabs.forget(|_| true, page(5));
    assert_eq!(views(&tabs), [page(5)]);
}

#[test]
fn tabs_come_back_from_disk() {
    let mut tabs = three();
    tabs.set_side(Some(1));
    tabs.open(View::Collection(4), false);
    let value = tabs.to_value(|view| match view {
        View::Page(id) => Some(format!("p{id}")),
        View::Collection(id) => Some(format!("c{id}")),
        View::AllPages | View::Stickies => None,
    });
    let number = |name: &str| name[1..].parse::<u32>().ok();
    let back = Tabs::from_value(&value, number, number).unwrap();
    assert_eq!(back, tabs);
    // Page 1 and the collection are gone; the tab in front keeps its place.
    let some = |name: &str| number(name).filter(|id| *id != 1);
    let back = Tabs::from_value(&value, some, |_| None).unwrap();
    assert_eq!(views(&back), [page(2), page(3)]);
    assert_eq!(back.current(), Tab::new(page(3)));
    assert_eq!(Tabs::from_value(&value, |_| None, |_| None), None);
    assert_eq!(Tabs::from_value(&serde_json::json!(3), number, number), None);
    // The sticky notes have no name and are always there.
    let wall = Tabs::new(View::Stickies);
    assert_eq!(Tabs::from_value(&wall.to_value(|_| None), |_| None, |_| None), Some(wall));
}

#[test]
fn days() {
    let day = Day::parse("2026-12-26").unwrap();
    assert_eq!(day.title(), "Saturday 26 December 2026");
    assert_eq!(day.to_string(), "2026-12-26");
    assert_eq!(Day::new(1970, 1, 1).unwrap().number(), 0);
    assert_eq!(day.plus(6).to_string(), "2027-01-01");
    assert_eq!(Day::parse("2024-02-28").unwrap().plus(2).to_string(), "2024-03-01");
    assert_eq!(Day::parse("2024-01-31").unwrap().plus_months(1).to_string(), "2024-02-29");
    assert_eq!(Day::parse("2024-01-31").unwrap().plus_months(-1).to_string(), "2023-12-31");
    for bad in ["2025-02-29", "2025-13-01", "today", "2025-01", "2025-01-01-01", ""] {
        assert_eq!(Day::parse(bad), None, "{bad}");
    }
    for number in (-200_000..200_000).step_by(37) {
        assert_eq!(Day::from_number(number).number(), number);
    }
}

#[test]
fn a_month_as_six_weeks() {
    let day = Day::parse("2026-12-26").unwrap();
    let monday = day.month_grid(true);
    assert_eq!(monday.len(), 42);
    assert_eq!(monday[0].to_string(), "2026-11-30");
    assert_eq!(monday[1].to_string(), "2026-12-01");
    assert_eq!(day.month_grid(false)[0].to_string(), "2026-11-29");
}

// ---- collections ----

mod lists {
    use notes_model::collections::*;
    use notes_model::day::Day;

    const HOUR: u64 = 3_600_000;

    fn clock() -> Clock {
        Clock { today: Day::parse("2026-12-26").unwrap(), offset: 3 * HOUR as i64 }
    }

    fn at(day: &str, hour: u64) -> u64 {
        Day::parse(day).unwrap().number() as u64 * 24 * HOUR + hour * HOUR
    }

    fn rule(field: &str, op: &str, value: &str) -> Rule {
        Rule { field: field.into(), op: op.into(), value: value.into() }
    }

    fn page() -> Facts {
        Facts {
            uid: "a".repeat(32),
            title: "Plan for Naivasha".into(),
            tags: vec!["Work".into()],
            created: at("2026-12-01", 12),
            // 22:00 in world time is the next day three hours to the east.
            edited: at("2026-12-19", 22),
            ..Default::default()
        }
    }

    #[test]
    fn rules_look_at_the_page() {
        let fits = |r: Rule| r.fits(&page(), &clock());
        assert_eq!(fits(rule("title", "has", "naivasha")), Some(true));
        assert_eq!(fits(rule("title", "not", "naivasha")), Some(false));
        assert_eq!(fits(rule("title", "starts", "plan")), Some(true));
        assert_eq!(fits(rule("tag", "is", "work")), Some(true));
        assert_eq!(fits(rule("tag", "none", "")), Some(false));
        assert_eq!(fits(rule("journal", "yes", "")), Some(false));
        assert_eq!(fits(rule("favourite", "no", "")), Some(true));
        // Seven days that end today begin on the 20th.
        assert_eq!(fits(rule("edited", "last", "7")), Some(true));
        assert_eq!(fits(rule("edited", "last", "1")), Some(false));
        assert_eq!(fits(rule("created", "from", "2026-12-01")), Some(true));
        assert_eq!(fits(rule("created", "before", "2026-12-01")), Some(false));
    }

    #[test]
    fn unfinished_and_unknown_rules_say_nothing() {
        for r in [rule("title", "has", " "), rule("created", "from", "soon"), rule("mood", "is", "x")] {
            assert_eq!(r.fits(&page(), &clock()), None);
            assert_eq!(fits_all(&[r], false, &page(), &clock()), None);
        }
        // A collection without rules has only the pages put in by hand.
        let mut own = Collection::new("b".repeat(32), "Trips");
        assert!(!own.has(&page(), &clock()));
        assert!(own.toggle(&page().uid));
        assert!(own.has(&page(), &clock()));
        assert!(!own.toggle(&page().uid));
    }

    #[test]
    fn one_or_all_rules() {
        let rules = [rule("tag", "is", "work"), rule("title", "has", "nothing")];
        assert_eq!(fits_all(&rules, true, &page(), &clock()), Some(true));
        assert_eq!(fits_all(&rules, false, &page(), &clock()), Some(false));
    }

    #[test]
    fn a_new_comparison_keeps_a_value_it_can_use() {
        let mut r = Rule::new(0);
        r.value = "x".into();
        r.set_op("starts");
        assert_eq!(r.value, "x");
        let mut r = Rule::new(2);
        assert_eq!(r.value, "7");
        r.set_op("before");
        assert_eq!(r.value, "");
    }

    #[test]
    fn collections_keep_what_they_do_not_know() {
        let uid = "c".repeat(32);
        let json = format!(
            r#"{{"collections":[{{"uid":"{uid}","title":"T","colour":3,
            "rules":[{{"field":"mood","op":"is","value":"good"}}]}},{{"title":"no name"}}]}}"#
        );
        let list = from_json(&json).unwrap();
        assert_eq!(list.len(), 1);
        let again = to_json(&list);
        assert!(again.contains("\"colour\":3") && again.contains("mood"));
        assert_eq!(from_json(&again).unwrap(), list);
        assert!(from_json("{").is_none());
    }

    #[test]
    fn sorts() {
        let one = |title: &str, edited| Facts { title: title.into(), edited, ..Default::default() };
        let mut pages = vec![one("", 5), one("b", 1), one("A", 3)];
        let titles = |p: &[Facts]| p.iter().map(|p| p.title.clone()).collect::<Vec<_>>();
        Sort::Title.order(&mut pages, false);
        assert_eq!(titles(&pages), ["A", "b", ""]);
        Sort::Edited.order(&mut pages, false);
        assert_eq!(titles(&pages), ["", "A", "b"]);
        Sort::Edited.order(&mut pages, true);
        assert_eq!(titles(&pages), ["b", "A", ""]);
    }
}

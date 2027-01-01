//! The list of workspaces.

use notes_model::library::{Library, new_uid};
use notes_model::spaces::{HOME, Spaces, clean_name, is_id, letter};

#[test]
fn starts_with_the_first_one() {
    let spaces = Spaces::default();
    assert_eq!(spaces.current(), HOME);
    assert_eq!(spaces.shown().count(), 1);
    assert_eq!(Spaces::from_json("{}").unwrap(), spaces);
    assert!(Spaces::from_json("[1]").is_err());
    assert!(Spaces::from_json("{\"spaces\":").is_err());
}

#[test]
fn survives_saving_with_what_is_unknown() {
    let id = new_uid();
    let mut spaces = Spaces::default();
    assert!(spaces.add(&id, "  Work \n and more "));
    assert!(!spaces.add(&id, "Again"));
    spaces.set_current(&id);
    spaces.person = "me.png".into();
    assert_eq!(spaces.set_picture(&id, "a.png"), "");
    assert_eq!(spaces.set_picture(&id, "b.png"), "a.png");
    let again = Spaces::from_json(&spaces.to_json()).unwrap();
    assert_eq!(again, spaces);
    assert_eq!(again.get(&id).unwrap().name, "Work and more");
    assert_eq!(again.current(), id);
    let newer = format!(r#"{{"new":1,"spaces":[{{"id":"{id}","name":"Work","mark":2}}]}}"#);
    let kept = Spaces::from_json(&newer).unwrap().to_json();
    assert!(kept.contains("\"new\"") && kept.contains("\"mark\""));
}

#[test]
fn ids_never_lead_out_of_the_folder() {
    let mut spaces = Spaces::default();
    for bad in ["", "..", "../home", "a/b", "C:\\Users", "home ", "HOME", HOME] {
        assert!(!spaces.add(bad, "Bad"), "{bad}");
    }
    assert!(is_id(HOME) && is_id(&new_uid()) && !is_id("..") && !is_id("pages"));
    let json = r#"{"current":"..","spaces":[{"id":"..","name":"Bad"},{"id":"pages","name":"Bad"},7]}"#;
    let read = Spaces::from_json(json).unwrap();
    assert_eq!(read.shown().count(), 1);
    assert_eq!(read.current(), HOME);
}

#[test]
fn only_a_removed_one_can_be_forgotten() {
    let id = new_uid();
    let mut spaces = Spaces::default();
    spaces.add(&id, "Old");
    spaces.set_current(&id);
    assert!(spaces.forget(&id).is_none());
    spaces.set_removed(&id, true);
    assert_eq!((spaces.shown().count(), spaces.removed().count()), (1, 1));
    // The one that was open last is not in the list any more.
    assert_eq!(spaces.current(), HOME);
    spaces.set_removed(&id, false);
    assert_eq!(spaces.current(), id);
    spaces.set_removed(&id, true);
    assert_eq!(spaces.forget(&id).unwrap().name, "Old");
    spaces.set_removed(HOME, true);
    assert_eq!(spaces.shown().count(), 1);
    assert!(spaces.forget(HOME).is_none());
    let hidden = r#"{"spaces":[{"id":"home","removed":true}]}"#;
    assert_eq!(Spaces::from_json(hidden).unwrap().shown().count(), 1);
}

#[test]
fn lost_folders_come_back() {
    let (a, b) = (new_uid(), new_uid());
    let mut spaces = Spaces::default();
    spaces.add(&a, "Known");
    assert!(spaces.adopt(vec![b.clone(), a.clone(), "x".into()]));
    assert!(!spaces.adopt(vec![b.clone(), a]));
    assert_eq!(spaces.get(&b).unwrap().name, "Workspace 2");
}

#[test]
fn names_and_letters() {
    assert_eq!(clean_name(" a\t b\n"), "a b");
    assert_eq!(clean_name(&"x".repeat(90)).len(), 60);
    let mut spaces = Spaces::default();
    spaces.rename(HOME, "  ");
    assert_eq!(spaces.get(HOME).unwrap().name, "My notes");
    spaces.rename(HOME, "evee");
    assert_eq!(spaces.get(HOME).unwrap().name, "evee");
    assert_eq!((letter("evee"), letter("(work)"), letter("")), ("E".into(), "W".into(), String::new()));
}

#[test]
fn recent_pages_with_the_open_one_first() {
    let mut library = Library::default();
    let ids: Vec<u32> = ["a", "b", "c"].iter().map(|title| library.add(title, None)).collect();
    assert!(library.recents(5).is_empty());
    for id in &ids {
        library.current = *id;
        library.opened(*id);
    }
    let names = |library: &Library, most| -> String {
        library.recents(most).iter().map(|page| page.title.as_str()).collect()
    };
    assert_eq!(names(&library, 5), "cba");
    assert_eq!(names(&library, 2), "cb");
    library.trash_page(ids[1]);
    assert_eq!(names(&library, 5), "ca");
    library.recents_open = false;
    assert!(!Library::from_json(&library.to_json()).unwrap().recents_open);
}

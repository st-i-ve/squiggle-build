//! Tests of the page tree, favourites, the Trash, deleting for good, lasting names and search.

use notes_model::from_json;
use notes_model::library::{
    Hit, Library, NewPage, PageText, Place, files_to_delete, is_uid, new_uid, search,
};

/// a, b (with c, which has d), e
fn sample() -> (Library, [u32; 5]) {
    let mut lib = Library::default();
    let a = lib.add("a", None);
    let b = lib.add("b", None);
    let c = lib.add("c", Some(b));
    let d = lib.add("d", Some(c));
    let e = lib.add("e", None);
    lib.current = a;
    (lib, [a, b, c, d, e])
}

fn ids(lib: &Library) -> Vec<(u32, usize)> {
    lib.rows().iter().map(|row| (row.id, row.depth)).collect()
}

#[test]
fn nested_pages_show_under_open_ones() {
    let (mut lib, [a, b, c, d, e]) = sample();
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (c, 1), (d, 2), (e, 0)]);
    lib.get_mut(b).unwrap().open = false;
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (e, 0)]);
    assert!(lib.rows()[1].has_children);
    lib.reveal(d);
    assert_eq!(ids(&lib).len(), 5);
}

#[test]
fn lines_beside_the_tree_end_at_the_last_page() {
    // a, b (with c, which has d, and x), e
    let (mut lib, [_, b, _, _, _]) = sample();
    lib.add("x", Some(b));
    let rows: Vec<(bool, u32)> = lib.rows().iter().map(|row| (row.last, row.through)).collect();
    // The line under b passes beside d, on its way to x.
    assert_eq!(rows, vec![(false, 0), (false, 0), (false, 0), (true, 1), (true, 0), (true, 0)]);
    lib.reveal(b);
    assert_eq!(lib.rows().iter().filter(|row| row.last).count(), 3);
}

#[test]
fn rows_of_a_database_stay_out_of_the_tree() {
    // c is a row of a database on b, with d in it. e is one too, but a page of its own.
    let (mut lib, [a, b, c, d, e]) = sample();
    let uid = |lib: &Library, id: u32| lib.get(id).unwrap().uid.clone();
    let owners = [c, e].map(|id| (uid(&lib, id), uid(&lib, b))).into_iter().collect();
    assert!(lib.set_entries(&owners));
    assert!(!lib.set_entries(&owners));
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (e, 0)]);
    assert!(!lib.rows()[1].has_children);
    // Behind b comes e, not into b before a page that nobody sees.
    let place = lib.place_at(a, 1, 0.9, 0).unwrap();
    assert_eq!((place.parent, place.before), (None, Some(e)));
    // The database page is lit for them.
    assert_eq!((lib.stand_in(c), lib.stand_in(d), lib.stand_in(e)), (b, b, e));

    // Known at the next start, before any page was read.
    let again = Library::from_json(&lib.to_json()).unwrap();
    assert_eq!(again.rows().len(), 3);

    lib.entries_shown = true;
    assert_eq!(ids(&lib).len(), 5);
    assert_eq!(lib.stand_in(d), d);
    lib.entries_shown = false;
    // The database is gone: its pages are back.
    assert!(lib.set_entries(&Default::default()));
    assert_eq!(ids(&lib).len(), 5);
}

#[test]
fn opening_a_branch_closes_the_others() {
    let (mut lib, [a, b, c, d, e]) = sample();
    let x = lib.add("x", Some(e));
    assert!(lib.any_open());
    lib.close_all();
    assert!(!lib.any_open());
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (e, 0)]);

    lib.one_branch = true;
    lib.reveal(d);
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (c, 1), (d, 2), (e, 0)]);
    lib.toggle(e);
    assert_eq!(ids(&lib), vec![(a, 0), (b, 0), (e, 0), (x, 1)]);
    lib.toggle(e);
    assert_eq!(ids(&lib).len(), 3);

    lib.one_branch = false;
    lib.reveal(d);
    lib.toggle(e);
    assert_eq!(ids(&lib).len(), 6);
    // It shows already, so nothing closes.
    lib.one_branch = true;
    lib.reveal(d);
    assert_eq!(ids(&lib).len(), 6);
}

#[test]
fn trash_takes_nested_pages_along_and_gives_them_back() {
    let (mut lib, [a, b, c, d, e]) = sample();
    assert_eq!(lib.trash_page(b), Some(a)); // The current page stays.
    assert_eq!(ids(&lib), vec![(a, 0), (e, 0)]);
    assert!(lib.in_trash(d));
    assert_eq!(lib.trash().len(), 1);
    lib.restore(b);
    assert_eq!(ids(&lib), vec![(a, 0), (e, 0), (b, 0), (c, 1), (d, 2)]);
    assert!(!lib.in_trash(d));
}

#[test]
fn deleting_the_current_page_shows_a_neighbour() {
    let (mut lib, [a, b, c, d, e]) = sample();
    lib.current = d;
    assert_eq!(lib.trash_page(c), Some(b)); // c has no sibling above, so its parent.
    lib.current = a;
    assert_eq!(lib.trash_page(a), Some(b)); // Nothing above, so the one below.
    lib.current = b;
    assert_eq!(lib.trash_page(b), Some(e));
    lib.current = e;
    assert_eq!(lib.trash_page(e), None);
}

#[test]
fn restoring_without_the_parent_goes_to_the_top() {
    let (mut lib, [_, b, c, d, _]) = sample();
    lib.trash_page(c);
    lib.trash_page(b);
    lib.restore(c);
    assert_eq!(lib.get(c).unwrap().parent, None);
    assert!(!lib.in_trash(d));
    assert!(lib.in_trash(b));
}

#[test]
fn ids_are_never_reused_and_files_are_adopted_once() {
    let (mut lib, [.., e]) = sample();
    lib.trash_page(e);
    lib.forget(&[e]);
    assert_eq!(lib.add("new", None), e + 1);

    let uid = new_uid();
    let count = lib.pages().len();
    lib.adopt(&uid, "by name");
    lib.adopt("7", "by number");
    assert_eq!(lib.pages().len(), count + 2);
    assert_eq!(lib.pages().last().unwrap().old, Some(7));
    for name in [uid.as_str(), "7", "007", "..", "CON", "notes"] {
        lib.adopt(name, "again");
    }
    assert_eq!(lib.pages().len(), count + 2);
}

#[test]
fn names_of_pages_are_safe_in_a_path_and_differ() {
    assert!(is_uid(&new_uid()));
    assert_ne!(new_uid(), new_uid());
    assert!(!is_uid("../../../../../../../../windows/x"));
    assert!(!is_uid("0123456789ABCDEF0123456789abcdef"));
}

#[test]
fn the_list_survives_a_file_and_bad_edits() {
    let (mut lib, [a, b, c, ..]) = sample();
    lib.get_mut(b).unwrap().icon = Some("star".into());
    lib.toggle_favourite(c);
    lib.opened(b);
    lib.opened(a);
    lib.settle();
    let again = Library::from_json(&lib.to_json()).unwrap();
    assert_eq!(again.pages(), lib.pages());
    assert_eq!(again.current, a);
    assert!(again.is_favourite(c));
    assert_eq!(again.by_recent(), lib.by_recent());

    // A loop, a missing parent, a repeated page and a name that would leave the folder.
    let (x, y, z) = (new_uid(), new_uid(), new_uid());
    let json = format!(
        r#"{{"version":2,"pages":[
        {{"uid":"{x}","title":"x","parent":"{y}","open":true}},
        {{"uid":"{y}","title":"y","parent":"{x}","open":true}},
        {{"uid":"{z}","title":"z","parent":"gone"}},
        {{"uid":"{z}","title":"copy"}},
        {{"uid":"../../secret","title":"bad"}}]}}"#
    );
    let lib = Library::from_json(&json).unwrap();
    assert_eq!(lib.rows().len(), 4);
    assert!(lib.to_json().contains(r#""parent": "gone""#)); // It may still arrive.
    assert!(lib.pages().iter().all(|page| is_uid(&page.uid)));
    assert!(Library::from_json("{").is_err());
    assert!(Library::from_json(r#"{"version":3,"pages":[]}"#).is_err());
}

#[test]
fn lists_of_version_03_keep_every_page_and_link() {
    let json = r#"{"version":1,"current":3,"sidebar":false,"pages":[
        {"id":1,"title":"x","parent":2,"open":true},
        {"id":2,"title":"y","open":true,"icon":"star"},
        {"id":3,"title":"z","parent":9},
        {"id":3,"title":"copy"},
        {"id":8,"title":"old","trashed":true}]}"#;
    let lib = Library::from_json(json).unwrap();
    let titles: Vec<&str> = lib.pages().iter().map(|page| page.title.as_str()).collect();
    assert_eq!(titles, vec!["x", "y", "z", "old"]);
    assert_eq!(lib.get(lib.current).unwrap().title, "z");
    assert_eq!(lib.trash().len(), 1);

    // Saving and loading keeps the names, and the numbers that say which old file is whose.
    let again = Library::from_json(&lib.to_json()).unwrap();
    let names = |lib: &Library| -> Vec<(String, Option<u32>)> {
        lib.pages().iter().map(|page| (page.uid.clone(), page.old)).collect()
    };
    assert_eq!(names(&again), names(&lib));
    assert_eq!(again.get(1).unwrap().parent, Some(2));
    assert!(again.knows_file("8"));

    let page = r#"{"title":"t","blocks":[{"type":"page","data":{"page":2}},
        {"type":"page","data":{"page":77}},{"type":"new","keep":[1]}]}"#;
    let page = lib.convert_page(page).unwrap();
    assert!(page.contains(&lib.get(2).unwrap().uid));
    assert!(page.contains("77") && page.contains(r#""keep":[1]"#));
    assert!(lib.convert_page("half a fi").is_none());
}

#[test]
fn many_pages_can_be_added_at_once() {
    let (mut lib, [a, ..]) = sample();
    let (x, y) = (new_uid(), new_uid());
    let new = |uid: &str, parent: Option<&str>, title: &str| NewPage {
        uid: uid.into(),
        parent: parent.map(Into::into),
        title: title.into(),
        icon: None,
    };
    let known = lib.get(a).unwrap().uid.clone();
    lib.add_all(vec![new(&x, None, "x"), new(&y, Some(x.as_str()), "y"), new(&known, None, "again")]);
    assert_eq!(lib.pages().len(), 7);
    let (x, y) = (lib.by_uid(&x).unwrap(), lib.by_uid(&y).unwrap());
    assert_eq!(lib.get(y).unwrap().parent, Some(x));
    // What comes in is closed.
    assert!(!lib.get(x).unwrap().open);
    assert_eq!(lib.get(a).unwrap().title, "a");
}

#[test]
fn pages_from_another_device_find_their_place_and_parent() {
    let (mut lib, [a, b, ..]) = sample();
    lib.settle();
    let place = |lib: &Library, id: u32| lib.get(id).unwrap().place;
    assert!(place(&lib, a) < place(&lib, b));
    let (parent, child) = (new_uid(), new_uid());
    let between = (place(&lib, a) + place(&lib, b)) / 2;

    lib.put(&child, "child".into(), None, Some(parent.clone()), false, between);
    lib.have_put();
    let id = lib.by_uid(&child).unwrap();
    assert_eq!(ids(&lib)[1], (id, 0));
    // Waiting for its parent is remembered.
    let mut lib = Library::from_json(&lib.to_json()).unwrap();
    lib.put(&parent, "parent".into(), Some("star".into()), None, false, 1);
    lib.have_put();
    let (above, id) = (lib.by_uid(&parent).unwrap(), lib.by_uid(&child).unwrap());
    assert_eq!(lib.get(id).unwrap().parent, Some(above));
    assert_eq!(ids(&lib)[0], (above, 0));

    // Each device moved one page into the other.
    lib.put(&parent, "parent".into(), None, Some(child.clone()), false, 1);
    lib.have_put();
    assert!(lib.pages().iter().all(|page| lib.ancestors(page.id).len() < 5));

    let gone = lib.remove_gone(&[parent.clone(), "unknown".into()]);
    assert_eq!(gone.len(), 1);
    assert!(lib.was_deleted(&parent));
    lib.put(&parent, "back".into(), None, None, false, 1);
    assert!(!lib.was_deleted(&parent));
}

#[test]
fn a_moved_page_is_the_only_one_with_a_new_place() {
    let (mut lib, [a, b, c, d, e]) = sample();
    lib.settle();
    let places = |lib: &Library, ids: [u32; 4]| ids.map(|id| lib.get(id).unwrap().place);
    let before = places(&lib, [a, b, c, d]);
    lib.move_page(e, None, Some(a));
    lib.settle();
    assert_eq!(places(&lib, [a, b, c, d]), before);
    assert!(lib.get(e).unwrap().place < before[0]);
}

// ---- moving ----

#[test]
fn pages_move_between_and_into_others() {
    let (mut lib, [a, b, c, d, e]) = sample();
    assert!(lib.move_page(e, None, Some(a)));
    assert_eq!(ids(&lib), vec![(e, 0), (a, 0), (b, 0), (c, 1), (d, 2)]);
    assert!(lib.move_page(c, Some(a), None));
    assert_eq!(ids(&lib), vec![(e, 0), (a, 0), (c, 1), (d, 2), (b, 0)]);
    assert!(lib.move_page(d, None, None));
    assert_eq!(ids(&lib), vec![(e, 0), (a, 0), (c, 1), (b, 0), (d, 0)]);
}

#[test]
fn a_page_cannot_go_into_itself_or_the_trash() {
    let (mut lib, [a, b, c, d, e]) = sample();
    let before = ids(&lib);
    assert!(!lib.move_page(b, Some(b), None));
    assert!(!lib.move_page(b, Some(d), None));
    assert!(!lib.move_page(a, None, Some(b))); // It is there already.
    assert!(!lib.move_page(e, None, None));
    assert!(!lib.move_page(a, None, Some(c))); // c is not at the top level.
    assert_eq!(ids(&lib), before);
    lib.trash_page(b);
    assert!(!lib.move_page(a, Some(c), None));
    assert!(!lib.move_page(c, None, None));
}

#[test]
fn a_drop_goes_where_the_pointer_is() {
    let (lib, [a, b, c, d, e]) = sample();
    let place = |parent, before, depth, inside| Some(Place { parent, before, depth, inside });
    // Rows: a, b, c, d, e.
    assert_eq!(lib.place_at(e, 0, 0.1, 0), place(None, Some(a), 0, false));
    assert_eq!(lib.place_at(e, 0, 0.5, 0), place(Some(a), None, 1, true));
    assert_eq!(lib.place_at(e, 0, 0.9, 0), place(None, Some(b), 0, false));
    // Below an open page means first in it.
    assert_eq!(lib.place_at(e, 1, 0.9, 0), place(Some(b), Some(c), 1, false));
    // Below the last page of a branch, moving left takes it further out.
    assert_eq!(lib.place_at(a, 3, 0.9, 2), place(Some(c), None, 2, false));
    assert_eq!(lib.place_at(a, 3, 0.9, 1), place(Some(b), None, 1, false));
    assert_eq!(lib.place_at(a, 3, 0.9, 0), place(None, Some(e), 0, false));
    // Not into itself.
    assert_eq!(lib.place_at(b, 1, 0.9, 0), None);
    assert_eq!(lib.place_at(b, 3, 0.5, 0), None);
    assert_eq!(lib.place_at(b, 9, 0.5, 0), None);
    assert_eq!(lib.place_at(d, 2, 0.9, 0), place(None, Some(e), 0, false));
}

// ---- favourites and recent pages ----

#[test]
fn favourites_leave_with_the_trash_and_come_back() {
    let (mut lib, [_, b, c, _, e]) = sample();
    lib.toggle_favourite(e);
    lib.toggle_favourite(c);
    let titles = |lib: &Library| -> Vec<String> {
        lib.favourites().iter().map(|page| page.title.clone()).collect()
    };
    assert_eq!(titles(&lib), vec!["e", "c"]);
    lib.trash_page(b);
    assert_eq!(titles(&lib), vec!["e"]);
    lib.restore(b);
    assert_eq!(titles(&lib), vec!["e", "c"]);
    lib.toggle_favourite(e);
    assert_eq!(titles(&lib), vec!["c"]);
}

#[test]
fn the_switcher_starts_with_the_page_before_this_one() {
    let (mut lib, [a, b, c, d, e]) = sample();
    for id in [a, d, b] {
        lib.opened(id);
        lib.current = id;
    }
    assert_eq!(lib.by_recent(), vec![d, a, c, e, b]);
    lib.trash_page(d);
    assert_eq!(lib.by_recent(), vec![a, c, e, b]);
}

// ---- deleting for good ----

#[test]
fn deleting_for_good_takes_only_that_page_and_its_nested_ones() {
    let (mut lib, [a, b, c, d, e]) = sample();
    assert!(lib.forget(&[a]).is_empty()); // Not in the Trash, so it stays.
    lib.trash_page(d);
    lib.trash_page(b);
    lib.trash_page(e);
    // d was deleted by itself before, so it has its own row and stays.
    assert_eq!(lib.with_nested(b), vec![b, c]);
    let gone = lib.forget(&lib.with_nested(b));
    assert_eq!(gone.len(), 2);
    assert_eq!(lib.get(d).unwrap().parent, None);
    assert_eq!(lib.trash().len(), 2);
    lib.restore(d);
    assert_eq!(ids(&lib), vec![(a, 0), (d, 0)]);
    assert_eq!(lib.all_trashed(), vec![e]);

    // A file that could not be deleted must not come back as a page.
    let lib = Library::from_json(&lib.to_json()).unwrap();
    assert!(lib.was_deleted(&gone[0].uid));
    assert!(!lib.was_deleted(&lib.pages()[0].uid));
}

/// What `Doc::files` says about a page with these files, or `None` if it cannot be read.
fn files(json: &str) -> Option<Vec<String>> {
    from_json(json).ok().map(|doc| doc.files())
}

#[test]
fn files_go_only_if_no_other_page_uses_them() {
    let gone = files(
        r#"{"title":"","blocks":[{"type":"image","data":{"file":"1.png"}},
            {"type":"file","data":{"file":"2.pdf"}},{"type":"image","data":{"file":"3.png"}},
            {"type":"image","data":{"file":"3.png"}}]}"#,
    );
    // Also a block of a newer version counts, wherever it keeps the name.
    let kept = files(
        r#"{"title":"","blocks":[{"type":"gallery","items":[{"file":"2.PDF"}]},
            {"type":"p","text":[{"t":"1.png"}]}]}"#,
    );
    let gone = [gone];
    assert_eq!(files_to_delete(&gone, &[kept.clone()]), vec!["1.png", "3.png"]);
    assert_eq!(files_to_delete(&gone, &[]), vec!["1.png", "2.pdf", "3.png"]);
}

#[test]
fn an_unreadable_page_keeps_every_file() {
    let one = files(r#"{"title":"","blocks":[{"type":"image","data":{"file":"1.png"}}]}"#);
    let bad = files(r#"{"title":"half a pa"#);
    assert!(one.is_some() && bad.is_none());
    assert!(files_to_delete(&[one.clone()], &[bad.clone()]).is_empty());
    assert!(files_to_delete(&[one, bad], &[]).is_empty());
}

#[test]
fn a_file_that_undo_can_bring_back_still_counts() {
    let json = r#"{"title":"","blocks":[{"type":"image","data":{"file":"1.png"}},
        {"type":"p","text":[]}]}"#;
    let mut doc = from_json(json).unwrap();
    doc.delete_blocks(0..1);
    assert_eq!(doc.files(), vec!["1.png"]);
}

// ---- search ----

fn find(query: &str, pages: &[(u32, &str, &str)]) -> Vec<Hit> {
    let texts: Vec<PageText> = pages.iter().map(|page| PageText::new(page.2.into())).collect();
    search(query, pages.iter().zip(&texts).map(|(page, text)| (page.0, page.1, Some(text))))
}

#[test]
fn search_finds_titles_first_then_text() {
    let pages = [
        (1, "Garden", "tomatoes\nwater the Harbour plants"),
        (4, "Old Harbour", ""),
        (2, "Harbour", "nothing"),
        (3, "Other", "nothing"),
    ];
    let hits = find("harbour", &pages);
    assert_eq!(hits.iter().map(|hit| hit.id).collect::<Vec<_>>(), vec![2, 4, 1]);
    assert_eq!(hits[0].line, "");
    assert_eq!(hits[2].line, "water the Harbour plants");
    // Words may be in different places, title and text alike.
    assert_eq!(find("garden TOMATO", &pages).len(), 1);
    // An empty search lists everything.
    assert_eq!(find("  ", &pages).len(), 4);
}

#[test]
fn long_lines_are_cut_around_the_match() {
    let line = format!("{} needle {}", "é".repeat(200), "x".repeat(300));
    let hits = find("needle", &[(1, "t", line.as_str())]);
    assert!(hits[0].line.starts_with('…'));
    assert!(hits[0].line.contains("needle"));
    assert!(hits[0].line.chars().count() <= 121);
}

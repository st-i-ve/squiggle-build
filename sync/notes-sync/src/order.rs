//! Merges the order of two lists of ids that came from one list.

use std::collections::{HashMap, HashSet};

use notes_model::place::in_order;

/// `keep` says which ids are in the result. An id that only one side moved goes where that side
/// put it; one that both moved goes where `remote` put it. New ids stay behind the id they were
/// put after.
pub fn merge<'a>(
    base: &[&'a str],
    local: &[&'a str],
    remote: &[&'a str],
    keep: impl Fn(&str) -> bool,
) -> Vec<String> {
    let in_base: HashMap<&str, usize> = base.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let in_remote: HashSet<&str> = remote.iter().copied().collect();
    let local_moved = moved(&in_base, local);
    let remote_moved = moved(&in_base, remote);
    let is_local = |id: &str| {
        !in_remote.contains(id) || (local_moved.contains(id) && !remote_moved.contains(id))
    };

    // What follows an id because the local side put it there.
    let mut follower: HashMap<Option<&'a str>, &'a str> = HashMap::new();
    let mut before = None;
    for id in local.iter().copied().filter(|id| keep(id)) {
        if is_local(id) {
            follower.insert(before, id);
        }
        before = Some(id);
    }

    let in_local: HashSet<&str> = local.iter().copied().collect();
    let mut out: Vec<String> = Vec::new();
    let mut chain = |out: &mut Vec<String>, after: Option<&'a str>| {
        let mut next = follower.remove(&after);
        while let Some(id) = next {
            out.push(id.to_string());
            next = follower.remove(&Some(id));
        }
    };
    chain(&mut out, None);
    for id in remote.iter().copied().filter(|id| keep(id)) {
        if !(in_local.contains(id) && is_local(id)) {
            out.push(id.to_string());
            chain(&mut out, Some(id));
        }
    }
    out
}

/// The ids that no longer stand in their old order.
fn moved<'a>(in_base: &HashMap<&str, usize>, side: &[&'a str]) -> HashSet<&'a str> {
    let known: Vec<&str> = side.iter().copied().filter(|id| in_base.contains_key(id)).collect();
    let places: Vec<usize> = known.iter().map(|id| in_base[id]).collect();
    let still = in_order(&places);
    known.into_iter().zip(still).filter(|(_, still)| !still).map(|(id, _)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(base: &str, local: &str, remote: &str) -> String {
        fn list(s: &str) -> Vec<&str> {
            s.split("").filter(|c| !c.is_empty()).collect()
        }
        let (b, l, r) = (list(base), list(local), list(remote));
        // Deleted on one side means gone.
        let keep = |id: &str| {
            (l.contains(&id) && r.contains(&id)) || !b.contains(&id)
        };
        merge(&b, &l, &r, keep).concat()
    }

    #[test]
    fn additions_and_deletions() {
        assert_eq!(run("abc", "abxc", "abc"), "abxc");
        assert_eq!(run("abc", "abxc", "yabc"), "yabxc");
        assert_eq!(run("abc", "abcx", "abcy"), "abcxy");
        assert_eq!(run("abc", "ac", "abcx"), "acx");
        assert_eq!(run("abc", "xabc", "bc"), "xbc");
        assert_eq!(run("", "ab", "cd"), "abcd");
    }

    #[test]
    fn moves() {
        assert_eq!(run("abcd", "dabc", "abcd"), "dabc");
        assert_eq!(run("abcd", "abcd", "dabc"), "dabc");
        assert_eq!(run("abcd", "dabc", "abxcd"), "dabxc");
        // Both moved the same one: the remote place.
        assert_eq!(run("abcd", "dabc", "adbc"), "adbc");
        // Behind something that the other side deleted.
        assert_eq!(run("abcd", "abcxd", "abd"), "abxd");
    }
}

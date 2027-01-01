//! Places in a list that several devices can change: one number for each entry, sorted by number
//! and then by name. Moving an entry changes only its own number, so moves made on two devices
//! do not get in each other's way.

/// Room between neighbours. Numbers stay far below 2^53, so any JSON reader keeps them exact.
const STEP: i64 = 1 << 20;

/// Marks a longest run of items that are already in rising order. The others were moved.
pub fn in_order<T: Ord>(items: &[T]) -> Vec<bool> {
    // `ends[n]` is the item with the smallest value that ends a rising run of n + 1 items.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; items.len()];
    for (i, item) in items.iter().enumerate() {
        let at = ends.partition_point(|end| items[*end] < *item);
        before[i] = at.checked_sub(1).map(|n| ends[n]);
        if at == ends.len() {
            ends.push(i);
        } else {
            ends[at] = i;
        }
    }
    let mut kept = vec![false; items.len()];
    let mut next = ends.last().copied();
    while let Some(i) = next {
        kept[i] = true;
        next = before[i];
    }
    kept
}

/// Changes as few places as possible so that they fit the order of the list.
///
/// `list` holds the name and place of every entry, in the order the user sees. Place 0 means
/// "none yet". Returns whether anything changed.
pub fn settle(list: &mut [(&str, &mut i64)]) -> bool {
    let known: Vec<usize> = (0..list.len()).filter(|i| *list[*i].1 != 0).collect();
    let keys: Vec<(i64, &str)> = known.iter().map(|i| (*list[*i].1, list[*i].0)).collect();
    let good = in_order(&keys);
    let mut keep = vec![false; list.len()];
    for (i, good) in known.iter().zip(good) {
        keep[*i] = good;
    }
    if keep.iter().all(|keep| *keep) {
        return false;
    }

    let mut from = 0;
    while from < list.len() {
        if keep[from] {
            from += 1;
            continue;
        }
        let to = (from..list.len()).find(|i| keep[*i]).unwrap_or(list.len());
        let count = (to - from) as i64;
        let low = from.checked_sub(1).map(|i| *list[i].1);
        let high = list.get(to).map(|(_, place)| **place);
        let (start, step) = match (low, high) {
            (Some(low), Some(high)) => (low, (high - low) / (count + 1)),
            (Some(low), None) => (low, STEP),
            (None, Some(high)) => (high - STEP * (count + 1), STEP),
            (None, None) => (0, STEP),
        };
        if step == 0 {
            // No room left here: number everything anew.
            return renumber(list);
        }
        for (n, i) in (from..to).enumerate() {
            let place = start + step * (n as i64 + 1);
            // 0 means "none". One further is still below the next one, unless there is no room.
            if place == 0 && step == 1 {
                return renumber(list);
            }
            *list[i].1 = if place == 0 { 1 } else { place };
        }
        from = to;
    }
    true
}

fn renumber(list: &mut [(&str, &mut i64)]) -> bool {
    for (i, (_, place)) in list.iter_mut().enumerate() {
        **place = STEP * (i as i64 + 1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(names: &[&str], places: &[i64]) -> Vec<i64> {
        let mut places = places.to_vec();
        let mut list: Vec<(&str, &mut i64)> =
            names.iter().copied().zip(places.iter_mut()).collect();
        settle(&mut list);
        let keys: Vec<(i64, &str)> = list.iter().map(|(name, place)| (**place, *name)).collect();
        assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{keys:?}");
        assert!(keys.iter().all(|(place, _)| *place != 0));
        assert!(!settle(&mut list), "the second time nothing changes");
        places
    }

    #[test]
    fn longest_run() {
        assert_eq!(in_order(&[1, 4, 2, 3]), [true, false, true, true]);
        assert_eq!(in_order(&[3, 1, 2]), [false, true, true]);
        assert!(in_order::<i32>(&[]).is_empty());
    }

    #[test]
    fn only_the_moved_one_changes() {
        let first = run(&["a", "b", "c", "d"], &[0, 0, 0, 0]);
        let moved = run(&["d", "a", "b", "c"], &[first[3], first[0], first[1], first[2]]);
        assert_eq!(moved[1..], first[..3]);
        let middle = run(&["a", "x", "b"], &[first[0], 0, first[1]]);
        assert_eq!((middle[0], middle[2]), (first[0], first[1]));
    }

    #[test]
    fn no_room_left() {
        run(&["a", "x", "b"], &[5, 0, 6]);
        run(&["a", "x", "b"], &[-1, 0, 1]);
        run(&["a", "b", "c", "d"], &[-10, 0, 0, 10]);
        // The same place twice is fine as long as the names are in order.
        run(&["a", "b"], &[7, 7]);
        run(&["b", "a"], &[7, 7]);
    }
}

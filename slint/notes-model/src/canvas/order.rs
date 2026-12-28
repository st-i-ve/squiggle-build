//! Order keys: texts that sort the way the items lie on each other. There is always room for one
//! more between two of them, so moving an item changes only that item.
//!
//! Keys use 0-9, A-Z and a-z, compared as plain bytes. The first five characters count up and
//! down, so that adding on top a thousand times does not make long keys.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const HEAD: usize = 5;
const FIRST: &str = "V0000";

fn digit(byte: u8) -> usize {
    // Characters we never write count as the nearest one below them.
    DIGITS.partition_point(|d| *d <= byte).saturating_sub(1)
}

fn step(key: &str, up: bool) -> Option<String> {
    let digit_at = |i| key.as_bytes().get(i).map_or(0, |b| digit(*b));
    let number = (0..HEAD).fold(0, |all, i| all * 62 + digit_at(i));
    let mut rest = if up { number + 1 } else { number.checked_sub(1)? };
    let mut out = vec![b'0'; HEAD];
    for place in out.iter_mut().rev() {
        *place = DIGITS[rest % 62];
        rest /= 62;
    }
    (rest == 0).then(|| String::from_utf8_lossy(&out).into_owned())
}

/// A key above `low` and below `high`. `None` stands for no limit on that side.
/// If the two are the same or the wrong way round, it is only above `low`.
pub fn between(low: Option<&str>, high: Option<&str>) -> String {
    let fits = |key: &String| {
        low.is_none_or(|low| key.as_str() > low) && high.is_none_or(|high| key.as_str() < high)
    };
    let made = match (low, high) {
        (None, None) => return FIRST.into(),
        (Some(low), None) => step(low, true),
        (None, Some(high)) => step(high, false),
        (Some(_), Some(_)) => None,
    };
    if let Some(key) = made.filter(fits) {
        return key;
    }
    let key = middle(low.unwrap_or("").as_bytes(), high.map(str::as_bytes));
    if fits(&key) { key } else { format!("{}V", low.unwrap_or("")) }
}

fn middle(low: &[u8], high: Option<&[u8]>) -> String {
    let mut high = high;
    let mut out = String::new();
    // Both keys end, so this does too; the limit is for keys we did not write.
    for i in 0..low.len().max(high.map_or(0, <[u8]>::len)) + 2 {
        let a = low.get(i).map_or(0, |b| digit(*b));
        let b = high.map_or(62, |high| high.get(i).map_or(0, |b| digit(*b)));
        if b > a + 1 {
            out.push(DIGITS[(a + b) / 2] as char);
            return out;
        }
        out.push(DIGITS[a] as char);
        if b > a {
            high = None; // Already below it, whatever follows.
        }
    }
    out.push('V');
    out
}

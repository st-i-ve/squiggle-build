//! Attachments. Their name is the SHA-256 of their content and their old ending, so the same file
//! has the same name everywhere and never changes.

use notes_model::os::OnDisk;
use notes_model::os::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// 64 hexadecimal digits, and an ending of up to 8 letters or digits.
pub fn is_name(name: &str) -> bool {
    let (hash, ending) = name.split_once('.').unwrap_or((name, "x"));
    hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (1..=8).contains(&ending.len())
        && ending.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The SHA-256 of a text, in hexadecimal.
pub fn hash_text(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// Copies everything and returns the hash of it.
pub fn copy(from: &mut dyn Read, to: &mut dyn Write) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(hex(&hash.finalize())),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hash.update(&buffer[..read]);
        to.write_all(&buffer[..read])?;
    }
}

/// The name a file should have.
pub fn name_of(path: &Path) -> io::Result<String> {
    let hash = copy(&mut File::open(path)?, &mut io::sink())?;
    let ending: String = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect::<String>()
        .to_lowercase();
    Ok(format!("{hash}.{}", if ending.is_empty() { "file" } else { &ending }))
}

/// Writes a second file and swaps it in, so a crash cannot leave half a file behind.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let fresh = path.with_extension("sync-tmp");
    let mut file = File::create(&fresh)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&fresh, path)
}

/// An own picture as the icon of a page: this, and the name of its file.
pub const PICTURE_ICON: &str = "picture:";

/// Every attachment that a page or its line in the list names, wherever it does so.
pub fn used(value: &Value, out: &mut Vec<String>) {
    each(value, &mut |name| {
        if !out.iter().any(|known| known == name) {
            out.push(name.to_string());
        }
    });
}

fn each(value: &Value, found: &mut dyn FnMut(&str)) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(name) if key == "file" && !name.is_empty() => found(name),
                    Value::String(icon) if key == "icon" => {
                        if let Some(name) = icon.strip_prefix(PICTURE_ICON) {
                            found(name);
                        }
                    }
                    _ => each(value, found),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|value| each(value, found)),
        _ => {}
    }
}

/// Gives attachments of older versions, such as "3.png", their lasting name. The old file stays.
/// Returns whether the page changed.
pub fn rename_old(value: &mut Value, folder: &Path) -> bool {
    let mut changed = false;
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if let (Some(name), "file") = (value.as_str(), key.as_str()) {
                    if let Some(new) = lasting(name, folder) {
                        *value = new.into();
                        changed = true;
                    }
                } else {
                    changed |= rename_old(value, folder);
                }
            }
        }
        Value::Array(list) => {
            for value in list {
                changed |= rename_old(value, folder);
            }
        }
        _ => {}
    }
    changed
}

fn lasting(name: &str, folder: &Path) -> Option<String> {
    let plain = !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    if name.is_empty() || !plain || is_name(name) {
        return None;
    }
    let old = folder.join(name);
    let new = name_of(&old).ok()?;
    let to = folder.join(&new);
    if !to.on_disk() {
        let part = to.with_extension("sync-tmp");
        fs::copy(&old, &part).ok()?;
        fs::rename(&part, &to).ok()?;
    }
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let hash = "0123456789abcdef".repeat(4);
        assert!(is_name(&format!("{hash}.png")));
        assert!(is_name(&hash));
        for bad in ["1.png", "", "../x", &format!("{hash}.p/g"), &format!("{hash}."),
            &format!("{hash}.a.b"), &hash.to_uppercase()] {
            assert!(!is_name(bad), "{bad}");
        }
        assert_eq!(hash_text("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}

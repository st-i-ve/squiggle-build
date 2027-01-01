//! The local account, in `account.json` in the program's own folder. It is the same for all
//! workspaces.
//!
//! It locks the app on this PC. It does not encrypt the notes, and whoever can delete this file
//! can remove the lock: that is also the way out for a forgotten password.
//!
//! Only an Argon2id hash with its own random salt is stored, never the password.

use crate::os::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{
    Error, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use serde_json::{Value, json};

pub enum Start {
    /// First run: offer an account.
    New,
    Locked { name: String },
    /// A browser: ask for the name and the password of the server it came from.
    Server,
    /// A browser that did so.
    In { name: String },
    /// The user chose to go on without an account.
    Skipped,
    /// The file is there but makes no sense. The app stays locked, and says so.
    Damaged,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("account.json")
}

/// `Ok(None)`: there is no file.
fn read(dir: &Path) -> Result<Option<Value>, String> {
    match fs::read(file(dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "account.json is damaged".to_string()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("account.json could not be read: {error}")),
    }
}

/// Writes a second file and swaps it in, so a crash cannot leave half a file behind.
fn write(dir: &Path, value: &Value) -> Result<(), String> {
    let run = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let fresh = file(dir).with_extension("tmp");
        let mut out = File::create(&fresh)?;
        out.write_all(value.to_string().as_bytes())?;
        out.sync_all()?;
        drop(out);
        fs::rename(&fresh, file(dir))
    };
    run().map_err(|error| format!("Could not save the account: {error}"))
}

pub fn start(dir: &Path) -> Start {
    let account = match read(dir) {
        Ok(Some(account)) => account,
        Ok(None) => return Start::New,
        Err(_) => return Start::Damaged,
    };
    if account["skipped"] == true {
        return Start::Skipped;
    }
    if account["server"] == true {
        return Start::In { name: account["name"].as_str().unwrap_or_default().to_string() };
    }
    match (account["name"].as_str(), account["password"].as_str()) {
        (Some(name), Some(hash)) if PasswordHash::new(hash).is_ok() => {
            Start::Locked { name: name.to_string() }
        }
        _ => Start::Damaged,
    }
}

pub fn skip(dir: &Path) -> Result<(), String> {
    refuse_second_account(dir)?;
    write(dir, &json!({ "skipped": true }))
}

/// The server let this browser in. It has the password, and nothing of it is kept here.
#[cfg(target_family = "wasm")]
pub fn enter(dir: &Path, name: &str) -> Result<(), String> {
    write(dir, &json!({ "name": name, "server": true }))
}

pub fn create(dir: &Path, name: &str, password: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name".into());
    }
    if password.is_empty() {
        return Err("Enter a password".into());
    }
    refuse_second_account(dir)?;
    write(dir, &json!({ "name": name, "password": protect(password)? }))
}

fn protect(password: &str) -> Result<String, String> {
    // Argon2id v19 with 19 MiB, 2 passes and 1 lane: the crate's defaults and OWASP's advice.
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt);
    hash.map(|hash| hash.to_string()).map_err(|error| format!("Could not protect the password: {error}"))
}

/// The password as it is stored. `None` without an account.
pub fn stored(dir: &Path) -> Option<String> {
    let account = read(dir).ok()??;
    account["password"].as_str().map(String::from)
}

/// Only what is named changes: the rest of the account stays as it is.
fn update(dir: &Path, key: &str, value: &str) -> Result<(), String> {
    let mut account = read(dir)?.ok_or("There is no account yet")?;
    if account["password"].as_str().is_none() {
        return Err("There is no account yet".into());
    }
    account[key] = value.into();
    write(dir, &account)
}

/// The email of the same account on the server, if it is there too.
pub fn email(dir: &Path) -> Option<String> {
    read(dir).ok()??["email"].as_str().map(String::from)
}

pub fn set_email(dir: &Path, email: &str) -> Result<(), String> {
    update(dir, "email", email)
}

pub fn rename(dir: &Path, name: &str) -> Result<(), String> {
    match name.trim() {
        "" => Err("Enter a name".into()),
        name => update(dir, "name", name),
    }
}

/// Slow on purpose, like `check`.
pub fn change(dir: &Path, old: &str, new: &str) -> Result<(), String> {
    if new.is_empty() {
        return Err("Enter a new password".into());
    }
    if !check(dir, old)? {
        return Err("The password you have now is not right".into());
    }
    update(dir, "password", &protect(new)?)
}

pub fn check(dir: &Path, password: &str) -> Result<bool, String> {
    let account = read(dir)?.ok_or("account.json is missing")?;
    let hash = account["password"].as_str().ok_or("account.json is damaged")?;
    let hash = PasswordHash::new(hash).map_err(|_| "account.json is damaged".to_string())?;
    match Argon2::default().verify_password(password.as_bytes(), &hash) {
        Ok(()) => Ok(true),
        Err(Error::Password) => Ok(false),
        Err(error) => Err(format!("The password could not be checked: {error}")),
    }
}

/// An account that is there is only ever replaced by the user deleting the file.
fn refuse_second_account(dir: &Path) -> Result<(), String> {
    match start(dir) {
        Start::New | Start::Server | Start::Skipped => Ok(()),
        Start::Locked { .. } | Start::In { .. } => Err(crate::os::here("There is already an account on this PC", "There is already an account in this browser").into()),
        Start::Damaged => Err("account.json is damaged or could not be read".into()),
    }
}

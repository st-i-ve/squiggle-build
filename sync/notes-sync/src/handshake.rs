//! One account for all devices, without the password ever leaving the one it is typed on.
//!
//! This is OPAQUE (RFC 9807), from the crate `opaque-ke`. The server keeps a record that is of no
//! use alone: only together with the password does it give the keys back. Both sides prove that
//! they have their part, and neither hears the part of the other. What the user wants to find on
//! a new device lies sealed on the server, and only the password opens it.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use opaque_ke::argon2::Argon2;
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration, ClientRegistrationFinishParameters,
    CredentialFinalization, CredentialRequest, CredentialResponse, Identifiers, RegistrationRequest,
    RegistrationResponse, RegistrationUpload, ServerLogin, ServerLoginParameters, ServerRegistration, ServerSetup,
};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2_10::Sha256;

use crate::files::hex;
use crate::proto::{AccountFinish, AccountStart, Answered, Challenge, LoggedIn, LoginFinish, LoginStart};
use crate::remote::{Fail, understand};

pub struct Suite;

impl CipherSuite for Suite {
    type OprfCs = opaque_ke::Ristretto255;
    type KeyExchange = opaque_ke::TripleDh<opaque_ke::Ristretto255, sha2_10::Sha512>;
    /// Argon2id with 19 MiB and 2 passes, for every guess of somebody who stole the server's data.
    type Ksf = Argon2<'static>;
}

/// Both sides must mean the same version of this.
const CONTEXT: &[u8] = b"squiggle account 1";
const TOKEN: &[u8] = b"squiggle token";
const LUGGAGE: &[u8] = b"squiggle luggage";

/// The password is wrong, or there is no such account: nobody can tell which.
#[derive(Debug, PartialEq, Eq)]
pub struct Wrong;

fn bytes(text: &str) -> Result<Vec<u8>, Wrong> {
    if text.len() % 2 != 0 || !text.is_ascii() {
        return Err(Wrong);
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).map_err(|_| Wrong)).collect()
}

/// The same address however it is typed.
pub fn clean_email(typed: &str) -> Result<String, String> {
    let email = typed.trim().to_lowercase();
    let good = email.split_once('@').is_some_and(|(name, place)| {
        !name.is_empty() && place.contains('.') && !place.starts_with('.') && !place.ends_with('.') && !place.contains('@')
    });
    if !good || email.chars().count() > 200 || email.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err("Enter an email address, such as name@example.com".into());
    }
    Ok(email)
}

// ---- sealing ----

fn cipher(secret: &[u8], what: &[u8]) -> XChaCha20Poly1305 {
    let mut key = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(None, secret).expand(what, &mut key).expect("32 bytes are not too many");
    XChaCha20Poly1305::new(&key.into())
}

fn seal(secret: &[u8], what: &[u8], content: &[u8]) -> String {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let payload = Payload { msg: content, aad: what };
    let sealed = cipher(secret, what).encrypt(&XNonce::from(nonce), payload).expect("it is not that long");
    hex(&nonce) + &hex(&sealed)
}

fn unseal(secret: &[u8], what: &[u8], sealed: &str) -> Result<Vec<u8>, Wrong> {
    let sealed = bytes(sealed)?;
    let (nonce, sealed) = sealed.split_at_checked(24).ok_or(Wrong)?;
    let payload = Payload { msg: sealed, aad: what };
    cipher(secret, what).decrypt(XNonce::from_slice(nonce), payload).map_err(|_| Wrong)
}

// ---- the server's side ----

/// The server's own keys. Whoever loses them loses all accounts, so a backup has them.
pub fn new_keys() -> String {
    hex(&ServerSetup::<Suite>::new(&mut OsRng).serialize())
}

fn keys(text: &str) -> Result<ServerSetup<Suite>, Wrong> {
    ServerSetup::deserialize(&bytes(text)?).map_err(|_| Wrong)
}

/// The first answer to somebody who makes an account or changes the password.
pub fn answer_account(keys_: &str, email: &str, request: &str) -> Result<String, Wrong> {
    let request = RegistrationRequest::deserialize(&bytes(request)?).map_err(|_| Wrong)?;
    let started = ServerRegistration::<Suite>::start(&keys(keys_)?, request, email.as_bytes()).map_err(|_| Wrong)?;
    Ok(hex(&started.message.serialize()))
}

/// What the server keeps of it.
pub fn record(upload: &str) -> Result<String, Wrong> {
    let upload = RegistrationUpload::<Suite>::deserialize(&bytes(upload)?).map_err(|_| Wrong)?;
    Ok(hex(&ServerRegistration::finish(upload).serialize()))
}

/// Somebody at the door. The server keeps it until they prove that they know the password.
pub struct Visitor(ServerLogin<Suite>);

fn server_side(email: &str) -> ServerLoginParameters<'_, '_> {
    ServerLoginParameters {
        context: Some(CONTEXT),
        identifiers: Identifiers { client: Some(email.as_bytes()), server: None },
    }
}

/// `record`: `None` for an email that is not known. The answer looks the same.
pub fn answer_login(keys_: &str, record: Option<&str>, email: &str, request: &str) -> Result<(Visitor, String), Wrong> {
    let record = match record {
        Some(record) => Some(ServerRegistration::<Suite>::deserialize(&bytes(record)?).map_err(|_| Wrong)?),
        None => None,
    };
    let request = CredentialRequest::deserialize(&bytes(request)?).map_err(|_| Wrong)?;
    let started = ServerLogin::start(&mut OsRng, &keys(keys_)?, record, request, email.as_bytes(), server_side(email));
    let started = started.map_err(|_| Wrong)?;
    Ok((Visitor(started.state), hex(&started.message.serialize())))
}

/// A visitor who proved it. What is sealed for them, only they can open.
pub struct Guest(Vec<u8>);

impl Visitor {
    pub fn check(self, email: &str, proof: &str) -> Result<Guest, Wrong> {
        let proof = CredentialFinalization::deserialize(&bytes(proof)?).map_err(|_| Wrong)?;
        let done = self.0.finish(proof, server_side(email)).map_err(|_| Wrong)?;
        Ok(Guest(done.session_key.to_vec()))
    }
}

impl Guest {
    pub fn seal_token(&self, token: &str) -> String {
        seal(&self.0, TOKEN, token.as_bytes())
    }
}

// ---- the side where the password is ----

/// How requests travel: see client.rs and browser.rs.
#[allow(async_fn_in_trait)] // Everything stays on one thread.
pub trait Line {
    /// `token`: "" for who has none yet.
    async fn post(&self, path: &str, token: &str, body: Vec<u8>) -> Result<Vec<u8>, Fail>;
}

async fn say<T: DeserializeOwned>(line: &impl Line, path: &str, token: &str, what: &impl Serialize) -> Result<T, Fail> {
    let body = serde_json::to_vec(what).map_err(|error| Fail::Other(error.to_string()))?;
    understand(&line.post(path, token, body).await?)
}

fn refused(_: Wrong) -> Fail {
    Fail::Denied("Wrong email or password".into())
}

fn strange<E>(_: E) -> Fail {
    Fail::Other("The server's answer makes no sense".into())
}

pub struct Inside {
    /// For this device alone. With `device: None` it is good for one change of the account.
    pub token: String,
    /// What was put in with `luggage`, for the new device.
    pub luggage: Vec<u8>,
}

/// `device`: what it is called in the list of devices. `None`: only to change the account.
pub async fn log_in(line: &impl Line, email: &str, password: &str, device: Option<&str>) -> Result<Inside, Fail> {
    let started = ClientLogin::<Suite>::start(&mut OsRng, password.as_bytes()).map_err(strange)?;
    let knock = LoginStart { email: email.into(), request: hex(&started.message.serialize()) };
    let challenge: Challenge = say(line, "/v1/login/start", "", &knock).await?;
    let response = bytes(&challenge.response).map_err(strange)?;
    let response = CredentialResponse::deserialize(&response).map_err(strange)?;
    let who = Identifiers { client: Some(email.as_bytes()), server: None };
    let how = ClientLoginFinishParameters::new(Some(CONTEXT), who, None);
    // This is where a wrong password shows, and a server that does not have our record.
    let done = started.state.finish(&mut OsRng, password.as_bytes(), response, how).map_err(|_| refused(Wrong))?;
    let proof = LoginFinish {
        id: challenge.id,
        proof: hex(&done.message.serialize()),
        device: device.map(String::from),
    };
    let inside: LoggedIn = say(line, "/v1/login/finish", "", &proof).await?;
    let token = unseal(&done.session_key, TOKEN, &inside.token).map_err(strange)?;
    let luggage = match &inside.luggage {
        Some(sealed) => unseal(&done.export_key, LUGGAGE, sealed).map_err(strange)?,
        None => Vec::new(),
    };
    Ok(Inside { token: String::from_utf8(token).map_err(strange)?, luggage })
}

/// Why somebody may make or change the account.
#[derive(Clone, Copy)]
pub enum May<'a> {
    /// The code that a new server shows.
    Code(&'a str),
    /// The token of a device that is connected, as long as there is no account.
    Device(&'a str),
    /// From `log_in` without a device.
    Changes(&'a str),
}

/// Makes the account, or replaces the email, the password and the luggage of the one there is.
pub async fn set_account(line: &impl Line, may: May<'_>, email: &str, password: &str, luggage: &[u8]) -> Result<(), Fail> {
    let (token, code) = match may {
        May::Code(code) => ("", Some(code.to_string())),
        May::Device(token) | May::Changes(token) => (token, None),
    };
    let started = ClientRegistration::<Suite>::start(&mut OsRng, password.as_bytes()).map_err(strange)?;
    let request = hex(&started.message.serialize());
    let ask = AccountStart { email: email.into(), request, code: code.clone() };
    let answer: Answered = say(line, "/v1/account/start", token, &ask).await?;
    let response = RegistrationResponse::deserialize(&bytes(&answer.response).map_err(strange)?).map_err(strange)?;
    let who = Identifiers { client: Some(email.as_bytes()), server: None };
    let how = ClientRegistrationFinishParameters::new(who, None);
    let done = started.state.finish(&mut OsRng, password.as_bytes(), response, how).map_err(strange)?;
    let finish = AccountFinish {
        email: email.into(),
        upload: hex(&done.message.serialize()),
        luggage: seal(&done.export_key, LUGGAGE, luggage),
        code,
    };
    say(line, "/v1/account/finish", token, &finish).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails() {
        assert_eq!(clean_email(" Robin@Example.com ").unwrap(), "robin@example.com");
        for wrong in ["", "robin", "@a.b", "robin@", "robin@home", "a b@c.de", "a@b@c.de", "a@.de"] {
            assert!(clean_email(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn seals() {
        let sealed = seal(b"secret", LUGGAGE, b"words");
        assert_eq!(unseal(b"secret", LUGGAGE, &sealed).unwrap(), b"words");
        assert_ne!(sealed, seal(b"secret", LUGGAGE, b"words"));
        assert!(unseal(b"other", LUGGAGE, &sealed).is_err());
        assert!(unseal(b"secret", TOKEN, &sealed).is_err());
        assert!(unseal(b"secret", LUGGAGE, "abcd").is_err());
        assert!(unseal(b"secret", LUGGAGE, "äöü").is_err());
    }
}

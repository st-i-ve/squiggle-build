//! What goes over the wire. The server and every client use these same types.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The blocks of a page: `{"blocks": [...]}`.
    Page,
    /// Title, icon, parent, place, in the Trash or not. Has the same id as its page.
    Meta,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Meta => "meta",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        [Kind::Page, Kind::Meta].into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub kind: Kind,
    pub id: String,
}

impl Key {
    pub fn page(id: &str) -> Key {
        Key { kind: Kind::Page, id: id.into() }
    }

    pub fn meta(id: &str) -> Key {
        Key { kind: Kind::Meta, id: id.into() }
    }
}

// The account: see handshake.rs. What looks like a name in there is hex.

/// `POST /v1/login/start`
#[derive(Clone, Serialize, Deserialize)]
pub struct LoginStart {
    pub email: String,
    pub request: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Challenge {
    pub id: String,
    pub response: String,
}

/// `POST /v1/login/finish`
#[derive(Clone, Serialize, Deserialize)]
pub struct LoginFinish {
    pub id: String,
    pub proof: String,
    /// What it is called in the list of devices, such as "Chrome on Windows". `None`: no device,
    /// only leave to change the account once.
    pub device: Option<String>,
}

/// Both sealed: the token for this one login, the luggage with the password.
#[derive(Clone, Serialize, Deserialize)]
pub struct LoggedIn {
    pub token: String,
    pub luggage: Option<String>,
}

/// `POST /v1/account/start`, with a token or with the code of a new server.
#[derive(Clone, Serialize, Deserialize)]
pub struct AccountStart {
    pub email: String,
    pub request: String,
    pub code: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Answered {
    pub response: String,
}

/// `POST /v1/account/finish`
#[derive(Clone, Serialize, Deserialize)]
pub struct AccountFinish {
    pub email: String,
    pub upload: String,
    pub luggage: String,
    pub code: Option<String>,
}

/// Answer to `GET /v1/login`: whether there is an account.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoginReady {
    pub ready: bool,
    /// The login without a password on the way. Servers before 0.4 have none.
    #[serde(default)]
    pub handshake: bool,
}

/// Answer to `GET /v1/hello`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    /// Random, made with the server's data. A restored backup gets a new one.
    pub server: String,
    pub device: String,
    pub read_only: bool,
    pub max_page: u64,
    pub max_file: u64,
    /// How many things `/v1/items` takes at once. 0: an older server, which takes them one by one.
    #[serde(default)]
    pub batch: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub kind: Kind,
    pub id: String,
    pub version: u64,
    /// Only on meta records of pages that were deleted for good: the version of the page's
    /// blocks at that moment. A page with a newer version was edited since and is not gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<u64>,
}

/// Answer to `GET /v1/changes?after=N`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Changes {
    pub server: String,
    /// The `after` of the next question.
    pub next: u64,
    pub more: bool,
    pub items: Vec<Change>,
}

/// Answer to `GET /v1/item/<kind>/<id>`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub version: u64,
    /// Null once a page that was deleted for good has been cleaned up.
    pub value: Value,
    #[serde(flatten)]
    pub by: By,
}

/// Who made a version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct By {
    /// The name of the token.
    #[serde(default)]
    pub device: String,
    /// The program: "app" or "notes".
    #[serde(default)]
    pub via: String,
    /// Seconds since 1970, by the server's clock.
    #[serde(default)]
    pub at: i64,
}

/// Body of `PUT /v1/item/<kind>/<id>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Put {
    pub server: String,
    /// Random. The same push sent twice counts once.
    pub push: String,
    /// The version this was made from. 0: a new item.
    pub base: u64,
    pub via: String,
    pub value: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PutReply {
    /// It is now this version.
    Accepted(u64),
    /// Not taken: the server already has this other version.
    Stale(u64),
}

/// One of the list that is the body of `PUT /v1/items`. They are taken in this order.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sent {
    pub kind: Kind,
    pub id: String,
    pub put: Put,
}

/// The answer to one of them. What is wrong with one does not stop the others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Taken {
    Accepted(u64),
    Stale(u64),
    Refused(String),
}

/// One of the list that is the body of `PUT /v1/items/wanted`. The answer is a list of `Item`, or
/// null for what is not there. It can be shorter than the question: then the rest is asked again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wanted {
    pub kind: Kind,
    pub id: String,
}

/// One line of `GET /v1/history/<kind>/<id>`, newest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Past {
    pub version: u64,
    pub size: u64,
    #[serde(flatten)]
    pub by: By,
}

/// One result of `GET /v1/search?q=...`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Found {
    pub page: String,
    /// The block that matched, or empty if it was the title.
    pub block: String,
    pub line: String,
}

/// Every meta record, for `GET /v1/pages`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageMeta {
    pub id: String,
    pub version: u64,
    pub value: Value,
}

/// What a failed request says.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
}

//! The sync steps. One `round` asks the server what is new, takes it in, and sends what changed
//! here. It can stop at any point, by a lost connection or a crash, and the next one goes on.
//!
//! What it has to remember is in its own folder:
//!
//! - `state.json`: how far the server's changes are known
//! - `base/<kind>/<id>.json`: see `Item`
//!
//! The network is asked about many things at once: a step that needs an answer stops with
//! `Stop::Need`, and is taken again from its start once the answer is there. So everything a step
//! does before it asks has to be harmless to do twice.
//!
//! Losing this folder loses no notes: both sides are then joined without a common version.

use notes_model::os::OnDisk;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use notes_model::os::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::remote::{Fail, Quick, Remote, Slow, at_once};
use crate::proto::{self, Key, Kind, Put, PutReply};
use crate::{files, is_uid, merge, new_uid};

/// Pages that are brought in step together.
const PAGES: usize = 200;
/// About so much is held in memory to be sent at once. An attachment is read while it is sent, so
/// it counts for less.
const HOLD: usize = 4 * 1024 * 1024;
const FILE_COUNTS: u64 = 8;
/// Attachments that are fetched before the app hears about them.
const FETCH: usize = 24;

/// Something as it is on this device.
#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    /// The token of the last `put` that is saved with it.
    pub token: String,
    pub value: Value,
}

/// A change to be made on this device.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub key: Key,
    /// What the merge was made from. `None`: there was nothing here.
    pub was: Option<Value>,
    pub now: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Done, and on disk together with the token.
    Saved,
    /// Nothing was changed. It will be offered again.
    NotNow,
    /// Changed, but not on disk yet.
    Unsaved,
}

/// The notes on this device.
pub trait Host {
    /// Everything there is, with a number that changes whenever the thing does.
    fn keys(&mut self) -> io::Result<Vec<(Key, u64)>>;
    /// Pages that were deleted here for good.
    fn deleted(&mut self) -> io::Result<HashSet<String>>;
    fn read(&mut self, key: &Key) -> io::Result<Option<Local>>;
    /// Makes the changes, all of one kind, and saves `token` with them. If something was edited
    /// since `was`, it has to be merged in: see `merge::rebase`. A meta record with `gone` means
    /// the page goes for good.
    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome;
    /// Where the attachments are.
    fn files(&self) -> &Path;
    /// These attachments are there now.
    fn arrived(&mut self, names: &[String]);
    /// How far a round is.
    fn progress(&mut self, _done: usize, _of: usize) {}
}

/// A version of a thing that this device and the server had in common.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Base {
    version: u64,
    value: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Pending {
    token: String,
    base: Base,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Inflight {
    push: String,
    base: u64,
    value: Value,
}

/// What is remembered about one thing.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Item {
    /// What the local version was made from.
    base: Option<Base>,
    /// Becomes the base once `token` is on disk with the local version. If the program stops in
    /// between, the token on disk tells whether the merge was saved.
    pending: Option<Pending>,
    /// Sent, or about to be, without an answer so far. It is sent again as it is until there is
    /// one, whatever happens to the local version meanwhile.
    inflight: Option<Inflight>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct State {
    server: String,
    after: u64,
    /// The server's version of every page and meta record.
    pages: BTreeMap<String, u64>,
    metas: BTreeMap<String, u64>,
    /// See `proto::Change::gone`.
    gone: BTreeMap<String, u64>,
}

impl State {
    fn heads(&mut self, kind: Kind) -> &mut BTreeMap<String, u64> {
        match kind {
            Kind::Page => &mut self.pages,
            Kind::Meta => &mut self.metas,
        }
    }

    fn head(&self, key: &Key) -> u64 {
        let heads = if key.kind == Kind::Page { &self.pages } else { &self.metas };
        heads.get(&key.id).copied().unwrap_or(0)
    }
}

/// How a round went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// How many things are not in step yet.
    pub waiting: usize,
    /// For people to read.
    pub problems: Vec<String>,
}

enum Step {
    Done,
    Again,
    Later,
    Take(Incoming),
}

/// What a step has to know from the server before it can go on.
enum Ask {
    Get(Key),
    Put(Key, Put),
    /// The server has to have these attachments.
    Files(Vec<String>),
}

enum Answer {
    Item(Result<Option<proto::Item>, Fail>),
    /// With the number of the push that it is for.
    Put(String, Result<PutReply, Fail>),
    /// The attachments could not be sent. If they were, they are in `Engine::sent`.
    Files(Fail),
}

enum Stop {
    Need(Ask),
    Fail(Fail),
}

impl From<Fail> for Stop {
    fn from(fail: Fail) -> Stop {
        Stop::Fail(fail)
    }
}

/// Something on its way through `Engine::work`.
struct Going {
    /// Its place in the order.
    at: usize,
    key: Key,
    turns: usize,
    answers: usize,
    answer: Option<Answer>,
}

fn wanted(key: &Key, answer: &mut Option<Answer>) -> Result<Option<proto::Item>, Stop> {
    match answer.take() {
        Some(Answer::Item(item)) => Ok(item?),
        _ => Err(Stop::Need(Ask::Get(key.clone()))),
    }
}

pub struct Engine {
    dir: PathBuf,
    via: String,
    state: State,
    saved_state: State,
    /// What was in step at the end of a round: its number from `Host::keys` and its version.
    clean: HashMap<Key, (u64, u64)>,
    /// Changed in the app's memory, but not on disk yet.
    awaiting: HashSet<Key>,
    /// What the server does not take, until it changes.
    stuck: HashMap<Key, (u64, String)>,
    /// Attachments the server has.
    sent: HashSet<String>,
    /// Attachments that pages here use and that are not here.
    wanted: BTreeSet<String>,
    /// Those of them that the server does not have either.
    nowhere: BTreeSet<String>,
    /// Leaves the attachments for later.
    pub without_files: bool,
    /// How many things of this round are done, and how many there are.
    done: usize,
    of: usize,
}

impl Engine {
    /// `via` is the name of the program, for the history.
    pub fn open(dir: &Path, via: &str) -> Engine {
        let state: State = read_json(&dir.join("state.json")).unwrap_or_default();
        Engine {
            dir: dir.into(),
            via: via.into(),
            saved_state: state.clone(),
            state,
            clean: HashMap::new(),
            awaiting: HashSet::new(),
            stuck: HashMap::new(),
            sent: HashSet::new(),
            wanted: BTreeSet::new(),
            nowhere: BTreeSet::new(),
            without_files: false,
            done: 0,
            of: 0,
        }
    }

    pub fn round(
        &mut self,
        host: &mut dyn Host,
        remote: &mut dyn Remote,
    ) -> Result<Report, Fail> {
        at_once(self.slow_round(host, &mut Quick(remote)))
    }

    /// The same for a browser. Between two questions the app goes on.
    pub async fn slow_round(
        &mut self,
        host: &mut dyn Host,
        remote: &mut impl Slow,
    ) -> Result<Report, Fail> {
        let result = self.run(host, remote).await;
        let saved = self.save_state();
        if result == Err(Fail::OtherServer) {
            // Seen while sending. The next round finds out more.
            self.state.server.clear();
        }
        let report = result?;
        saved.map_err(local)?;
        Ok(report)
    }

    async fn run(&mut self, host: &mut dyn Host, remote: &mut impl Slow) -> Result<Report, Fail> {
        self.ask(remote).await?;
        // The server drops attachments that no page used for a month, so it is asked again.
        self.sent.clear();
        let stamps: HashMap<Key, u64> = host.keys().map_err(local)?.into_iter().collect();
        let deleted = host.deleted().map_err(local)?;

        let mut all: BTreeSet<Key> = stamps.keys().cloned().collect();
        all.extend(self.state.pages.keys().map(|id| Key::page(id)));
        all.extend(self.state.metas.keys().map(|id| Key::meta(id)));
        let stamp = |key: &Key| stamps.get(key).copied().unwrap_or(0);
        self.stuck.retain(|key, (seen, _)| *seen == stamp(key));
        let todo: Vec<Key> = all
            .into_iter()
            .filter(|key| {
                let now = (stamp(key), self.state.head(key));
                // A deleted page has no stamp, but its record still has to be sent.
                let gone = key.kind == Kind::Meta && deleted.contains(&key.id);
                (self.clean.get(key) != Some(&now) || gone) && !self.stuck.contains_key(key)
            })
            .collect();
        (self.done, self.of) = (0, todo.len());
        let (pages, metas): (Vec<Key>, Vec<Key>) =
            todo.into_iter().partition(|key| key.kind == Kind::Page);

        let mut later = 0;
        for some in pages.chunks(PAGES) {
            later += self.work(some.to_vec(), host, remote, &stamps, &deleted).await?;
        }
        // All at once, so that a page and the page it is nested in arrive together.
        let metas = parents_first(metas, host).map_err(local)?;
        later += self.work(metas, host, remote, &stamps, &deleted).await?;

        let mut problems: Vec<String> = self.stuck.values().map(|(_, why)| why.clone()).collect();
        if !self.without_files {
            self.fetch_files(host, remote, &mut problems).await?;
        }
        problems.sort();
        problems.dedup();
        Ok(Report { waiting: later + self.stuck.len(), problems })
    }

    /// Learns which versions the server has.
    async fn ask(&mut self, remote: &mut impl Slow) -> Result<(), Fail> {
        loop {
            let changes = remote.changes(self.state.after).await?;
            if changes.server != self.state.server {
                // Another server, or a restored backup. Its version numbers mean something else,
                // so everything that was in common is forgotten.
                match fs::remove_dir_all(self.dir.join("base")) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        return Err(local(error));
                    }
                    _ => {}
                }
                let more = self.state.after > 0;
                self.state = State { server: changes.server.clone(), ..State::default() };
                self.clean.clear();
                self.stuck.clear();
                self.sent.clear();
                self.save_state().map_err(local)?;
                if more {
                    continue; // The answer was for the old numbers.
                }
            }
            if !changes.items.is_empty() {
                self.nowhere.clear();
            }
            for change in &changes.items {
                if !is_uid(&change.id) {
                    continue;
                }
                self.state.heads(change.kind).insert(change.id.clone(), change.version);
                if change.kind == Kind::Meta {
                    match change.gone {
                        Some(version) => self.state.gone.insert(change.id.clone(), version),
                        None => self.state.gone.remove(&change.id),
                    };
                }
            }
            self.state.after = changes.next;
            if !changes.more {
                return Ok(());
            }
        }
    }

    /// Brings these in step. Returns how many are not.
    async fn work(
        &mut self,
        keys: Vec<Key>,
        host: &mut dyn Host,
        remote: &mut impl Slow,
        stamps: &HashMap<Key, u64>,
        deleted: &HashSet<String>,
    ) -> Result<usize, Fail> {
        let mut left = keys;
        let mut later = 0;
        // Somebody can always be faster than us. Then the next round goes on.
        for _ in 0..4 {
            let token = new_uid();
            let mut batch: Vec<(usize, Incoming)> = Vec::new();
            let mut next = Vec::new();
            let mut fatal: Option<Fail> = None;
            let mut waiting: VecDeque<Going> = left
                .into_iter()
                .enumerate()
                .map(|(at, key)| Going { at, key, turns: 0, answers: 0, answer: None })
                .collect();
            while !waiting.is_empty() {
                // First as many steps as possible, then one question for all of them.
                let mut asking: Vec<(Going, Option<Ask>)> = Vec::new();
                let mut weight = 0;
                // Records go to the server in this order, so that nobody sees a page before the
                // one it is in. If one has to wait for its picture, so do those after it.
                let mut hold = false;
                while weight < HOLD
                    && let Some(mut going) = waiting.pop_front()
                {
                    if fatal.is_some() && going.answer.is_none() {
                        continue;
                    }
                    let answer = &mut going.answer;
                    let step = match self.step(&going.key, &token, host, answer, deleted) {
                        Ok(Step::Again) if going.turns < 7 => {
                            going.turns += 1;
                            going.answer = None;
                            waiting.push_front(going);
                            continue;
                        }
                        Ok(step) => step,
                        // Other things than the network kept it busy all the time.
                        Err(Stop::Need(_)) if going.answers >= 12 => Step::Again,
                        Err(Stop::Need(ask)) => {
                            going.answer = None;
                            weight += self.weight(&ask, host.files());
                            let record = going.key.kind == Kind::Meta;
                            hold |= record && matches!(ask, Ask::Files(_));
                            let holds = hold && matches!(ask, Ask::Put(..));
                            asking.push((going, if holds { None } else { Some(ask) }));
                            continue;
                        }
                        // Only this one is a problem.
                        Err(Stop::Fail(Fail::TooBig)) => {
                            let why = self.too_big(&going.key, host);
                            self.stick(&going.key, stamps, why);
                            Step::Done
                        }
                        Err(Stop::Fail(Fail::Other(why))) => {
                            self.stick(&going.key, stamps, why);
                            Step::Done
                        }
                        // The answers that did come are still worth something.
                        Err(Stop::Fail(fail)) => {
                            fatal.get_or_insert(fail);
                            continue;
                        }
                    };
                    let Going { at, key, .. } = going;
                    self.done += 1;
                    match step {
                        Step::Done => {
                            if !self.stuck.contains_key(&key) {
                                let stamp = stamps.get(&key).copied().unwrap_or(0);
                                self.clean.insert(key.clone(), (stamp, self.state.head(&key)));
                            }
                        }
                        Step::Again => next.push(key),
                        Step::Later => later += 1,
                        // The page list has one token for all records. A newer one would hide
                        // whether the records that are still being saved got there.
                        Step::Take(Incoming { key, .. })
                            if key.kind == Kind::Meta
                                && self.awaiting.iter().any(|key| key.kind == Kind::Meta) =>
                        {
                            // It must not count as saved when another record is, with this token.
                            let mut item = self.load(&key);
                            item.pending = None;
                            self.store(&key, &item)?;
                            later += 1;
                        }
                        Step::Take(incoming) => batch.push((at, incoming)),
                    }
                }
                if fatal.is_none() && !asking.is_empty() {
                    host.progress(self.done.min(self.of), self.of);
                    self.ask_all(&mut asking, host.files(), remote).await;
                }
                for (going, _) in asking.into_iter().rev() {
                    waiting.push_front(going);
                }
            }
            if let Some(fail) = fatal {
                return Err(fail);
            }
            // Some had to wait longer for their answer than others.
            batch.sort_by_key(|(at, _)| *at);
            let batch: Vec<Incoming> = batch.into_iter().map(|(_, incoming)| incoming).collect();
            // Pages one by one, because some may be open in the editor and others not.
            let pages = batch.first().is_some_and(|incoming| incoming.key.kind == Kind::Page);
            let size = if pages { 1 } else { batch.len().max(1) };
            for some in batch.chunks(size) {
                match host.put(&token, some) {
                    Outcome::Saved => {
                        for incoming in some {
                            self.settle_pending(&incoming.key)?;
                            // A page can come or go with its record.
                            self.clean.remove(&Key::page(&incoming.key.id));
                            next.push(incoming.key.clone());
                        }
                    }
                    Outcome::NotNow => later += some.len(),
                    Outcome::Unsaved => {
                        later += some.len();
                        self.awaiting.extend(some.iter().map(|incoming| incoming.key.clone()));
                    }
                }
            }
            left = next;
            if left.is_empty() {
                break;
            }
        }
        Ok(later + left.len())
    }

    fn weight(&self, ask: &Ask, folder: &Path) -> usize {
        match ask {
            Ask::Get(_) => 0,
            Ask::Put(_, put) => serde_json::to_vec(&put.value).map_or(0, |text| text.len()),
            Ask::Files(names) => {
                let size = |name: &String| fs::metadata(folder.join(name)).map_or(0, |m| m.len());
                (names.iter().map(size).sum::<u64>() / FILE_COUNTS) as usize
            }
        }
    }

    /// Asks everything at once. Who gets no answer asks again.
    async fn ask_all(
        &mut self,
        asking: &mut [(Going, Option<Ask>)],
        folder: &Path,
        remote: &mut impl Slow,
    ) {
        let mut files: BTreeSet<String> = BTreeSet::new();
        let (mut gets, mut puts) = (Vec::new(), Vec::new());
        let (mut who_gets, mut who_puts) = (Vec::new(), Vec::new());
        for (i, (_, ask)) in asking.iter_mut().enumerate() {
            match ask.take() {
                Some(Ask::Get(key)) => {
                    gets.push(key);
                    who_gets.push(i);
                }
                Some(Ask::Put(key, put)) => {
                    puts.push((key, put));
                    who_puts.push(i);
                }
                Some(Ask::Files(names)) => {
                    files.extend(names.iter().cloned());
                    *ask = Some(Ask::Files(names));
                }
                None => {}
            }
        }

        let mut stop: Option<Fail> = None;
        if !files.is_empty() {
            let failed = self.send_files(files.into_iter().collect(), folder, remote).await;
            stop = failed.values().find(|fail| fail.stops_all()).cloned();
            for (going, ask) in asking.iter_mut() {
                let Some(Ask::Files(names)) = ask.take() else { continue };
                going.answers += 1;
                let fail = names.iter().find_map(|name| failed.get(name)).cloned();
                going.answer = fail.map(Answer::Files);
            }
        }
        if !gets.is_empty() {
            let mut items = match &stop {
                Some(fail) => vec![Err(fail.clone()); gets.len()],
                None => remote.get_all(&gets).await,
            };
            if items.is_empty() {
                let why = "The server's answer makes no sense. Is this the right address?";
                items.push(Err(Fail::Other(why.into())));
            }
            let mut fails = items.iter().filter_map(|item| item.as_ref().err());
            stop = stop.or(fails.find(|fail| fail.stops_all()).cloned());
            for (i, item) in who_gets.into_iter().zip(items) {
                asking[i].0.answers += 1;
                asking[i].0.answer = Some(Answer::Item(item));
            }
        }
        if !puts.is_empty() {
            let replies = match &stop {
                Some(fail) => vec![Err(fail.clone()); puts.len()],
                None => remote.put_all(&puts).await,
            };
            for ((i, (_, put)), reply) in who_puts.into_iter().zip(puts).zip(replies) {
                asking[i].0.answers += 1;
                asking[i].0.answer = Some(Answer::Put(put.push, reply));
            }
        }
    }

    fn stick(&mut self, key: &Key, stamps: &HashMap<Key, u64>, why: String) {
        self.stuck.insert(key.clone(), (stamps.get(key).copied().unwrap_or(0), why));
    }

    fn too_big(&self, key: &Key, host: &mut dyn Host) -> String {
        let meta = host.read(&Key::meta(&key.id)).ok().flatten();
        let title = meta.and_then(|m| Some(m.value["title"].as_str()?.to_string()));
        format!("The page \"{}\" is too big to sync", title.unwrap_or_default())
    }

    /// The next thing to do for one page or meta record.
    fn step(
        &mut self,
        key: &Key,
        token: &str,
        host: &mut dyn Host,
        answer: &mut Option<Answer>,
        deleted: &HashSet<String>,
    ) -> Result<Step, Stop> {
        let mut item = self.load(key);
        let here = host.read(key).map_err(local)?;

        if let Some(pending) = &item.pending {
            if here.as_ref().is_some_and(|here| here.token == pending.token) {
                self.settle_pending(key)?;
                item = self.load(key);
            } else if self.awaiting.contains(key) && here.is_some() {
                return Ok(Step::Later);
            } else {
                item.pending = None;
                self.store(key, &item)?;
            }
        }
        self.awaiting.remove(key);

        if let Some(sent) = item.inflight.clone() {
            let put = Put {
                server: self.state.server.clone(),
                push: sent.push,
                base: sent.base,
                via: self.via.clone(),
                value: sent.value,
            };
            let reply = match answer.take() {
                Some(Answer::Put(push, reply)) if push == put.push => reply,
                _ => return Err(Stop::Need(Ask::Put(key.clone(), put))),
            };
            if let Err(fail) = &reply
                && fail.stops_all()
            {
                return Err(fail.clone().into());
            }
            // Any other answer is final.
            item.inflight = None;
            if let Ok(PutReply::Accepted(version)) = reply {
                let gone = put.value.get("gone").and_then(Value::as_u64);
                item.base = Some(Base { version, value: put.value });
                if let (Kind::Meta, Some(gone)) = (key.kind, gone) {
                    self.state.gone.insert(key.id.clone(), gone);
                } else if key.kind == Kind::Meta {
                    self.state.gone.remove(&key.id);
                }
            }
            self.store(key, &item)?;
            match reply? {
                PutReply::Accepted(version) => {
                    let head = self.state.heads(key.kind).entry(key.id.clone()).or_insert(0);
                    *head = version.max(*head);
                }
                PutReply::Stale(version) => {
                    self.state.heads(key.kind).insert(key.id.clone(), version);
                }
            }
        }

        let head = self.state.head(key);
        if item.base.as_ref().is_some_and(|base| base.version > head) {
            // Cannot happen with a server that keeps its word. Joining is always safe.
            item.base = None;
        }
        match key.kind {
            Kind::Page => self.step_page(key, token, item, here, host, answer, deleted),
            Kind::Meta if here.is_none() && deleted.contains(&key.id) => {
                self.step_deleted(key, token, item, answer)
            }
            Kind::Meta => self.step_meta(key, token, item, here, host, answer),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_page(
        &mut self,
        key: &Key,
        token: &str,
        mut item: Item,
        here: Option<Local>,
        host: &mut dyn Host,
        answer: &mut Option<Answer>,
        deleted: &HashSet<String>,
    ) -> Result<Step, Stop> {
        let head = self.state.head(key);
        let have = item.base.as_ref().map_or(0, |base| base.version);
        let is_gone = self.state.gone.get(&key.id).is_some_and(|gone| head <= *gone);
        let Some(here) = here else {
            if is_gone || deleted.contains(&key.id) || head == 0 {
                return Ok(Step::Done);
            }
            let Some(new) = wanted(key, answer)?.filter(|new| !new.value.is_null()) else {
                return Ok(Step::Done);
            };
            let base = Base { version: new.version, value: new.value.clone() };
            return self.take(key, token, item, base, None, new.value);
        };

        let mut good = here.value.clone();
        let filled = merge::fill_ids(&mut good, &mut new_uid);
        if files::rename_old(&mut good, host.files()) || filled {
            // Without ids nothing can be compared, so they are saved before anything else.
            return Ok(Step::Take(Incoming { key: key.clone(), was: Some(here.value), now: good }));
        }

        let same = item.base.as_ref().is_some_and(|base| base.value == here.value);
        if is_gone && same {
            return Ok(Step::Done);
        }
        self.want_files(&here.value, host.files());
        if head > have {
            let Some(new) = wanted(key, answer)? else {
                return Err(Fail::Other("The server lost a page".into()).into());
            };
            self.state.heads(key.kind).insert(key.id.clone(), new.version);
            if new.value.is_null() {
                // Cleaned up after it was deleted for good. Ours is newer and brings it back.
                let value = item.base.map_or(Value::Null, |base| base.value);
                item.base = Some(Base { version: new.version, value });
                self.store(key, &item)?;
                return Ok(Step::Again);
            }
            return self.join(key, token, item, here, new.version, new.value);
        }
        if same {
            return Ok(Step::Done);
        }
        let mut names = Vec::new();
        files::used(&here.value, &mut names);
        self.need_files(&names, host.files(), answer)?;
        self.push(key, item, here.value)
    }

    fn step_meta(
        &mut self,
        key: &Key,
        token: &str,
        mut item: Item,
        here: Option<Local>,
        host: &mut dyn Host,
        answer: &mut Option<Answer>,
    ) -> Result<Step, Stop> {
        let head = self.state.head(key);
        let have = item.base.as_ref().map_or(0, |base| base.version);
        // The icon can be a picture.
        if let Some(here) = &here {
            self.want_files(&here.value, host.files());
        }
        if head > have || (here.is_none() && head > 0) {
            let Some(new) = wanted(key, answer)? else {
                return Err(Fail::Other("The server lost a page's title".into()).into());
            };
            self.state.heads(key.kind).insert(key.id.clone(), new.version);
            let base = Base { version: new.version, value: new.value.clone() };
            let mut value = new.value;
            if let Some(gone) = value.get("gone").and_then(Value::as_u64) {
                let renamed = here.as_ref().is_some_and(|here| {
                    item.base.as_ref().is_none_or(|old| is_renamed(&old.value, &here.value))
                });
                if renamed || self.edited_since(&key.id, gone, host)? {
                    // It was deleted for good, but not this version of it.
                    back_in_trash(&mut value);
                } else if let Some(here) = here {
                    return self.take(key, token, item, base, Some(here.value), value);
                } else {
                    item.base = Some(base);
                    self.store(key, &item)?;
                    return Ok(Step::Done);
                }
            }
            return match here {
                Some(here) if value == base.value => {
                    self.join(key, token, item, here, base.version, value)
                }
                Some(here) => {
                    let old = item.base.as_ref().map(|base| &base.value);
                    let now = merge::merge(key.kind, old, &here.value, &value, &mut new_uid);
                    self.take(key, token, item, base, Some(here.value), now)
                }
                None => self.take(key, token, item, base, None, value),
            };
        }
        let Some(here) = here else { return Ok(Step::Done) };
        if item.base.as_ref().is_some_and(|base| base.value == here.value) {
            return Ok(Step::Done);
        }
        let mut names = Vec::new();
        files::used(&here.value, &mut names);
        self.need_files(&names, host.files(), answer)?;
        self.push(key, item, here.value)
    }

    /// A page that was deleted for good on this device.
    fn step_deleted(
        &mut self,
        key: &Key,
        token: &str,
        mut item: Item,
        answer: &mut Option<Answer>,
    ) -> Result<Step, Stop> {
        let page = Key::page(&key.id);
        let version = self.load(&page).base.map_or(0, |base| base.version);
        let head = self.state.head(key);
        if item.base.as_ref().map_or(0, |base| base.version) < head {
            let Some(new) = wanted(key, answer)? else { return Ok(Step::Done) };
            self.state.heads(key.kind).insert(key.id.clone(), new.version);
            let base = Base { version: new.version, value: new.value };
            let renamed = item.base.as_ref().is_some_and(|old| is_renamed(&old.value, &base.value));
            if renamed && base.value.get("gone").is_none() {
                // Another device gave it a new title, which nobody saw here.
                let mut value = base.value.clone();
                back_in_trash(&mut value);
                return self.take(key, token, item, base, None, value);
            }
            item.base = Some(base);
            self.store(key, &item)?;
        }
        // Never synced: nobody else knows it.
        let Some(base) = item.base.clone() else { return Ok(Step::Done) };
        let gone = base.value.get("gone").and_then(Value::as_u64);
        if self.state.head(&page) > gone.unwrap_or(version) {
            // Edited on another device in the meantime.
            let mut value = base.value.clone();
            back_in_trash(&mut value);
            return self.take(key, token, item, base, None, value);
        }
        if gone.is_some() {
            return Ok(Step::Done);
        }
        let mut value = base.value;
        value["gone"] = version.into();
        self.push(key, item, value)
    }

    /// Whether a page has edits, here or on the server, that whoever deleted it did not see.
    fn edited_since(&self, id: &str, gone: u64, host: &mut dyn Host) -> Result<bool, Fail> {
        let page = Key::page(id);
        if self.state.head(&page) > gone {
            return Ok(true);
        }
        let Some(here) = host.read(&page).map_err(local)? else { return Ok(false) };
        let item = self.load(&page);
        let same = item.base.as_ref().is_some_and(|base| base.value == here.value);
        Ok(!same || item.inflight.is_some() || item.pending.is_some())
    }

    /// Joins the local version with a newer one of the server.
    fn join(
        &mut self,
        key: &Key,
        token: &str,
        mut item: Item,
        here: Local,
        version: u64,
        value: Value,
    ) -> Result<Step, Stop> {
        let old = item.base.as_ref().map(|base| &base.value);
        let now = merge::merge(key.kind, old, &here.value, &value, &mut new_uid);
        let base = Base { version, value };
        if now == here.value {
            // Nothing changes here, so there is nothing to save but what we compare with.
            item.base = Some(base);
            self.store(key, &item)?;
            return Ok(Step::Again);
        }
        self.take(key, token, item, base, Some(here.value), now)
    }

    fn take(
        &mut self,
        key: &Key,
        token: &str,
        mut item: Item,
        base: Base,
        was: Option<Value>,
        now: Value,
    ) -> Result<Step, Stop> {
        item.pending = Some(Pending { token: token.into(), base });
        self.store(key, &item)?;
        Ok(Step::Take(Incoming { key: key.clone(), was, now }))
    }

    /// Writes down what is about to be sent. The next step sends it.
    fn push(&mut self, key: &Key, mut item: Item, value: Value) -> Result<Step, Stop> {
        let base = item.base.as_ref().map_or(0, |base| base.version);
        item.inflight = Some(Inflight { push: new_uid(), base, value });
        self.store(key, &item)?;
        Ok(Step::Again)
    }

    fn settle_pending(&mut self, key: &Key) -> Result<(), Fail> {
        let mut item = self.load(key);
        if let Some(pending) = item.pending.take() {
            item.base = Some(pending.base);
            self.store(key, &item)?;
        }
        Ok(())
    }

    // ---- attachments ----

    fn want_files(&mut self, value: &Value, folder: &Path) {
        let mut names = Vec::new();
        files::used(value, &mut names);
        let missing = names.into_iter().filter(|n| files::is_name(n) && !folder.join(n).on_disk());
        self.wanted.extend(missing);
    }

    /// Before the page that uses them, so that nobody sees a page without its pictures.
    fn need_files(
        &self,
        names: &[String],
        folder: &Path,
        answer: &mut Option<Answer>,
    ) -> Result<(), Stop> {
        let names: Vec<String> = names
            .iter()
            .filter(|n| files::is_name(n) && !self.sent.contains(*n) && folder.join(n).is_a_file())
            .cloned()
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        match answer.take() {
            Some(Answer::Files(fail)) => Err(fail.into()),
            _ => Err(Stop::Need(Ask::Files(names))),
        }
    }

    /// Returns what went wrong, by name.
    async fn send_files(
        &mut self,
        names: Vec<String>,
        folder: &Path,
        remote: &mut impl Slow,
    ) -> HashMap<String, Fail> {
        let missing = match remote.missing(&names).await {
            Ok(missing) => missing,
            Err(fail) => return names.into_iter().map(|name| (name, fail.clone())).collect(),
        };
        let jobs: Vec<(String, PathBuf)> = missing
            .into_iter()
            .map(|name| {
                let from = folder.join(&name);
                (name, from)
            })
            .collect();
        let results = remote.send_files(&jobs).await;
        let mut failed = HashMap::new();
        for ((name, _), result) in jobs.into_iter().zip(results) {
            match result {
                Ok(()) => {}
                Err(Fail::TooBig) => {
                    let why = "A file is too big to sync. It stays on this device.".to_string();
                    self.stuck.insert(Key { kind: Kind::Page, id: name }, (0, why));
                }
                Err(fail) => {
                    failed.insert(name, fail);
                }
            }
        }
        self.sent.extend(names.into_iter().filter(|name| !failed.contains_key(name)));
        failed
    }

    async fn fetch_files(
        &mut self,
        host: &mut dyn Host,
        remote: &mut impl Slow,
        problems: &mut Vec<String>,
    ) -> Result<(), Fail> {
        let folder = host.files().to_path_buf();
        self.wanted.retain(|name| !folder.join(name).on_disk());
        let names: Vec<String> = self.wanted.difference(&self.nowhere).cloned().collect();
        for (i, some) in names.chunks(FETCH).enumerate() {
            host.progress(i * FETCH, names.len());
            let jobs: Vec<(String, PathBuf)> =
                some.iter().map(|name| (name.clone(), folder.join(name))).collect();
            let mut arrived = Vec::new();
            let mut stop = None;
            let results = remote.fetch_files(&jobs).await;
            for (name, result) in some.iter().zip(results) {
                match result {
                    Ok(true) => {
                        self.wanted.remove(name);
                        self.sent.insert(name.clone());
                        arrived.push(name.clone());
                    }
                    Ok(false) => {
                        self.nowhere.insert(name.clone());
                    }
                    Err(Fail::Other(why)) => problems.push(why),
                    Err(Fail::TooBig) => {}
                    Err(fail) => stop = Some(fail),
                }
            }
            if !arrived.is_empty() {
                host.arrived(&arrived);
            }
            if let Some(fail) = stop {
                return Err(fail);
            }
        }
        Ok(())
    }

    // ---- its own files ----

    fn path(&self, key: &Key) -> PathBuf {
        self.dir.join("base").join(key.kind.name()).join(format!("{}.json", key.id))
    }

    /// A file that cannot be read counts as "nothing in common".
    fn load(&self, key: &Key) -> Item {
        read_json(&self.path(key)).unwrap_or_default()
    }

    fn store(&self, key: &Key, item: &Item) -> Result<(), Fail> {
        write_json(&self.path(key), item).map_err(local)
    }

    fn save_state(&mut self) -> io::Result<()> {
        if self.state != self.saved_state {
            write_json(&self.dir.join("state.json"), &self.state)?;
            self.saved_state = self.state.clone();
        }
        Ok(())
    }
}

/// A new title is work like any other: whoever deletes a page has to have seen it.
fn is_renamed(old: &Value, new: &Value) -> bool {
    old.get("title") != new.get("title")
}

fn back_in_trash(meta: &mut Value) {
    if let Some(meta) = meta.as_object_mut() {
        meta.remove("gone");
        meta.insert("trashed".into(), true.into());
    }
}

/// So that no device ever sees a page before the page it is nested in.
fn parents_first(keys: Vec<Key>, host: &mut dyn Host) -> io::Result<Vec<Key>> {
    let mut parents: HashMap<String, String> = HashMap::new();
    for key in &keys {
        if let Some(here) = host.read(key)?
            && let Some(parent) = here.value["parent"].as_str()
        {
            parents.insert(key.id.clone(), parent.to_string());
        }
    }
    let depth = |key: &Key| {
        let mut depth = 0;
        let mut at = &key.id;
        while let Some(parent) = parents.get(at)
            && depth <= parents.len()
        {
            depth += 1;
            at = parent;
        }
        depth
    };
    let mut sorted: Vec<(usize, Key)> = keys.into_iter().map(|key| (depth(&key), key)).collect();
    sorted.sort();
    Ok(sorted.into_iter().map(|(_, key)| key).collect())
}

fn local(error: io::Error) -> Fail {
    Fail::Other(format!("The notes on this device could not be read or saved: {error}"))
}

fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    files::write(path, &serde_json::to_string(value)?)
}

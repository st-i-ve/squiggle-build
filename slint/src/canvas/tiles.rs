//! Keeps the visible part of the whiteboard painted.
//!
//! Slint would fill every shape again for each frame. So other threads paint the board into
//! square pictures, which the graphics card only has to move while the user pans. While the user
//! zooms, the old pictures are stretched until the new ones are there. Whatever is being
//! dragged is painted once into a picture of its own and pushed around.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::os::Instant;

use notes_model::canvas::{Body, Canvas, Id, Item, Point, Rect, View, pt};
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use super::draw::{Artist, Drawing, Placed, is_linked, paint, placed};
use crate::ui::BoardTile;

/// Pixels of the screen along one side.
const TILE: u32 = 512;
/// How long one frame may spend on turning items into drawings.
const BUDGET: Duration = Duration::from_millis(5);

type Pixels = SharedPixelBuffer<Rgba8Pixel>;
type Key = (i32, i32);
type Work = Box<dyn FnOnce() + Send>;

/// A few threads that wait for work.
#[cfg(not(target_family = "wasm"))]
pub struct Pool(Sender<Work>);

/// A browser has one thread: each piece of work gets a moment of its own.
#[cfg(target_family = "wasm")]
pub struct Pool;

#[cfg(target_family = "wasm")]
impl Pool {
    pub fn new() -> Pool {
        Pool
    }

    fn send(&self, work: Work) {
        crate::os::thread::spawn(work);
    }
}

#[cfg(not(target_family = "wasm"))]
impl Pool {
    pub fn new() -> Pool {
        let (send, receive) = channel::<Work>();
        let receive: Arc<Mutex<Receiver<Work>>> = Arc::new(Mutex::new(receive));
        let cores = crate::os::thread::available_parallelism().map_or(2, |n| n.get());
        for _ in 0..(cores / 2).clamp(1, 4) {
            let receive = receive.clone();
            crate::os::thread::spawn(move || {
                loop {
                    // The lock is only held while waiting for the next piece of work.
                    let work = match receive.lock() {
                        Ok(receive) => receive.recv(),
                        Err(_) => return,
                    };
                    match work {
                        Ok(work) => work(),
                        Err(_) => return,
                    }
                }
            });
        }
        Pool(send)
    }

    fn send(&self, work: Work) {
        let _ = self.0.send(work);
    }
}

/// Something painted on its own: what moves as it is, or what changes while something moves.
struct Layer {
    area: Rect,
    scale: f32,
    picture: Image,
    /// How far its items had been moved when it was painted.
    by: Point,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Tile(Key),
    /// 0: what changes. 1: what only moves.
    Layer(usize),
}

/// What the threads hand back.
pub struct Done {
    scale: f32,
    parts: Vec<(Part, Rect, Option<Pixels>)>,
    layers: [Option<(Rect, Point)>; 2],
    keeps: [bool; 2],
}

/// What is moving right now.
#[derive(Default)]
pub struct Lifted {
    /// Everything that is not in the tiles.
    pub all: HashSet<Id>,
    /// Those of them that keep their looks, and how far they have moved.
    pub rigid: HashSet<Id>,
    pub by: Point,
}

pub struct Tiles {
    pool: Pool,
    /// Pixels for each board unit in the tiles that are there now.
    scale: f32,
    /// Painted tiles, also those with nothing on them.
    have: HashSet<Key>,
    stale: HashSet<Key>,
    /// The tiles with a picture, in the order of the model.
    shown: Vec<Key>,
    model: Rc<VecModel<BoardTile>>,
    busy: bool,
    cache: HashMap<Id, (Rc<Item>, Arc<Drawing>)>,
    /// What the tiles leave out.
    lifted: HashSet<Id>,
    layers: [Option<Layer>; 2],
    layer_model: Rc<VecModel<BoardTile>>,
    /// The board's count of changes when the layer of changing items was painted.
    layer_rev: u64,
    last_by: Point,
    dpr: f32,
}

impl Tiles {
    pub fn new() -> Tiles {
        Tiles {
            pool: Pool::new(),
            scale: 0.0,
            have: HashSet::new(),
            stale: HashSet::new(),
            shown: Vec::new(),
            model: Rc::default(),
            busy: false,
            cache: HashMap::new(),
            lifted: HashSet::new(),
            layers: [None, None],
            layer_model: Rc::default(),
            layer_rev: 0,
            last_by: pt(0.0, 0.0),
            dpr: 1.0,
        }
    }

    pub fn model(&self) -> ModelRc<BoardTile> {
        ModelRc::from(self.model.clone())
    }

    pub fn layer_model(&self) -> ModelRc<BoardTile> {
        ModelRc::from(self.layer_model.clone())
    }

    /// Another page, or other colours.
    pub fn clear(&mut self) {
        self.cache.clear();
        self.forget_tiles();
        self.lifted.clear();
        self.layers = [None, None];
        self.model.set_vec(Vec::new());
        self.layer_model.set_vec(Vec::new());
    }

    fn forget_tiles(&mut self) {
        self.have.clear();
        self.stale.clear();
        self.shown.clear();
        self.scale = 0.0;
    }

    /// Everything is painted again, but what is there stays until then.
    pub fn repaint(&mut self) {
        self.cache.clear();
        self.stale.extend(&self.have);
        self.layer_rev = 0;
    }

    /// The item looks different for a reason that is not in the item.
    pub fn repaint_item(&mut self, item: &Item) {
        self.cache.remove(&item.id);
        self.mark(item.covers());
    }

    fn mark(&mut self, area: Rect) {
        if self.scale > 0.0 {
            let area = area.grown(2.0 / self.scale);
            let touched = self.have.iter().filter(|key| tile_area(**key, self.scale).touches(&area));
            self.stale.extend(touched.copied().collect::<Vec<Key>>());
        }
    }

    /// Starts painting what is missing. True: call again soon, there is more to prepare.
    pub fn update(
        &mut self,
        canvas: &mut Canvas,
        artist: &mut Artist,
        view: View,
        visible: Rect,
        dpr: f32,
        lifted: Lifted,
        writing: Option<Id>,
        send: fn(Done),
    ) -> bool {
        self.dpr = dpr;
        let changes = canvas.take_stale();
        if !lifted.rigid.is_empty() {
            self.last_by = lifted.by;
        }
        // What was put down again belongs into the tiles.
        let down: Vec<Id> = self.lifted.difference(&lifted.all).copied().collect();
        for (id, area) in changes {
            // Something that is taken up leaves its old place, which is the first change of it.
            if !self.lifted.contains(&id) || down.contains(&id) {
                self.mark(area);
            }
        }
        for id in &down {
            if let Some(item) = canvas.get(*id) {
                let area = item.covers();
                self.mark(area);
            }
        }
        let up: Vec<Id> = lifted.all.difference(&self.lifted).copied().collect();
        for id in up {
            if let Some(item) = canvas.get(id) {
                let area = item.covers();
                self.mark(area);
            }
        }
        self.lifted = lifted.all.clone();
        if self.busy {
            return false; // `finished` comes back here.
        }

        let scale = view.zoom * dpr;
        let fresh = self.scale != scale;
        let range = |area: Rect| {
            let side = TILE as f32 / scale;
            let from = |v: f32| (v / side).floor() as i32;
            let columns = from(area.x)..=from(area.right());
            let rows = from(area.y)..=from(area.bottom());
            rows.flat_map(move |row| columns.clone().map(move |column| (column, row)))
        };
        let missing = |key: &Key| fresh || !self.have.contains(key) || self.stale.contains(key);
        let mut keys: Vec<Key> = range(visible).filter(missing).collect();

        // The layers: which of them, and which part of the board each has to cover.
        let around = visible.grown(visible.w.max(visible.h) * 0.25);
        let mut wanted: [Option<(Rect, Point)>; 2] = [None, None];
        let mut keeps = [false, false];
        for (i, want) in wanted.iter_mut().enumerate() {
            let mine = |id: &Id| lifted.rigid.contains(id) == (i == 1);
            let items = lifted.all.iter().filter(|id| mine(id)).filter_map(|id| canvas.get(*id));
            let Some(all) = items.map(|item| item.covers()).reduce(Rect::union) else { continue };
            let Some(area) = common(all, around) else { continue };
            if let Some(layer) = self.layers[i].as_ref().filter(|layer| layer.scale == scale) {
                let there = layer.area.moved(lifted.by - layer.by);
                let needed = common(all, visible);
                let covered = needed.is_none_or(|needed| there.grown(0.5).covers(&needed));
                if covered && if i == 1 { true } else { self.layer_rev == canvas.rev() } {
                    keeps[i] = true;
                    continue;
                }
            }
            *want = Some((area, lifted.by));
        }
        let idle = keys.is_empty() && wanted.iter().all(Option::is_none);
        let gone = (0..2).any(|i| self.layers[i].is_some() && !keeps[i] && wanted[i].is_none());
        if idle && !gone {
            // Nothing to do on the screen: get the tiles around it ready.
            let ring = visible.grown(TILE as f32 * 0.75 / scale);
            keys = range(ring).filter(missing).collect();
            if keys.is_empty() {
                return false;
            }
        }

        // Turn items into drawings, as far as the time allows.
        let parts = keys.iter().map(|key| tile_area(*key, scale));
        let parts = parts.chain(wanted.iter().flatten().map(|(area, _)| *area));
        let Some(all) = parts.reduce(Rect::union) else {
            self.apply(Done { scale, parts: Vec::new(), layers: wanted, keeps });
            return false;
        };
        let start = Instant::now();
        let mut lists: [Vec<Placed>; 3] = Default::default();
        for item in canvas.items() {
            if item.hidden() || matches!(item.body, Body::Group(_)) || !item.covers().touches(&all) {
                continue;
            }
            let list = match (lifted.all.contains(&item.id), lifted.rigid.contains(&item.id)) {
                (false, _) => 2,
                (true, rigid) => usize::from(rigid),
            };
            if list < 2 && wanted[list].is_none() {
                continue;
            }
            let known = self.cache.get(&item.id).filter(|(before, _)| same_look(before, item));
            let drawing = match known {
                Some((_, drawing)) => drawing.clone(),
                None => {
                    if start.elapsed() > BUDGET {
                        return true;
                    }
                    let drawing = artist.place(canvas, item, writing == Some(item.id)).drawing;
                    // A map also depends on its nodes, so it is drawn each time.
                    if !matches!(item.body, Body::MindMap(_)) {
                        self.cache.insert(item.id, (item.clone(), drawing.clone()));
                    }
                    drawing
                }
            };
            lists[list].push(placed(item, drawing));
        }
        if wanted[0].is_some() {
            self.layer_rev = canvas.rev();
        }
        for key in &keys {
            self.stale.remove(key);
        }

        // Hand it all out.
        self.busy = true;
        let lists = lists.map(Arc::new);
        let mut jobs: Vec<(Part, Rect, u32, u32, usize)> = Vec::new();
        for (i, want) in wanted.iter().enumerate() {
            if let Some((area, _)) = want {
                let side = |v: f32| ((v * scale).ceil() as u32).clamp(1, 8192);
                jobs.push((Part::Layer(i), *area, side(area.w), side(area.h), i));
            }
        }
        jobs.extend(keys.iter().map(|key| (Part::Tile(*key), tile_area(*key, scale), TILE, TILE, 2)));
        let open = Arc::new(Mutex::new((jobs.len(), Vec::new())));
        for (part, area, w, h, list) in jobs {
            let (items, open) = (lists[list].clone(), open.clone());
            let work = move || {
                let mut pixels = Pixels::new(w, h);
                let any = paint(&items, area, scale, pixels.make_mut_bytes(), w, h);
                let Ok(mut open) = open.lock() else { return };
                open.0 -= 1;
                open.1.push((part, area, any.then_some(pixels)));
                if open.0 == 0 {
                    let parts = std::mem::take(&mut open.1);
                    let done = Done { scale, parts, layers: wanted, keeps };
                    // Fails only when the program ends.
                    let _ = slint::invoke_from_event_loop(move || send(done));
                }
            };
            // The threads only stop when the program does.
            self.pool.send(Box::new(work));
        }
        false
    }

    /// All of a batch appears at once, so nothing is there twice or missing in between.
    pub fn finished(&mut self, done: Done) {
        self.busy = false;
        self.apply(done);
    }

    fn apply(&mut self, done: Done) {
        if done.scale != self.scale && done.parts.iter().any(|(part, ..)| matches!(part, Part::Tile(_))) {
            self.forget_tiles();
            self.scale = done.scale;
        }
        let side = TILE as f32 / self.dpr;
        let mut rows: Vec<BoardTile> = Vec::new();
        let replace = self.shown.is_empty();
        for i in 0..2 {
            if !done.keeps[i] && done.layers[i].is_none() {
                self.layers[i] = None;
            }
        }
        for (part, area, pixels) in done.parts {
            let picture = pixels.map(Image::from_rgba8_premultiplied);
            let key = match part {
                Part::Tile(key) => key,
                Part::Layer(i) => {
                    let by = done.layers[i].map_or(pt(0.0, 0.0), |(_, by)| by);
                    self.layers[i] =
                        picture.map(|picture| Layer { area, scale: done.scale, picture, by });
                    continue;
                }
            };
            self.have.insert(key);
            let tile = picture.map(|picture| BoardTile {
                x: key.0 as f32 * side,
                y: key.1 as f32 * side,
                w: side,
                h: side,
                picture,
            });
            let place = self.shown.iter().position(|known| *known == key);
            match (tile, place) {
                (Some(tile), _) if replace => {
                    self.shown.push(key);
                    rows.push(tile);
                }
                (Some(tile), Some(i)) => self.model.set_row_data(i, tile),
                (Some(tile), None) => {
                    self.shown.push(key);
                    self.model.push(tile);
                }
                (None, Some(i)) => {
                    self.shown.remove(i);
                    self.model.remove(i);
                }
                (None, None) => {}
            }
        }
        if replace {
            self.model.set_vec(rows);
        }
    }

    /// Lets go of tiles that are far away.
    pub fn trim(&mut self, visible: Rect) {
        if self.scale == 0.0 || self.busy {
            return;
        }
        let keep = visible.grown(2.0 * TILE as f32 / self.scale);
        let far = |key: &Key| !tile_area(*key, self.scale).touches(&keep);
        for i in (0..self.shown.len()).rev() {
            if far(&self.shown[i]) {
                self.shown.remove(i);
                self.model.remove(i);
            }
        }
        let scale = self.scale;
        self.have.retain(|key| tile_area(*key, scale).touches(&keep));
        self.stale.retain(|key| tile_area(*key, scale).touches(&keep));
    }

    /// Where the tiles start on the screen and how much they are stretched.
    pub fn place(&self, view: View) -> (Point, f32) {
        let snap = |v: f32| (v * self.dpr).round() / self.dpr;
        let at = pt(-view.at.x, -view.at.y) * view.zoom;
        let stretch = if self.scale > 0.0 { view.zoom * self.dpr / self.scale } else { 1.0 };
        (pt(snap(at.x), snap(at.y)), if (stretch - 1.0).abs() < 1e-4 { 1.0 } else { stretch })
    }

    pub fn show_layers(&mut self, view: View) {
        let rows: Vec<BoardTile> = self
            .layers
            .iter()
            .enumerate()
            .filter_map(|(i, layer)| {
                let layer = layer.as_ref()?;
                let by = if i == 1 { self.last_by - layer.by } else { pt(0.0, 0.0) };
                let at = view.to_screen(pt(layer.area.x, layer.area.y) + by);
                let size = layer.picture.size();
                let zoom = view.zoom / layer.scale;
                let (w, h) = (size.width as f32 * zoom, size.height as f32 * zoom);
                Some(BoardTile { x: at.x, y: at.y, w, h, picture: layer.picture.clone() })
            })
            .collect();
        while self.layer_model.row_count() > rows.len() {
            self.layer_model.remove(self.layer_model.row_count() - 1);
        }
        for (i, row) in rows.into_iter().enumerate() {
            if i >= self.layer_model.row_count() {
                self.layer_model.push(row);
            } else if self.layer_model.row_data(i).as_ref() != Some(&row) {
                self.layer_model.set_row_data(i, row);
            }
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }
}

fn tile_area(key: Key, scale: f32) -> Rect {
    let side = TILE as f32 / scale;
    Rect::new(key.0 as f32 * side, key.1 as f32 * side, side, side)
}

fn common(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (right, bottom) = (a.right().min(b.right()), a.bottom().min(b.bottom()));
    (right > x && bottom > y).then(|| Rect::new(x, y, right - x, bottom - y))
}

/// Whether the drawing of one is also right for the other. Where it is does not matter, except
/// for connectors and frames.
fn same_look(a: &Rc<Item>, b: &Rc<Item>) -> bool {
    if Rc::ptr_eq(a, b) {
        return true;
    }
    let size = a.rect.w == b.rect.w && a.rect.h == b.rect.h;
    size && a.body == b.body && (!is_linked(a) || a.rect == b.rect)
}

//! A whole board as drawings, for everything that is not the whiteboard itself: exports,
//! templates, presenting, the small map, pages.

use std::path::Path as FilePath;
use std::sync::Arc;

use notes_model::canvas::{Body, Canvas, Item, Rect};

use crate::canvas::draw::{Artist, Picture, Placed};
use crate::media;

/// Every item on the board, ready for `paint`. `folder` is where the pictures are; they are
/// read here if the artist does not have them yet. `without`: items that are not wanted.
pub fn scene(
    artist: &mut Artist,
    canvas: &Canvas,
    folder: Option<&FilePath>,
    without: &dyn Fn(&Item) -> bool,
) -> Vec<Placed> {
    let mut out = Vec::new();
    for item in canvas.items().filter(|item| !item.hidden() && !without(item)) {
        if let Body::Picture(picture) = &item.body
            && !matches!(artist.pictures.get(&picture.file), Some(Some(_)))
        {
            let path = folder.and_then(|folder| media::kept_path(folder, &picture.file));
            let read = path.and_then(|path| media::read_picture(&path));
            let read = read.and_then(|(pixels, _)| Picture::new(pixels.bytes, pixels.w, pixels.h));
            artist.pictures.insert(picture.file.clone(), read.map(Arc::new));
        }
        out.push(artist.place(canvas, item, false));
    }
    out
}

/// What lies in a frame, without the frame's own edge and title: for presenting and pages.
pub fn slide(artist: &mut Artist, canvas: &Canvas, folder: Option<&FilePath>, area: &Rect) -> Vec<Placed> {
    let away = |item: &Item| {
        matches!(item.body, Body::Frame(_)) && item.rect.covers(area) || !item.covers().touches(area)
    };
    scene(artist, canvas, folder, &away)
}


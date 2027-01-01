//! The dialog with templates: ours, and those the user saved in the folder `board-templates`.

use std::cell::RefCell;
use crate::os::fs;
use std::path::PathBuf;

use notes_model::canvas::{Canvas, templates};
use serde_json::{Value, json};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use super::{image, picture, pictures, say, scene, whole, with_artist, with_more};
use crate::canvas::with_board;
use crate::ui::{BoardMore, BoardTemplate, Host};
use crate::{with_app, with_shell};

struct Ready {
    name: String,
    canvas: Canvas,
    /// Where it is saved, if it is the user's own.
    file: Option<PathBuf>,
}

thread_local! {
    static READY: RefCell<Vec<Ready>> = const { RefCell::new(Vec::new()) };
}

pub fn connect(more: &BoardMore) {
    more.on_put_template(|index| {
        READY.with_borrow(|ready| {
            let Some(template) = ready.get(index as usize) else { return };
            with_board(|stage, canvas| stage.board.add_template(canvas, &template.canvas));
        });
    });
    more.on_remove_template(remove);
    more.on_save_template(|name| save(name.trim()));
}

fn folder() -> Option<PathBuf> {
    with_shell(|shell| shell.folder()).flatten().map(|folder| folder.join("board-templates"))
}

pub fn open() {
    let state = with_board(|stage, canvas| (!canvas.is_empty(), !stage.board.selected.is_empty()));
    let Some((some, selected)) = state else {
        return say("Open the whiteboard of this page first");
    };
    fill();
    let can_save = some && folder().is_some();
    with_more(|more| {
        more.set_can_save(can_save);
        more.set_saves_selection(selected);
    });
    with_app(|app| app.global::<Host>().set_overlay("board-templates".into()));
}

/// The user's own, by name. Files that make no sense are left alone and not shown.
fn saved() -> Vec<Ready> {
    let Some(entries) = folder().and_then(|folder| fs::read_dir(folder).ok()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_none_or(|ending| ending != "json") {
            continue;
        }
        let Some(value) = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            continue;
        };
        let canvas = Canvas::from_value(&value["whiteboard"]);
        if canvas.len() > 0 {
            let name = value["name"].as_str().unwrap_or("Template").to_string();
            out.push(Ready { name, canvas, file: Some(path) });
        }
    }
    out.sort_by_key(|ready| ready.name.to_lowercase());
    out
}

fn fill() {
    let mut all = saved();
    all.extend(templates::TEMPLATES.iter().map(|template| Ready {
        name: template.name.to_string(),
        canvas: template.canvas(),
        file: None,
    }));
    let rows: Vec<BoardTemplate> = all
        .iter()
        .map(|ready| BoardTemplate {
            name: ready.name.as_str().into(),
            picture: Image::default(),
            own: ready.file.is_some(),
        })
        .collect();
    let files = pictures();
    let drawings = with_artist(|artist| {
        let mut draw = |ready: &Ready| {
            let area = whole(&ready.canvas)?.grown(10.0);
            let items = scene::scene(artist, &ready.canvas, files.as_deref(), &|_| false);
            Some((items, area))
        };
        all.iter().map(&mut draw).collect::<Vec<_>>()
    });
    READY.set(all);
    with_more(|more| more.set_templates(ModelRc::new(VecModel::from(rows))));
    let drawings = drawings.unwrap_or_default();
    crate::os::thread::spawn(move || {
        for (row, drawing) in drawings.into_iter().enumerate() {
            let Some((items, area)) = drawing else { continue };
            // Twice the size on the screen, for sharp edges.
            let buffer = picture(&items, area, 400.0, 250.0, None);
            let count = row;
            let _ = slint::invoke_from_event_loop(move || {
                with_more(|more| {
                    let rows = more.get_templates();
                    if let Some(mut template) = rows.row_data(count) {
                        template.picture = image(buffer);
                        rows.set_row_data(count, template);
                    }
                });
            });
        }
    });
}

fn save(name: &str) {
    let Some(folder) = folder().filter(|_| !name.is_empty()) else { return };
    let part = with_board(|stage, canvas| {
        let ids = &stage.board.selected;
        if ids.is_empty() { canvas.to_value() } else { templates::take(canvas, ids).to_value() }
    });
    let Some(part) = part else { return };
    let text = json!({ "name": name, "whiteboard": part }).to_string();
    let written = fs::create_dir_all(&folder).and_then(|()| {
        // Never over an older one, not even one with the same name.
        let mut number = 1;
        loop {
            match fs::File::create_new(folder.join(format!("{number}.json"))) {
                Ok(mut file) => {
                    use std::io::Write;
                    return file.write_all(text.as_bytes()).and_then(|()| file.sync_all());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => return Err(error),
            }
        }
    });
    if written.is_err() {
        say("Could not save the template");
    }
    fill();
}

fn remove(index: i32) {
    let file = READY.with_borrow(|ready| {
        let ready = ready.get(index as usize)?;
        Some((ready.file.clone()?, ready.name.clone()))
    });
    let Some((path, name)) = file else { return };
    // Kept under another ending, so that nothing is lost by a wrong click.
    if fs::rename(&path, path.with_extension("removed")).is_ok() {
        say(&format!("Removed the template {name}"));
    }
    fill();
}

//! Places the simple table on the screen. What it does to the data is in `notes_model::table`.

use notes_model::table::{self, Change, Table};
use serde_json::Value;
use slint::{Model, ModelRc, SharedString, VecModel};

use crate::ui::{TableCol, TableRow, TableView};

/// Text, size, bold, width it may take. Returns the height.
pub type Measure<'a> = dyn FnMut(&str, f32, bool, f32) -> f32 + 'a;

// The same values as in ui/table.slint.
const TOP: f32 = 12.0;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
const TEXT: f32 = 14.0;
const LINE: f32 = 18.0;
/// The add button and the scroll bar.
const BELOW: f32 = 26.0;

/// `old` is this same block's last view: its models are updated in place, so the parts of the
/// table that did not change are not made again.
pub fn lay_out(
    data: &Value,
    _width: f32,
    old: Option<&TableView>,
    measure: &mut Measure,
) -> (TableView, f32) {
    let table = Table::read(data);
    let mut cols = Vec::with_capacity(table.columns.len());
    let mut w = 0.0;
    for column in &table.columns {
        cols.push(TableCol { x: w, w: column.width });
        w += column.width;
    }

    let mut rows = Vec::with_capacity(table.rows.len());
    let mut y = 0.0;
    for (r, row) in table.rows.iter().enumerate() {
        let bold = table.header && r == 0;
        let mut h = LINE;
        for (cell, col) in row.cells.iter().zip(&cols) {
            if !cell.is_empty() {
                h = h.max(measure(cell, TEXT, bold, col.w - 2.0 * PAD_X));
            }
        }
        let h = h.ceil() + 2.0 * PAD_Y;
        let before = old.and_then(|view| view.rows.row_data(r)).map(|row| row.cells);
        let cells = row.cells.iter().map(SharedString::from).collect();
        rows.push(TableRow { y, h, cells: sync(before.as_ref(), cells) });
        y += h;
    }

    let view = TableView {
        cols: sync(old.map(|view| &view.cols), cols),
        rows: sync(old.map(|view| &view.rows), rows),
        header: table.header,
        w,
        h: y,
    };
    (view, TOP + y + BELOW)
}

/// See `notes_model::table::apply`.
pub fn handle(data: &Value, name: &str, a: i32, b: i32, text: &str) -> Option<Change> {
    table::apply(data, name, a, b, text)
}

/// Questions from the screen. They change nothing.
pub fn ask(view: &TableView, name: &str, a: f32, _b: f32, text: &str) -> i32 {
    match name {
        // Always a real row or column, also just outside the table.
        "row-at" => last(view.rows.iter().map(|row| row.y), a),
        "col-at" => last(view.cols.iter().map(|col| col.x), a),
        "bytes" => text.len() as i32,
        "is-grid" => table::is_grid(text) as i32,
        _ => 0,
    }
}

/// The last place that starts at or before `at`.
pub fn last(starts: impl Iterator<Item = f32>, at: f32) -> i32 {
    starts.take_while(|start| *start <= at).count().max(1) as i32 - 1
}

/// Makes the old model equal to `new` with as few changes as possible, or makes a new model.
pub fn sync<T: Clone + PartialEq + 'static>(old: Option<&ModelRc<T>>, new: Vec<T>) -> ModelRc<T> {
    let Some(old) = old else {
        return ModelRc::new(VecModel::from(new));
    };
    let Some(model) = old.as_any().downcast_ref::<VecModel<T>>() else {
        return ModelRc::new(VecModel::from(new));
    };
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, item) in new.into_iter().enumerate() {
        match model.row_data(i) {
            None => model.push(item),
            Some(before) if before != item => model.set_row_data(i, item),
            Some(_) => {}
        }
    }
    old.clone()
}

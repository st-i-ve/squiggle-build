//! The browser prints, and asks which printer.

use js_sys::Uint8Array;

pub fn print(_: usize, _: &str, pdf: Vec<u8>) -> Result<Option<String>, String> {
    crate::io::print(Uint8Array::from(pdf.as_slice()));
    Ok(None)
}

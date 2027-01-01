//! Printing is not in the browser yet.

pub fn print(_: usize, _: &str, _: Vec<u8>) -> Result<Option<String>, String> {
    Err("Printing does not work in the browser yet".into())
}

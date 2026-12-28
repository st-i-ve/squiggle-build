//! Only resvg, which the app has through Slint: take this off `mermaid`.
use resvg::{tiny_skia, usvg};

fn main() {
    let source = std::env::args().nth(1).unwrap_or_default();
    let mut options = usvg::Options::default();
    options.fontdb_mut().load_font_data(source.clone().into_bytes());
    if let Ok(tree) = usvg::Tree::from_str(&source, &options)
        && let Some(mut map) = tiny_skia::Pixmap::new(64, 64)
    {
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut map.as_mut());
        println!("{}", map.data().len());
    }
}

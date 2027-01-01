use notes_render::{Order, What, mermaid};

fn main() {
    let source = std::env::args().nth(1).unwrap_or_default();
    let order = Order { what: What::Mermaid, source, size: 1600, scale: 100, dark: true };
    println!("{:?}", mermaid::draw(&order).map(|picture| picture.w));
}

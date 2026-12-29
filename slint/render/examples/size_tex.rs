use notes_render::{Order, What, tex};

fn main() {
    let source = std::env::args().nth(1).unwrap_or_default();
    let order = Order { what: What::Equation, source, size: 1600, scale: 100, dark: true };
    println!("{:?}", tex::draw(&order).map(|picture| picture.w));
}

use notes_render::pdf::{News, Reader};

fn main() {
    let (send, news) = std::sync::mpsc::channel();
    let reader = Reader::open(std::env::args().nth(1).unwrap_or_default().into(), move |new| {
        let _ = send.send(new);
    });
    reader.want(vec![(0, 1000)]);
    while let Ok(new) = news.recv() {
        match new {
            News::Failed(error) => return println!("{error}"),
            News::Page(_, page) => return println!("{:?}", page.map(|picture| picture.w)),
            News::Open(sizes) => println!("{}", sizes.len()),
        }
    }
}

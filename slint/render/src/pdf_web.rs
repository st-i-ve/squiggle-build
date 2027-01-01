//! PDF files are not shown in the browser yet.

use std::path::PathBuf;

use crate::Picture;

pub type Wanted = (usize, u32);

pub enum News {
    Open(Vec<(f32, f32)>),
    Page(Wanted, Result<Picture, String>),
    Failed(String),
}

pub struct Reader;

impl Reader {
    pub fn open(_: PathBuf, tell: impl Fn(News) + Send + 'static) -> Self {
        let tell = move || tell(News::Failed("PDF files are not shown in the browser yet".into()));
        gloo_timers::callback::Timeout::new(0, tell).forget();
        Reader
    }

    pub fn want(&self, _: Vec<Wanted>) {}
}

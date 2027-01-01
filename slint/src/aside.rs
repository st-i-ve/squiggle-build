//! Asking another computer takes a while. On Windows that happens on a thread of its own. In a
//! browser the program goes on until the answer is there.

#[cfg(not(target_family = "wasm"))]
macro_rules! aside {
    ($work:block) => { drop(crate::os::thread::spawn(move || $work)) };
}
#[cfg(target_family = "wasm")]
macro_rules! aside {
    ($work:block) => { wasm_bindgen_futures::spawn_local(async move $work) };
}
#[cfg(not(target_family = "wasm"))]
macro_rules! answer {
    ($asked:expr) => { $asked };
}
#[cfg(target_family = "wasm")]
macro_rules! answer {
    ($asked:expr) => { $asked.await };
}

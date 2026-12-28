//! The threads that draw. One picture at a time, the newest first for what is being typed.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::{Order, Picture, draw};

/// Deep nesting in a file needs room: Windows gives a thread 2 MB if nobody asks for more.
pub(crate) const STACK: usize = 32 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(8);
/// So many threads may be stuck before nothing new is started.
const MOST_STUCK: usize = 3;
/// More waiting orders than this are for things that have long left the screen.
const MOST_WAITING: usize = 64;

/// Runs `work`; a panic in it becomes an error.
pub(crate) fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("This could not be drawn".to_string()))
}

#[derive(Default)]
struct Queue {
    orders: Mutex<(VecDeque<(u32, Order)>, bool)>,
    news: Condvar,
}

/// Draws equations and diagrams in the background. Ends its thread when it is dropped.
pub struct Studio {
    queue: Arc<Queue>,
}

impl Studio {
    /// `done` runs on a thread of the studio.
    pub fn new(done: impl Fn(Order, Result<Picture, String>) + Send + 'static) -> Self {
        let queue = Arc::new(Queue::default());
        let own = queue.clone();
        let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || run(&own, done));
        Studio { queue }
    }

    /// `slot` says what the picture is for. A newer order for the same slot takes the place of
    /// one that has not started, so fast typing never builds up a queue. 0 is for no slot.
    /// Returns the orders that will not be drawn because of this one.
    pub fn ask(&self, slot: u32, order: Order) -> Vec<Order> {
        let mut all = self.queue.orders.lock().unwrap_or_else(PoisonError::into_inner);
        let mut dropped = Vec::new();
        if slot != 0
            && let Some(old) = all.0.iter().position(|(other, _)| *other == slot)
        {
            dropped.extend(all.0.remove(old));
        }
        while all.0.len() >= MOST_WAITING {
            dropped.extend(all.0.pop_back());
        }
        all.0.push_front((slot, order));
        self.queue.news.notify_one();
        dropped.into_iter().map(|(_, order)| order).collect()
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.queue.orders.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        self.queue.news.notify_one();
    }
}

fn next(queue: &Queue) -> Option<Order> {
    let mut all = queue.orders.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if all.1 {
            return None;
        }
        if let Some((_, order)) = all.0.pop_front() {
            return Some(order);
        }
        all = queue.news.wait(all).unwrap_or_else(PoisonError::into_inner);
    }
}

fn run(queue: &Queue, done: impl Fn(Order, Result<Picture, String>)) {
    let stuck = Arc::new(AtomicUsize::new(0));
    while let Some(order) = next(queue) {
        let result = in_time(&order, &stuck);
        done(order, result);
    }
}

/// Each picture gets a thread of its own, because a thread that hangs can only be left behind.
fn in_time(order: &Order, stuck: &Arc<AtomicUsize>) -> Result<Picture, String> {
    if stuck.load(Ordering::SeqCst) >= MOST_STUCK {
        return Err("Too many pictures are taking too long. Restart the app to try again".into());
    }
    let (send, receive) = channel();
    let (work, running) = (order.clone(), stuck.clone());
    running.fetch_add(1, Ordering::SeqCst);
    let started = std::thread::Builder::new().name("picture".into()).stack_size(STACK).spawn(
        move || {
            let result = guarded(|| draw(&work));
            running.fetch_sub(1, Ordering::SeqCst);
            let _ = send.send(result);
        },
    );
    if started.is_err() {
        stuck.fetch_sub(1, Ordering::SeqCst);
        return Err("There is not enough memory to draw this".into());
    }
    match receive.recv_timeout(PATIENCE) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Err("This takes too long to draw".into()),
        Err(RecvTimeoutError::Disconnected) => Err("This could not be drawn".into()),
    }
}

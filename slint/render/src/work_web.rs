//! The same as work.rs for a browser, which has one thread: each picture is drawn when there is a
//! moment.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{Order, Picture, draw};

/// Nothing can be caught here: a fault ends the program.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    work()
}

const MOST_WAITING: usize = 64;

type Done = Box<dyn Fn(Order, Result<Picture, String>) + Send>;

pub struct Studio {
    orders: Arc<Mutex<VecDeque<(u32, Order)>>>,
    done: Arc<Mutex<Done>>,
}

impl Studio {
    pub fn new(done: impl Fn(Order, Result<Picture, String>) + Send + 'static) -> Self {
        Studio { orders: Arc::default(), done: Arc::new(Mutex::new(Box::new(done))) }
    }

    pub fn ask(&self, slot: u32, order: Order) -> Vec<Order> {
        let mut all = self.orders.lock().unwrap_or_else(PoisonError::into_inner);
        let mut dropped = Vec::new();
        if slot != 0
            && let Some(old) = all.iter().position(|(other, _)| *other == slot)
        {
            dropped.extend(all.remove(old));
        }
        while all.len() >= MOST_WAITING {
            dropped.extend(all.pop_back());
        }
        all.push_front((slot, order));
        let (orders, done) = (self.orders.clone(), self.done.clone());
        gloo_timers::callback::Timeout::new(0, move || {
            let next = orders.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
            if let Some((_, order)) = next {
                let result = draw(&order);
                done.lock().unwrap_or_else(PoisonError::into_inner)(order, result);
            }
        })
        .forget();
        dropped.into_iter().map(|(_, order)| order).collect()
    }
}

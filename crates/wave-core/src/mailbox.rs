//! A tiny "latest value wins" handoff, used to feed device writer threads.
//!
//! Slow hardware never back-pressures the render loop: publishing overwrites
//! whatever was not consumed yet. Writers wake on a condvar, take the newest
//! frame, and go back to sleep.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

struct Inner<T> {
    value: Option<T>,
    closed: bool,
    version: u64,
}

pub struct Latest<T> {
    inner: Mutex<Inner<T>>,
    cv: Condvar,
}

pub enum WaitOutcome<T> {
    Value(T, u64),
    Timeout,
    Closed,
}

impl<T> Latest<T> {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                value: None,
                closed: false,
                version: 0,
            }),
            cv: Condvar::new(),
        }
    }

    /// Stores `value`, replacing any unconsumed one. Returns the new version.
    pub fn publish(&self, value: T) -> u64 {
        let mut g = self.inner.lock().unwrap();
        if g.closed {
            return g.version;
        }
        g.value = Some(value);
        g.version += 1;
        let v = g.version;
        drop(g);
        self.cv.notify_one();
        v
    }

    pub fn has_newer_than(&self, version: u64) -> bool {
        let g = self.inner.lock().unwrap();
        g.value.is_some() && g.version > version
    }

    /// Waits until a value newer than `since_version` is available.
    pub fn wait_take(&self, since_version: u64, timeout: Duration) -> WaitOutcome<T> {
        let mut g = self.inner.lock().unwrap();
        let deadline = Instant::now() + timeout;
        loop {
            if g.value.is_some() && g.version > since_version {
                let v = g.value.take().unwrap();
                return WaitOutcome::Value(v, g.version);
            }
            if g.closed {
                return WaitOutcome::Closed;
            }
            let now = Instant::now();
            if now >= deadline {
                return WaitOutcome::Timeout;
            }
            let (ng, res) = self.cv.wait_timeout(g, deadline - now).unwrap();
            g = ng;
            if res.timed_out() {
                // Loop once more so a value published right at the deadline wins.
                if g.value.is_some() && g.version > since_version {
                    let v = g.value.take().unwrap();
                    return WaitOutcome::Value(v, g.version);
                }
                if g.closed {
                    return WaitOutcome::Closed;
                }
                return WaitOutcome::Timeout;
            }
        }
    }

    pub fn close(&self) {
        let mut g = self.inner.lock().unwrap();
        g.closed = true;
        drop(g);
        self.cv.notify_all();
    }
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn latest_wins() {
        let l = Latest::new();
        assert_eq!(l.publish(1), 1);
        assert_eq!(l.publish(2), 2);
        match l.wait_take(0, Duration::from_millis(10)) {
            WaitOutcome::Value(v, ver) => {
                assert_eq!(v, 2);
                assert_eq!(ver, 2);
            }
            _ => panic!("expected value"),
        }
        assert!(matches!(
            l.wait_take(2, Duration::from_millis(5)),
            WaitOutcome::Timeout
        ));
    }

    #[test]
    fn wakes_waiter_and_closes() {
        let l = Arc::new(Latest::new());
        let l2 = l.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            l2.publish("hi");
        });
        let r = l.wait_take(0, Duration::from_millis(500));
        assert!(matches!(r, WaitOutcome::Value("hi", 1)));
        t.join().unwrap();
        l.close();
        assert!(matches!(
            l.wait_take(1, Duration::from_millis(50)),
            WaitOutcome::Closed
        ));
    }
}

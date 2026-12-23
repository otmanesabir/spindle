use std::ptr;
use std::sync::{Condvar, Mutex};

struct Held {
    owner: Option<usize>,
    depth: usize,
    signals: u64,
}

/// Tells threads apart. Unlike `thread::current` it allocates nothing in the caller's threads.
fn me() -> usize {
    thread_local!(static ME: u8 = const { 0 });
    ME.with(|me| ptr::from_ref(me).addr())
}

/// PulseAudio's main loop lock: recursive, and fully released while waiting.
pub struct LoopLock {
    held: Mutex<Held>,
    released: Condvar,
    signalled: Condvar,
}

impl LoopLock {
    pub fn new() -> Self {
        Self {
            held: Mutex::new(Held { owner: None, depth: 0, signals: 0 }),
            released: Condvar::new(),
            signalled: Condvar::new(),
        }
    }

    pub fn lock(&self) {
        let me = me();
        let mut held = self.held.lock().unwrap();
        while held.owner.is_some_and(|owner| owner != me) {
            held = self.released.wait(held).unwrap();
        }
        held.owner = Some(me);
        held.depth += 1;
    }

    pub fn unlock(&self) {
        let mut held = self.held.lock().unwrap();
        if held.owner != Some(me()) {
            return;
        }
        held.depth -= 1;
        if held.depth == 0 {
            held.owner = None;
            self.released.notify_one();
        }
    }

    pub fn wait(&self) {
        let me = me();
        let mut held = self.held.lock().unwrap();
        if held.owner != Some(me) {
            return;
        }
        let depth = std::mem::take(&mut held.depth);
        held.owner = None;
        self.released.notify_one();
        let seen = held.signals;
        while held.signals == seen {
            held = self.signalled.wait(held).unwrap();
        }
        while held.owner.is_some() {
            held = self.released.wait(held).unwrap();
        }
        held.owner = Some(me);
        held.depth = depth;
    }

    pub fn signal(&self) {
        self.held.lock().unwrap().signals += 1;
        self.signalled.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn wait_releases_every_level_and_restores_it() {
        let lock = Arc::new(LoopLock::new());
        let entered = Arc::new(AtomicBool::new(false));
        lock.lock();
        lock.lock();
        let other = {
            let (lock, entered) = (lock.clone(), entered.clone());
            thread::spawn(move || {
                lock.lock();
                entered.store(true, Ordering::SeqCst);
                lock.signal();
                lock.unlock();
            })
        };
        lock.wait();
        assert!(entered.load(Ordering::SeqCst));
        other.join().unwrap();

        let blocked = Arc::new(AtomicBool::new(true));
        let probe = {
            let (lock, blocked) = (lock.clone(), blocked.clone());
            thread::spawn(move || {
                lock.lock();
                blocked.store(false, Ordering::SeqCst);
                lock.unlock();
            })
        };
        lock.unlock();
        thread::sleep(Duration::from_millis(30));
        assert!(blocked.load(Ordering::SeqCst), "one level must still be held");
        lock.unlock();
        probe.join().unwrap();
        assert!(!blocked.load(Ordering::SeqCst));
    }
}

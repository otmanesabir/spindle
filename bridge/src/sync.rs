use std::ptr;
use std::sync::{Condvar, Mutex, MutexGuard};

struct Held {
    owner: Option<usize>,
    depth: usize,
    signals: u64,
    /// Threads that wait for the lock.
    wanting: usize,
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
            held: Mutex::new(Held { owner: None, depth: 0, signals: 0, wanting: 0 }),
            released: Condvar::new(),
            signalled: Condvar::new(),
        }
    }

    pub fn lock(&self) {
        let mut held = self.take(self.held.lock().unwrap());
        held.depth += 1;
    }

    fn take<'a>(&self, mut held: MutexGuard<'a, Held>) -> MutexGuard<'a, Held> {
        let me = me();
        held.wanting += 1;
        while held.owner.is_some_and(|owner| owner != me) {
            held = self.released.wait(held).unwrap();
        }
        held.wanting -= 1;
        held.owner = Some(me);
        held
    }

    pub fn is_mine(&self) -> bool {
        self.held.lock().unwrap().owner == Some(me())
    }

    /// Returns whether others can take the lock now.
    pub fn unlock(&self) -> bool {
        let mut held = self.held.lock().unwrap();
        if held.owner != Some(me()) {
            return false;
        }
        held.depth -= 1;
        if held.depth == 0 {
            held.owner = None;
            self.released.notify_one();
        }
        held.depth == 0
    }

    /// How many signals there were, for the thread that holds the lock.
    pub fn signals(&self) -> Option<u64> {
        let held = self.held.lock().unwrap();
        (held.owner == Some(me())).then_some(held.signals)
    }

    /// Waits for a signal that was not `seen` yet.
    pub fn wait(&self, seen: u64) {
        let mut held = self.held.lock().unwrap();
        if held.owner != Some(me()) {
            return;
        }
        let depth = std::mem::take(&mut held.depth);
        held.owner = None;
        self.released.notify_one();
        while held.signals == seen {
            held = self.signalled.wait(held).unwrap();
        }
        self.take(held).depth = depth;
    }

    /// Gives the lock to whoever is waiting for it, and takes it back afterwards.
    pub fn let_others_in(&self) {
        let mut held = self.held.lock().unwrap();
        if held.owner != Some(me()) || held.wanting == 0 {
            return;
        }
        let depth = std::mem::take(&mut held.depth);
        held.owner = None;
        self.released.notify_one();
        held.wanting += 1;
        held = self.released.wait(held).unwrap();
        held.wanting -= 1;
        self.take(held).depth = depth;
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
    fn others_get_in_before_the_lock_is_taken_back() {
        let lock = Arc::new(LoopLock::new());
        lock.lock();
        lock.let_others_in();
        let entered = Arc::new(AtomicBool::new(false));
        let other = {
            let (lock, entered) = (lock.clone(), entered.clone());
            thread::spawn(move || {
                lock.lock();
                entered.store(true, Ordering::SeqCst);
                lock.unlock();
            })
        };
        while lock.held.lock().unwrap().wanting == 0 {
            thread::yield_now();
        }
        assert!(!entered.load(Ordering::SeqCst));
        lock.let_others_in();
        assert!(entered.load(Ordering::SeqCst) && lock.is_mine());
        assert!(lock.unlock(), "held once, as before");
        other.join().unwrap();
    }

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
        lock.wait(lock.signals().unwrap());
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

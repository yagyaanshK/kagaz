//! A privacy decision and its buffered audio share one lock. A callback
//! which was waiting when the gate closed must not enqueue old samples
//! after the queue was cleared, or emit a frame after closing completes.

use std::collections::VecDeque;
use std::sync::Mutex;

pub(super) trait Buffer {
    fn clear(&mut self);
}

impl<T> Buffer for VecDeque<T> {
    fn clear(&mut self) {
        VecDeque::clear(self);
    }
}

pub(super) struct Gate<T> {
    state: Mutex<(bool, T)>,
}

impl<T: Default> Default for Gate<T> {
    fn default() -> Self {
        Self {
            state: Mutex::new((false, T::default())),
        }
    }
}

impl<T: Buffer> Gate<T> {
    pub fn set_open(&self, open: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = open;
        if !open {
            state.1.clear();
        }
    }

    pub fn with_open<R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        self.with(|open, buffer| open.then(|| f(buffer)))
    }

    /// Also used by the TV clock to emit silence when closed. Output is
    /// committed under this lock, so closing waits for an in-flight frame.
    pub fn with<R>(&self, f: impl FnOnce(bool, &mut T) -> R) -> R {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(state.0, &mut state.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc, Barrier};

    #[test]
    fn queued_callbacks_cannot_refill_a_closed_gate_or_replay_old_audio() {
        let gate = Arc::new(Gate::<VecDeque<i16>>::default());
        gate.set_open(true);
        gate.with_open(|q| q.extend([1, 2]));
        let resume = Arc::new(Barrier::new(2));
        let (g, wait) = (gate.clone(), resume.clone());
        let callback = std::thread::spawn(move || {
            wait.wait();
            g.with_open(|q| q.extend([3, 4]));
        });
        gate.set_open(false);
        resume.wait();
        callback.join().unwrap();
        gate.with(|open, q| {
            assert!(!open);
            assert!(q.is_empty());
        });
        gate.set_open(true);
        gate.with_open(|q| assert!(q.is_empty()));
    }

    #[test]
    fn closing_waits_for_a_frame_already_being_committed() {
        let gate = Arc::new(Gate::<VecDeque<i16>>::default());
        gate.set_open(true);
        let (started, frame) = mpsc::channel();
        let finish = Arc::new(Barrier::new(2));
        let (g, wait) = (gate.clone(), finish.clone());
        let output = std::thread::spawn(move || {
            g.with_open(|_| {
                started.send(()).unwrap();
                wait.wait();
            })
        });
        frame.recv().unwrap();
        let (closed, done) = mpsc::channel();
        let g = gate.clone();
        let closing = std::thread::spawn(move || {
            g.set_open(false);
            closed.send(()).unwrap();
        });
        assert!(done.recv_timeout(std::time::Duration::from_millis(20)).is_err());
        finish.wait();
        output.join().unwrap();
        closing.join().unwrap();
        done.recv().unwrap();
        assert!(gate.with_open(|_| ()).is_none());
    }
}

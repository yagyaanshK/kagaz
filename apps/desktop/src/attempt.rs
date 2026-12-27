//! Results from a cancelled or replaced network request cannot become
//! the current session. Callers hold their own mutex around these steps,
//! and release it while waiting on the network.

pub struct Attempt<T> {
    turn: u64,
    value: Option<T>,
}

impl<T> Attempt<T> {
    pub const fn new() -> Self {
        Self { turn: 0, value: None }
    }
    pub fn begin(&mut self) -> u64 {
        self.turn = self.turn.wrapping_add(1);
        self.value = None;
        self.turn
    }
    pub fn current(&self, turn: u64) -> bool {
        self.turn == turn
    }
    pub fn install(&mut self, turn: u64, value: T) -> bool {
        if !self.current(turn) {
            return false;
        }
        self.value = Some(value);
        true
    }
    pub fn take(&mut self) -> Option<(u64, T)> {
        self.value.take().map(|value| (self.turn, value))
    }
    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_or_a_new_request_prevents_a_late_result_becoming_current() {
        let mut attempts = Attempt::new();
        let first = attempts.begin();
        let second = attempts.begin();
        assert!(attempts.install(second, "new session"));
        assert!(!attempts.install(first, "old session"));
        assert_eq!(attempts.get(), Some(&"new session"));
        let (turn, session) = attempts.take().unwrap();
        assert_eq!(session, "new session");
        assert!(attempts.take().is_none(), "only one poll may use a session at a time");
        attempts.begin();
        assert!(!attempts.current(turn));
        assert!(!attempts.install(turn, session));
        assert!(attempts.get().is_none());
    }
}

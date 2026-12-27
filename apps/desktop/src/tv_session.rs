//! Reserve the shared TV sender before either kind of sharing starts.
//! Checking two independent status fields leaves a gap while GNOME or
//! the network is starting. A lease covers setup, playback and teardown.

use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Screen,
    Private,
}

#[derive(Default)]
struct State {
    next: u64,
    owner: Option<(u64, Kind, String)>,
}

#[derive(Default)]
struct Registry(Mutex<State>);
static SENDER: Registry = Registry(Mutex::new(State { next: 0, owner: None }));

pub struct Lease<'a> {
    registry: &'a Registry,
    id: u64,
}

impl Registry {
    fn reserve(&self, kind: Kind, name: &str) -> Result<Lease<'_>, String> {
        let mut state = self.0.lock().map_err(|e| e.to_string())?;
        if let Some((_, kind, name)) = &state.owner {
            let what = if *kind == Kind::Private {
                "Private sharing"
            } else {
                "Screen mirroring"
            };
            return Err(format!(
                "{what} is starting, playing or stopping on {name}. Stop it there first."
            ));
        }
        state.next = state.next.wrapping_add(1);
        let id = state.next;
        state.owner = Some((id, kind, name.into()));
        Ok(Lease { registry: self, id })
    }
}

pub fn reserve(kind: Kind, name: &str) -> Result<Lease<'static>, String> {
    SENDER.reserve(kind, name)
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut state = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.owner.as_ref().is_some_and(|(id, _, _)| *id == self.id) {
            state.owner = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Barrier};

    #[test]
    fn simultaneous_private_and_whole_screen_startups_cannot_both_reserve_the_sender() {
        let registry = Registry::default();
        let start = Barrier::new(3);
        let finish = Barrier::new(3);
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| {
            for kind in [Kind::Private, Kind::Screen] {
                let (registry, start, finish, tx) = (&registry, &start, &finish, tx.clone());
                scope.spawn(move || {
                    start.wait();
                    let lease = registry.reserve(kind, "Test display");
                    tx.send(lease.is_ok()).unwrap();
                    finish.wait();
                    drop(lease);
                });
            }
            start.wait();
            assert_eq!(
                [rx.recv().unwrap(), rx.recv().unwrap()]
                    .into_iter()
                    .filter(|x| *x)
                    .count(),
                1
            );
            finish.wait();
        });
        assert!(registry.reserve(Kind::Screen, "Test display").is_ok());
    }

    #[test]
    fn a_failed_setup_releases_its_reservation() {
        let registry = Registry::default();
        {
            let _setup = registry.reserve(Kind::Private, "Test display").unwrap();
        }
        assert!(registry.reserve(Kind::Screen, "Test display").is_ok());
    }
}

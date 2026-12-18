//! When this computer goes to sleep or wakes, and when its screen locks
//! or unlocks (Linux): logind's PrepareForSleep on the system bus, the
//! screen saver's ActiveChanged on the person's session bus.
//!
//! A remote session uses it (the owner, 2026-12-18: with a session open,
//! the desktop stayed stuck after waking and logging in) to give this
//! computer's keys back and to end itself before the sleep, and to
//! connect again after it. So that there is time for that, sleep is held
//! back by a moment while the watch runs (logind's "delay" lock, let go
//! as soon as the window has done it, and never more than a second).

use dbus::blocking::Connection;
use dbus::message::MatchRule;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// About to sleep: what is to be done before, is done now.
    Sleeping,
    Woke,
    Locked,
    Unlocked,
}

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

/// Start watching, once for the program's life (later calls do nothing).
/// `told` is called on a watching thread; for `Sleeping` the sleep waits
/// for it to return.
pub fn watch(told: impl Fn(Rest) + Send + Sync + 'static) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let told: Arc<dyn Fn(Rest) + Send + Sync> = Arc::new(told);
    {
        let told = told.clone();
        let _ = std::thread::Builder::new().name("rest-sleep".into()).spawn(move || {
            if let Err(e) = sleeps(told) {
                eprintln!("kagaz: sleep is not watched ({e})");
            }
        });
    }
    let _ = std::thread::Builder::new().name("rest-lock".into()).spawn(move || {
        if let Err(e) = locks(told) {
            eprintln!("kagaz: the screen lock is not watched ({e})");
        }
    });
}

/// Hold sleep back until let go (dropped), as logind lets a program do.
fn hold(c: &Connection) -> Option<dbus::arg::OwnedFd> {
    let p = c.with_proxy(LOGIN, "/org/freedesktop/login1", Duration::from_secs(5));
    p.method_call(MANAGER, "Inhibit", ("sleep", "Kagaz", "A remote session gives the keys back and pauses", "delay"))
        .ok()
        .map(|(fd,): (dbus::arg::OwnedFd,)| fd)
}

fn sleeps(told: Arc<dyn Fn(Rest) + Send + Sync>) -> Result<(), dbus::Error> {
    let c = Connection::new_system()?;
    let held = Arc::new(Mutex::new(hold(&c)));
    let rule = MatchRule::new_signal(MANAGER, "PrepareForSleep");
    c.add_match(rule, move |(going,): (bool,), conn: &Connection, _: &dbus::Message| {
        if going {
            told(Rest::Sleeping);
            // Done: the sleep may go on.
            held.lock().unwrap().take();
        } else {
            *held.lock().unwrap() = hold(conn);
            told(Rest::Woke);
        }
        true
    })?;
    loop {
        c.process(Duration::from_secs(60))?;
    }
}

fn locks(told: Arc<dyn Fn(Rest) + Send + Sync>) -> Result<(), dbus::Error> {
    let c = Connection::new_session()?;
    let last: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
    // GNOME's own name for it, and the common one; whichever says it
    // first, once.
    for interface in ["org.gnome.ScreenSaver", "org.freedesktop.ScreenSaver"] {
        let (told, last) = (told.clone(), last.clone());
        c.add_match(MatchRule::new_signal(interface, "ActiveChanged"), move |(on,): (bool,), _: &Connection, _: &dbus::Message| {
            let mut was = last.lock().unwrap();
            if *was != Some(on) {
                *was = Some(on);
                told(if on { Rest::Locked } else { Rest::Unlocked });
            }
            true
        })?;
    }
    loop {
        c.process(Duration::from_secs(60))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run on a bus of the test's own (it says the screen locked, and no
    /// other program must hear that):
    /// `KAGAZ_PRIVATE_BUS=1 dbus-run-session -- cargo test -p kagaz-core rest`.
    #[test]
    fn a_lock_and_an_unlock_are_told_once_each() {
        if std::env::var_os("KAGAZ_PRIVATE_BUS").is_none() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        std::thread::spawn(move || {
            let _ = locks(Arc::new(move |r| {
                let _ = tx.lock().unwrap().send(r);
            }));
        });
        std::thread::sleep(Duration::from_millis(500));
        let c = Connection::new_session().unwrap();
        let say = |interface: &str, on: bool| {
            let m = dbus::Message::new_signal("/org/gnome/ScreenSaver", interface, "ActiveChanged").unwrap().append1(on);
            use dbus::channel::Sender;
            c.send(m).unwrap();
        };
        say("org.gnome.ScreenSaver", true);
        say("org.freedesktop.ScreenSaver", true);
        say("org.gnome.ScreenSaver", false);
        let wait = Duration::from_secs(3);
        assert_eq!(rx.recv_timeout(wait).unwrap(), Rest::Locked);
        assert_eq!(rx.recv_timeout(wait).unwrap(), Rest::Unlocked);
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "said once each");
    }
}

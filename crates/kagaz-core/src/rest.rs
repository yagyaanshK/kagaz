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
//!
//! After a wake it also says when this computer is on a network again:
//! that can take seconds or, where the Wi-Fi card does not come back,
//! forever, and connecting before it is of no use.

use dbus::blocking::Connection;
use dbus::message::MatchRule;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// About to sleep: what is to be done before, is done now.
    Sleeping,
    Woke,
    /// On a network again after waking; once for each wake.
    Online,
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

/// Whether a network interface is one of this computer's own, or a bridge
/// or the like that leads to one (`net` is /sys/class/net). Loopback,
/// Tailscale, other VPNs and virtual machines' networks are not: they
/// keep their addresses with no network there at all.
fn leads_out(net: &Path, name: &str, depth: u8) -> bool {
    let here = net.join(name);
    if here.join("device").exists() {
        return true;
    }
    depth > 0
        && std::fs::read_dir(&here).is_ok_and(|all| {
            all.flatten().any(|e| {
                e.file_name().to_str().and_then(|n| n.strip_prefix("lower_")).is_some_and(|below| leads_out(net, below, depth - 1))
            })
        })
}

/// Whether this computer is on a network: an address on an interface
/// that leads out.
fn online() -> bool {
    let net = Path::new("/sys/class/net");
    if_addrs::get_if_addrs()
        .is_ok_and(|all| all.iter().any(|i| !i.is_loopback() && !i.is_link_local() && leads_out(net, &i.name, 3)))
}

/// Say `Online` once this computer is on a network, unless it sleeps or
/// wakes again before that (`now` moves on from `wake`).
fn when_online(told: Arc<dyn Fn(Rest) + Send + Sync>, now: Arc<AtomicU64>, wake: u64, online: impl Fn() -> bool + Send + 'static, step: Duration) {
    let _ = std::thread::Builder::new().name("rest-network".into()).spawn(move || {
        for n in 0u64.. {
            // Often at first; a network gone for minutes is looked for less.
            std::thread::sleep(if n < 120 { step } else { step * 5 });
            if now.load(Ordering::SeqCst) != wake {
                return;
            }
            if online() {
                return told(Rest::Online);
            }
        }
    });
}

fn sleeps(told: Arc<dyn Fn(Rest) + Send + Sync>) -> Result<(), dbus::Error> {
    let c = Connection::new_system()?;
    let held = Arc::new(Mutex::new(hold(&c)));
    let turn = Arc::new(AtomicU64::new(0));
    let rule = MatchRule::new_signal(MANAGER, "PrepareForSleep");
    c.add_match(rule, move |(going,): (bool,), conn: &Connection, _: &dbus::Message| {
        let wake = turn.fetch_add(1, Ordering::SeqCst) + 1;
        if going {
            told(Rest::Sleeping);
            // Done: the sleep may go on.
            held.lock().unwrap().take();
        } else {
            *held.lock().unwrap() = hold(conn);
            told(Rest::Woke);
            when_online(told.clone(), turn.clone(), wake, online, Duration::from_secs(1));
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

    #[test]
    fn only_a_way_out_is_a_network() {
        let net = std::env::temp_dir().join(format!("kagaz-net-{}", std::process::id()));
        // A card; a bridge over it; a VPN; a bridge for virtual machines.
        for d in ["card/device", "bridge/lower_card", "vpn", "machines/lower_vnet0", "vnet0"] {
            std::fs::create_dir_all(net.join(d)).unwrap();
        }
        let said: Vec<bool> = ["card", "bridge", "vpn", "machines", "gone"].iter().map(|n| leads_out(&net, n, 3)).collect();
        std::fs::remove_dir_all(&net).unwrap();
        assert_eq!(said, [true, true, false, false, false]);
    }

    #[test]
    fn a_network_is_told_once_and_only_for_the_latest_wake() {
        use std::sync::atomic::AtomicBool;
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let told: Arc<dyn Fn(Rest) + Send + Sync> = Arc::new(move |r| {
            let _ = tx.lock().unwrap().send(r);
        });
        let (now, up) = (Arc::new(AtomicU64::new(1)), Arc::new(AtomicBool::new(false)));
        let look = |up: &Arc<AtomicBool>| {
            let up = up.clone();
            move || up.load(Ordering::SeqCst)
        };
        let step = Duration::from_millis(5);
        when_online(told.clone(), now.clone(), 1, look(&up), step);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "nothing while there is no network");
        // It sleeps and wakes again: the first wake's watch is over.
        now.store(3, Ordering::SeqCst);
        when_online(told, now, 3, look(&up), step);
        std::thread::sleep(Duration::from_millis(50));
        up.store(true, Ordering::SeqCst);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), Rest::Online);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "said once");
    }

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

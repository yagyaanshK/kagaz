//! A TV's remote control in the window (kagaz-core `tv::google_remote`):
//! paired once with a code the TV shows, then connected only while the
//! remote is open on the page. The TV's news (on or asleep, its volume, the
//! app in front, the end) come as "tv-remote" events.

use super::blocking;
use tauri::AppHandle;

#[cfg(not(target_os = "ios"))]
mod here {
    use super::super::tvs;
    use kagaz_core::tv::google_remote::{self, Key, Pairing, Remote, Trouble};
    use std::collections::HashSet;
    use std::net::IpAddr;
    use std::sync::{LazyLock, Mutex};
    use tauri::{AppHandle, Emitter};

    use super::super::attempt::Attempt;

    enum Connection {
        Remote(Remote),
        Pairing(Pairing),
    }

    struct Sessions {
        owner: Option<String>,
        name: Option<String>,
        attempt: Attempt<Connection>,
        closed: HashSet<String>,
    }
    static SESSION: LazyLock<Mutex<Sessions>> = LazyLock::new(|| {
        Mutex::new(Sessions {
            owner: None,
            name: None,
            attempt: Attempt::new(),
            closed: HashSet::new(),
        })
    });
    const CANCELLED: &str = "This remote was closed or replaced.";

    fn address(name: &str) -> Result<IpAddr, String> {
        let at = tvs::tvs_saved()
            .into_iter()
            .find(|s| s.name == name)
            .and_then(|s| s.address);
        at.and_then(|a| a.parse().ok())
            .ok_or_else(|| "this TV has not been found on the network yet".into())
    }

    fn begin(owner: &str, name: &str) -> Result<u64, String> {
        if owner.is_empty() || owner.len() > 128 {
            return Err("Invalid remote request".into());
        }
        let mut session = SESSION.lock().map_err(|e| e.to_string())?;
        if session.closed.contains(owner) {
            return Err(CANCELLED.into());
        }
        session.owner = Some(owner.into());
        session.name = Some(name.into());
        Ok(session.attempt.begin())
    }

    fn current(owner: &str, turn: u64) -> bool {
        SESSION
            .lock()
            .is_ok_and(|s| s.owner.as_deref() == Some(owner) && s.attempt.current(turn))
    }

    fn install(owner: &str, turn: u64, value: Connection) -> Result<(), String> {
        let mut s = SESSION.lock().map_err(|e| e.to_string())?;
        if s.owner.as_deref() != Some(owner) || !s.attempt.install(turn, value) {
            return Err(CANCELLED.into());
        }
        Ok(())
    }

    /// Each dialog owns its own attempts and events. Closing an older
    /// dialog must not close the TV subsequently opened by another one.
    pub fn open(app: AppHandle, name: String, owner: String) -> Result<bool, String> {
        let turn = begin(&owner, &name)?;
        let tv = name.clone();
        let listener = owner.clone();
        let news = move |n| {
            if current(&listener, turn) {
                let _ = app.emit("tv-remote", serde_json::json!({"owner":listener,"tv":tv,"news":n}));
            }
        };
        match Remote::open(&name, address(&name)?, news) {
            Ok(remote) => {
                install(&owner, turn, Connection::Remote(remote))?;
                Ok(true)
            }
            Err(Trouble::NotPaired) => {
                let s = SESSION.lock().map_err(|e| e.to_string())?;
                if s.owner.as_deref() != Some(&owner) || !s.attempt.current(turn) {
                    return Err(CANCELLED.into());
                }
                // The protocol can signal rejection by closing before
                // its first message, which also happens on a transient
                // disconnect. Keep the saved pin until a new pairing or
                // an explicit removal; a retry may use it successfully.
                Ok(false)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn pair(name: String, owner: String) -> Result<(), String> {
        let turn = begin(&owner, &name)?;
        let pairing = Pairing::begin(address(&name)?)?;
        install(&owner, turn, Connection::Pairing(pairing))
    }

    pub fn code(code: String, owner: String) -> Result<(), String> {
        let (name, turn, mut pairing) = {
            let mut s = SESSION.lock().map_err(|e| e.to_string())?;
            if s.owner.as_deref() != Some(&owner) {
                return Err(CANCELLED.into());
            }
            if !matches!(s.attempt.get(), Some(Connection::Pairing(_))) {
                return Err("The TV shows no code now. Ask for a new one.".into());
            }
            let (turn, Connection::Pairing(pairing)) = s.attempt.take().unwrap() else {
                unreachable!()
            };
            (s.name.clone().unwrap_or_default(), turn, pairing)
        };
        // The TV can take seconds to answer. Close and a new remote must
        // stay usable while it does; no network waits under SESSION.
        let result = pairing.finish(&name, &code);
        if !current(&owner, turn) {
            return Err(CANCELLED.into());
        }
        if result.is_err() {
            install(&owner, turn, Connection::Pairing(pairing))?;
        }
        result
    }

    fn with(owner: &str, f: impl FnOnce(&Remote) -> Result<(), String>) -> Result<(), String> {
        let s = SESSION.lock().map_err(|e| e.to_string())?;
        if s.owner.as_deref() != Some(owner) {
            return Err(CANCELLED.into());
        }
        match s.attempt.get() {
            Some(Connection::Remote(remote)) => f(remote),
            _ => Err("the remote is not connected".into()),
        }
    }
    pub fn press(key: &str, owner: &str) -> Result<(), String> {
        let key = Key::named(key).ok_or("no such button")?;
        with(owner, |r| r.press(key))
    }
    pub fn text(text: &str, owner: &str) -> Result<(), String> {
        with(owner, |r| r.text(text))
    }
    pub fn app(app: &str, owner: &str) -> Result<(), String> {
        with(owner, |r| r.app(app))
    }
    pub fn close(owner: &str) {
        if owner.is_empty() || owner.len() > 128 {
            return;
        }
        if let Ok(mut s) = SESSION.lock() {
            // Close may reach us before the queued blocking job starts.
            // Its owner remains cancelled even when another dialog is open.
            s.closed.insert(owner.into());
            if s.owner.as_deref() == Some(owner) {
                s.attempt.begin();
                s.owner = None;
                s.name = None;
            }
        }
    }
    pub fn forget(name: &str) {
        if let Ok(mut s) = SESSION.lock() {
            if s.name.as_deref() == Some(name) {
                if let Some(owner) = s.owner.take() {
                    s.closed.insert(owner);
                }
                s.attempt.begin();
                s.owner = None;
                s.name = None;
            }
        }
        google_remote::forget(name);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn a_job_queued_before_close_cannot_start_after_it() {
            let owner = uuid::Uuid::new_v4().to_string();
            close(&owner);
            assert!(begin(&owner, "Test display").is_err());
        }
        #[test]
        fn closing_an_older_owner_cannot_cancel_the_next_dialog() {
            let owner = uuid::Uuid::new_v4().to_string();
            let older = uuid::Uuid::new_v4().to_string();
            let turn = begin(&owner, "Test display").unwrap();
            close(&older);
            assert!(current(&owner, turn));
            assert!(begin(&older, "Other display").is_err());
            assert!(current(&owner, turn));
            close(&owner);
        }
    }
}

#[cfg(target_os = "ios")]
mod here {
    use tauri::AppHandle;
    const NOT_HERE: &str = "the TV's remote does not work on an iPhone yet";
    pub fn open(_: AppHandle, _: String, _: String) -> Result<bool, String> {
        Err(NOT_HERE.into())
    }
    pub fn pair(_: String, _: String) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn code(_: String, _: String) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn press(_: &str, _: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn text(_: &str, _: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn app(_: &str, _: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn close(_: &str) {}
    pub fn forget(_: &str) {}
}

/// Opens the remote of the TV called `name`; false when it has to be
/// paired first.
#[tauri::command]
pub async fn tv_remote_open(app: AppHandle, name: String, owner: String) -> Result<bool, String> {
    blocking(move || here::open(app, name, owner)).await
}

/// Has the TV show its pairing code.
#[tauri::command]
pub async fn tv_remote_pair(name: String, owner: String) -> Result<(), String> {
    blocking(move || here::pair(name, owner)).await
}

/// Answers with the code the person read on the TV.
#[tauri::command]
pub async fn tv_remote_code(code: String, owner: String) -> Result<(), String> {
    blocking(move || here::code(code, owner)).await
}

#[tauri::command]
pub fn tv_remote_press(key: String, owner: String) -> Result<(), String> {
    here::press(&key, &owner)
}

#[tauri::command]
pub fn tv_remote_text(text: String, owner: String) -> Result<(), String> {
    here::text(&text, &owner)
}

/// Starts an app on the TV, by its package.
#[tauri::command]
pub fn tv_remote_app(app: String, owner: String) -> Result<(), String> {
    here::app(&app, &owner)
}

/// The remote was put away.
#[tauri::command]
pub async fn tv_remote_close(owner: String) -> Result<(), String> {
    blocking(move || {
        here::close(&owner);
        Ok(())
    })
    .await
}

/// The TV was removed from the list: its pairing goes with it.
pub fn forget(name: &str) {
    here::forget(name);
}

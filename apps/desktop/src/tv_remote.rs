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
    use std::net::IpAddr;
    use std::sync::Mutex;
    use tauri::{AppHandle, Emitter};

    /// The remote that is open, with its TV's name.
    static OPEN: Mutex<Option<(String, Remote)>> = Mutex::new(None);
    /// The TV that shows its code now.
    static PAIRING: Mutex<Option<(String, Pairing)>> = Mutex::new(None);

    fn address(name: &str) -> Result<IpAddr, String> {
        let at = tvs::tvs_saved().into_iter().find(|s| s.name == name).and_then(|s| s.address);
        at.and_then(|a| a.parse().ok()).ok_or_else(|| "this TV has not been found on the network yet".into())
    }

    /// Connects; false when the TV has to be paired first.
    pub fn open(app: AppHandle, name: String) -> Result<bool, String> {
        close();
        let tv = name.clone();
        let news = move |n| {
            let _ = app.emit("tv-remote", serde_json::json!({ "tv": tv, "news": n }));
        };
        match Remote::open(&name, address(&name)?, news) {
            Ok(r) => {
                *OPEN.lock().map_err(|e| e.to_string())? = Some((name, r));
                Ok(true)
            }
            Err(Trouble::NotPaired) => {
                google_remote::forget(&name);
                Ok(false)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn pair(name: String) -> Result<(), String> {
        close();
        let p = Pairing::begin(address(&name)?)?;
        *PAIRING.lock().map_err(|e| e.to_string())? = Some((name, p));
        Ok(())
    }

    pub fn code(code: String) -> Result<(), String> {
        let mut at = PAIRING.lock().map_err(|e| e.to_string())?;
        let (name, p) = at.as_mut().ok_or("The TV shows no code now. Ask for a new one.")?;
        p.finish(name, &code)?;
        *at = None;
        Ok(())
    }

    fn with(f: impl FnOnce(&Remote) -> Result<(), String>) -> Result<(), String> {
        let open = OPEN.lock().map_err(|e| e.to_string())?;
        f(&open.as_ref().ok_or("the remote is not connected")?.1)
    }

    pub fn press(key: &str) -> Result<(), String> {
        let key = Key::named(key).ok_or("no such button")?;
        with(|r| r.press(key))
    }

    pub fn text(text: &str) -> Result<(), String> {
        with(|r| r.text(text))
    }

    pub fn app(app: &str) -> Result<(), String> {
        with(|r| r.app(app))
    }

    pub fn close() {
        if let Ok(mut o) = OPEN.lock() {
            *o = None;
        }
        if let Ok(mut p) = PAIRING.lock() {
            *p = None;
        }
    }

    pub fn forget(name: &str) {
        google_remote::forget(name);
    }
}

#[cfg(target_os = "ios")]
mod here {
    use tauri::AppHandle;
    const NOT_HERE: &str = "the TV's remote does not work on an iPhone yet";
    pub fn open(_: AppHandle, _: String) -> Result<bool, String> {
        Err(NOT_HERE.into())
    }
    pub fn pair(_: String) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn code(_: String) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn press(_: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn text(_: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn app(_: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub fn close() {}
    pub fn forget(_: &str) {}
}

/// Opens the remote of the TV called `name`; false when it has to be
/// paired first.
#[tauri::command]
pub async fn tv_remote_open(app: AppHandle, name: String) -> Result<bool, String> {
    blocking(move || here::open(app, name)).await
}

/// Has the TV show its pairing code.
#[tauri::command]
pub async fn tv_remote_pair(name: String) -> Result<(), String> {
    blocking(move || here::pair(name)).await
}

/// Answers with the code the person read on the TV.
#[tauri::command]
pub async fn tv_remote_code(code: String) -> Result<(), String> {
    blocking(move || here::code(code)).await
}

#[tauri::command]
pub fn tv_remote_press(key: String) -> Result<(), String> {
    here::press(&key)
}

#[tauri::command]
pub fn tv_remote_text(text: String) -> Result<(), String> {
    here::text(&text)
}

/// Starts an app on the TV, by its package.
#[tauri::command]
pub fn tv_remote_app(app: String) -> Result<(), String> {
    here::app(&app)
}

/// The remote was put away.
#[tauri::command]
pub async fn tv_remote_close() -> Result<(), String> {
    blocking(|| {
        here::close();
        Ok(())
    })
    .await
}

/// The TV was removed from the list: its pairing goes with it.
pub fn forget(name: &str) {
    here::forget(name);
}

//! Computers & phones for the window (kagaz-core `remote`): the devices
//! the person added, kept in `<config>/remote.toml`, how each is reached
//! now, what is nearby, and add, rename, forget and each device's paths and
//! settings. The viewer (remote_view.rs) comes on top of this.
//!
//! `LIST`: every change to the list is load, change, save in one go, so a
//! look around the network (seconds) cannot undo a rename made meanwhile.

use super::blocking;
use kagaz_core::remote::tailscale::{self, Tailscale};
use kagaz_core::remote::{self, Described, Device, Devices, PathReport, PathTo, Settings, StoreError, Way};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

static LIST: Mutex<()> = Mutex::new(());
const QUICK: Duration = Duration::from_millis(2500);

/// Experimental, explicit Android screen-reader pass. Never invoked by
/// background discovery; Android Settings is opened only after a tap.
#[tauri::command]
pub async fn remote_tailscale_reader(app: tauri::AppHandle, action: String) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    { blocking(move || super::mobile::tailscale_reader(&app, action)).await }
    #[cfg(not(target_os = "android"))]
    { let _ = (app, action); Err("The experimental Tailscale reader is Android only.".into()) }
}

fn load() -> Result<Devices, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    Devices::load(&Devices::default_path()).map_err(|e| e.to_string())
}

fn update<T>(change: impl FnOnce(&mut Devices) -> Result<T, StoreError>) -> Result<(T, Devices), String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    Devices::update(&Devices::default_path(), change).map_err(|e| e.to_string())
}

/// How one path does, for the page.
#[derive(Debug, Clone, Serialize)]
pub struct PathState {
    /// "Local network", "Tailscale", "Name", "Its hotspot".
    pub label: String,
    pub host: String,
    /// "Remote Desktop", "VNC on port 5901".
    pub way: String,
    pub answers: bool,
    /// Where it answered, when that differs from `host` (a name, the gateway).
    pub address: Option<String>,
    pub millis: Option<u32>,
    pub trouble: Option<String>,
}

/// How one device does now.
#[derive(Debug, Clone, Serialize)]
pub struct State {
    pub id: String,
    pub within: bool,
    /// The path in use: its label and how long it took to open.
    pub path: Option<String>,
    pub millis: Option<u32>,
    /// Why it is out of reach, in words.
    pub why: Option<String>,
    pub paths: Vec<PathState>,
}

/// How each path of a device did, for the page.
pub(crate) fn path_states(d: &Device, reports: &[PathReport]) -> Vec<PathState> {
    reports
        .iter()
        .map(|r| {
            let p = &d.paths[r.path];
            let answer = r.outcome.as_ref().ok();
            PathState {
                label: p.kind.label().to_string(),
                host: p.host.clone(),
                way: r.way.words(),
                answers: answer.is_some(),
                address: answer.map(|a| a.addr.ip().to_string()).filter(|ip| *ip != p.host),
                millis: answer.map(|a| a.millis),
                trouble: r.outcome.as_ref().err().map(|t| t.to_string()),
            }
        })
        .collect()
}

fn state(d: &Device, reports: &[PathReport], tailscale: &Tailscale) -> State {
    let best = remote::best(d, reports);
    State {
        id: d.id.clone(),
        within: best.is_some(),
        path: best.as_ref().map(|a| d.paths[a.path].kind.label().to_string()),
        millis: best.as_ref().map(|a| a.millis),
        why: best.is_none().then(|| remote::why_not(d, reports, tailscale)),
        paths: path_states(d, reports),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Checked {
    pub devices: Devices,
    pub states: Vec<State>,
}

#[tauri::command]
pub fn remote_saved() -> Result<Devices, String> {
    load()
}

/// How every saved device does now (`only`: just that one): all their
/// paths at once, so a device that is off costs one wait, not one each.
#[tauri::command]
pub async fn remote_check(only: Option<String>) -> Result<Checked, String> {
    blocking(move || {
        let devices = load()?;
        let wanted: Vec<&Device> = devices
            .devices
            .iter()
            .filter(|d| only.as_deref().is_none_or(|id| d.id == id))
            .collect();
        // A device that shows no screen yet (it took only SSH) is asked for
        // Remote Desktop and VNC too: turned on there since, they are added.
        let asked: Vec<Device> = wanted
            .iter()
            .map(|d| {
                let mut d = (*d).clone();
                if !d.ways.iter().any(|w| w.speaks.shows_screen()) {
                    for s in remote::Speaks::ALL {
                        if !d.ways.iter().any(|w| w.speaks == s) {
                            d.ways.push(Way::new(s));
                        }
                    }
                }
                d
            })
            .collect();
        let (checks, tailscale) = std::thread::scope(|s| {
            let jobs: Vec<_> = asked.iter().map(|d| s.spawn(move || remote::check(d, QUICK))).collect();
            let tailscale = tailscale::status();
            let checks: Vec<Vec<PathReport>> = jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect();
            (checks, tailscale)
        });
        let at = remote::store::now();
        let ((), saved) = update(|all| {
            for (d, reports) in wanted.iter().zip(&checks) {
                let new: Vec<Way> = reports
                    .iter()
                    .filter(|r| r.outcome.is_ok() && !d.ways.iter().any(|w| w.speaks == r.way.speaks))
                    .map(|r| r.way)
                    .collect();
                if !new.is_empty() {
                    all.note_ways(&d.id, &new);
                }
                if let Some(a) = remote::best(d, reports) {
                    all.note_reached(&d.id, a.path, at);
                    if all.find(&d.id)?.same_rdp_connection(d) {
                        all.note_identity(&d.id, &a.seen.identity);
                    }
                }
            }
            Ok(())
        })?;
        let states = wanted.iter().zip(&checks).map(|(d, r)| state(d, r, &tailscale)).collect();
        Ok(Checked { devices: saved, states })
    })
    .await
}

/// A device on this network that shows its screen.
#[derive(Debug, Clone, Serialize)]
pub struct Near {
    pub address: String,
    pub way: Way,
    pub words: String,
    /// The name in its certificate, when it showed one.
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NearPeer {
    pub name: String,
    pub address: String,
    pub os: String,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Nearby {
    /// Not saved yet.
    pub network: Vec<Near>,
    /// "on", "off", "none" (not installed), or "unavailable" (no list API).
    pub tailscale: &'static str,
    /// Tailscale devices not saved yet.
    pub peers: Vec<NearPeer>,
}

/// Look over this network and in Tailscale for devices not added yet.
#[tauri::command]
pub async fn remote_nearby() -> Result<Nearby, String> {
    blocking(move || {
        let (found, tailscale) = std::thread::scope(|s| {
            let search = s.spawn(|| remote::search(Duration::from_millis(400)));
            let tailscale = tailscale::status();
            (search.join().unwrap_or_default(), tailscale)
        });
        let saved = load()?;
        let known = |host: &str| saved.devices.iter().any(|d| d.paths.iter().any(|p| p.host.eq_ignore_ascii_case(host)));
        let identity_known =
            |f: &remote::Found| !f.seen.identity.is_empty() && saved.devices.iter().any(|d| d.identity.matches(&f.seen.identity));
        Ok(Nearby {
            network: found
                .iter()
                .filter(|f| !known(&f.ip.to_string()) && !identity_known(f))
                .map(|f| Near {
                    address: f.ip.to_string(),
                    way: f.way,
                    words: f.way.words(),
                    name: f.seen.identity.name.clone(),
                })
                .collect(),
            tailscale: match tailscale {
                Tailscale::Unavailable => "unavailable",
                Tailscale::NotInstalled => "none",
                Tailscale::Off => "off",
                Tailscale::On { .. } => "on",
            },
            peers: tailscale
                .peers()
                .iter()
                .filter(|p| !known(&p.address))
                .map(|p| NearPeer {
                    name: p.name.clone(),
                    address: p.address.clone(),
                    os: p.os.to_ascii_lowercase(),
                    online: p.online,
                })
                .collect(),
        })
    })
    .await
}

/// Ask a host what it speaks, before it is added.
#[tauri::command]
pub async fn remote_describe(host: String) -> Result<Described, String> {
    blocking(move || {
        if host.trim().is_empty() {
            return Err("an address or a name is needed".into());
        }
        Ok(remote::describe(&host, &[], &tailscale::status(), QUICK))
    })
    .await
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewDevice {
    pub name: String,
    /// What [`remote_describe`] found, with the ways the person kept.
    pub found: Described,
    pub user: Option<String>,
    /// A phone that also shares its hotspot.
    #[serde(default)]
    pub hotspot: bool,
    /// "computer", "laptop" or "phone".
    #[serde(default)]
    pub shape: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Added {
    pub id: String,
    pub devices: Devices,
}

#[tauri::command]
pub fn remote_add(new: NewDevice) -> Result<Added, String> {
    if new.found.ways.is_empty() {
        return Err("say what the device speaks: Remote Desktop or VNC".into());
    }
    let mut paths = vec![PathTo::new(&new.found.host)];
    if new.hotspot {
        paths.push(PathTo::gateway());
    }
    let device = Device {
        name: new.name,
        shape: new.shape,
        system: new.found.system,
        ways: new.found.ways,
        paths,
        identity: new.found.identity,
        user: new.user.filter(|u| !u.trim().is_empty()),
        // Offered ticked the first time a password is asked for.
        remember: super::remote_vault::SUPPORTED,
        ..Default::default()
    };
    let (id, devices) = update(|d| d.add(device))?;
    Ok(Added { id, devices })
}

#[tauri::command]
pub fn remote_rename(id: String, name: String) -> Result<Devices, String> {
    update(|d| d.rename(&id, &name)).map(|(_, d)| d)
}

#[tauri::command]
pub fn remote_forget(id: String) -> Result<Devices, String> {
    let (gone, devices) = update(|d| d.forget(&id))?;
    remote::store::forget_link_secret(&Devices::default_path(), &gone.id);
    // Its password goes with it; a store that cannot be reached now does
    // not keep the device.
    let mut keys = vec![gone.id.clone(), gone.password_key()];
    keys.extend(gone.rdp_connections.iter().map(|p| gone.password_key_for(p.mode, p.port)));
    keys.sort(); keys.dedup();
    for key in keys { let _ = super::remote_vault::forget(&key); }
    Ok(devices)
}

/// What this build can do: keep a password in the system's password
/// store, and open Remote Desktop sessions (VNC it always can).
#[derive(Debug, Clone, Serialize)]
pub struct Abilities {
    pub remember: bool,
    pub rdp: bool,
}

#[tauri::command]
pub fn remote_abilities() -> Abilities {
    Abilities {
        remember: super::remote_vault::SUPPORTED,
        rdp: remote::session::RDP_HERE,
    }
}

/// Remember this device's password from now on, or stop and forget the
/// one that is kept.
#[tauri::command]
pub async fn remote_remember(id: String, on: bool) -> Result<Devices, String> {
    blocking(move || {
        let (key, devices) = update(|d| {
            let id = d.find(&id)?.id.clone();
            let key = d.find(&id)?.password_key();
            if let Some(dev) = d.devices.iter_mut().find(|x| x.id == id) {
                dev.remember = on;
            }
            Ok(key)
        })?;
        if !on {
            super::remote_vault::forget(&key)?;
        }
        Ok(devices)
    })
    .await
}

/// An explicit service selection; a port number alone is never called an
/// Ubuntu mode. Each mode/port has its own account and certificate metadata.
#[tauri::command]
pub fn remote_rdp_mode(id: String, mode: kagaz_core::remote::store::RdpMode, port: Option<u16>) -> Result<Devices, String> {
    update(|all| {
        let id = all.find(&id)?.id.clone();
        all.devices.iter_mut().find(|d| d.id == id).expect("just found").set_rdp_mode(mode, port)
    }).map(|(_, list)| list)
}

/// One more way to reach a device; `host` empty for "its hotspot".
#[tauri::command]
pub fn remote_path_add(id: String, host: String) -> Result<Devices, String> {
    let path = if host.trim().is_empty() { PathTo::gateway() } else { PathTo::new(&host) };
    update(|d| d.add_path(&id, path)).map(|(_, d)| d)
}

#[tauri::command]
pub fn remote_path_remove(id: String, host: String) -> Result<Devices, String> {
    update(|d| d.remove_path(&id, &host)).map(|(_, d)| d)
}

/// The device's screen, mouse and sound settings, its shape and its account.
/// What holds for every session's window (the page of Computers &
/// phones' own settings).
#[tauri::command]
pub fn remote_windows_settings(app: tauri::AppHandle, windows: kagaz_core::remote::store::Windows) -> Result<Devices, String> {
    use tauri::Emitter;
    let (_, list) = update(|d| {
        d.windows = windows;
        Ok(())
    })?;
    // A session's window follows at once (a call at the door shown or not).
    let _ = app.emit("remote-windows-settings", windows);
    Ok(list)
}

#[tauri::command]
pub fn remote_settings(id: String, settings: Settings, user: Option<String>, shape: Option<String>) -> Result<Devices, String> {
    update(|d| {
        let id = d.find(&id)?.id.clone();
        if let Some(dev) = d.devices.iter_mut().find(|x| x.id == id) {
            dev.settings = settings;
            dev.user = user.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
            if let Some(shape) = shape.filter(|s| ["computer", "laptop", "phone"].contains(&s.as_str())) {
                dev.shape = shape;
            }
        }
        Ok(())
    })
    .map(|(_, d)| d)
}

// ---------- pairing with a computer that runs Kagaz ----------

/// The pairing under way, between showing the words and the person's yes.
static PAIRING: Mutex<Option<remote::pair::Started>> = Mutex::new(None);

#[derive(Serialize)]
pub struct PairWords {
    words: String,
    name: String,
}

/// This computer's name, as the other one will list it.
fn my_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Kagaz".into())
}

/// Reaches the computer, gives it the code, and returns the three words
/// to compare.
#[tauri::command]
pub async fn remote_pair_begin(host: String, port: Option<u16>, code: String) -> Result<PairWords, String> {
    blocking(move || {
        let started = remote::pair::begin(&host, port.unwrap_or(3390), &code, &my_name()).map_err(|e| e.to_string())?;
        let words = PairWords { words: started.words.clone(), name: started.name.clone() };
        *PAIRING.lock().map_err(|e| e.to_string())? = Some(started);
        Ok(words)
    })
    .await
}

#[derive(Serialize)]
pub struct Paired {
    id: String,
    devices: Devices,
}

/// The person here said the words match, or not; on yes, waits for the
/// person there, and the computer is saved.
#[tauri::command]
pub async fn remote_pair_finish(yes: bool) -> Result<Paired, String> {
    blocking(move || {
        let started = PAIRING.lock().map_err(|e| e.to_string())?.take().ok_or("no pairing is under way")?;
        let id = {
            let _list = LIST.lock().map_err(|e| e.to_string())?;
            started.finish(yes, &Devices::default_path()).map_err(|e| e.to_string())?
        };
        Ok(Paired { id, devices: load()? })
    })
    .await
}

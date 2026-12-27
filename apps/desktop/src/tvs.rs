//! TVs & displays in the window (kagaz-core `tv`): the TVs the person
//! added, kept in `<config>/tvs.json`; a search of the network; and showing
//! this device's screen on one. On a computer the screen comes through the
//! system's capture (the desktop's own dialog on Linux); on a phone through
//! Android's prompt and the phone's own encoder (KagazTv.kt), handed over
//! below. Beside Kagaz's own sender, the system's own is offered.

use super::blocking;
use kagaz_core::tv::{self, Way};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::net::IpAddr;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// A TV the person added.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    pub name: String,
    #[serde(default)]
    pub model: Option<String>,
    /// Where it was last seen on the network.
    #[serde(default)]
    pub address: Option<String>,
    /// The person typed its address: it is reached there, whether or not a
    /// search of the network finds it.
    #[serde(default)]
    pub typed: bool,
    /// What the person calls it; `name` stays its own, which it is found by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

impl Saved {
    /// The name to show.
    fn shown(&self) -> &str {
        self.nickname.as_deref().unwrap_or(&self.name)
    }
}

/// Gives the TV called `name` a nickname; none, or its own name, takes the
/// nickname away.
fn nickname(list: &mut [Saved], name: &str, nickname: &str) -> Result<(), String> {
    let new = Some(nickname.trim()).filter(|n| !n.is_empty() && *n != name);
    if let Some(n) = new {
        if n.chars().count() > 60 {
            return Err("That name is too long: 60 letters at most.".into());
        }
        if list.iter().any(|s| s.name != name && (s.shown() == n || s.name == n)) {
            return Err(format!("Another of your TVs is called {n}."));
        }
    }
    let tv = list.iter_mut().find(|s| s.name == name).ok_or("that TV is not in your list")?;
    tv.nickname = new.map(String::from);
    Ok(())
}

/// A TV found nearby, for the window.
/// A TV's own volume.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Volume {
    /// 0 to 100.
    pub level: u8,
    pub muted: bool,
}

/// Reads a TV's volume, or changes it; `None` where it cannot be set.
#[cfg(not(target_os = "ios"))]
fn volume(ip: IpAddr, level: Option<u8>, muted: Option<bool>) -> Result<Option<Volume>, String> {
    use kagaz_core::tv::cast::volume::{change, read, Change};
    let v = match (level, muted) {
        (Some(l), _) => change(ip, Change::To(l))?,
        (_, Some(m)) => change(ip, Change::Mute(m))?,
        _ => read(ip)?,
    };
    Ok((!v.fixed).then_some(Volume { level: v.level, muted: v.muted }))
}

#[cfg(target_os = "ios")]
fn volume(_: IpAddr, _: Option<u8>, _: Option<bool>) -> Result<Option<Volume>, String> {
    Ok(None)
}

/// An added TV's volume: set to `level`, or muted or not, or only read.
#[tauri::command]
pub async fn tv_volume(name: String, level: Option<u8>, muted: Option<bool>) -> Result<Option<Volume>, String> {
    blocking(move || {
        let at = tvs_saved().into_iter().find(|s| s.name == name).and_then(|s| s.address);
        let ip = at.and_then(|a| a.parse().ok()).ok_or("this TV has not been found on the network yet")?;
        volume(ip, level, muted).inspect_err(|e| log(&format!("the volume of {name}: {e}")))
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub name: String,
    pub model: Option<String>,
    pub address: Option<String>,
    /// What it takes, in words.
    pub ways: Vec<String>,
    /// It takes Kagaz's screen mirroring over the network right now
    /// (Miracast or Google Cast).
    pub mirror: bool,
    pub added: bool,
    /// It is a Google TV or Android TV: Kagaz can be its remote.
    pub remote: bool,
    /// How loud it is (an added TV with Google Cast that lets it be set).
    pub volume: Option<Volume>,
}

static LIST: Mutex<()> = Mutex::new(());

/// Kagaz's log: what was found, and how each session went.
fn log(line: &str) {
    kagaz_core::cameras::tapo::serve::log(&format!("tv: {line}"));
}

fn path() -> std::path::PathBuf {
    kagaz_core::paths::config_dir().join("tvs.json")
}

fn read() -> Vec<Saved> {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn update(change: impl FnOnce(&mut Vec<Saved>)) -> Result<Vec<Saved>, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    let mut list = read();
    change(&mut list);
    let p = path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("could not save the TVs: {e}"))?;
    Ok(list)
}

/// The address a TV is reached at when the person typed it (private_share.rs).
#[cfg(target_os = "linux")]
pub fn typed_address(name: &str) -> Option<String> {
    tvs_saved().into_iter().find(|s| s.name == name && s.typed).and_then(|s| s.address)
}

#[tauri::command]
pub fn tvs_saved() -> Vec<Saved> {
    let _list = LIST.lock();
    read()
}

/// The TVs that answer on this network within a few seconds; added ones get
/// their address refreshed.
#[tauri::command]
pub async fn tvs_search() -> Result<Vec<Found>, String> {
    blocking(|| {
        let mut tvs = tv::nearby(Duration::from_secs(4), false).inspect_err(|e| log(&format!("the search failed: {e}")))?;
        // Those added by their address: known by the name kept for them,
        // and asked for there when the search missed them.
        for s in read().into_iter().filter(|s| s.typed) {
            let Some(ip) = s.address.as_deref().and_then(|a| a.parse::<IpAddr>().ok()) else { continue };
            if let Some(t) = tvs.iter_mut().find(|t| t.address == Some(ip)) {
                t.name = s.name;
            } else if !tvs.iter().any(|t| t.name == s.name) {
                tvs.extend(tv::at(ip).map(|t| tv::Tv { name: s.name, ..t }));
            }
        }
        let list: Vec<String> = tvs.iter().map(|t| format!("{} ({})", t.name, t.ways.iter().map(|w| w.label()).collect::<Vec<_>>().join(", "))).collect();
        log(&format!("found {}", if list.is_empty() { "none".to_string() } else { list.join("; ") }));
        let saved = update(|list| {
            for t in &tvs {
                if let Some(s) = list.iter_mut().find(|s| s.name == t.name) {
                    s.address = t.address.map(|a| a.to_string());
                    if t.model.is_some() {
                        s.model = t.model.clone();
                    }
                }
            }
        })?;
        // How loud the added ones are, asked of all at once.
        let loud: Vec<Option<Volume>> = std::thread::scope(|s| {
            let asked: Vec<_> = tvs
                .iter()
                .map(|t| {
                    let ip = t.address.filter(|_| t.has(Way::GoogleCast) && saved.iter().any(|s| s.name == t.name));
                    ip.map(|ip| s.spawn(move || volume(ip, None, None).ok().flatten()))
                })
                .collect();
            asked.into_iter().map(|a| a.and_then(|a| a.join().ok().flatten())).collect()
        });
        Ok(tvs
            .into_iter()
            .zip(loud)
            .map(|(t, volume)| Found {
                volume,
                remote: t.has(Way::AndroidTvRemote),
                added: saved.iter().any(|s| s.name == t.name),
                mirror: t.has(Way::MiracastNetwork) || t.has(Way::GoogleCast),
                ways: t.ways.iter().map(|w| w.label().to_string()).collect(),
                address: t.address.map(|a| a.to_string()),
                model: t.model,
                name: t.name,
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub fn tv_add(name: String, model: Option<String>, address: Option<String>) -> Result<Vec<Saved>, String> {
    update(|list| {
        if !list.iter().any(|s| s.name == name) {
            list.push(Saved { name, model, address, typed: false, nickname: None });
        }
    })
}

/// Adds the TV at an address the person typed, for a network where no
/// search finds it. Its name, and the list with it.
#[tauri::command]
pub async fn tv_add_at(address: String) -> Result<(String, Vec<Saved>), String> {
    blocking(move || {
        let ip: IpAddr = address.trim().parse().map_err(|_| "Type its address as numbers, such as 192.0.2.20.".to_string())?;
        let found = tv::at(ip);
        log(&match &found {
            Some(t) => format!("asked for at an address: {} ({})", t.name, t.ways.iter().map(|w| w.label()).collect::<Vec<_>>().join(", ")),
            None => "asked for at an address: nothing answered".into(),
        });
        let t = found.ok_or_else(|| format!("No TV answered at {ip}. Check that it is on, and the address in its network settings."))?;
        if !t.has(Way::MiracastNetwork) && !t.has(Way::GoogleCast) {
            return Err(format!("{} answered, but takes neither Google Cast nor screen mirroring over the network.", t.name));
        }
        let name = t.name.clone();
        let list = update(|list| match list.iter_mut().find(|s| s.name == t.name || s.address.as_deref() == Some(&ip.to_string())) {
            Some(s) => {
                s.name = t.name;
                s.address = Some(ip.to_string());
                s.model = t.model.or(s.model.take());
                s.typed = true;
            }
            None => list.push(Saved { name: t.name, model: t.model, address: Some(ip.to_string()), typed: true, nickname: None }),
        })?;
        Ok((name, list))
    })
    .await
}

#[tauri::command]
pub fn tv_nickname(name: String, nickname: String) -> Result<Vec<Saved>, String> {
    let mut done = Ok(());
    let list = update(|list| done = self::nickname(list, &name, &nickname))?;
    done.map(|_| list)
}

#[tauri::command]
pub fn tv_forget(name: String) -> Result<Vec<Saved>, String> {
    super::tv_remote::forget(&name);
    update(|list| list.retain(|s| s.name != name))
}

/// What a session tells the window ("tv-session" events).
#[derive(Debug, Clone, Serialize)]
struct News {
    tv: String,
    line: String,
    /// "starting", "playing", "ended" or "failed".
    phase: &'static str,
}

static STOP: AtomicBool = AtomicBool::new(false);
static SHOWING: Mutex<Option<String>> = Mutex::new(None);

/// The TV this device's screen is on now, if any.
#[tauri::command]
pub fn tv_showing() -> Option<String> {
    SHOWING.lock().ok().and_then(|s| s.clone())
}

/// Shows this device's screen on the TV called `name`. `what`: "screen"
/// (the desktop asks which on Linux), "window" (Linux), or "extend" (a new
/// monitor for the TV, Linux). Runs until stopped; news comes as
/// "tv-session" events. On a phone, Android's consent comes first, from the
/// page (plugin `kagaz-tv|consent`).
#[tauri::command]
pub fn tv_show(app: AppHandle, name: String, what: String) -> Result<(), String> {
    let sender = super::tv_session::reserve(super::tv_session::Kind::Screen, &name)?;
    {
        let mut showing = SHOWING.lock().map_err(|e| e.to_string())?;
        if let Some(on) = showing.as_ref() {
            return Err(format!("this screen is already on {on}"));
        }
        *showing = Some(name.clone());
    }
    STOP.store(false, Ordering::SeqCst);
    #[cfg(not(target_os = "android"))]
    computer_watch(&app);
    std::thread::Builder::new()
        .name("kagaz-tv".into())
        .spawn(move || {
            let _sender = sender;
            let noted = std::cell::Cell::new(None::<Instant>);
            let say = |line: String, phase: &'static str| {
                // Also in the system's log (logcat on a phone), for finding faults.
                eprintln!("tv: [{phase}] {line}");
                // In Kagaz's log too; a running session's numbers, which
                // come every second, once every half a minute.
                let numbers = phase == "playing" && !line.starts_with("Playing");
                if !numbers || noted.get().is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                    log(&format!("[{phase}] {line}"));
                    if numbers {
                        noted.set(Some(Instant::now()));
                    }
                }
                let _ = app.emit("tv-session", News { tv: name.clone(), line, phase });
            };
            say("Starting...".into(), "starting");
            log(&format!("showing this screen ({what}) on {name}"));
            let result = session(&app, &name, &what, &say);
            match result {
                Ok(line) => say(line, "ended"),
                Err(e) => say(e, "failed"),
            }
            if let Ok(mut s) = SHOWING.lock() {
                *s = None;
            }
        })
        .map_err(|e| {
            if let Ok(mut s) = SHOWING.lock() { *s = None; }
            e.to_string()
        })?;
    Ok(())
}

fn session(app: &AppHandle, name: &str, what: &str, say: &dyn Fn(String, &'static str)) -> Result<String, String> {
    use kagaz_core::tv::miracast::{video, Options};
    use kagaz_core::tv::send::{self, Said};
    let engine = video::Engine::from_settings();
    #[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(unused_mut))]
    let mut pictures = pictures(what, engine)?;
    let saved = read().into_iter().find(|s| s.name == name);
    // In the sound settings and the tray: the name the person gave it.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let shown = saved.as_ref().map(|s| s.shown().to_string()).unwrap_or_else(|| name.to_string());
    // A computer's session starts hidden, its sound on the computer; the
    // switches (the TV's card, the strip, the shortcuts, the tray) show
    // more. A phone keeps its own (KagazTv.kt).
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let (_sound, mut pictures) = {
        let sound = kagaz_core::tv::sound::available().then(|| kagaz_core::tv::sound::Sound::start(&shown));
        kagaz_core::tv::switches::begin(sound.is_some());
        live::begin(app, &shown);
        (sound, Ended(pictures, app.clone()))
    };
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let mut guarded = kagaz_core::tv::switches::Guarded::new(pictures.0.as_mut());
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let pictures: &mut dyn kagaz_core::tv::miracast::Pictures = &mut guarded;
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let pictures: &mut dyn kagaz_core::tv::miracast::Pictures = pictures.as_mut();
    let opts = Options {
        name: "Kagaz".into(),
        max_height: 1080,
        engine,
        priority: video::Priority::from_settings(),
        length: None,
        wait: Duration::from_secs(30),
    };
    // One added by its address is reached there; others by their name, as
    // the network may have given them a new address since.
    let typed = saved.filter(|s| s.typed).and_then(|s| s.address);
    let report = send::mirror_named(typed.as_deref().unwrap_or(name), None, &opts, pictures, &STOP, |s| match s {
        Said::Line(l) => say(l, "starting"),
        // A note is for the record (the phone's log), not the page.
        Said::Event(kagaz_core::tv::miracast::Event::Note(line)) => {
            eprintln!("tv: [note] {line}");
            // Its sound's count comes every ten seconds: not for the log.
            if !line.starts_with("Sound:") {
                log(&format!("[note] {line}"));
            }
        }
        Said::Event(e) => {
            let playing = matches!(e, kagaz_core::tv::miracast::Event::Playing(_) | kagaz_core::tv::miracast::Event::Progress { .. });
            if let Some(l) = send::describe(&e) {
                say(l.trim().to_string(), if playing { "playing" } else { "starting" });
            }
        }
    })?;
    Ok(send::ended(&report))
}

/// A computer's pictures, whose end ends the session's switches (however
/// the session ends: the switches go back, the sound returns).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct Ended(Box<dyn kagaz_core::tv::miracast::Pictures>, AppHandle);

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Drop for Ended {
    fn drop(&mut self) {
        kagaz_core::tv::switches::end();
        live::end(&self.1);
    }
}

/// Where the pictures come from on this system.
fn pictures(
    what: &str,
    engine: kagaz_core::tv::miracast::video::Engine,
) -> Result<Box<dyn kagaz_core::tv::miracast::Pictures>, String> {
    #[cfg(target_os = "linux")]
    {
        use kagaz_core::tv::capture::{Choice, Screen};
        let choice = match what {
            "window" => Choice::Window,
            "extend" => Choice::Extend { width: 1920, height: 1080 },
            _ => Choice::Screen,
        };
        let screen = Screen::ask(choice, engine.wants_gpu_pictures())?;
        screen.first_picture(Duration::from_secs(5)).ok_or("the desktop sent no picture of the screen")?;
        Ok(Box::new(screen))
    }
    #[cfg(windows)]
    {
        let _ = engine;
        if what != "screen" {
            return Err("on Windows Kagaz shows the main screen so far".into());
        }
        let mut screen = kagaz_core::tv::capture_win::Screen::main()?;
        screen.first_picture(Duration::from_secs(5)).ok_or("Windows sent no picture of the screen")?;
        Ok(Box::new(screen))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = engine;
        if what != "screen" {
            return Err("on a Mac Kagaz shows the main display so far".into());
        }
        let screen = kagaz_core::tv::capture_mac::Screen::main()?;
        screen.first_picture(Duration::from_secs(5)).ok_or("macOS sent no picture of the screen")?;
        Ok(Box::new(screen))
    }
    #[cfg(target_os = "android")]
    {
        let _ = (what, engine);
        Ok(Box::new(kagaz_core::tv::miracast::external::PhoneScreen::new()))
    }
    #[cfg(target_os = "ios")]
    {
        let _ = (what, engine);
        Err("showing an iPhone's screen on a TV is AirPlay's, from Control Centre".into())
    }
}

/// Ends the session (the TV is told).
#[tauri::command]
pub fn tv_stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// The system's own sender beside Kagaz's (on a phone the page asks the
/// plugin instead).
#[tauri::command]
pub fn tv_system_sender() -> Result<String, String> {
    #[cfg(not(target_os = "ios"))]
    {
        tv::open_system_sender()
    }
    #[cfg(target_os = "ios")]
    {
        Ok("Control Centre, Screen Mirroring, then the TV (TVs with AirPlay).".into())
    }
}

/// The phone's own steps (KagazTvPlugin.kt): "consent" (Android's prompt
/// to share the screen), "systemCast" (Android's Cast or Samsung's Smart
/// View), "dex" (Samsung DeX). Says what happened.
#[tauri::command]
pub async fn tv_phone(app: AppHandle, what: String) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        if !matches!(what.as_str(), "consent" | "systemCast" | "dex") {
            return Err(format!("no phone step called {what}"));
        }
        blocking(move || {
            let phone = app.try_state::<TvPhone>().ok_or("the phone's TV side is not ready")?;
            let said: Said = phone.0.run_mobile_plugin(&what, Nothing {}).map_err(|e| e.to_string())?;
            Ok(said.said.unwrap_or_default())
        })
        .await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, what);
        Err("this is for Kagaz on a phone".into())
    }
}

/// How a phone session's switches stand (KagazTv.kt): whether the TV gets
/// a blur in place of the screen, and where the sound plays.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Switches {
    pub live: bool,
    pub screen_hidden: bool,
    pub sound_on_tv: bool,
    /// Whether this phone can send its sound at all.
    #[serde(default)]
    pub sound: bool,
    /// The sound is wanted on the TV but the app playing keeps it to the
    /// phone (Android hands over silence for it).
    #[serde(default)]
    pub sound_kept: bool,
    /// Android can offer the quick panel's tiles itself (13 and later).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiles: Option<bool>,
    /// The floating button is on (and Android allows it); `None` in news
    /// of a switch, which leaves it as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<bool>,
}

/// The switches as they stand; `None` on a computer, which has none yet.
#[tauri::command]
pub async fn tv_controls(app: AppHandle) -> Result<Option<Switches>, String> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        blocking(move || {
            let phone = app.try_state::<TvPhone>().ok_or("the phone's TV side is not ready")?;
            phone.0.run_mobile_plugin("controls", Nothing {}).map(Some).map_err(|e| e.to_string())
        })
        .await
    }
    #[cfg(not(target_os = "android"))]
    {
        computer_watch(&app);
        Ok(computer_switches())
    }
}

/// Turns a switch: "screen" (on: shown), "sound" (on: on the TV), "all"
/// (on: everything shown), "float" (the floating button), "tiles"
/// (Android's offer to add the quick panel's tiles).
#[tauri::command]
pub async fn tv_control(app: AppHandle, what: String, on: bool) -> Result<Option<Switches>, String> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        #[derive(Serialize)]
        struct Turn {
            what: String,
            on: bool,
        }
        blocking(move || {
            let phone = app.try_state::<TvPhone>().ok_or("the phone's TV side is not ready")?;
            phone.0.run_mobile_plugin("control", Turn { what, on }).map(Some).map_err(|e| e.to_string())
        })
        .await
    }
    #[cfg(not(target_os = "android"))]
    {
        computer_watch(&app);
        if cfg!(target_os = "ios") {
            return Ok(None);
        }
        #[cfg(not(target_os = "ios"))]
        kagaz_core::tv::switches::turn(&what, on)?;
        let _ = (what, on);
        Ok(computer_switches())
    }
}

/// A computer's switches as the page knows them; `None` with no session.
#[cfg(not(target_os = "android"))]
fn computer_switches() -> Option<Switches> {
    #[cfg(not(target_os = "ios"))]
    {
        let s = kagaz_core::tv::switches::state();
        s.live.then_some(Switches {
            live: s.live,
            screen_hidden: s.screen_hidden,
            sound_on_tv: s.sound_on_tv,
            sound: s.sound,
            sound_kept: false,
            tiles: None,
            floating: None,
        })
    }
    #[cfg(target_os = "ios")]
    None
}

/// Every change of a computer's switches goes to the page as
/// "tv-controls", whoever turned it (the card, the strip, a shortcut, the
/// tray).
#[cfg(not(target_os = "android"))]
pub fn computer_watch(app: &AppHandle) {
    #[cfg(not(target_os = "ios"))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let app = app.clone();
        ONCE.call_once(move || {
            kagaz_core::tv::switches::watch(move |s| {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                live::changed(&app, s);
                let _ = app.emit(
                    "tv-controls",
                    Switches {
                        live: s.live,
                        screen_hidden: s.screen_hidden,
                        sound_on_tv: s.sound_on_tv,
                        sound: s.sound,
                        sound_kept: false,
                        tiles: None,
                        floating: None,
                    },
                );
            });
        });
    }
    #[cfg(target_os = "ios")]
    let _ = app;
}

#[cfg(target_os = "android")]
struct TvPhone(tauri::plugin::PluginHandle<tauri::Wry>);

#[cfg(target_os = "android")]
#[derive(Serialize)]
struct Nothing {}

#[cfg(target_os = "android")]
#[derive(Deserialize)]
struct Said {
    said: Option<String>,
}

/// Registered on the app builder, before plugin initialization. Registering
/// another plugin from a plugin's setup callback deadlocks Tauri's store.
#[cfg(any(windows, target_os = "macos"))]
pub fn shortcuts() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_global_shortcut::{Shortcut, ShortcutState};
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|_app, shortcut: &Shortcut, ev| {
            if ev.state() != ShortcutState::Pressed {
                return;
            }
            for (id, keys) in live::KEYS {
                if keys.parse::<Shortcut>().is_ok_and(|k| k == *shortcut) {
                    live::press(id);
                }
            }
        })
        .build()
}

/// The phone's side (KagazTvPlugin.kt for consent and Android's own Cast).
pub fn init() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("kagaz-tv")
        .setup(|_app, _api| {
            // This computer as a screen, if it was left on.
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            super::here::resume(_app);
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let handle = _api.register_android_plugin("app.kagaz", "KagazTvPlugin")?;
                _app.manage(TvPhone(handle));
                let _ = phone::APP.set(_app.clone());
                phone::connect();
            }
            Ok(())
        })
        .build()
}

/// The phone's encoder (KagazTv.kt), both ways.
#[cfg(target_os = "android")]
mod phone {
    use jni::objects::{GlobalRef, JByteArray, JClass, JString, JValue};
    use jni::sys::jboolean;
    use jni::{JNIEnv, JavaVM};
    use kagaz_core::tv::miracast::external;
    use std::sync::OnceLock;

    static KAGAZ_TV: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
    /// The app, to tell its page of a change made outside it.
    pub static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

    /// The switches changed (from the notification, a tile, the floating
    /// button or the page), or a session began or ended.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazTv_changed(
        _env: JNIEnv,
        _class: JClass,
        live: jboolean,
        screen_hidden: jboolean,
        sound_on_tv: jboolean,
        sound_kept: jboolean,
    ) {
        use tauri::Emitter;
        if let Some(app) = APP.get() {
            let _ = app.emit(
                "tv-controls",
                super::Switches {
                    live: live != 0,
                    screen_hidden: screen_hidden != 0,
                    sound_on_tv: sound_on_tv != 0,
                    sound: true,
                    sound_kept: sound_kept != 0,
                    tiles: None,
                    floating: None,
                },
            );
        }
    }

    /// KagazTv.attach, when the plugin loads.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazTv_hello(env: JNIEnv, class: JClass) {
        if KAGAZ_TV.get().is_some() {
            return;
        }
        if let (Ok(vm), Ok(class)) = (env.get_java_vm(), env.new_global_ref(class)) {
            let _ = KAGAZ_TV.set((vm, class));
        }
    }

    /// An encoded picture from the phone's encoder.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazTv_frame(env: JNIEnv, _class: JClass, data: JByteArray, key: jboolean) {
        if let Ok(bytes) = env.convert_byte_array(&data) {
            external::push(bytes, key != 0);
        }
    }

    /// One Opus packet of the phone's sound.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazTv_sound(env: JNIEnv, _class: JClass, data: JByteArray) {
        if let Ok(bytes) = env.convert_byte_array(&data) {
            external::push_sound(bytes);
        }
    }

    /// The person stopped sharing from the notification (or Android did).
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazTv_stopAsked(_env: JNIEnv, _class: JClass) {
        super::tv_stop();
    }

    fn call<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Result<T, String> {
        let (vm, class) = KAGAZ_TV.get().ok_or("the phone's screen sender is not ready yet")?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let class: &JClass = class.as_obj().into();
        let out = f(&mut env, class);
        // Name the Java exception, not just that there was one.
        let mut thrown = None;
        if env.exception_check().unwrap_or(false) {
            let e = env.exception_occurred().ok();
            let _ = env.exception_clear();
            if let Some(e) = e {
                thrown = env
                    .call_method(&e, "toString", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                    .ok()
                    .and_then(|o| env.get_string(&JString::from(o)).ok().map(String::from));
                let _ = env.exception_clear();
            }
        }
        out.map_err(|e| thrown.unwrap_or_else(|| e.to_string()))
    }

    pub fn connect() {
        external::connect(
            |w| {
                let said = call(|env, class| {
                    let v = env.call_static_method(
                        class,
                        "start",
                        "(IIIIZ)Ljava/lang/String;",
                        &[
                            JValue::Int(w.width as i32),
                            JValue::Int(w.height as i32),
                            JValue::Int(w.fps as i32),
                            JValue::Int(w.bits_per_second as i32),
                            JValue::Bool(w.reshape.into()),
                        ],
                    )?;
                    let o = v.l()?;
                    if o.is_null() {
                        return Ok(String::new());
                    }
                    Ok(env.get_string(&JString::from(o))?.into())
                })?;
                if said.is_empty() {
                    Ok(())
                } else {
                    Err(format!("the phone's encoder did not start: {said}"))
                }
            },
            || {
                let _ = call(|env, class| env.call_static_method(class, "keyFrame", "()V", &[]).map(|_| ()));
            },
            || {
                let _ = call(|env, class| env.call_static_method(class, "stop", "()V", &[]).map(|_| ()));
            },
            || call(|env, class| env.call_static_method(class, "canSound", "()Z", &[])?.z()).unwrap_or(false),
            |bits| {
                call(|env, class| env.call_static_method(class, "setBitRate", "(I)Z", &[JValue::Int(bits as i32)])?.z())
                    .unwrap_or(false)
            },
        );
    }
}

/// While a computer's session runs: the strip on top, the tray icon and
/// the shortcuts, each turning the same switches as the TV's card. The
/// strip is kept out of what the TV shows (Windows, macOS). GNOME on
/// Wayland lets no window keep itself on top, so there the tray and the
/// shortcuts stand in for it.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod live {
    use kagaz_core::tv::switches::{self, State};
    use std::sync::Mutex;
    use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
    use tauri::{AppHandle, Manager, Wry};

    const STRIP: &str = "tv-strip";
    const TRAY: &str = "tv";
    /// The shortcuts on Windows and macOS (Linux: keys.rs, the same keys).
    #[cfg(any(windows, target_os = "macos"))]
    pub const KEYS: [(&str, &str); 2] = [("all", "ctrl+alt+KeyH"), ("sound", "ctrl+alt+KeyS")];

    struct Tray {
        all: MenuItem<Wry>,
        screen: CheckMenuItem<Wry>,
        sound: CheckMenuItem<Wry>,
    }
    static TRAY_ITEMS: Mutex<Option<Tray>> = Mutex::new(None);
    #[cfg(target_os = "linux")]
    static KEYS_HELD: Mutex<Option<kagaz_core::tv::keys::Keys>> = Mutex::new(None);

    /// A shortcut or a tray item's id, done.
    pub fn press(id: &str) {
        let s = switches::state();
        let _ = match id {
            "all" => switches::toggle_all(),
            "screen" => switches::turn("screen", s.screen_hidden),
            "sound" if s.sound => switches::turn("sound", !s.sound_on_tv),
            _ => return,
        };
    }

    pub fn begin(app: &AppHandle, tv: &str) {
        strip(app);
        let a = app.clone();
        let tv = tv.to_string();
        let _ = app.run_on_main_thread(move || tray(&a, &tv));
        keys(app);
    }

    pub fn end(app: &AppHandle) {
        if let Some(w) = app.get_webview_window(STRIP) {
            let _ = w.destroy();
        }
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            *TRAY_ITEMS.lock().unwrap() = None;
            let _ = a.remove_tray_by_id(TRAY);
        });
        #[cfg(target_os = "linux")]
        {
            let k = KEYS_HELD.lock().unwrap().take();
            drop(k);
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            use tauri_plugin_global_shortcut::GlobalShortcutExt;
            for (_, keys) in KEYS {
                let _ = app.global_shortcut().unregister(keys);
            }
        }
    }

    /// The tray menu follows the switches.
    pub fn changed(app: &AppHandle, s: State) {
        let _ = app.run_on_main_thread(move || {
            if let Some(t) = TRAY_ITEMS.lock().unwrap().as_ref() {
                let anything = !s.screen_hidden || (s.sound && s.sound_on_tv);
                let _ = t.all.set_text(if anything { "Hide everything" } else { "Show everything" });
                let _ = t.screen.set_checked(!s.screen_hidden);
                let _ = t.sound.set_checked(s.sound && s.sound_on_tv);
                let _ = t.sound.set_enabled(s.sound);
            }
        });
    }

    /// GNOME (and other desktops) on Wayland: no window keeps itself on top.
    fn wayland() -> bool {
        cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("GDK_BACKEND").map_or(true, |b| !b.starts_with("x11"))
    }

    fn strip(app: &AppHandle) {
        if wayland() || app.get_webview_window(STRIP).is_some() {
            return;
        }
        let size = (420.0, 48.0);
        let built = tauri::WebviewWindowBuilder::new(app, STRIP, tauri::WebviewUrl::App("tv-strip.html".into()))
            .title("Kagaz: TV")
            .inner_size(size.0, size.1)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .build();
        let Ok(w) = built else { return };
        // Kept out of the picture the TV gets.
        #[cfg(windows)]
        if let Ok(h) = w.hwnd() {
            kagaz_core::tv::keep_off_the_tv(h.0 as *mut std::ffi::c_void);
        }
        #[cfg(target_os = "macos")]
        if let Ok(n) = w.ns_window() {
            kagaz_core::tv::keep_off_the_tv(n);
        }
        // At the top middle of the main screen, as Windows' own cast bar.
        if let Ok(Some(m)) = w.primary_monitor() {
            let (ms, mp, scale) = (m.size(), m.position(), m.scale_factor());
            let w_px = (size.0 * scale) as i32;
            let _ = w.set_position(tauri::PhysicalPosition::new(mp.x + (ms.width as i32 - w_px) / 2, mp.y + (8.0 * scale) as i32));
        }
    }

    fn tray(app: &AppHandle, tv: &str) {
        use tauri::tray::TrayIconBuilder;
        if app.tray_by_id(TRAY).is_some() {
            return;
        }
        let made = (|| -> tauri::Result<Tray> {
            let s = switches::state();
            let all = MenuItem::with_id(app, "tv-all", "Show everything", true, None::<&str>)?;
            let screen = CheckMenuItem::with_id(app, "tv-screen", "Screen on TV", true, !s.screen_hidden, None::<&str>)?;
            let sound = CheckMenuItem::with_id(app, "tv-sound", "Sound on TV", s.sound, s.sound && s.sound_on_tv, None::<&str>)?;
            let stop = MenuItem::with_id(app, "tv-stop", "Stop mirroring", true, None::<&str>)?;
            let open = MenuItem::with_id(app, "tv-open", "Open Kagaz", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&all, &screen, &sound, &PredefinedMenuItem::separator(app)?, &stop, &open])?;
            let mut b = TrayIconBuilder::with_id(TRAY).menu(&menu).tooltip(format!("Kagaz: mirroring to {tv}"));
            if let Some(icon) = app.default_window_icon() {
                b = b.icon(icon.clone());
            }
            b.on_menu_event(|app, ev| match ev.id().as_ref() {
                "tv-all" => press("all"),
                "tv-screen" => press("screen"),
                "tv-sound" => press("sound"),
                "tv-stop" => super::tv_stop(),
                "tv-open" => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.unminimize();
                        let _ = w.set_focus();
                    }
                }
                _ => {}
            })
            .build(app)?;
            Ok(Tray { all, screen, sound })
        })();
        match made {
            Ok(t) => {
                *TRAY_ITEMS.lock().unwrap() = Some(t);
                changed(app, switches::state());
            }
            Err(e) => eprintln!("tv: no tray icon: {e}"),
        }
    }

    fn keys(app: &AppHandle) {
        #[cfg(target_os = "linux")]
        {
            let _ = app;
            let held = kagaz_core::tv::keys::Keys::start(press, |why| eprintln!("tv: no shortcuts: {why}"));
            *KEYS_HELD.lock().unwrap() = Some(held);
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            use tauri_plugin_global_shortcut::GlobalShortcutExt;
            for (_, keys) in KEYS {
                if let Err(e) = app.global_shortcut().register(keys) {
                    eprintln!("tv: the shortcut {keys} could not be had: {e}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tv_takes_a_nickname_and_keeps_its_own_name() {
        // As an earlier Kagaz kept it: no nickname in the file.
        let mut list: Vec<Saved> = serde_json::from_str(r#"[{"name":"TV-0123"},{"name":"TV-4567","typed":true}]"#).unwrap();
        nickname(&mut list, "TV-0123", "  Lounge ").unwrap();
        assert_eq!((list[0].name.as_str(), list[0].shown()), ("TV-0123", "Lounge"));
        assert!(nickname(&mut list, "TV-4567", "Lounge").is_err(), "two TVs under one name");
        assert!(nickname(&mut list, "TV-4567", "TV-0123").is_err(), "another TV's own name");
        assert!(nickname(&mut list, "TV-4567", &"x".repeat(61)).is_err());
        assert!(nickname(&mut list, "gone", "Den").is_err());
        assert_eq!(list[1].shown(), "TV-4567");
        nickname(&mut list, "TV-0123", "").unwrap();
        assert_eq!((list[0].nickname.clone(), list[0].shown()), (None, "TV-0123"));
    }
}

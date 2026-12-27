//! Private sharing: a live copy of the screen without the apps the person
//! chose to hide, for a meeting's window list, a TV, or a second monitor.
//! Apart from ordinary mirroring (`tv/`), which it only borrows the
//! sending from.
//!
//! GNOME on Wayland only so far: apps there cannot see each other's
//! windows, so a small extension of GNOME's own shell makes the copy
//! (`gnome/private-sharing/extension.js`) and draws it into an empty window
//! of Kagaz's ([`canvas`]). It is asked for over the session bus, and it
//! ends the copy when Kagaz goes away. Nothing runs until [`start`].

pub mod canvas;
pub mod card;
pub mod launchers;
pub mod meeting;
mod gate;
pub mod sound;

use crate::tv::capture::{GpuPicture, Screen};
use crate::tv::miracast::Pictures;
use canvas::Canvas;
use dbus::arg::{RefArg, Variant};
use dbus::blocking::Connection;
use dbus::message::MatchRule;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The window's name in a meeting's list.
pub const TITLE: &str = "Kagaz shared screen";
/// The extension's name to GNOME.
pub const UUID: &str = "private-sharing@app.kagaz";
const NAME: &str = "app.kagaz.PrivateSharing";
const PATH: &str = "/app/kagaz/PrivateSharing";
const EXTENSION: &str = include_str!("../../gnome/private-sharing/extension.js");
const METADATA: &str = include_str!("../../gnome/private-sharing/metadata.json");
/// What this Kagaz speaks (`VERSION` in extension.js). GNOME loads an
/// extension once, at sign-in, so an older one may still be running.
const VERSION: u32 = 1;

/// How far the desktop is ready for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Ready {
    /// Not GNOME on Wayland.
    Unsupported,
    /// The extension is not installed (or not this Kagaz's).
    Missing,
    /// Installed; GNOME loads it at the next sign-in.
    SignIn,
    Yes,
}

/// An app with a window open now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    /// Every name its windows go by; what [`Options::hidden`] takes.
    pub names: Vec<String>,
    /// GNOME's description of its icon.
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub windows: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Monitor {
    pub index: i32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub primary: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Look {
    pub on: bool,
    pub apps: Vec<App>,
    pub monitors: Vec<Monitor>,
}

/// What a hidden app leaves in its place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InPlace {
    /// What is behind it.
    #[default]
    Gone,
    /// Frosted glass, with nothing of the app in it.
    Glass,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Options {
    pub hidden: Vec<String>,
    pub look: InPlace,
    /// The monitor copied; the main one when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<i32>,
    /// The monitor the copy covers, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second: Option<i32>,
}

fn extension_dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let data = data.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    data.join("gnome-shell/extensions").join(UUID)
}

fn gnome_on_wayland() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    desktop.split(':').any(|d| d == "gnome") && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn installed() -> bool {
    let d = extension_dir();
    let same = |file: &str, text: &str| std::fs::read_to_string(d.join(file)).is_ok_and(|t| t == text);
    same("extension.js", EXTENSION) && same("metadata.json", METADATA)
}

/// The version GNOME has loaded and running, if any.
fn running() -> Option<u32> {
    use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
    let c = Connection::new_session().ok()?;
    c.with_proxy(NAME, PATH, Duration::from_secs(3)).get(NAME, "Version").ok()
}

/// The GNOME versions the extension was tried on, as in its metadata.json,
/// by which GNOME itself refuses it elsewhere.
const TRIED: [&str; 1] = ["50"];

/// Whether this GNOME is one of them; one that does not say is left to
/// GNOME's own check.
fn tried_here() -> bool {
    use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
    let version = Connection::new_session().ok().and_then(|c| {
        c.with_proxy("org.gnome.Shell", "/org/gnome/Shell", Duration::from_secs(3)).get::<String>("org.gnome.Shell", "ShellVersion").ok()
    });
    version.is_none_or(|v| TRIED.contains(&v.split('.').next().unwrap_or("")))
}

pub fn ready() -> Ready {
    if !gnome_on_wayland() || !tried_here() {
        return Ready::Unsupported;
    }
    match running() {
        Some(VERSION) => Ready::Yes,
        _ if installed() => Ready::SignIn,
        _ => Ready::Missing,
    }
}

/// Puts the extension where GNOME looks for it. Turning it on is the
/// desktop's setting, which the app changes; GNOME loads it at sign-in.
pub fn install() -> Result<(), String> {
    if !gnome_on_wayland() || !tried_here() {
        return Err("private sharing works on GNOME 50 only so far".into());
    }
    let d = extension_dir();
    let done = std::fs::create_dir_all(&d)
        .and_then(|_| std::fs::write(d.join("extension.js"), EXTENSION))
        .and_then(|_| std::fs::write(d.join("metadata.json"), METADATA));
    done.map_err(|e| format!("could not put the extension in place: {e}"))
}

/// Takes it away again.
pub fn remove() -> Result<(), String> {
    let d = extension_dir();
    for f in ["extension.js", "metadata.json"] {
        match std::fs::remove_file(d.join(f)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("could not take the extension away: {e}")),
            _ => {}
        }
    }
    // Only if nothing else is in it.
    let _ = std::fs::remove_dir(&d);
    Ok(())
}

fn said(e: dbus::Error) -> String {
    match e.name() {
        Some("org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner") => {
            "GNOME has not loaded Kagaz's extension: sign out and in once".into()
        }
        _ => e.message().unwrap_or("GNOME did not answer").to_string(),
    }
}

/// The apps open now, and the monitors.
pub fn look() -> Result<Look, String> {
    let c = Connection::new_session().map_err(|e| format!("no desktop session bus: {e}"))?;
    let (text,): (String,) =
        c.with_proxy(NAME, PATH, Duration::from_secs(5)).method_call(NAME, "Look", ()).map_err(said)?;
    serde_json::from_str(&text).map_err(|e| format!("GNOME's answer could not be read: {e}"))
}

/// Private sharing, on. Dropping it ends the copy.
pub struct Sharing {
    // In this order: the extension lets go of the window before it closes.
    bus: Mutex<Connection>,
    canvas: Canvas,
    window: u64,
    size: (u32, u32),
    ended: Arc<Mutex<Option<String>>>,
}

/// Turns it on: opens the empty window and has the extension fill it.
/// `app_id`: Kagaz's own, for the window's icon in a meeting's list.
pub fn start(app_id: &str, options: &Options) -> Result<Sharing, String> {
    let seen = look()?;
    let m = seen
        .monitors
        .iter()
        .find(|m| options.monitor.map_or(m.primary, |i| m.index == i))
        .ok_or("that screen is not there now")?;
    let bus = Connection::new_session().map_err(|e| format!("no desktop session bus: {e}"))?;
    let ended = Arc::new(Mutex::new(None));
    let e = ended.clone();
    let rule = MatchRule::new_signal(NAME, "Ended").with_path(PATH);
    bus.add_match(rule, move |(why,): (String,), _, _| {
        *e.lock().unwrap() = Some(why);
        true
    })
    .map_err(said)?;
    // GNOME shares a window in whole steps of the monitor's scale.
    let canvas = Canvas::open(app_id, TITLE, m.width, m.height, m.scale.ceil().clamp(1.0, 4.0) as u32)?;
    #[derive(Serialize)]
    struct Begin<'a> {
        title: &'a str,
        pid: u32,
        #[serde(flatten)]
        options: &'a Options,
    }
    let text = serde_json::to_string(&Begin { title: TITLE, pid: std::process::id(), options }).map_err(|e| e.to_string())?;
    let (window,): (u64,) =
        bus.with_proxy(NAME, PATH, Duration::from_secs(10)).method_call(NAME, "Begin", (text,)).map_err(said)?;
    Ok(Sharing { bus: Mutex::new(bus), canvas, window, size: (m.width, m.height), ended })
}

impl Sharing {
    /// Another list or look, at once.
    pub fn set(&self, options: &Options) -> Result<(), String> {
        let text = serde_json::to_string(options).map_err(|e| e.to_string())?;
        let bus = self.bus.lock().unwrap();
        bus.with_proxy(NAME, PATH, Duration::from_secs(5)).method_call(NAME, "Set", (text,)).map_err(said)
    }

    /// Why it ended by itself (the screen locked, the screens changed),
    /// if it did.
    pub fn ended(&self) -> Option<String> {
        {
            let bus = self.bus.lock().unwrap();
            while bus.process(Duration::ZERO).unwrap_or(false) {}
        }
        let why = self.ended.lock().unwrap().clone();
        why.or_else(|| (!self.canvas.open_still()).then(|| "The desktop closed the window for the copy.".into()))
    }

    /// The copy's size.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The copy's own pictures: only ever the window, never the screen.
    pub fn pictures(&self, gpu: bool) -> Result<Copy, String> {
        Copy::of(self.window, gpu)
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        let bus = self.bus.lock().unwrap();
        let _: Result<(), _> = bus.with_proxy(NAME, PATH, Duration::from_secs(3)).method_call(NAME, "End", ());
    }
}

/// The copy as a source of pictures, for a TV's session or a preview.
pub struct Copy {
    screen: Screen,
    /// GNOME ends the share when this closes.
    _bus: Connection,
}

impl Copy {
    /// Asked of GNOME itself, by the window's number: there is no list to
    /// pick the wrong thing from.
    fn of(window: u64, gpu: bool) -> Result<Copy, String> {
        const M: &str = "org.gnome.Mutter.ScreenCast";
        type Props = HashMap<String, Variant<Box<dyn RefArg>>>;
        let refused = |e: dbus::Error| format!("GNOME refused to share the copy: {}", e.message().unwrap_or_default());
        let c = Connection::new_session().map_err(|e| format!("no desktop session bus: {e}"))?;
        let five = Duration::from_secs(5);
        let (session,): (dbus::Path<'static>,) =
            c.with_proxy(M, "/org/gnome/Mutter/ScreenCast", five).method_call(M, "CreateSession", (Props::new(),)).map_err(refused)?;
        let s = c.with_proxy(M, session, five);
        let of = format!("{M}.Session");
        let mut o = Props::new();
        o.insert("window-id".into(), Variant(Box::new(window)));
        // The extension draws the pointer into the copy itself.
        o.insert("cursor-mode".into(), Variant(Box::new(0u32)));
        let (stream,): (dbus::Path<'static>,) = s.method_call(&*of, "RecordWindow", (o,)).map_err(refused)?;
        let node: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
        let n = node.clone();
        c.add_match(MatchRule::new_signal(format!("{M}.Stream"), "PipeWireStreamAdded").with_path(stream), move |(id,): (u32,), _, _| {
            *n.lock().unwrap() = Some(id);
            false
        })
        .map_err(refused)?;
        let _: () = s.method_call(&*of, "Start", ()).map_err(refused)?;
        let end = Instant::now() + five;
        let id = loop {
            if let Some(id) = *node.lock().unwrap() {
                break id;
            }
            if Instant::now() > end {
                return Err("GNOME gave no pictures of the copy".into());
            }
            let _ = c.process(Duration::from_millis(50));
        };
        let screen = Screen::from_node(None, id, gpu)?;
        screen.first_picture(five).ok_or("GNOME sent no picture of the copy")?;
        Ok(Copy { screen, _bus: c })
    }
}

impl Pictures for Copy {
    fn picture(&mut self, _due: Duration, width: usize, height: usize) -> &[u8] {
        self.screen.picture(width, height)
    }

    fn delivered(&self) -> u64 {
        Pictures::delivered(&self.screen)
    }

    fn gpu_picture(&mut self) -> Option<Option<Arc<GpuPicture>>> {
        self.screen.gpu_picture()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// extension.js and this file must speak the same version.
    #[test]
    fn the_versions_tried_are_the_ones_gnome_is_told() {
        let m: serde_json::Value = serde_json::from_str(METADATA).unwrap();
        let told: Vec<&str> = m["shell-version"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(told, TRIED);
    }

    #[test]
    fn the_extension_is_this_version() {
        assert!(EXTENSION.contains(&format!("const VERSION = {VERSION};")));
        assert!(EXTENSION.contains(NAME) && EXTENSION.contains(PATH));
        let m: serde_json::Value = serde_json::from_str(METADATA).unwrap();
        assert_eq!(m["uuid"], UUID);
    }

    #[test]
    fn options_are_as_the_extension_reads_them() {
        let o = Options { hidden: vec!["chat.desktop".into()], look: InPlace::Glass, monitor: None, second: Some(1) };
        assert_eq!(serde_json::to_string(&o).unwrap(), r#"{"hidden":["chat.desktop"],"look":"glass","second":1}"#);
    }
}

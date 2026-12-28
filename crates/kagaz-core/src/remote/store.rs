//! The computers and phones the person added, with every way to reach
//! each, in `<config>/remote.toml`. A remembered device is listed even when
//! it is out of reach, as a remembered printer is. Passwords are never
//! here: they go in the system's password store, when the person says so.

use super::{Speaks, Way};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where a path leads through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    /// An address on a local network (it changes when the router says so).
    Address,
    /// A name the network resolves ("study-laptop.local").
    Name,
    /// The device's address in the person's Tailscale network.
    Tailscale,
    /// Whatever gateway this device has now: a phone sharing its hotspot
    /// is the gateway of everything joined to it, at a random address.
    Gateway,
    /// A paired computer from another network, through its door
    /// (remote/far.rs), at the addresses it last gave (`Device::far`).
    Far,
}

impl PathKind {
    pub fn label(self) -> &'static str {
        match self {
            PathKind::Address => "Local network",
            PathKind::Name => "Name",
            PathKind::Tailscale => "Tailscale",
            PathKind::Gateway => "Its hotspot",
            PathKind::Far => "From afar",
        }
    }

    /// The kind a typed host is: Tailscale's addresses are 100.64.0.0/10
    /// (and its names end in .ts.net), any other address is local.
    pub fn of(host: &str) -> PathKind {
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) if v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64 => PathKind::Tailscale,
            Ok(IpAddr::V6(v6)) if v6.segments()[0] == 0xfd7a && v6.segments()[1] == 0x115c => PathKind::Tailscale,
            Ok(_) => PathKind::Address,
            Err(_) if host.to_ascii_lowercase().trim_end_matches('.').ends_with(".ts.net") => PathKind::Tailscale,
            Err(_) => PathKind::Name,
        }
    }
}

/// One way to reach a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathTo {
    pub kind: PathKind,
    /// The address or name; empty for [`PathKind::Gateway`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// When it last answered (seconds since the epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok: Option<u64>,
}

impl PathTo {
    pub fn new(host: &str) -> PathTo {
        let host = host.trim();
        PathTo {
            kind: PathKind::of(host),
            host: host.to_string(),
            last_ok: None,
        }
    }

    pub fn gateway() -> PathTo {
        PathTo {
            kind: PathKind::Gateway,
            host: String::new(),
            last_ok: None,
        }
    }

    /// "Local network · 192.0.2.20", "Its hotspot".
    pub fn words(&self) -> String {
        if self.host.is_empty() {
            self.kind.label().to_string()
        } else {
            format!("{} · {}", self.kind.label(), self.host)
        }
    }
}

/// What tells a device from another at the same address: a Remote Desktop
/// computer shows a certificate before any sign-in. Windows renews that
/// certificate every few months but keeps the name in it, so the name finds
/// the device again and the fingerprint notices a change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// The name in the certificate (the computer's own name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// SHA-256 of the certificate, in hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<String>,
}

impl Identity {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.certificate.is_none()
    }

    /// Is `seen` this device? The same certificate, or the same name.
    pub fn matches(&self, seen: &Identity) -> bool {
        match (&self.certificate, &seen.certificate) {
            (Some(a), Some(b)) if a == b => return true,
            _ => {}
        }
        match (&self.name, &seen.name) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }
}

/// Where the keys go that this computer normally keeps for itself (Print
/// Screen, the Windows key, Alt + Tab, Ctrl + Alt + Del) while the
/// device's screen is being used. Each press goes to one side only, never
/// both: a screenshot of one screen, a menu on one computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SystemKeys {
    /// To the device in full screen (nothing of this computer shows
    /// then); to this computer in a window.
    #[default]
    FullScreen,
    /// To the device whenever Kagaz is in front with the pointer on it.
    Window,
    /// To this computer always; the viewer's key menu sends them.
    Never,
}

impl SystemKeys {
    fn is_default(&self) -> bool {
        *self == SystemKeys::default()
    }
}

/// How a device's screen is shown and driven; the defaults are what the
/// person gets without touching anything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Keep the remote's own screen size and scale the picture, instead of
    /// asking the device to redraw at the viewer's size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_size: bool,
    /// One monitor (counted from 1); none for all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<u32>,
    /// 0 (sharpest) to 10 (smoothest); none lets Kagaz follow the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<u8>,
    /// The device has its mouse buttons swapped: send the other button, so
    /// a left click here is a left click there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub swapped_buttons: bool,
    /// Do not play the device's sound here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    /// Remote Desktop's older picture (changed areas as plain bitmaps)
    /// instead of the newer one (H.264 and its companions, each frame
    /// acknowledged): for a computer whose picture comes out wrong.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub older_picture: bool,
    /// Where this computer's own keys go during a session.
    #[serde(default, skip_serializing_if = "SystemKeys::is_default")]
    pub system_keys: SystemKeys,
    /// How files sent from here reach a Remote Desktop computer: "ask"
    /// (the computer asks where to save them; none means this), "open"
    /// (a folder with them opens there), "clipboard" (pasted there),
    /// "ssh" (copied over SSH into `ssh_folder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_files: Option<String>,
    /// The folder there that files sent over SSH go into (Downloads
    /// unless said).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_folder: Option<String>,
    /// A folder of this computer shown to it as a drive in every session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_folder: Option<String>,
    /// Where files from it go here, when they come other than by a drop
    /// on a folder (its drop zone, say): "ask" (where, each time; none
    /// means this), "downloads", "folder" (`receive_folder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_files: Option<String>,
    /// The folder files from it go into, for "folder".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_folder: Option<String>,
    /// Kagaz turned on the computer's own settings for drawing and
    /// encoding its Remote Desktop screen with its graphics chip (and
    /// can put back what was there before).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub graphics_chip: bool,
    /// Its session's window as it was last closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSize>,
}

/// A session's window: its size in points (not maximised), and whether it
/// was maximised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
}

/// These are user-selected connection profiles, never inferred from a port.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RdpMode {
    #[default]
    Standard,
    DesktopSharing,
    RemoteLogin,
}

impl RdpMode {
    fn is_standard(&self) -> bool { *self == Self::Standard }
    pub fn port(self) -> u16 {
        if self == Self::DesktopSharing { 3390 } else { 3389 }
    }
    fn key(self) -> &'static str {
        match self { Self::Standard => "standard", Self::DesktopSharing => "desktop-sharing", Self::RemoteLogin => "remote-login" }
    }
}

/// No password is kept here: each service has its own OS-vault key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RdpConnection {
    pub mode: RdpMode,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
    #[serde(default, skip_serializing_if = "Identity::is_empty")]
    pub identity: Identity,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Kagaz's own id for it (random; the device knows nothing of it).
    pub id: String,
    /// The name the person gave it ("Study laptop").
    pub name: String,
    /// "computer", "laptop" or "phone": which picture it gets.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shape: String,
    /// What it runs, when known ("windows", "linux", "android", "macos").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(default)]
    pub ways: Vec<Way>,
    #[serde(default, skip_serializing_if = "RdpMode::is_standard")]
    pub rdp_mode: RdpMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_legacy_port: Option<u16>,
    /// Other modes/ports retain their account metadata when the live
    /// fields below switch. Legacy devices keep their original fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rdp_connections: Vec<RdpConnection>,
    #[serde(default)]
    pub paths: Vec<PathTo>,
    #[serde(default, skip_serializing_if = "Identity::is_empty")]
    pub identity: Identity,
    /// The account to sign in with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Keep the password in the system's password store once one is given
    /// (the store is the window's affair; nothing of it is in this list).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
    #[serde(default, skip_serializing_if = "settings_default")]
    pub settings: Settings,
    /// When it last answered, and over which path ("Tailscale").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_path: Option<String>,
    /// Paired with Kagaz on it (remote/link.rs): it shares its screen, and
    /// this device signs in with its id there (`user`) and the secret
    /// made at pairing, kept apart from this list (`secrets_path`) so
    /// that the list can be shown anywhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paired: bool,
    /// Where a paired computer said it can be reached from afar, the last
    /// time it was asked (none while it has From anywhere off; it may
    /// know none and post them in the address book later).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub far: Vec<String>,
}

/// Where the secrets of paired computers are kept: next to the list,
/// readable by this account only.
pub fn secrets_path(list: &Path) -> PathBuf {
    list.with_file_name("remote-secrets.toml")
}

#[derive(Default, Serialize, Deserialize)]
struct Secrets {
    #[serde(default)]
    secrets: std::collections::BTreeMap<String, String>,
}

fn read_secrets(list: &Path) -> Secrets {
    std::fs::read_to_string(secrets_path(list)).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

fn write_secrets(list: &Path, secrets: &Secrets) -> Result<(), StoreError> {
    let path = secrets_path(list);
    let text = toml::to_string(secrets).map_err(|e| StoreError::Parse(e.to_string(), path.clone()))?;
    let part = path.with_extension("toml.new");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| StoreError::Io { path: path.clone(), source: e })?;
    }
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut f = options.open(&part).map_err(|e| StoreError::Io { path: part.clone(), source: e })?;
        f.write_all(text.as_bytes()).map_err(|e| StoreError::Io { path: part.clone(), source: e })?;
    }
    std::fs::rename(&part, &path).map_err(|e| StoreError::Io { path: path.clone(), source: e })
}

/// The secret a paired computer knows this device by.
pub fn link_secret(list: &Path, id: &str) -> Option<String> {
    read_secrets(list).secrets.get(id).cloned()
}

pub fn keep_link_secret(list: &Path, id: &str, secret: &str) -> Result<(), StoreError> {
    let mut all = read_secrets(list);
    all.secrets.insert(id.to_string(), secret.to_string());
    write_secrets(list, &all)
}

pub fn forget_link_secret(list: &Path, id: &str) {
    let mut all = read_secrets(list);
    if all.secrets.remove(id).is_some() {
        let _ = write_secrets(list, &all);
    }
}

/// How long a computer running Kagaz may take to let a device in: the
/// person there is asked, and has 30 seconds to answer.
pub const ASKING_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

fn settings_default(s: &Settings) -> bool {
    *s == Settings::default()
}

impl Device {
    /// Windows helpers are never launched against an explicit Ubuntu service.
    pub fn windows_rdp_helpers(&self) -> bool {
        !self.paired && self.rdp_mode == RdpMode::Standard && (self.system.is_empty() || self.system == "windows")
    }

    pub fn rdp_connection(&self) -> Option<RdpConnection> {
        let way = self.way(Speaks::Rdp)?;
        Some(RdpConnection { mode: self.rdp_mode, port: way.port, user: self.user.clone(), remember: self.remember, identity: self.identity.clone() })
    }

    pub fn password_key_for(&self, mode: RdpMode, port: u16) -> String {
        let legacy = self.rdp_legacy_port.unwrap_or_else(|| self.way(Speaks::Rdp).map_or(3389, |w| w.port));
        if self.paired || (mode == RdpMode::Standard && port == legacy) {
            self.id.clone()
        } else {
            format!("{}:rdp:{}:{port}", self.id, mode.key())
        }
    }

    pub fn password_key(&self) -> String {
        self.password_key_for(self.rdp_mode, self.way(Speaks::Rdp).map_or(3389, |w| w.port))
    }

    pub fn same_rdp_connection(&self, other: &Device) -> bool {
        self.rdp_mode == other.rdp_mode && self.way(Speaks::Rdp) == other.way(Speaks::Rdp)
    }

    pub fn set_rdp_mode(&mut self, mode: RdpMode, port: Option<u16>) -> Result<(), StoreError> {
        let previous = self.rdp_connection().filter(|_| !self.paired).ok_or(StoreError::RdpUnavailable)?;
        if port == Some(0) { return Err(StoreError::InvalidPort); }
        if mode == previous.mode && port.is_none_or(|p| p == previous.port) { return Ok(()); }
        self.rdp_legacy_port.get_or_insert(previous.port);
        self.rdp_connections.retain(|p| p.mode != previous.mode || p.port != previous.port);
        self.rdp_connections.push(previous);
        let saved = self.rdp_connections.iter().rev().find(|p| p.mode == mode && port.is_none_or(|v| p.port == v)).cloned();
        let next = saved.unwrap_or_else(|| RdpConnection { mode, port: port.unwrap_or_else(|| mode.port()), user: None, remember: false, identity: Identity::default() });
        self.rdp_mode = next.mode;
        self.user = next.user;
        self.remember = next.remember;
        self.identity = next.identity;
        self.ways.retain(|w| w.speaks != Speaks::Rdp);
        self.ways.insert(0, Way { speaks: Speaks::Rdp, port: next.port });
        Ok(())
    }

    /// A result from an older attempt updates that profile, even when
    /// another window has since chosen a different mode or port.
    pub fn update_rdp_connection(&mut self, snapshot: &Device, update: impl FnOnce(&mut RdpConnection)) {
        let Some(mut state) = snapshot.rdp_connection() else { return };
        if self.same_rdp_connection(snapshot) {
            state = self.rdp_connection().expect("same RDP connection");
            update(&mut state);
            self.user = state.user;
            self.remember = state.remember;
            self.identity = state.identity;
        } else {
            if let Some(saved) = self.rdp_connections.iter_mut().find(|p| p.mode == state.mode && p.port == state.port) {
                update(saved);
            }
        }
    }

    /// The password to sign in with, from what the person typed: for a
    /// computer running Kagaz, that is its PIN (empty asks the person
    /// there), joined to the secret made at pairing.
    pub fn password_from(&self, list: &Path, typed: Option<String>) -> Option<String> {
        match (self.paired, typed) {
            (true, Some(pin)) => link_secret(list, &self.id).map(|secret| super::link::password(&secret, &pin)),
            (_, typed) => typed,
        }
    }

    /// How long to wait for it to let this device in.
    pub fn sign_in_wait(&self, usual: std::time::Duration) -> std::time::Duration {
        if self.paired {
            usual.max(ASKING_WAIT)
        } else {
            usual
        }
    }

    /// The way in that shows its screen: Remote Desktop before VNC.
    pub fn screen_way(&self) -> Option<Way> {
        [Speaks::Rdp, Speaks::Vnc]
            .iter()
            .find_map(|s| self.ways.iter().find(|w| w.speaks == *s).copied())
    }

    pub fn way(&self, speaks: Speaks) -> Option<Way> {
        self.ways.iter().find(|w| w.speaks == speaks).copied()
    }
}

/// What holds for every session's window, whichever device it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Windows {
    /// Closing Kagaz's main window leaves the sessions' windows open (and
    /// Kagaz running behind them) instead of ending every session after
    /// a question.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_open: bool,
    /// A call at the door shows in a session's window too, with Answer
    /// and Decline.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub ring: bool,
    /// The last session's window closed, whichever device: how a device's
    /// first window opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<WindowSize>,
}

fn yes() -> bool {
    true
}

impl Default for Windows {
    fn default() -> Self {
        Windows { keep_open: false, ring: true, last: None }
    }
}

impl Windows {
    fn is_default(&self) -> bool {
        *self == Windows::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Devices {
    #[serde(default)]
    pub devices: Vec<Device>,
    /// The sessions' windows, for all devices.
    #[serde(default, skip_serializing_if = "Windows::is_default")]
    pub windows: Windows,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("connection modes are available for unpaired RDP devices only")]
    RdpUnavailable,
    #[error("the RDP port must be between 1 and 65535")]
    InvalidPort,
    #[error("cannot read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not a valid device list: {0}", path = .1.display())]
    Parse(String, PathBuf),
    #[error("no computer or phone called \"{0}\"")]
    NoSuchDevice(String),
    #[error("\"{0}\" fits more than one device: {1}")]
    Ambiguous(String, String),
    #[error("a device's name cannot be empty")]
    EmptyName,
    #[error("an address or a name is needed to reach the device")]
    NoPath,
    #[error("that is the device's only way to reach it; add another first, or forget the device")]
    LastPath,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Devices {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("remote.toml")
    }

    pub fn load(path: &Path) -> Result<Devices, StoreError> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let mut list: Devices = toml::from_str(&text).map_err(|e| StoreError::Parse(e.to_string(), path.to_path_buf()))?;
                for d in &mut list.devices {
                    if d.password_key() != d.id {
                        if let Some(p) = d.rdp_connections.iter().find(|p| p.mode == d.rdp_mode && Some(p.port) == d.way(Speaks::Rdp).map(|w| w.port)) {
                            d.remember = p.remember;
                        }
                    }
                }
                Ok(list)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Devices::default()),
            Err(source) => Err(StoreError::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let mut stored = self.clone();
        for d in &mut stored.devices {
            if d.password_key() != d.id {
                if let Some(current) = d.rdp_connection() {
                    d.rdp_connections.retain(|p| p.mode != current.mode || p.port != current.port);
                    d.rdp_connections.push(current);
                }
                // Older apps do not understand the profiles and use the
                // legacy vault key. Never let them auto-send its password
                // to the currently selected custom endpoint.
                d.remember = false;
            }
        }
        let text = toml::to_string_pretty(&stored).map_err(|e| StoreError::Parse(e.to_string(), path.to_path_buf()))?;
        std::fs::write(path, text).map_err(io)
    }

    /// Load, change, save in one go, on the list as it is on disk now, so
    /// a long job (a look around the network) cannot undo a rename made
    /// meanwhile. Returns what `change` returned and the list as saved.
    pub fn update<T>(
        path: &Path,
        change: impl FnOnce(&mut Devices) -> Result<T, StoreError>,
    ) -> Result<(T, Devices), StoreError> {
        let mut devices = Devices::load(path)?;
        let out = change(&mut devices)?;
        devices.save(path)?;
        Ok((out, devices))
    }

    /// The device `which` means: its id, its exact name, or the start of
    /// its name, whichever fits one device (names without regard to case).
    pub fn find(&self, which: &str) -> Result<&Device, StoreError> {
        let want = which.trim().to_lowercase();
        if let Some(d) = self.devices.iter().find(|d| d.id == which) {
            return Ok(d);
        }
        if let Some(d) = self.devices.iter().find(|d| d.name.to_lowercase() == want) {
            return Ok(d);
        }
        let fits: Vec<&Device> = self
            .devices
            .iter()
            .filter(|d| !want.is_empty() && d.name.to_lowercase().starts_with(&want))
            .collect();
        match fits.as_slice() {
            [one] => Ok(one),
            [] => Err(StoreError::NoSuchDevice(which.to_string())),
            many => Err(StoreError::Ambiguous(
                which.to_string(),
                many.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", "),
            )),
        }
    }

    fn find_mut(&mut self, which: &str) -> Result<&mut Device, StoreError> {
        let id = self.find(which)?.id.clone();
        Ok(self.devices.iter_mut().find(|d| d.id == id).expect("just found"))
    }

    /// Remember a device; returns its id. A name already taken gets a
    /// number after it, so two can always be told apart.
    pub fn add(&mut self, mut device: Device) -> Result<String, StoreError> {
        let name = device.name.trim().to_string();
        if name.is_empty() {
            return Err(StoreError::EmptyName);
        }
        if device.paths.is_empty() {
            return Err(StoreError::NoPath);
        }
        device.name = self.free_name(&name, None);
        if device.id.is_empty() {
            device.id = uuid::Uuid::new_v4().simple().to_string();
        }
        if device.shape.is_empty() {
            device.shape = if device.system == "android" || device.system == "ios" {
                "phone"
            } else {
                "computer"
            }
            .to_string();
        }
        let id = device.id.clone();
        self.devices.push(device);
        Ok(id)
    }

    fn free_name(&self, name: &str, except: Option<&str>) -> String {
        let taken = |n: &str| {
            self.devices
                .iter()
                .any(|d| Some(d.id.as_str()) != except && d.name.eq_ignore_ascii_case(n))
        };
        if !taken(name) {
            return name.to_string();
        }
        (2..)
            .map(|i| format!("{name} {i}"))
            .find(|n| !taken(n))
            .expect("some number is free")
    }

    pub fn forget(&mut self, which: &str) -> Result<Device, StoreError> {
        let id = self.find(which)?.id.clone();
        let at = self.devices.iter().position(|d| d.id == id).expect("just found");
        Ok(self.devices.remove(at))
    }

    pub fn rename(&mut self, which: &str, name: &str) -> Result<(), StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::EmptyName);
        }
        let id = self.find(which)?.id.clone();
        let name = self.free_name(name, Some(&id));
        self.find_mut(&id)?.name = name;
        Ok(())
    }

    /// One more way to reach a device (nothing happens when it is already
    /// there).
    pub fn add_path(&mut self, which: &str, path: PathTo) -> Result<(), StoreError> {
        if path.kind != PathKind::Gateway && path.host.is_empty() {
            return Err(StoreError::NoPath);
        }
        let d = self.find_mut(which)?;
        if !d.paths.iter().any(|p| p.kind == path.kind && p.host.eq_ignore_ascii_case(&path.host)) {
            d.paths.push(path);
        }
        Ok(())
    }

    pub fn remove_path(&mut self, which: &str, host: &str) -> Result<(), StoreError> {
        let d = self.find_mut(which)?;
        if d.paths.len() <= 1 {
            return Err(StoreError::LastPath);
        }
        let gateway = host.is_empty() || host.eq_ignore_ascii_case("hotspot");
        d.paths
            .retain(|p| !(p.host.eq_ignore_ascii_case(host) || (gateway && p.kind == PathKind::Gateway)));
        Ok(())
    }

    /// Ways it was found to take since it was added (Remote Desktop turned on
    /// on a computer that took only SSH): added after the ones it had.
    pub fn note_ways(&mut self, id: &str, found: &[Way]) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            for w in found {
                if !d.ways.iter().any(|x| x.speaks == w.speaks) {
                    d.ways.push(*w);
                }
            }
        }
    }

    /// A path answered: when, and through what.
    /// What a paired computer said of reaching it from afar: kept, with a
    /// path for it while it has From anywhere on, none while off.
    pub fn note_far(&mut self, id: &str, on: bool, addresses: Vec<String>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            let has = d.paths.iter().any(|p| p.kind == PathKind::Far);
            if !on {
                d.paths.retain(|p| p.kind != PathKind::Far);
            } else if !has {
                d.paths.push(PathTo { kind: PathKind::Far, host: String::new(), last_ok: None });
            }
            d.far = addresses;
        }
    }

    pub fn note_reached(&mut self, id: &str, path: usize, at: u64) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            d.last_seen = Some(at);
            if let Some(p) = d.paths.get_mut(path) {
                p.last_ok = Some(at);
                d.last_path = Some(p.kind.label().to_string());
            }
        }
    }

    /// The device was found again at a new local address: that address
    /// takes the place of the local addresses that no longer answer.
    pub fn note_moved(&mut self, id: &str, host: &str, at: u64) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            d.paths.retain(|p| p.kind != PathKind::Address);
            d.paths.insert(
                0,
                PathTo {
                    kind: PathKind::Address,
                    host: host.to_string(),
                    last_ok: Some(at),
                },
            );
            d.last_seen = Some(at);
            d.last_path = Some(PathKind::Address.label().to_string());
        }
    }

    /// What the device showed of itself; `true` when it had another
    /// certificate before (worth telling the person).
    pub fn note_identity(&mut self, id: &str, seen: &Identity) -> bool {
        let Some(d) = self.devices.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        if seen.is_empty() {
            return false;
        }
        let changed = matches!((&d.identity.certificate, &seen.certificate), (Some(a), Some(b)) if a != b);
        // Another certificate than the one remembered is not taken on
        // here: the person is asked when they connect (`trust_identity`).
        if !changed {
            d.identity = seen.clone();
        }
        changed
    }

    /// The person accepted the certificate the device shows now.
    pub fn trust_identity(&mut self, id: &str, seen: &Identity) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            if !seen.is_empty() {
                d.identity = seen.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ubuntu_modes_keep_accounts_certificates_and_vault_keys_separate() {
        let mut d = laptop(); d.id = "example-device".into(); d.user = Some("standard-user".into()); d.remember = true;
        d.identity.certificate = Some("standard-cert".into());
        let legacy_key = d.password_key();
        d.set_rdp_mode(RdpMode::DesktopSharing, None).unwrap();
        assert_eq!(d.way(Speaks::Rdp).unwrap().port, 3390);
        assert_eq!(d.user, None); assert!(!d.remember); assert!(d.identity.is_empty());
        let sharing_key = d.password_key(); assert_ne!(sharing_key, legacy_key);
        d.user = Some("sharing-user".into()); d.remember = true; d.identity.certificate = Some("sharing-cert".into());
        d.set_rdp_mode(RdpMode::RemoteLogin, None).unwrap();
        assert_eq!(d.way(Speaks::Rdp).unwrap().port, 3389);
        let login_key = d.password_key(); assert_ne!(login_key, legacy_key); assert_ne!(login_key, sharing_key);
        assert_eq!(d.user, None); assert!(!d.remember); assert!(d.identity.is_empty());
        d.user = Some("login-user".into()); d.identity.certificate = Some("login-cert".into());
        d.set_rdp_mode(RdpMode::DesktopSharing, None).unwrap();
        assert_eq!(d.password_key(), sharing_key); assert_eq!(d.user.as_deref(), Some("sharing-user"));
        assert_eq!(d.identity.certificate.as_deref(), Some("sharing-cert")); assert!(d.remember);
        d.set_rdp_mode(RdpMode::Standard, None).unwrap();
        assert_eq!(d.password_key(), legacy_key); assert_eq!(d.user.as_deref(), Some("standard-user"));
        assert_eq!(d.identity.certificate.as_deref(), Some("standard-cert")); assert!(d.remember);
    }

    #[test]
    fn custom_rdp_ports_have_separate_credentials_and_can_be_restored() {
        let mut d = laptop(); d.id = "example-device".into(); d.user = Some("original-user".into()); d.remember = true;
        let key = d.password_key();
        d.set_rdp_mode(RdpMode::Standard, Some(4400)).unwrap();
        assert_ne!(d.password_key(), key); assert_eq!(d.user, None); assert!(!d.remember);
        d.user = Some("other-service-user".into());
        d.set_rdp_mode(RdpMode::Standard, Some(3389)).unwrap();
        assert_eq!(d.password_key(), key); assert_eq!(d.user.as_deref(), Some("original-user"));
        assert!(d.set_rdp_mode(RdpMode::RemoteLogin, Some(0)).is_err());
        assert_eq!(d.way(Speaks::Rdp).unwrap().port, 3389);
    }

    #[test]
    fn a_late_connection_result_cannot_update_the_other_mode() {
        let mut d = laptop();d.id = "example-device".into();d.user = Some("first-user".into());
        let connecting = d.clone();
        d.set_rdp_mode(RdpMode::DesktopSharing, None).unwrap();
        d.user = Some("sharing-user".into());
        d.update_rdp_connection(&connecting, |p| {p.user = Some("accepted-standard-user".into());p.remember = true;});
        assert_eq!(d.user.as_deref(), Some("sharing-user"));assert!(!d.remember);
        d.set_rdp_mode(RdpMode::Standard, None).unwrap();
        assert_eq!(d.user.as_deref(), Some("accepted-standard-user"));assert!(d.remember);
    }

    #[test]
    fn paired_devices_cannot_be_switched_to_an_ubuntu_profile() {
        let mut d = laptop();d.paired = true;let before = d.clone();
        assert!(d.set_rdp_mode(RdpMode::DesktopSharing, None).is_err());assert_eq!(d,before);
    }

    #[test]
    fn profile_roundtrip_does_not_enable_the_legacy_vault_key_for_older_apps() {
        let path = std::env::temp_dir().join(format!("kagaz-rdp-profiles-{}.toml", std::process::id()));
        let mut d = laptop();d.set_rdp_mode(RdpMode::RemoteLogin,None).unwrap();
        d.user = Some("login-user".into());d.remember = true;
        let list = Devices { devices: vec![d], ..Default::default() };
        list.save(&path).unwrap();
        let raw: Devices = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!raw.devices[0].remember);
        let restored = Devices::load(&path).unwrap();
        assert!(restored.devices[0].remember);assert_eq!(restored.devices[0].user.as_deref(),Some("login-user"));
        assert_eq!(restored.devices[0].rdp_mode,RdpMode::RemoteLogin);
        std::fs::remove_file(path).unwrap();
    }

    fn laptop() -> Device {
        Device {
            name: "Study laptop".into(),
            system: "windows".into(),
            ways: vec![Way::new(Speaks::Rdp)],
            paths: vec![PathTo::new("192.0.2.20"), PathTo::new("100.64.0.7")],
            ..Default::default()
        }
    }

    #[test]
    fn a_typed_host_knows_its_kind() {
        assert_eq!(PathKind::of("192.0.2.20"), PathKind::Address);
        assert_eq!(PathKind::of("100.64.0.7"), PathKind::Tailscale);
        assert_eq!(PathKind::of("100.127.255.254"), PathKind::Tailscale);
        assert_eq!(PathKind::of("100.128.0.1"), PathKind::Address);
        assert_eq!(PathKind::of("study-laptop.local"), PathKind::Name);
        assert_eq!(PathKind::of("study-laptop.example.ts.net"), PathKind::Tailscale);
        assert_eq!(PathKind::of("fd7a:115c:a1e0::7"), PathKind::Tailscale);
    }

    #[test]
    fn devices_are_found_by_id_name_or_its_start() {
        let mut all = Devices::default();
        let id = all.add(laptop()).unwrap();
        all.add(Device {
            name: "Study phone".into(),
            system: "android".into(),
            paths: vec![PathTo::gateway()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(all.find(&id).unwrap().name, "Study laptop");
        assert_eq!(all.find("study LAPTOP").unwrap().id, id);
        assert_eq!(all.find("study l").unwrap().id, id);
        assert!(matches!(all.find("study"), Err(StoreError::Ambiguous(..))));
        assert!(matches!(all.find("kitchen"), Err(StoreError::NoSuchDevice(_))));
        assert_eq!(all.find("study phone").unwrap().shape, "phone");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let mut all = Devices::default();
        all.add(laptop()).unwrap();
        let second = all.add(laptop()).unwrap();
        assert_eq!(all.find(&second).unwrap().name, "Study laptop 2");
        // Renaming a device to its own name leaves it alone.
        all.rename(&second, "study laptop 2").unwrap();
        assert_eq!(all.find(&second).unwrap().name, "study laptop 2");
    }

    #[test]
    fn a_device_needs_a_name_and_a_path() {
        let mut all = Devices::default();
        assert!(matches!(
            all.add(Device { name: " ".into(), ..laptop() }),
            Err(StoreError::EmptyName)
        ));
        assert!(matches!(
            all.add(Device { paths: vec![], ..laptop() }),
            Err(StoreError::NoPath)
        ));
    }

    #[test]
    fn paths_come_and_go_but_never_all() {
        let mut all = Devices::default();
        let id = all.add(laptop()).unwrap();
        all.add_path(&id, PathTo::new("study-laptop.local")).unwrap();
        all.add_path(&id, PathTo::new("STUDY-LAPTOP.local")).unwrap();
        assert_eq!(all.find(&id).unwrap().paths.len(), 3);
        all.remove_path(&id, "192.0.2.20").unwrap();
        all.remove_path(&id, "100.64.0.7").unwrap();
        assert!(matches!(all.remove_path(&id, "study-laptop.local"), Err(StoreError::LastPath)));
    }

    #[test]
    fn a_new_local_address_replaces_the_old_ones() {
        let mut all = Devices::default();
        let id = all.add(laptop()).unwrap();
        all.note_moved(&id, "192.0.2.57", 1000);
        let d = all.find(&id).unwrap();
        let hosts: Vec<&str> = d.paths.iter().map(|p| p.host.as_str()).collect();
        assert_eq!(hosts, ["192.0.2.57", "100.64.0.7"]);
        assert_eq!(d.last_path.as_deref(), Some("Local network"));
    }

    #[test]
    fn identity_matches_by_certificate_or_name_and_notices_a_change() {
        let first = Identity {
            name: Some("STUDY-LAPTOP".into()),
            certificate: Some("aa".into()),
        };
        let renewed = Identity {
            name: Some("study-laptop".into()),
            certificate: Some("bb".into()),
        };
        let other = Identity {
            name: Some("OFFICE".into()),
            certificate: Some("cc".into()),
        };
        assert!(first.matches(&renewed));
        assert!(!first.matches(&other));
        let mut all = Devices::default();
        let id = all.add(laptop()).unwrap();
        assert!(!all.note_identity(&id, &first));
        // Another certificate is noticed every time and not taken on...
        assert!(all.note_identity(&id, &renewed));
        assert!(all.note_identity(&id, &renewed));
        assert_eq!(all.devices[0].identity, first);
        // ...until the person says so.
        all.trust_identity(&id, &renewed);
        assert_eq!(all.devices[0].identity, renewed);
        assert!(!all.note_identity(&id, &renewed));
    }

    #[test]
    fn a_custom_standard_port_also_blocks_legacy_password_autofill() {
        let dir = std::env::temp_dir().join(format!("kagaz-profile-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("remote.toml");
        let mut d = laptop();
        d.set_rdp_mode(RdpMode::Standard, Some(4444)).unwrap();
        d.remember = true;
        let mut all = Devices::default();
        all.devices.push(d);
        all.save(&path).unwrap();
        let raw: Devices = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!raw.devices[0].remember);
        let mut restored = Devices::load(&path).unwrap().devices.remove(0);
        assert!(restored.remember);
        assert_ne!(restored.password_key(), restored.id);
        restored.set_rdp_mode(RdpMode::Standard, Some(3389)).unwrap();
        assert_eq!(restored.password_key(), restored.id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_list_survives_a_round_trip_and_stays_short() {
        let dir = std::env::temp_dir().join(format!("kagaz-remote-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("remote.toml");
        let ((), saved) = Devices::update(&path, |d| d.add(laptop()).map(|_| ())).unwrap();
        assert_eq!(Devices::load(&path).unwrap(), saved);
        let text = std::fs::read_to_string(&path).unwrap();
        // Defaults are not written out.
        assert!(!text.contains("settings"), "{text}");
        assert!(!text.contains("remember"), "{text}");
        // A choice that is not the default is, in words the page shares.
        let (_, saved) = Devices::update(&path, |d| {
            d.devices[0].settings.system_keys = SystemKeys::Window;
            Ok(())
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("system_keys = \"window\""), "{text}");
        assert_eq!(Devices::load(&path).unwrap(), saved);
        let from_page: Settings = serde_json::from_str(r#"{"system_keys":"full-screen"}"#).unwrap();
        assert_eq!(from_page, Settings::default());
        // What holds for every session's window: said only when changed.
        assert!(!text.contains("[windows]"), "{text}");
        assert!(saved.windows.ring && !saved.windows.keep_open);
        let (_, saved) = Devices::update(&path, |d| {
            d.windows = Windows { keep_open: true, ring: false, last: None };
            Ok(())
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[windows]") && text.contains("keep_open = true") && text.contains("ring = false"), "{text}");
        assert_eq!(Devices::load(&path).unwrap(), saved);
        assert_eq!(serde_json::from_str::<Windows>("{}").unwrap(), Windows::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

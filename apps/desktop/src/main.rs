//! The Kagaz window: a thin layer over kagaz-core. Every command here has a
//! CLI twin; the window never does anything the command line cannot.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kagaz_core::output::{self, Format, OutputOptions};
use kagaz_core::scan::{ColorMode, ScanRequest};
use kagaz_core::{explain, open_ports, Device, DiscoverOptions, Explanation, Host};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

mod bench;
mod attempt;
mod bluetooth;
mod calls;
mod doorbell;
mod fans;
#[cfg(target_os = "android")]
mod hearing;
mod lan;
mod lights;
mod alexa;
mod wipro_credentials;
mod media;
mod onetouch;
mod otqr;
#[cfg(mobile)]
mod mobile;
mod places;
mod printers;
mod printing;
mod purifiers;
mod remote;
mod remote_vault;
mod remote_view;
#[cfg(target_os = "linux")]
mod remote_helper;
mod remote_windows;
#[cfg(not(mobile))]
mod share;
#[cfg(desktop)]
mod ring_notice;
mod ringtones;
mod prefs;
mod private_share;
mod tv_remote;
mod tvs;
mod tv_session;
#[cfg(not(mobile))]
mod here;
mod saving;
mod xiaomi;

/// Run a blocking core call off the UI thread.
#[cfg(not(mobile))]
fn share_state() -> share::Share {
    share::Share::default()
}
#[cfg(mobile)]
fn share_state() -> () {}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn discover(timeout: u64) -> Result<Vec<Device>, String> {
    blocking(move || {
        kagaz_core::discover(&DiscoverOptions {
            timeout: Duration::from_secs(timeout.clamp(1, 30)),
            ..Default::default()
        })
        .map_err(|e| e.to_string())
    })
    .await
}

/// Everything on this device's networks for Home's "Found on your
/// network": each address, what it calls itself and what it probably is.
#[tauri::command]
async fn nearby_sweep(seconds: f32) -> Result<Vec<kagaz_core::nearby::Host>, String> {
    blocking(move || Ok(kagaz_core::nearby::sweep(Duration::from_secs_f32(seconds.clamp(2.0, 10.0))))).await
}

/// One device from that list asked what it is (Ask it what it is).
#[tauri::command]
async fn nearby_look_closer(host: kagaz_core::nearby::Host) -> Result<kagaz_core::nearby::Closer, String> {
    blocking(move || Ok(kagaz_core::nearby::look_closer(host))).await
}

/// Every port of one device (1 to 65535), each that takes a connection
/// asked what it is (the sheet's Check every port).
#[tauri::command]
async fn nearby_every_port(host: kagaz_core::nearby::Host) -> Result<kagaz_core::nearby::Closer, String> {
    blocking(move || Ok(kagaz_core::nearby::every_port(host))).await
}

/// A device's own web page (its settings), in the system's browser. Only
/// a plain http(s) address.
#[tauri::command]
async fn open_web(app: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.chars().any(|c| c.is_whitespace() || c == '"') {
        return Err("not a web address".into());
    }
    #[cfg(mobile)]
    {
        mobile::open_web(&app, &url)
    }
    #[cfg(desktop)]
    {
        let _ = app;
        let mut cmd = if cfg!(target_os = "windows") {
            std::process::Command::new("explorer")
        } else if cfg!(target_os = "macos") {
            std::process::Command::new("open")
        } else {
            std::process::Command::new("xdg-open")
        };
        cmd.arg(&url)
            .spawn()
            .map(|mut child| drop(std::thread::spawn(move || child.wait())))
            .map_err(|e| e.to_string())
    }
}

#[tauri::command]
async fn explain_device(device: Device) -> Result<Explanation, String> {
    blocking(move || {
        let host = Host::detect();
        let ports = device
            .addresses
            .iter()
            .find(|a| a.is_ipv4())
            .map(|ip| open_ports(*ip, Duration::from_millis(800)))
            .unwrap_or_default();
        Ok(explain(&device, &host, &ports))
    })
    .await
}

#[tauri::command]
async fn scan_capabilities(device: Device) -> Result<kagaz_core::scan::Capabilities, String> {
    blocking(move || kagaz_core::scan::capabilities(&device).map_err(|e| e.to_string())).await
}

#[derive(Debug, Clone, Deserialize)]
struct OutputRequest {
    format: Format,
    color: ColorMode,
    quality: Option<u8>,
    max_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct WrittenFile {
    path: String,
    bytes: u64,
    pages: usize,
    warning: Option<String>,
}

/// Ask where to save a scan; `None` when the person cancels.
#[tauri::command]
async fn choose_save_path(
    app: AppHandle,
    suggested_name: String,
    extension: String,
) -> Result<Option<String>, String> {
    #[cfg(mobile)]
    {
        // No save dialog on a phone: the file is made in the cache and
        // then copied into Downloads/Kagaz.
        let _ = (&app, &extension);
        return mobile::save_path(&suggested_name).map(Some);
    }
    #[allow(unreachable_code)]
    blocking(move || {
        let label = match extension.as_str() {
            "pdf" => "PDF document",
            "jpg" => "JPEG image",
            "png" => "PNG image",
            "mp4" => "MP4 video",
            _ => "File",
        };
        // The dialog opens where the last file of this kind was saved
        // (videos apart from scans and pictures), else in the saving folder.
        let remember = if extension == "mp4" { "last_save_dir_video" } else { "last_save_dir" };
        let start = kagaz_core::paths::setting(remember)
            .map(std::path::PathBuf::from)
            .filter(|d| d.is_dir())
            .unwrap_or_else(saving::dir);
        let picked = app
            .dialog()
            .file()
            .set_file_name(&suggested_name)
            .set_directory(start)
            .add_filter(label, &[extension.as_str()])
            .blocking_save_file();
        if let Some(dir) = picked.as_ref().and_then(|p| p.as_path()).and_then(|p| p.parent()) {
            let _ = kagaz_core::paths::set_setting(remember, Some(&dir.display().to_string()));
        }
        Ok(picked.map(|p| p.to_string()))
    })
    .await
}

/// Scan and write the files; progress arrives on the `scan-progress` event.
#[tauri::command]
async fn scan(
    app: AppHandle,
    device: Device,
    mut request: ScanRequest,
    output: OutputRequest,
    path: String,
) -> Result<Vec<WrittenFile>, String> {
    printing::cancellable(&mut request);
    blocking(move || {
        let pages = kagaz_core::scan::scan(&device, &request, &mut |event| {
            let _ = app.emit("scan-progress", &event);
        })
        .map_err(|e| e.to_string())?;
        write_scan(&app, &pages, &output, path)
    })
    .await
}

/// The largest page a scan may be once opened, in bytes (the window greys
/// out resolutions beyond it).
#[tauri::command]
fn scan_max_bytes() -> u64 {
    kagaz_core::scan::MAX_IMAGE_BYTES
}

/// Write scanned pages as the person chose (PDF, JPEG, PNG; on a phone,
/// then into Downloads/Kagaz).
fn write_scan(
    app: &AppHandle,
    pages: &[kagaz_core::scan::Page],
    output: &OutputRequest,
    path: String,
) -> Result<Vec<WrittenFile>, String> {
    let files = output::encode_files(
        pages,
        &OutputOptions {
            format: output.format,
            color: output.color,
            quality: output.quality,
            max_bytes: output.max_bytes,
        },
    )
    .map_err(|e| e.to_string())?;
    write_encoded(app, files, path)
}

/// Write files already encoded (bench.rs: Compress's) at `path`; on a
/// phone, then into Downloads/Kagaz.
fn write_encoded(
    app: &AppHandle,
    files: Vec<kagaz_core::output::Encoded>,
    path: String,
) -> Result<Vec<WrittenFile>, String> {
    let written = output::write_encoded(files, &PathBuf::from(path)).map_err(|e| e.to_string())?;
    #[cfg(mobile)]
    let written = written
        .into_iter()
        .map(|mut w| {
            w.path = PathBuf::from(mobile::publish(app, &w.path)?);
            Ok(w)
        })
        .collect::<Result<Vec<_>, String>>()?;
    #[cfg(not(mobile))]
    let _ = app;
    Ok(written
        .into_iter()
        .map(|w| WrittenFile {
            path: w.path.display().to_string(),
            bytes: w.bytes,
            pages: w.pages,
            warning: w.warning,
        })
        .collect())
}

/// Show a saved file in the file manager, picked out where it can be; on
/// a phone, its Downloads.
#[tauri::command]
async fn show_in_folder(app: AppHandle, path: String) -> Result<(), String> {
    #[cfg(mobile)]
    {
        #[cfg(target_os = "android")]
        if path.starts_with("content://") { return mobile::show_remote_folder(&app, path); }
        let _ = path;
        mobile::show_downloads(&app)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        blocking(move || reveal(std::path::Path::new(&path))).await
    }
}

/// On a phone: call sound on the loudspeaker (`on`) or the earpiece. A
/// computer has only one way to play it.
#[tauri::command]
fn phone_speaker(app: AppHandle, on: bool) -> Result<(), String> {
    #[cfg(mobile)]
    {
        mobile::loudspeaker(&app, on)
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, on);
        Ok(())
    }
}

/// On a phone: a doorbell call takes the phone's call audio (`on`) or
/// gives it back. A computer shares its microphone freely.
#[tauri::command]
fn phone_call_audio(app: AppHandle, on: bool) -> Result<(), String> {
    #[cfg(mobile)]
    {
        mobile::call_audio(&app, on)
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, on);
        Ok(())
    }
}

/// On Android: the call's microphone recorded by Kagaz itself, from both
/// of the phone's microphones (CallMic.kt), muted or not. False elsewhere,
/// and when it cannot: the page then records it.
#[tauri::command]
fn phone_call_mic(app: AppHandle, on: bool, muted: bool) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        mobile::call_mic(&app, on, muted)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, on, muted);
        Ok(false)
    }
}

/// On a phone: whether doorbell calls ring in Do Not Disturb; none on a
/// computer, which has no such switch for Kagaz.
#[tauri::command]
fn ring_in_dnd(app: AppHandle) -> Result<Option<bool>, String> {
    #[cfg(mobile)]
    {
        mobile::ring_in_dnd(&app).map(Some)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(None)
    }
}

/// On a phone: whether doorbell rings can show at all (Kagaz's
/// notifications on, and the calls' own kind not off); none on a computer.
/// Off, a ring comes in unseen, so the doorbell page warns.
#[tauri::command]
fn rings_shown(app: AppHandle) -> Result<Option<bool>, String> {
    #[cfg(mobile)]
    {
        mobile::rings_shown(&app).map(Some)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(None)
    }
}

/// Android's doorbell alert checklist; permission changes are user initiated.
#[tauri::command]
fn doorbell_alerts(app: AppHandle, action: String) -> Result<Option<serde_json::Value>, String> {
    #[cfg(target_os = "android")]
    {
        mobile::doorbell_alerts(&app, action).map(Some)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, action);
        Ok(None)
    }
}

/// On a phone: open the system page where that switch is.
#[tauri::command]
fn ring_dnd_settings(app: AppHandle) -> Result<(), String> {
    #[cfg(mobile)]
    {
        mobile::ring_settings(&app)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("only on a phone".into())
    }
}

#[cfg(desktop)]
fn reveal(path: &std::path::Path) -> Result<(), String> {
    use std::process::Command;
    // Wait for it in the background, so it leaves nothing behind.
    let open = |c: &mut Command| {
        c.spawn().map(|mut child| drop(std::thread::spawn(move || child.wait()))).map_err(|e| e.to_string())
    };
    #[cfg(target_os = "linux")]
    {
        // Files, Dolphin and the like pick the file out (FileManager1);
        // else its folder opens.
        let uri = format!("['{}']", file_uri(path));
        let picked = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.FileManager1"])
            .args(["--object-path", "/org/freedesktop/FileManager1"])
            .args(["--method", "org.freedesktop.FileManager1.ShowItems", &uri, ""])
            .output()
            .is_ok_and(|o| o.status.success());
        if picked {
            return Ok(());
        }
        open(Command::new("xdg-open").arg(path.parent().ok_or("the file has no folder")?))
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        open(Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())))
    }
    #[cfg(target_os = "macos")]
    {
        open(Command::new("open").arg("-R").arg(path))
    }
}

/// Open a folder in the file manager.
#[cfg(desktop)]
fn open_folder(dir: &std::path::Path) -> Result<(), String> {
    use std::process::Command;
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(dir)
        .spawn()
        .map(|mut child| drop(std::thread::spawn(move || child.wait())))
        .map_err(|e| e.to_string())
}

/// A file's address (file:///...), every byte but plain ones escaped.
#[cfg(target_os = "linux")]
fn file_uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

#[derive(Debug, Clone, Deserialize)]
struct ButtonChange {
    action: String,
    resolution: u32,
    size: String,
    duplex: bool,
}

/// The Brother Scan-button settings on this computer, when the tool is installed.
#[tauri::command]
fn button_settings() -> Option<Vec<kagaz_core::scan::button_settings::ActionSettings>> {
    use kagaz_core::scan::button_settings as bs;
    bs::available().then(bs::get_all)
}

#[tauri::command]
fn button_settings_set(
    change: ButtonChange,
) -> Result<Vec<kagaz_core::scan::button_settings::ActionSettings>, String> {
    use kagaz_core::scan::button_settings as bs;
    bs::set(
        &change.action,
        change.resolution,
        change.duplex,
        &change.size,
    )
    .map_err(|e| e.to_string())?;
    Ok(bs::get_all())
}

#[tauri::command]
fn button_settings_reset(
    action: String,
) -> Result<Vec<kagaz_core::scan::button_settings::ActionSettings>, String> {
    use kagaz_core::scan::button_settings as bs;
    bs::reset(&action).map_err(|e| e.to_string())?;
    Ok(bs::get_all())
}

/// The camera engine, kept alive for the window's lifetime once started.
struct CameraState {
    engine: std::sync::Mutex<Option<CameraEngine>>,
    /// Cameras with a download in progress (a camera serves one at a time).
    downloading: std::sync::Mutex<std::collections::HashSet<String>>,
    /// A login waiting for its second-factor code: the session and the code type.
    pending_login: std::sync::Mutex<Option<(kagaz_core::cameras::tapo::Session, u32)>>,
}

#[derive(Clone)]
struct CameraEngine {
    _server: std::sync::Arc<kagaz_core::cameras::tapo::TsServer>,
    /// The helper engine, for the fallback playback modes; there is no
    /// build of it for phones, and the window's own player needs none.
    engine: Option<std::sync::Arc<kagaz_core::extras::go2rtc::Engine>>,
    cameras: Vec<kagaz_core::cameras::tapo::Camera>,
    /// Cameras reached directly on this network (device id → address).
    local: std::collections::HashMap<String, String>,
    /// Xiaomi cameras, which the video engine reaches by itself.
    xiaomi: Vec<XiaomiCamera>,
}

#[derive(Clone)]
struct XiaomiCamera {
    cam: kagaz_core::cameras::xiaomi::Camera,
    /// Where it answered on this network just now; empty when it did not.
    here: String,
}

impl XiaomiCamera {
    /// Its id in the window, apart from Tapo's device ids.
    fn id(&self) -> String {
        format!("xiaomi:{}", self.cam.did)
    }
}

/// A Xiaomi camera's card from `from` to `to` for the window's own player.
fn xiaomi_playback(
    cam: &kagaz_core::cameras::xiaomi::Camera,
    from: i64,
    to: i64,
    hand: &mut dyn FnMut(Vec<kagaz_core::media::Media>) -> bool,
) -> String {
    use kagaz_core::cameras::xiaomi::live;
    let mut view = match with_xiaomi_session(|s| live::open_playback(s, cam, from, to)) {
        Ok(v) => v,
        Err(e) => return e,
    };
    loop {
        match view.next() {
            Ok(items) if items.is_empty() => continue,
            Ok(items) => {
                if !hand(items) {
                    return String::new();
                }
            }
            // The camera stops sending at the end of what was asked for.
            Err(e) if e.contains("stopped sending") => return String::new(),
            Err(e) => return e,
        }
    }
}

/// Sound from the window's microphone for a camera's speaker.
enum Talk {
    Sound(Vec<i16>),
    Stop,
}

/// Where to send talk-back for each camera with a live view open (by its
/// window id); the live view's own loop passes it on to the camera.
static TALK: std::sync::Mutex<Option<std::collections::HashMap<String, std::sync::mpsc::SyncSender<Talk>>>> =
    std::sync::Mutex::new(None);

/// Talk through a camera's speaker: 8 kHz 16-bit mono sound, base64.
#[tauri::command]
fn camera_talk(device_id: String, data: String) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?;
    let pcm: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let talk = TALK.lock().unwrap();
    let tx = talk
        .as_ref()
        .and_then(|m| m.get(&device_id))
        .ok_or("this camera's live view is not open")?;
    // A full queue drops this piece rather than delay what follows.
    let _ = tx.try_send(Talk::Sound(pcm));
    Ok(())
}

#[tauri::command]
fn camera_talk_stop(device_id: String) {
    if let Some(tx) = TALK.lock().unwrap().as_ref().and_then(|m| m.get(&device_id)) {
        let _ = tx.try_send(Talk::Stop);
    }
}

/// A Xiaomi camera's live view for the window's own player, until nobody
/// watches (`hand` says so) or the camera stops; returns why it ended.
fn xiaomi_live(
    cam: &kagaz_core::cameras::xiaomi::Camera,
    quality: kagaz_core::cameras::xiaomi::live::Quality,
    hand: &mut dyn FnMut(Vec<kagaz_core::media::Media>) -> bool,
) -> String {
    use kagaz_core::cameras::xiaomi::{live, Session};
    let path = Session::default_path();
    let mut session = match Session::load(&path) {
        Ok(s) => s,
        Err(_) => return "Sign in to Xiaomi again.".into(),
    };
    let before = session.pass_token.clone();
    let opened = live::open(&mut session, cam, quality, true);
    if session.pass_token != before {
        let _ = session.save(&path);
    }
    let mut view = match opened {
        Ok(v) => v,
        Err(e) => return e,
    };
    let id = format!("xiaomi:{}", cam.did);
    let (tx, talk) = std::sync::mpsc::sync_channel::<Talk>(50);
    TALK.lock().unwrap().get_or_insert_with(Default::default).insert(id.clone(), tx);
    let mut talking = false;
    let why = loop {
        // Talk-back first: it waits for nothing.
        while let Ok(t) = talk.try_recv() {
            let sent = match t {
                Talk::Sound(pcm) => {
                    let started = if talking { Ok(()) } else { view.start_talking() };
                    talking = started.is_ok();
                    started.and_then(|_| view.talk(&pcm))
                }
                Talk::Stop if talking => {
                    talking = false;
                    view.stop_talking()
                }
                Talk::Stop => Ok(()),
            };
            if let Err(e) = sent {
                kagaz_core::cameras::tapo::serve::log(&format!("talk to {}: {e}", cam.name));
            }
        }
        match view.next() {
            Ok(items) if items.is_empty() => continue,
            Ok(items) => {
                if !hand(items) {
                    break String::new();
                }
            }
            Err(e) => break e,
        }
    };
    if let Some(m) = TALK.lock().unwrap().as_mut() {
        m.remove(&id);
    }
    why
}

#[derive(Debug, Clone, Serialize)]
struct CameraView {
    name: String,
    model: String,
    device_id: String,
    /// "tapo" or "xiaomi": what the camera can do beyond live view differs.
    brand: String,
    /// go2rtc stream name.
    stream: String,
    /// WebSocket URL for go2rtc's player (MSE/WebRTC), HD.
    ws_url: String,
    /// The same for the low-resolution stream, for small tiles.
    ws_url_vga: String,
    /// MPEG-TS over HTTP, for a plain <video> (the route WebKit plays),
    /// each camera on its own loopback host so the webview's per-host
    /// connection limit never applies.
    ts_url: String,
    ts_url_vga: String,
    /// Set when the live view comes straight from the camera on this network.
    local_address: String,
}

#[derive(Debug, Clone, Serialize)]
struct CamerasStatus {
    logged_in: bool,
    /// The brands signed in to ("tapo", "xiaomi"): their cameras are the
    /// account's, in Kagaz whether or not the video engine runs yet.
    signed_in: Vec<&'static str>,
    running: bool,
    api_port: u16,
    player_script: String,
    cameras: Vec<CameraView>,
    message: String,
}

fn camera_views(e: &CameraEngine) -> Vec<CameraView> {
    e.cameras
        .iter()
        .enumerate()
        .map(|(i, c)| CameraView {
            name: c.name.clone(),
            model: c.model.clone(),
            device_id: c.device_id.clone(),
            brand: "tapo".into(),
            stream: kagaz_core::extras::go2rtc::yaml_key(&c.name),
            ws_url: e
                .engine
                .as_ref()
                .map(|g| g.ws_url(&c.name))
                .unwrap_or_default(),
            ws_url_vga: e
                .engine
                .as_ref()
                .map(|g| g.ws_url(&format!("{} vga", c.name)))
                .unwrap_or_default(),
            ts_url: e
                ._server
                .tile_url(i, &kagaz_core::extras::go2rtc::yaml_key(&c.name)),
            ts_url_vga: e._server.tile_url(
                i,
                &kagaz_core::extras::go2rtc::yaml_key(&format!("{} vga", c.name)),
            ),
            local_address: e.local.get(&c.device_id).cloned().unwrap_or_default(),
        })
        .chain(e.xiaomi.iter().enumerate().map(|(j, x)| {
            let _ = j;
            // Only the window's own player shows these: Kagaz speaks to the
            // camera itself, so there is no engine stream to point at.
            CameraView {
                name: x.cam.name.clone(),
                model: x.cam.model.clone(),
                device_id: x.id(),
                brand: "xiaomi".into(),
                stream: String::new(),
                ws_url: String::new(),
                ws_url_vga: String::new(),
                ts_url: String::new(),
                ts_url_vga: String::new(),
                local_address: x.here.clone(),
            }
        }))
        .collect()
}

fn xiaomi_of(e: &CameraEngine, id: &str) -> Option<XiaomiCamera> {
    e.xiaomi.iter().find(|x| x.id() == id).cloned()
}

/// The saved Xiaomi sign-in, saved again when its token was renewed on the way.
fn with_xiaomi_session<T>(f: impl FnOnce(&mut kagaz_core::cameras::xiaomi::Session) -> Result<T, String>) -> Result<T, String> {
    use kagaz_core::cameras::xiaomi::Session;
    let path = Session::default_path();
    let mut session = Session::load(&path).map_err(|_| "Sign in to Xiaomi again.".to_string())?;
    let before = session.pass_token.clone();
    let out = f(&mut session);
    if session.pass_token != before {
        let _ = session.save(&path);
    }
    out
}

/// Days with footage on a Xiaomi camera's card (local days).
fn xiaomi_days(app: &AppHandle, cam: &kagaz_core::cameras::xiaomi::Camera, days: u32) -> Result<RecordingDays, String> {
    use kagaz_core::cameras::tapo::recordings;
    let offset = local_utc_offset_minutes();
    let now = unix_now();
    let today = recordings::day_of(now, offset);
    let today_start = recordings::day_start(&today, offset).ok_or("no today")?;
    let _ = app.emit("cameras-progress", format!("{}: looking at its card…", cam.name));
    let starts = with_xiaomi_session(|s| kagaz_core::cameras::xiaomi::card::days(s, cam, today_start, days.min(30)))?;
    let mut dates: Vec<String> = starts.iter().map(|&t| recordings::dash_date(&recordings::day_of(t + 3600, offset))).collect();
    dates.sort();
    Ok(RecordingDays {
        utc_offset_minutes: offset,
        dates,
        today: recordings::dash_date(&today),
    })
}

/// A day's footage on a Xiaomi camera's card, as stretches (asked every
/// ten minutes, so a gap shorter than that may not show).
fn xiaomi_clips(app: &AppHandle, cam: &kagaz_core::cameras::xiaomi::Camera, date: &str) -> Result<RecordingClips, String> {
    use kagaz_core::cameras::tapo::{recordings, Clip, SdCard};
    use kagaz_core::cameras::xiaomi::card;
    let offset = local_utc_offset_minutes();
    let day_start = recordings::day_start(&date.replace('-', ""), offset).ok_or("not a date")?;
    let now = unix_now();
    let name = cam.name.clone();
    let files = with_xiaomi_session(|s| {
        card::day(s, cam, day_start, now, &mut |t| {
            let s = (t + i64::from(offset) * 60).rem_euclid(86_400);
            let _ = app.emit("cameras-progress", format!("{name}: card checked up to {:02}:{:02}", s / 3600, s % 3600 / 60));
        })
    })?;
    let _ = app.emit("cameras-progress", String::new());
    Ok(RecordingClips {
        utc_offset_minutes: offset,
        sd_card: SdCard {
            state: "normal".into(),
            total_bytes: 0,
            free_bytes: 0,
            loop_recording: true,
            recording_since: 0,
        },
        clips: card::stretches(&files)
            .into_iter()
            .map(|(start, end)| Clip { start, end, video_type: 1 })
            .collect(),
        detections: Vec::new(),
        day_start,
        source: "camera".into(),
        whole_day: day_start + 86_400 <= now,
        restarts: Vec::new(),
        corrections: Vec::new(),
    })
}

/// The Xiaomi account's cameras. Each is looked for on this network by its
/// device ID: the address it answers from is used, since the cloud's may
/// be stale.
fn xiaomi_cameras() -> Result<Vec<XiaomiCamera>, String> {
    use kagaz_core::cameras::xiaomi::{local, Session, XiaomiError};
    let path = Session::default_path();
    let mut session = Session::load(&path).map_err(|e| e.to_string())?;
    let before = (session.pass_token.clone(), session.regions.clone());
    let cloud = session.connect().map_err(|e| match e {
        XiaomiError::SignedOut => "The Xiaomi sign-in has expired: sign in again.".to_string(),
        other => other.to_string(),
    })?;
    let (cams, regions) = cloud.cameras(&session.regions).map_err(|e| e.to_string())?;
    if !regions.is_empty() {
        session.regions = regions;
    }
    if (session.pass_token.clone(), session.regions.clone()) != before {
        let _ = session.save(&path);
    }
    let known: Vec<std::net::Ipv4Addr> = cams.iter().filter_map(|c| c.ip.parse().ok()).collect();
    let here = local::find(&known, std::time::Duration::from_secs(2));
    Ok(cams
        .into_iter()
        .map(|mut cam| {
            let found = here.get(&cam.did).map(|ip| ip.to_string()).unwrap_or_default();
            if !found.is_empty() {
                cam.ip = found.clone();
            }
            XiaomiCamera { cam, here: found }
        })
        .collect())
}

/// Where the cameras stand: not logged in, ready, or running with its streams.
#[tauri::command]
fn cameras_status(state: tauri::State<CameraState>) -> CamerasStatus {
    use kagaz_core::cameras::tapo::Session;
    let signed_in: Vec<&'static str> = [
        ("tapo", Session::default_path().is_file()),
        ("xiaomi", kagaz_core::cameras::xiaomi::Session::default_path().is_file()),
    ]
    .into_iter()
    .filter_map(|(b, on)| on.then_some(b))
    .collect();
    let logged_in = !signed_in.is_empty();
    let guard = state.engine.lock().unwrap();
    match guard.as_ref() {
        Some(e) => CamerasStatus {
            logged_in,
            signed_in,
            running: true,
            api_port: e.engine.as_ref().map(|g| g.api_port).unwrap_or(0),
            player_script: e
                .engine
                .as_ref()
                .map(|g| format!("http://127.0.0.1:{}/video-stream.js", g.api_port))
                .unwrap_or_default(),
            cameras: camera_views(e),
            message: String::new(),
        },
        None => CamerasStatus {
            logged_in,
            signed_in,
            running: false,
            api_port: 0,
            player_script: String::new(),
            cameras: Vec::new(),
            message: if logged_in {
                String::new()
            } else {
                "Sign in to your Tapo (TP-Link) or Xiaomi account to see your cameras.".into()
            },
        },
    }
}

/// Start serving the account's cameras and the video engine (downloaded on first use).
#[tauri::command]
async fn cameras_start(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
) -> Result<CamerasStatus, String> {
    use kagaz_core::cameras::tapo::{Session, TsServer};
    use kagaz_core::extras::go2rtc;
    if state.engine.lock().unwrap().is_some() {
        return Ok(cameras_status(state));
    }
    let built = blocking(move || {
        let tapo = Session::load(&Session::default_path()).ok();
        let has_xiaomi = kagaz_core::cameras::xiaomi::Session::default_path().is_file();
        if tapo.is_none() && !has_xiaomi {
            return Err("Sign in to your Tapo (TP-Link) or Xiaomi account first.".to_string());
        }
        // Each account's cameras; one account failing leaves the other's.
        let mut problems = Vec::new();
        let (session, cameras) = match tapo {
            Some(mut session) => {
                let cameras = match session.cameras() {
                    Ok(c) => Ok(c),
                    // An old token: refresh it once, then ask again.
                    Err(kagaz_core::cameras::tapo::CloudError::Unauthorized) => session
                        .refresh()
                        .map_err(|_| "The TP-Link session has expired: log in again.".to_string())
                        .and_then(|_| {
                            let _ = session.save(&Session::default_path());
                            session.cameras().map_err(|e| e.to_string())
                        }),
                    Err(e) => Err(e.to_string()),
                };
                match cameras {
                    Ok(c) => (session, c),
                    Err(e) if !has_xiaomi => return Err(e),
                    Err(e) => {
                        problems.push(format!("Tapo: {e}"));
                        (session, Vec::new())
                    }
                }
            }
            // No Tapo account: the server still carries the engine's streams.
            None => (Session::begin(""), Vec::new()),
        };
        let xiaomi = if has_xiaomi {
            match xiaomi_cameras() {
                Ok(cams) => cams,
                Err(e) if cameras.is_empty() => return Err(e),
                Err(e) => {
                    problems.push(format!("Xiaomi: {e}"));
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        for p in &problems {
            let _ = app.emit("cameras-progress", p.clone());
        }
        let server = TsServer::start(session, cameras.clone(), 0).map_err(|e| e.to_string())?;
        let local = kagaz_core::cameras::tapo::local_sources(&server, &cameras);
        let _ = app.emit(
            "cameras-progress",
            format!("{} camera(s) on this network", local.local.len()),
        );
        // The helper engine, where a build of it exists: the fallback modes
        // need it, the window's own player does not.
        let engine = match go2rtc::ensure(&mut |ev| {
            let text = match ev {
                go2rtc::Event::Downloading { bytes } => {
                    format!("downloading the video engine ({} MB)...", bytes / 1_000_000)
                }
                go2rtc::Event::Verified => "video engine verified".to_string(),
                go2rtc::Event::Ready(_) => "video engine ready".to_string(),
            };
            let _ = app.emit("cameras-progress", text);
        })
        .map_err(|e| e.to_string())
        .and_then(|binary| {
            go2rtc::Engine::start(&binary, 0, &local.streams).map_err(|e| e.to_string())
        }) {
            Ok(engine) => {
                server.set_engine_port(engine.api_port);
                Some(std::sync::Arc::new(engine))
            }
            Err(why) => {
                let _ = app.emit("cameras-progress", format!("built-in player only ({why})"));
                None
            }
        };
        Ok(CameraEngine {
            _server: server,
            engine,
            cameras,
            local: local.local,
            xiaomi,
        })
    })
    .await?;
    *state.engine.lock().unwrap() = Some(built);
    Ok(cameras_status(state))
}

/// Start the cameras again from scratch, after an account was added or
/// removed: the video engine is stopped and every account's cameras read anew.
#[tauri::command]
async fn cameras_restart(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
) -> Result<CamerasStatus, String> {
    let old = state.engine.lock().unwrap().take();
    drop(old);
    let tapo = kagaz_core::cameras::tapo::Session::default_path().is_file();
    if !tapo && !kagaz_core::cameras::xiaomi::Session::default_path().is_file() {
        return Ok(cameras_status(state));
    }
    cameras_start(app, state).await
}

/// The running camera engine, or why there is none.
fn running(state: &tauri::State<'_, CameraState>) -> Result<CameraEngine, String> {
    state
        .engine
        .lock()
        .map_err(|_| "camera state poisoned".to_string())?
        .as_ref()
        .cloned()
        .ok_or_else(|| "the cameras are not running".to_string())
}

fn camera_of(
    e: &CameraEngine,
    device_id: &str,
) -> Result<(usize, kagaz_core::cameras::tapo::Camera), String> {
    e.cameras
        .iter()
        .position(|c| c.device_id == device_id)
        .map(|i| (i, e.cameras[i].clone()))
        .ok_or_else(|| "no such camera".to_string())
}

#[derive(Debug, Clone, Serialize)]
struct RecordingDays {
    utc_offset_minutes: i32,
    /// "YYYY-MM-DD", camera-local.
    dates: Vec<String>,
    today: String,
}

/// Days with footage on this camera's card over the last `days`.
#[tauri::command]
async fn recording_days(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
    device_id: String,
    days: u32,
) -> Result<RecordingDays, String> {
    use kagaz_core::cameras::tapo::recordings::{self, Recordings};
    let e = running(&state)?;
    if let Some(x) = xiaomi_of(&e, &device_id) {
        return blocking(move || xiaomi_days(&app, &x.cam, days)).await;
    }
    let (_, cam) = camera_of(&e, &device_id)?;
    blocking(move || {
        let session = e._server.session();
        let rec = Recordings::new(&session, &cam);
        let offset = rec.utc_offset_minutes().map_err(|e| e.to_string())?;
        let now = unix_now();
        let today = recordings::day_of(now, offset);
        let first = recordings::day_of(now - i64::from(days) * 86_400, offset);
        let dates = rec
            .dates(&first, &today)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|d| recordings::dash_date(d))
            .collect();
        Ok(RecordingDays {
            utc_offset_minutes: offset,
            dates,
            today: recordings::dash_date(&today),
        })
    })
    .await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecordingClips {
    utc_offset_minutes: i32,
    sd_card: kagaz_core::cameras::tapo::SdCard,
    clips: Vec<kagaz_core::cameras::tapo::Clip>,
    /// What the camera detected that day (motion, person), for the timeline.
    detections: Vec<DetectionView>,
    /// Unix time at which the day starts on the camera's clock.
    day_start: i64,
    /// Where this list came from: "camera", "saved" (kept from an earlier
    /// answer) or "footage" (worked out from the downloaded recordings).
    #[serde(default)]
    source: String,
    /// Saved after the day had ended, so nothing more can be added to it.
    #[serde(default)]
    whole_day: bool,
    /// Restarts in the day's recording (real times; filled when answering).
    #[serde(default, skip_deserializing)]
    restarts: Vec<RestartView>,
    /// Stretches whose times were corrected (real times).
    #[serde(default, skip_deserializing)]
    corrections: Vec<CorrectionView>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct RestartView {
    /// When the camera went off and came back, as shown on the timeline.
    stopped: i64,
    resumed: i64,
    /// The camera set its clock from the internet here (so its times are right after it).
    corrected_at: Option<i64>,
    /// Until when its times are unsure: the fix above, or the end of the day's footage.
    unsure_until: i64,
    /// A correction covers the stretch after this restart (seconds added).
    offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct CorrectionView {
    /// Real times of the corrected stretch, and how much was added.
    from: i64,
    until: i64,
    offset: i64,
    source: String,
    note: String,
    /// The stretch in the camera's own times, to remove it by.
    camera_from: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DetectionView {
    start: i64,
    end: i64,
    kind: u32,
    label: String,
}

/// The clips of one camera-local day ("YYYY-MM-DD"). A day that is over is
/// read from the list saved last time, without asking the camera; today,
/// or a day never asked, comes from the camera and is saved. When the camera
/// cannot answer, the saved list is used, or failing that the downloaded
/// footage shows where recordings exist.
#[tauri::command]
async fn recording_clips(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
    device_id: String,
    date: String,
) -> Result<RecordingClips, String> {
    if let Some(x) = running(&state).ok().and_then(|e| xiaomi_of(&e, &device_id)) {
        return blocking(move || xiaomi_clips(&app, &x.cam, &date)).await;
    }
    let list = recording_clips_as_labelled(state, device_id.clone(), date).await?;
    Ok(in_real_time(list, &device_id))
}

/// Move a day's list to real time with the camera's clock corrections, and
/// say where it restarted.
fn in_real_time(mut list: RecordingClips, device_id: &str) -> RecordingClips {
    use kagaz_core::cameras::tapo::clock;
    let root = kagaz_core::paths::recordings_dir();
    let fixes = clock::Corrections::load(&root, device_id);
    let day_end = list.clips.iter().map(|c| c.end).max().unwrap_or(0);
    list.restarts = clock::restarts(&list.clips)
        .into_iter()
        .map(|r| RestartView {
            stopped: fixes.to_real(r.stopped),
            resumed: fixes.to_real(r.resumed),
            corrected_at: r.corrected_at.map(|t| fixes.to_real(t)),
            unsure_until: fixes.to_real(r.corrected_at.unwrap_or(day_end)),
            offset: fixes
                .0
                .iter()
                .find(|c| c.from <= r.resumed && r.resumed < c.until)
                .map(|c| c.offset),
        })
        .collect();
    let (lo, hi) = (list.day_start - 86_400, list.day_start + 2 * 86_400);
    list.corrections = fixes
        .0
        .iter()
        .filter(|c| c.until > lo && c.from < hi)
        .map(|c| CorrectionView {
            from: c.from + c.offset,
            until: c.until + c.offset,
            offset: c.offset,
            source: c.source.clone(),
            note: c.note.clone(),
            camera_from: c.from,
        })
        .collect();
    list.clips = fixes.clips(&list.clips);
    for d in &mut list.detections {
        (d.start, d.end) = fixes.span(d.start, d.end);
    }
    list
}

/// Correct a camera's clock for a day: it showed `shown` (its burned-in time,
/// unix) when the real time was `real`. Covers the stretch from the restart
/// before that moment to the next restart or the end of the day. Returns the
/// day's list in real time.
#[tauri::command]
async fn clock_correct(
    state: tauri::State<'_, CameraState>,
    device_id: String,
    date: String,
    shown: i64,
    real: i64,
    note: String,
) -> Result<RecordingClips, String> {
    use kagaz_core::cameras::tapo::clock;
    let list = recording_clips_as_labelled(state, device_id.clone(), date.clone()).await?;
    let root = kagaz_core::paths::recordings_dir();
    let day = dashed_day(&date);
    let mut saved = clock::load_day(&root, &device_id, &day);
    let fix = clock::correction_for(&list.clips, shown, real, note);
    // A new pair for the same stretch replaces the old one.
    saved
        .corrections
        .retain(|c| c.until <= fix.from || c.from >= fix.until);
    saved.corrections.push(fix);
    clock::save_day(&root, &device_id, &day, &saved).map_err(|e| e.to_string())?;
    Ok(in_real_time(list, &device_id))
}

/// Remove the correction starting at camera time `camera_from`.
#[tauri::command]
async fn clock_uncorrect(
    state: tauri::State<'_, CameraState>,
    device_id: String,
    date: String,
    camera_from: i64,
) -> Result<RecordingClips, String> {
    use kagaz_core::cameras::tapo::clock;
    let root = kagaz_core::paths::recordings_dir();
    let day = dashed_day(&date);
    let mut saved = clock::load_day(&root, &device_id, &day);
    saved.corrections.retain(|c| c.from != camera_from);
    clock::save_day(&root, &device_id, &day, &saved).map_err(|e| e.to_string())?;
    let list = recording_clips_as_labelled(state, device_id.clone(), date).await?;
    Ok(in_real_time(list, &device_id))
}

fn dashed_day(date: &str) -> String {
    let day: String = date.chars().filter(|c| c.is_ascii_digit()).collect();
    kagaz_core::cameras::tapo::recordings::dash_date(&day)
}

/// A real span in the camera's own times (it may have been corrected).
fn camera_span(device_id: &str, from: i64, to: i64) -> (i64, i64) {
    let fixes = kagaz_core::cameras::tapo::clock::Corrections::load(
        &kagaz_core::paths::recordings_dir(),
        device_id,
    );
    let start = fixes.to_camera(from);
    (start, start + (to - from))
}

/// The day's list in the camera's own times.
async fn recording_clips_as_labelled(
    state: tauri::State<'_, CameraState>,
    device_id: String,
    date: String,
) -> Result<RecordingClips, String> {
    use kagaz_core::cameras::tapo::cache;
    use kagaz_core::cameras::tapo::recordings::{self, Recordings};
    let e = running(&state)?;
    let (_, cam) = camera_of(&e, &device_id)?;
    blocking(move || {
        let root = kagaz_core::paths::recordings_dir();
        let day: String = date.chars().filter(|c| c.is_ascii_digit()).collect();
        let dashed = recordings::dash_date(&day);
        let saved = || {
            cache::load_list(&root, &cam.device_id, &dashed)
                .and_then(|v| serde_json::from_value::<RecordingClips>(v).ok())
                .map(|mut l| {
                    l.source = "saved".into();
                    l
                })
        };
        // A finished day does not change: use the saved list as it is.
        let local_today = {
            let t = kagaz_core::localtime::now();
            format!("{:04}{:02}{:02}", t.year, t.month, t.day)
        };
        if day < local_today {
            if let Some(l) = saved().filter(|l| l.whole_day) {
                return Ok(l);
            }
        }
        let session = e._server.session();
        let rec = Recordings::new(&session, &cam);
        let asked = (|| -> Result<RecordingClips, String> {
            let offset = rec.utc_offset_minutes().map_err(|e| e.to_string())?;
            let day_start = recordings::day_start(&day, offset).ok_or("bad date")?;
            Ok(RecordingClips {
                utc_offset_minutes: offset,
                sd_card: rec.sd_card().map_err(|e| e.to_string())?,
                clips: rec.clips(&day).map_err(|e| e.to_string())?,
                // Detections are a nicety: a refusal leaves the timeline without them.
                detections: rec
                    .detections(day_start, day_start + 86_400)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|d| DetectionView {
                        start: d.start,
                        end: d.end,
                        kind: d.kind,
                        label: d.label().to_string(),
                    })
                    .collect(),
                day_start,
                source: "camera".into(),
                // Asked after the day (and a few minutes for the last clip) ended.
                whole_day: unix_now() > day_start + 86_400 + 600,
                restarts: Vec::new(),
                corrections: Vec::new(),
            })
        })();
        match asked {
            Ok(list) => {
                if let Ok(v) = serde_json::to_value(&list) {
                    let _ = cache::save_list(&root, &cam.device_id, &dashed, &v);
                }
                Ok(list)
            }
            Err(why) => {
                if let Some(l) = saved() {
                    return Ok(l);
                }
                // Nothing saved: where the downloaded footage is, recordings exist.
                let offset = local_utc_offset_minutes();
                let day_start = recordings::day_start(&day, offset).ok_or("bad date")?;
                let spans = cache::coverage(&root, &cam.device_id, day_start, day_start + 86_400);
                if spans.is_empty() {
                    return Err(why);
                }
                Ok(RecordingClips {
                    utc_offset_minutes: offset,
                    sd_card: kagaz_core::cameras::tapo::SdCard {
                        state: "unknown".into(),
                        ..Default::default()
                    },
                    clips: spans
                        .into_iter()
                        .map(|(start, end)| kagaz_core::cameras::tapo::Clip {
                            start,
                            end,
                            video_type: 1,
                        })
                        .collect(),
                    detections: Vec::new(),
                    day_start,
                    source: "footage".into(),
                    whole_day: false,
                    restarts: Vec::new(),
                    corrections: Vec::new(),
                })
            }
        }
    })
    .await
}

/// This computer's offset from UTC in minutes (for a camera that cannot be asked).
fn local_utc_offset_minutes() -> i32 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let t = kagaz_core::localtime::now();
    let local = (((t.hour * 60 + t.minute) * 60 + t.second) as i64) - now.rem_euclid(86_400);
    // Into -12 h .. +14 h, rounded to the quarter hour.
    let mut minutes = local.div_euclid(60) as i32;
    if minutes > 14 * 60 {
        minutes -= 24 * 60;
    } else if minutes < -12 * 60 {
        minutes += 24 * 60;
    }
    (minutes as f64 / 15.0).round() as i32 * 15
}

#[derive(Debug, Clone, Serialize)]
struct PlaybackHandle {
    token: String,
    stream: String,
    /// The footage is on disk: it plays from there, not from the camera.
    cached: bool,
    /// MPEG-TS from the engine on this camera's own loopback host.
    ts_url: String,
}

/// Start playing recorded footage between two unix times through the engine.
#[tauri::command]
async fn playback_start(
    state: tauri::State<'_, CameraState>,
    device_id: String,
    from: i64,
    to: i64,
    speed: Option<f64>,
) -> Result<PlaybackHandle, String> {
    let e = running(&state)?;
    let (index, cam) = camera_of(&e, &device_id)?;
    let speed = speed.unwrap_or(1.0).clamp(0.25, 8.0);
    // The window speaks real time; the camera and the files its own.
    let (from, to) = camera_span(&device_id, from, to);
    blocking(move || {
        let (token, url) = e
            ._server
            .playback_url_at(&cam.device_id, from, to, false, speed);
        let stream = format!("playback-{token}");
        let engine = e
            .engine
            .as_ref()
            .ok_or("the helper is not running here; the built-in player plays recordings")?;
        engine
            .add_stream(&stream, &url)
            .map_err(|e| e.to_string())?;
        let cached = kagaz_core::cameras::tapo::cache::find(
            &kagaz_core::paths::recordings_dir(),
            &cam.device_id,
            from,
        )
        .is_some();
        Ok(PlaybackHandle {
            ts_url: e._server.tile_url(index, &stream),
            token,
            stream,
            cached,
        })
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
struct ClipView {
    /// The clip's MP4 on the tile's own loopback address.
    url: String,
    /// Unix time of the clip's first frame (when `exact`), and where it ends.
    start: i64,
    end: i64,
    exact: bool,
}

/// The downloaded clip holding moment `at`, as an MP4 the window can play,
/// seek and speed up itself (made the first time, which takes a few
/// seconds). None when that moment is not on disk.
#[tauri::command]
async fn playback_clip(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
    device_id: String,
    at: i64,
) -> Result<Option<ClipView>, String> {
    use kagaz_core::cameras::tapo::cache;
    let e = running(&state)?;
    let (index, cam) = camera_of(&e, &device_id)?;
    let fixes = kagaz_core::cameras::tapo::clock::Corrections::load(
        &kagaz_core::paths::recordings_dir(),
        &device_id,
    );
    let at = fixes.to_camera(at);
    blocking(move || {
        let Some(entry) = cache::find(&kagaz_core::paths::recordings_dir(), &cam.device_id, at)
        else {
            return Ok(None);
        };
        if !cache::mp4_path(&entry).is_file() {
            let _ = app.emit("clip-preparing", &cam.device_id);
        }
        let ffmpeg = kagaz_core::extras::ffmpeg::ensure(&mut |_| {}).map_err(|e| e.to_string())?;
        cache::ensure_mp4(&entry, &ffmpeg).map_err(|e| e.to_string())?;
        let url = e
            ._server
            .clip_url(index, &entry)
            .ok_or("clip outside the recordings folder")?;
        let (start, end) = fixes.span(entry.start, entry.covered_end());
        Ok(Some(ClipView {
            url,
            start,
            end,
            exact: entry.exact_start,
        }))
    })
    .await
}

#[tauri::command]
fn playback_state(
    state: tauri::State<'_, CameraState>,
    token: String,
) -> Result<kagaz_core::cameras::tapo::PlaybackState, String> {
    let e = running(&state)?;
    e._server
        .playback_state(&token)
        .ok_or_else(|| "unknown playback".to_string())
}

/// End a playback: the engine drops its source and the camera frees its slot.
#[tauri::command]
async fn playback_stop(
    state: tauri::State<'_, CameraState>,
    token: String,
    stream: String,
) -> Result<(), String> {
    let e = running(&state)?;
    blocking(move || {
        if let Some(engine) = &e.engine {
            engine.remove_stream(&stream);
        }
        e._server.forget_playback(&token);
        Ok(())
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
struct DownloadProgress {
    device_id: String,
    bytes: u64,
    done: bool,
    error: String,
}

/// Save footage between two unix times as MP4; progress on `download-progress`.
#[tauri::command]
async fn download_recording(
    app: AppHandle,
    state: tauri::State<'_, CameraState>,
    device_id: String,
    from: i64,
    to: i64,
    path: String,
) -> Result<u64, String> {
    use kagaz_core::cameras::tapo::download;
    let e = running(&state)?;
    let (_, cam) = camera_of(&e, &device_id)?;
    let (from, to) = camera_span(&device_id, from, to);
    {
        let mut busy = state.downloading.lock().map_err(|_| "state poisoned")?;
        if !busy.insert(device_id.clone()) {
            return Err("this camera is already sending a download; wait for it".into());
        }
    }
    let id = device_id.clone();
    let result = blocking(move || {
        let out = PathBuf::from(&path);
        let report = |bytes: u64, note: &str| {
            let _ = app.emit(
                "download-progress",
                DownloadProgress {
                    device_id: id.clone(),
                    bytes,
                    done: false,
                    error: note.to_string(),
                },
            );
        };
        let mut progress = |p: download::Progress| {
            let download::Progress::Bytes(bytes) = p;
            report(bytes, "");
            true
        };
        // Sound needs ffmpeg, fetched once; without it the engine saves the picture only.
        let ffmpeg_binary = kagaz_core::extras::ffmpeg::ensure(&mut |ev| {
            let note = match ev {
                kagaz_core::extras::go2rtc::Event::Downloading { bytes } => {
                    format!(
                        "fetching ffmpeg for the sound, once ({} MB)…",
                        bytes / 1_000_000
                    )
                }
                kagaz_core::extras::go2rtc::Event::Verified => "ffmpeg verified".to_string(),
                kagaz_core::extras::go2rtc::Event::Ready(_) => String::new(),
            };
            if !note.is_empty() {
                report(0, &note);
            }
        });
        match ffmpeg_binary {
            Ok(ffmpeg_binary) => download::save_span_with_sound(
                &e._server.session(),
                &cam,
                from,
                to,
                &out,
                &ffmpeg_binary,
                &mut progress,
            )
            .map_err(|e| e.to_string()),
            Err(why) => {
                report(0, &format!("no ffmpeg ({why}); saving the picture only"));
                let engine = e
                    .engine
                    .as_ref()
                    .ok_or("neither ffmpeg nor the helper is available to save with")?;
                download::save_span(&e._server, engine, &cam, from, to, &out, &mut progress)
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    if let Ok(mut busy) = state.downloading.lock() {
        busy.remove(&device_id);
    }
    result
}

#[derive(Debug, Clone, Serialize)]
struct LoginStep {
    code_needed: bool,
    message: String,
}

/// Log in to the TP-Link account; may ask for the emailed code next.
#[tauri::command]
async fn tapo_login(
    state: tauri::State<'_, CameraState>,
    email: String,
    password: String,
) -> Result<LoginStep, String> {
    use kagaz_core::cameras::tapo::{cloud, CloudError, Session};
    let step = blocking(move || {
        let mut session = Session::begin(&email);
        match session.do_login(&password) {
            Ok(()) => {
                session.local_password = password.clone();
                session
                    .save(&Session::default_path())
                    .map_err(|e| e.to_string())?;
                Ok((None, LoginStep { code_needed: false, message: String::new() }))
            }
            Err(CloudError::MfaRequired { types, .. }) => {
                let mfa_type = if types.contains(&cloud::MFA_EMAIL) || types.is_empty() {
                    cloud::MFA_EMAIL
                } else {
                    types[0]
                };
                session
                    .send_mfa_code(mfa_type, &password)
                    .map_err(|e| e.to_string())?;
                session.local_password = password.clone();
                let message = if mfa_type == cloud::MFA_EMAIL {
                    "TP-Link is sending a code to the account's email (check spam too); enter it here.".to_string()
                } else {
                    "Check the Tapo app on your phone for the code and enter it here.".to_string()
                };
                Ok((Some((session, mfa_type)), LoginStep { code_needed: true, message }))
            }
            Err(e) => Err(e.to_string()),
        }
    })
    .await?;
    let (pending, step) = step;
    *state.pending_login.lock().map_err(|_| "state poisoned")? = pending;
    Ok(step)
}

/// Finish a login with the second-factor code.
#[tauri::command]
async fn tapo_login_code(state: tauri::State<'_, CameraState>, code: String) -> Result<(), String> {
    use kagaz_core::cameras::tapo::Session;
    let pending = state
        .pending_login
        .lock()
        .map_err(|_| "state poisoned")?
        .clone()
        .ok_or("no login is waiting for a code; start again")?;
    let (mut session, mfa_type) = pending;
    blocking(move || {
        session
            .submit_mfa(&code, mfa_type)
            .map_err(|e| e.to_string())?;
        session
            .save(&Session::default_path())
            .map_err(|e| e.to_string())
    })
    .await?;
    *state.pending_login.lock().map_err(|_| "state poisoned")? = None;
    Ok(())
}

/// Forget the saved session (the cameras must not be running).
#[tauri::command]
fn tapo_logout(state: tauri::State<'_, CameraState>) -> Result<(), String> {
    use kagaz_core::cameras::tapo::Session;
    if running(&state).is_ok() {
        return Err("stop the cameras first (close and reopen the window)".into());
    }
    match std::fs::remove_file(Session::default_path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The saved groups, with every current camera placed exactly once.
#[tauri::command]
fn camera_layout(
    state: tauri::State<'_, CameraState>,
) -> Result<kagaz_core::cameras::Layout, String> {
    use kagaz_core::cameras::Layout;
    let mut layout = Layout::load(&Layout::default_path()).map_err(|e| e.to_string())?;
    if let Ok(e) = running(&state) {
        let ids: Vec<String> = e
            .cameras
            .iter()
            .map(|c| c.device_id.clone())
            .chain(e.xiaomi.iter().map(|x| x.id()))
            .collect();
        layout.reconcile(&ids);
    }
    Ok(layout)
}

#[tauri::command]
fn save_camera_layout(layout: kagaz_core::cameras::Layout) -> Result<(), String> {
    use kagaz_core::cameras::Layout;
    layout
        .save(&Layout::default_path())
        .map_err(|e| e.to_string())
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `KAGAZ_OPEN=cameras` opens the window on the camera grid and starts it;
/// `KAGAZ_OPEN=remote:<device>` on that computer's or phone's screen
/// (`kagaz remote open` starts the window so; `kagaz remote send` adds
/// `KAGAZ_SEND`, the files to offer once the session is open).
#[tauri::command]
fn startup_view() -> String {
    std::env::var("KAGAZ_OPEN").unwrap_or_default()
}

#[tauri::command]
fn default_scan_name(extension: String) -> String {
    format!(
        "scan-{}.{}",
        kagaz_core::localtime::now().file_stamp(),
        extension
    )
}

/// The phone's print dialog and Downloads folder (an empty plugin elsewhere).
#[cfg(mobile)]
fn phone_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    mobile::init()
}

#[cfg(not(mobile))]
fn phone_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("kagaz-phone").build()
}

/// The system the page runs on, told before the page loads, so it wears
/// that system's look from its first frame (ui/platform.js, ui/skins.css).
/// Any Linux desktop gets GNOME's: Kagaz's windows are GTK ones there.
fn os_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let os = if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "gnome"
    };
    tauri::plugin::Builder::new("kagaz-os")
        .js_init_script(format!("window.__KAGAZ_OS__ = \"{os}\";"))
        .build()
}

/// GNOME (and other systemd desktops) decide which app a window belongs to
/// from the systemd unit its process runs in. Started from a terminal,
/// Kagaz sits in the terminal's unit and the dock files its window under
/// the terminal (or an editor) with that app's icon. Move this process into
/// its own `app-kagaz-desktop-<pid>.scope`, the name a desktop launcher
/// would give it, so the dock matches it to Kagaz's entry. Best effort:
/// nothing happens without systemd, or when a launcher already did this.
#[cfg(target_os = "linux")]
fn own_app_scope() {
    let pid = std::process::id();
    let current = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    if current.contains("kagaz") || !current.contains("user@") {
        return;
    }
    // The unit name escapes the desktop id's dash, as the XDG scope naming asks.
    let unit = format!("app-kagaz\\x2ddesktop-{pid}.scope");
    let moved = std::process::Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            "StartTransientUnit",
            "ssa(sv)a(sa(sv))",
            &unit,
            "fail",
            "1",
            "PIDs",
            "au",
            "1",
            &pid.to_string(),
            "0",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !moved {
        return;
    }
    // The move is a systemd job; wait briefly so the window opens in the new scope.
    for _ in 0..20 {
        if std::fs::read_to_string("/proc/self/cgroup")
            .unwrap_or_default()
            .contains("kagaz")
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[allow(dead_code)] // the library build (lib.rs) starts at `run`
fn main() {
    run()
}

/// When Android's activity has to be given the app's window anew.
#[cfg(any(target_os = "android", test))]
#[derive(Default)]
struct Windows {
    /// The app's last window closed, and its process stayed.
    closed: bool,
    /// The activities there are to show it in.
    activities: usize,
    /// Those going away whose page is not cleaned up yet. That goes by the
    /// page's name, so a new page of that name would be cleaned up with it.
    leaving: usize,
}

#[cfg(any(target_os = "android", test))]
impl Windows {
    /// Something changed; whether a window is to be opened now.
    fn after(&mut self, change: impl FnOnce(&mut Windows)) -> bool {
        change(self);
        let open = self.closed && self.activities > 0 && self.leaving == 0;
        self.closed &= !open;
        open
    }
    fn shown(&mut self) {
        self.activities += 1;
    }
    fn gone(&mut self) {
        self.activities = self.activities.saturating_sub(1);
        self.leaving += 1;
    }
    fn cleaned(&mut self) {
        self.leaving = self.leaving.saturating_sub(1);
    }
}

#[cfg(test)]
#[test]
fn a_window_is_opened_again_once_the_old_one_is_cleaned_up() {
    let close = |w: &mut Windows| w.closed = true;
    // Opened, closed, and opened again later.
    let mut w = Windows::default();
    assert!(!w.after(Windows::shown) && !w.after(Windows::gone) && !w.after(close) && !w.after(Windows::cleaned));
    assert!(w.after(Windows::shown));
    // Android opens it anew before the old one goes, as after an update.
    assert!(!w.after(Windows::shown) && !w.after(Windows::gone) && !w.after(close));
    assert!(w.after(Windows::cleaned));
    // The same, told of the closing last.
    assert!(!w.after(Windows::shown) && !w.after(Windows::gone) && !w.after(Windows::cleaned));
    assert!(w.after(close));
    // An activity made anew with its window kept: nothing to open.
    assert!(!w.after(Windows::gone) && !w.after(Windows::shown) && !w.after(Windows::cleaned));
}

/// Android: closing Kagaz (swiping it away) destroys its window, which
/// would end the app and with it the doorbell line. While the person wants
/// to be rung, the process stays (the line's foreground service keeps it),
/// and the next time Kagaz is opened its new activity gets a new window.
/// Android can also open the app anew before it takes the old activity away,
/// as after an update: the new one gets its window when the old one is gone.
#[cfg(target_os = "android")]
mod reopen {
    use super::Windows;
    use std::ffi::c_void;
    use std::sync::{Mutex, MutexGuard, OnceLock};
    use tauri::{AppHandle, Manager};

    pub static APP: OnceLock<AppHandle> = OnceLock::new();
    static WINDOWS: Mutex<Windows> = Mutex::new(Windows { closed: false, activities: 0, leaving: 0 });

    fn windows() -> MutexGuard<'static, Windows> {
        WINDOWS.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called by MainActivity.onCreate (after the activity is registered).
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_MainActivity_kagazShown(_env: *mut c_void, _this: *mut c_void) {
        after(Windows::shown);
    }

    /// Called by MainActivity.onDestroy, before its window closes.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_MainActivity_kagazGone(_env: *mut c_void, _this: *mut c_void) {
        after(Windows::gone);
    }

    /// And once its page has been cleaned up.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_MainActivity_kagazCleaned(_env: *mut c_void, _this: *mut c_void) {
        after(Windows::cleaned);
    }

    /// Whether an activity is there though the last window has closed.
    pub fn empty_activity() -> bool {
        windows().activities > 0
    }

    /// The last window has closed and the process stays.
    pub fn closed() {
        after(|w| w.closed = true);
    }

    fn after(change: impl FnOnce(&mut Windows)) {
        if !windows().after(change) {
            return;
        }
        let Some(app) = APP.get().cloned() else {
            return;
        };
        // Not on Android's UI thread: building a window waits for it.
        std::thread::spawn(move || {
            if !app.webview_windows().is_empty() {
                return;
            }
            let Some(config) = app.config().app.windows.first().cloned() else {
                return;
            };
            match tauri::WebviewWindowBuilder::from_config(&app, &config).and_then(|b| b.build()) {
                Ok(_) => eprintln!("kagaz: window opened again"),
                Err(e) => eprintln!("kagaz: could not open the window again: {e}"),
            }
        });
    }

    /// The call went into (or out of) Android's picture-in-picture window:
    /// the page shows only the call while it is in one (KagazNative.kt).
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazNative_pip(
        _env: *mut std::ffi::c_void,
        _class: *mut std::ffi::c_void,
        on: u8,
    ) {
        if let Some(app) = APP.get() {
            use tauri::Emitter;
            let _ = app.emit("picture-in-picture", on != 0);
        }
    }

    /// The call's microphone, recorded by Kagaz itself (CallMic.kt): 8 kHz
    /// 16-bit mono, 40 ms at a time, into the call.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazNative_micPcm(
        env: jni::JNIEnv,
        _class: jni::objects::JClass,
        data: jni::objects::JByteArray,
    ) {
        let Some(app) = APP.get() else {
            return;
        };
        let Ok(bytes) = env.convert_byte_array(&data) else {
            return;
        };
        let pcm: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        super::calls::send_mic(app, &pcm);
    }

    /// What the call's microphone is doing (CallMic.kt, JSON), for the page
    /// (the "call-mic" event) and the call's log.
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazNative_micState(
        mut env: jni::JNIEnv,
        _class: jni::objects::JClass,
        state: jni::objects::JString,
    ) {
        let Some(app) = APP.get() else {
            return;
        };
        let Ok(s) = env.get_string(&state) else {
            return;
        };
        let s: String = s.into();
        kagaz_core::cameras::tapo::serve::log(&format!("call microphone: {s}"));
        use tauri::Emitter;
        let _ = app.emit("call-mic", s);
    }

    /// The ring notification (KagazNative.kt): 0 its card was tapped (show
    /// the ring), 1 Answer, 2 Decline; 3 Hang up (picture-in-picture).
    #[no_mangle]
    pub extern "system" fn Java_app_kagaz_KagazNative_ring(
        _env: *mut std::ffi::c_void,
        _class: *mut std::ffi::c_void,
        action: i32,
    ) {
        let Some(app) = APP.get().cloned() else {
            return;
        };
        // A door station on the network, if one rings; else the OneTouch call.
        std::thread::spawn(move || {
            if action == 3 {
                // Hang up, from the call's picture-in-picture window.
                if super::doorbell::in_call(&app) {
                    super::doorbell::hangup_here(&app);
                } else {
                    let _ = super::calls::calls_hangup(app);
                }
                return;
            }
            let door = super::doorbell::ringing(&app);
            match (action, door) {
                (0, _) => super::calls::open_ring(&app),
                (1, true) => {
                    super::calls::open_ring(&app);
                    super::doorbell::answer_here(&app, true);
                }
                (2, true) => super::doorbell::answer_here(&app, false),
                (1, false) => super::calls::answer_here(&app),
                (2, false) => super::calls::decline_here(&app),
                _ => {}
            }
        });
    }
}

/// GNOME keeps its dark style in a setting GTK 3 windows do not read, so a
/// dark desktop still got a light Kagaz. Hand it to GTK, which the window's
/// web view follows (the page's prefers-color-scheme), now and whenever it
/// changes. Desktops without that setting (KDE sets GTK's own) are left alone.
#[cfg(target_os = "linux")]
fn follow_dark_style() {
    use gtk::gio::prelude::*;
    use gtk::prelude::*;
    let Some(schema) = gtk::gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
    else {
        return;
    };
    if !schema.has_key("color-scheme") {
        return;
    }
    let settings = gtk::gio::Settings::new("org.gnome.desktop.interface");
    let apply = |s: &gtk::gio::Settings| {
        if let Some(gtk_settings) = gtk::Settings::default() {
            gtk_settings
                .set_gtk_application_prefer_dark_theme(s.string("color-scheme") == "prefer-dark");
        }
    };
    if settings.string("color-scheme") == "prefer-dark" {
        apply(&settings);
    }
    settings.connect_changed(Some("color-scheme"), move |s, _| apply(s));
    // The signal lasts as long as the settings object: keep it for the app's life.
    std::mem::forget(settings);
}

/// The app. The desktop starts it from `main`; Android and iOS load the
/// library (lib.rs) and start it here.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).as_deref() == Some("--session-helper") {
        let result = std::env::args().nth(2).ok_or_else(|| "Missing session helper request".to_string()).and_then(remote_helper::run);
        if result.is_err() { eprintln!("Kagaz could not start its session file helper."); }
        return;
    }
    #[cfg(target_os = "linux")]
    own_app_scope();
    let builder = tauri::Builder::default()
        // Closing a window that shows a session ends it; closing the
        // main one with sessions in windows of their own ends them all,
        // or leaves them (remote_windows.rs): the person is asked.
        .on_window_event(remote_windows::on_event)
        .manage(CameraState {
            engine: std::sync::Mutex::new(None),
            downloading: std::sync::Mutex::new(std::collections::HashSet::new()),
            pending_login: std::sync::Mutex::new(None),
        })
        .manage(doorbell::DoorbellState::new())
        .manage(printing::CopyState::default())
        .manage(printing::IdState::default())
        .manage(bench::Benches::default())
        .manage(calls::CallsState::default())
        .manage(onetouch::OneTouchState::default())
        .manage(media::Watches::default())
        .manage(remote_view::Viewers::default())
        .manage(remote_windows::SessionWindows::default())
        .manage(share_state())
        .manage(xiaomi::XiaomiState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(phone_plugin())
        .plugin(os_plugin());
    #[cfg(any(windows, target_os = "macos"))]
    let builder = builder.plugin(tvs::shortcuts());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(hearing::init());
    builder.plugin(tvs::init())
        .setup(|app| {
            #[cfg(target_os = "linux")]
            follow_dark_style();
            // Sharing this computer goes on again only if the person left
            // it on; otherwise nothing of it runs.
            #[cfg(not(mobile))]
            share::resume(app.handle());
            // A phone hands out its own folders for settings and caches.
            #[cfg(mobile)]
            {
                let p = app.path();
                kagaz_core::paths::set_app_dirs(
                    p.app_config_dir()?,
                    p.app_cache_dir()?,
                    p.app_data_dir()?,
                );
                #[cfg(target_os = "android")]
                let _ = reopen::APP.set(app.handle().clone());
            }
            // Fans: one kept connection per fan while it is in use.
            fans::start_links();
            // Fire light schedules while Kagaz is open (nothing until one is set).
            #[cfg(not(mobile))]
            lights::start_schedules(app.handle().clone());
            // Listen for the doorbell from the start: that is what it is for.
            let port = kagaz_core::intercom::stations::Stations::load().listen_port;
            doorbell::start(app.handle(), port);
            // And take the OneTouch account's calls, when signed in.
            calls::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            discover,
            nearby_sweep,
            nearby_look_closer,
            nearby_every_port,
            open_web,
            explain_device,
            scan_capabilities,
            choose_save_path,
            scan,
            default_scan_name,
            button_settings,
            button_settings_set,
            button_settings_reset,
            cameras_status,
            cameras_start,
            cameras_restart,
            camera_talk,
            phone_speaker,
            phone_call_audio,
            phone_call_mic,
            ring_in_dnd,
            rings_shown,
            doorbell_alerts,
            ring_dnd_settings,
            camera_talk_stop,
            media::camera_record_start,
            media::camera_record_stop,
            saving::save_folder,
            saving::save_folder_choose,
            saving::save_folder_reset,
            prefs::pref_get,
            prefs::pref_set,
            tvs::tvs_saved,
            tvs::tvs_search,
            tvs::tv_add,
            tvs::tv_add_at,
            tvs::tv_nickname,
            tvs::tv_volume,
            tv_remote::tv_remote_open,
            tv_remote::tv_remote_pair,
            tv_remote::tv_remote_code,
            tv_remote::tv_remote_press,
            tv_remote::tv_remote_text,
            tv_remote::tv_remote_app,
            tv_remote::tv_remote_close,
            tvs::tv_forget,
            tvs::tv_show,
            tvs::tv_showing,
            tvs::tv_stop,
            tvs::tv_system_sender,
            tvs::tv_phone,
            tvs::tv_controls,
            tvs::tv_control,
            private_share::private_state,
            private_share::private_setup,
            private_share::private_hide,
            private_share::private_in_place,
            private_share::private_start,
            private_share::private_stop,
            private_share::private_second,
            private_share::private_tv,
            private_share::private_tv_stop,
            private_share::private_preview,
            private_share::private_screen,
            private_share::private_sound,
            private_share::private_voice,
            #[cfg(not(mobile))]
            here::here_status,
            #[cfg(not(mobile))]
            here::here_set,
            #[cfg(not(mobile))]
            here::here_answer,
            #[cfg(not(mobile))]
            here::here_watch,
            #[cfg(not(mobile))]
            here::here_stop,
            saving::save_folder_open,
            saving::save_picture,
            xiaomi::xiaomi_signed_in,
            xiaomi::xiaomi_login_password,
            xiaomi::xiaomi_login_phone,
            xiaomi::xiaomi_login_captcha,
            xiaomi::xiaomi_login_code,
            xiaomi::xiaomi_qr_start,
            xiaomi::xiaomi_cancel,
            xiaomi::xiaomi_logout,
            xiaomi::xiaomi_open_page,
            recording_days,
            recording_clips,
            clock_correct,
            clock_uncorrect,
            playback_start,
            playback_clip,
            playback_state,
            playback_stop,
            download_recording,
            camera_layout,
            save_camera_layout,
            tapo_login,
            tapo_login_code,
            tapo_logout,
            startup_view,
            doorbell::doorbell_status,
            doorbell::doorbell_answer,
            doorbell::doorbell_decline,
            doorbell::doorbell_open_door,
            doorbell::doorbell_hangup,
            doorbell::doorbell_listen,
            doorbell::doorbell_stations,
            doorbell::doorbell_station_save,
            doorbell::doorbell_station_remove,
            doorbell::doorbell_probe,
            doorbell::doorbell_discover,
            printing::printer_status,
            printers::printers_saved,
            printers::printer_add,
            printers::printer_forget,
            printers::printers_seen,
            printers::printer_state,
            lights::lights_saved,
            lights::lights_scan,
            lights::lights_qr_start,
            lights::lights_alexa_start,
            lights::lights_alexa_check,
            lights::lights_alexa_routines,
            lights::lights_alexa_cancel,
            lights::lights_qr_check,
            lights::lights_qr_stop,
            lights::lights_project,
            lights::light_key,
            lights::light_send,
            lights::light_rename,
            lights::light_set_room,
            lights::light_forget,
            lights::light_bring_back,
            places::places_settle,
            places::places_here,
            places::place_change,
            lights::lights_wipro_signin,
            lights::lights_accounts_sync,
            lights::lights_account_fold,
            lights::lights_account_rename,
            lights::lights_setup_homes,
            lights::lights_setup_start,
            lights::lights_setup_check,
            lights::lights_setup_stop,
            lights::lights_wifi_now,
            lights::light_schedules,
            lights::light_schedule_set,
            lights::light_schedule_remove,
            lights::lights_location,
            lights::lights_location_set,
            lights::modes::lights_modes,
            lights::modes::lights_mode_save,
            lights::modes::lights_mode_remove,
            lights::modes::lights_mode_set,
            lights::lights_daylight,
            lights::lights_daylight_look,
            lights::lights_daylight_set,
            lights::light_daylight_resume,
            lights::lights_shows,
            lights::lights_music_scale,
            lights::lights_music_set,
            lights::lights_theatre_range,
            lights::lights_theatre_set,
            lights::lights_show_stop,
            fans::fans_saved,
            fans::fans_scan,
            lan::lan_allowed,
            lan::lan_ask,
            lan::lan_settings,
            fans::fans_bluetooth_ready,
            bluetooth::ble_nearby,
            fans::fan_add,
            fans::fan_forget,
            fans::fan_rename,
            fans::fan_set_room,
            purifiers::purifiers_saved,
            purifiers::purifiers_scan,
            purifiers::purifier_add,
            purifiers::purifier_forget,
            purifiers::purifier_rename,
            remote::remote_saved,
            remote::remote_check,
            remote::remote_nearby,
            remote::remote_tailscale_reader,
            remote::remote_describe,
            remote::remote_add,
            remote::remote_rename,
            remote::remote_forget,
            remote::remote_path_add,
            remote::remote_path_remove,
            remote::remote_settings,
            remote::remote_remember,
            remote::remote_rdp_mode,
            remote::remote_abilities,
            remote_view::remote_connect,
            remote_view::remote_input,
            remote_view::remote_painted,
            remote_view::remote_refresh,
            remote_view::remote_video_off,
            remote_view::remote_numbers,
            remote_view::remote_clipboard_push,
            remote_view::remote_send_files,
            remote_view::remote_fullscreen,
            remote_view::remote_keys,
            remote_view::remote_locks,
            remote_view::remote_pinch,
            remote_view::remote_pick_folder,
            remote_view::remote_graphics,
            remote_view::remote_drag_begin,
            remote_view::remote_drag_end,
            remote_view::remote_helper_running,
            remote_view::remote_helper_start,
            remote_view::remote_receive_enable,
            remote_view::remote_receive_begin,
            remote_view::remote_receive_end,
            remote_view::remote_fetch_their_files,
            remote_view::remote_drag_out,
            remote_view::remote_close_window,
            remote_windows::remote_windows,
            remote_windows::remote_window_open,
            remote_windows::remote_main_show,
            remote_windows::remote_close_all,
            remote::remote_windows_settings,
            remote::remote_pair_begin,
            #[cfg(not(mobile))]
            share::share_status,
            #[cfg(not(mobile))]
            share::share_settings,
            #[cfg(not(mobile))]
            share::share_send,
            #[cfg(not(mobile))]
            share::share_sessions,
            remote::remote_pair_finish,
            remote_view::remote_startup_files,
            remote_view::remote_disconnect,
            fans::fan_send,
            printing::print_queues,
            printing::choose_print_file,
            printing::print_file,
            calls::calls_status,
            calls::calls_enable,
            calls::calls_restart,
            calls::calls_answer,
            calls::calls_decline,
            calls::calls_hangup,
            calls::calls_call,
            calls::calls_press,
            calls::calls_audio,
            calls::calls_video,
            calls::calls_media,
            media::camera_watch,
            media::playback_watch,
            media::media_unwatch,
            media::page_log,
            onetouch::onetouch_watch,
            printing::upload_document,
            printing::copy_scan,
            printing::copy_print,
            printing::copy_discard,
            printing::id_scan_side,
            printing::scan_cancel,
            bench::bench_open_file,
            bench::bench_view,
            bench::bench_tidy,
            bench::bench_frames,
            bench::bench_crop_start,
            bench::bench_crop,
            bench::bench_compress,
            bench::bench_undo,
            bench::bench_reset,
            bench::bench_save,
            bench::bench_to_copy,
            bench::scan_to_bench,
            printing::id_picture,
            printing::copy_picture,
            scan_max_bytes,
            show_in_folder,
            printing::id_page,
            onetouch::onetouch_status,
            onetouch::onetouch_login,
            onetouch::onetouch_logout,
            onetouch::onetouch_reconnect,
            onetouch::onetouch_forget,
            onetouch::onetouch_refresh,
            onetouch::onetouch_live,
            onetouch::onetouch_stop,
            onetouch::onetouch_recordings,
            onetouch::onetouch_peek,
            ringtones::ringtones_list,
            ringtones::ringtones_set,
            ringtones::ring_style_set,
            ringtones::ringtone_audio,
            ringtones::ringtone_add,
            ringtones::ringtone_remove,
            onetouch::onetouch_history,
            onetouch::onetouch_people,
            onetouch::onetouch_family_invite,
            onetouch::onetouch_family_remove,
            otqr::onetouch_qr_decode,
            onetouch::onetouch_recording_media
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| {
            // A release Windows app has no console: a startup panic used
            // to look like nothing happened. Show the actual error locally
            // before exiting; do not write or upload a diagnostic log.
            #[cfg(windows)]
            {
                use windows::core::{w, PCWSTR};
                use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
                let text = format!(
                    "Kagaz could not start.\n\n{error}\n\nIf the error mentions WebView2, install or repair Microsoft Edge WebView2 Runtime, then try again."
                );
                let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Kagaz could not start"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
                }
                std::process::exit(1);
            }
            #[cfg(not(windows))]
            panic!("error while building the Kagaz window: {error}");
        })
        .run(|app, event| {
            // Android: the window was closed; keep the doorbell line, and
            // lights that move with the sound.
            #[cfg(target_os = "android")]
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = &event {
                if calls::wanted() || hearing::on() || reopen::empty_activity() {
                    api.prevent_exit();
                    eprintln!("kagaz: window closed; the process stays");
                    reopen::closed();
                    return;
                }
            }
            // Stop the camera engine when the window goes away, and let
            // go of the fans (a kept connection would block them).
            if let tauri::RunEvent::Exit = event {
                alexa::shutdown();
                fans::close_links();
                lights::end_show(std::time::Duration::from_secs(8));
                #[cfg(not(mobile))]
                share::shutdown(app);
                if let Some(state) = app.try_state::<CameraState>() {
                    if let Ok(mut guard) = state.engine.lock() {
                        guard.take();
                    }
                }
            }
        });
}

//! Private sharing in the window (kagaz-core `private_share`): the apps the
//! person hides, kept in `<config>/private-sharing.json`; turning the copy
//! on for a meeting; and showing it on a TV or on a second monitor. Apart
//! from ordinary mirroring (tvs.rs): its own page, its own session, its own
//! switch. Off at every start.
//!
//! GNOME on Wayland only so far; elsewhere the page is not offered.

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(not(target_os = "linux"))]
pub use elsewhere::*;

/// Elsewhere the page asks once, and stays away.
#[cfg(not(target_os = "linux"))]
mod elsewhere {
    const NOT_HERE: &str = "private sharing works on GNOME (Wayland) only so far";

    pub fn on_tv() -> Option<String> {
        None
    }
    #[tauri::command]
    pub fn private_state() -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({ "ready": "unsupported" }))
    }
    macro_rules! not_here {
        ($($name:ident),*) => {$(
            #[tauri::command]
            pub fn $name() -> Result<serde_json::Value, String> {
                Err(NOT_HERE.into())
            }
        )*};
    }
    not_here!(private_setup, private_hide, private_in_place, private_start, private_stop, private_second, private_tv, private_tv_stop, private_preview);
}

#[cfg(target_os = "linux")]
mod linux {
    use super::super::{blocking, tvs};
    use base64::Engine as _;
    use kagaz_core::private_share::{self as ps, App, Copy, InPlace, Monitor, Options, Ready, Sharing};
    use kagaz_core::tv::miracast::{Event, Pictures};
    use kagaz_core::tv::send::{self, Said};
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard};
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter};

    /// Kagaz's launcher, whose icon the copy has in a meeting's list.
    const APP_ID: &str = "kagaz-desktop";

    fn log(line: &str) {
        kagaz_core::cameras::tapo::serve::log(&format!("private sharing: {line}"));
    }

    // ---------- what is kept ----------

    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Kept {
        hidden: Vec<App>,
        in_place: InPlace,
    }

    static KEPT: Mutex<()> = Mutex::new(());

    fn path() -> std::path::PathBuf {
        kagaz_core::paths::config_dir().join("private-sharing.json")
    }

    /// The list. One that cannot be read is an error, not an empty list:
    /// an app the person hid must not come back unseen.
    fn read() -> Result<Kept, String> {
        match std::fs::read_to_string(path()) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("the list of hidden apps ({}) cannot be read: {e}", path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(format!("the list of hidden apps cannot be read: {e}")),
        }
    }

    fn update(change: impl FnOnce(&mut Kept)) -> Result<Kept, String> {
        let _one = KEPT.lock().map_err(|e| e.to_string())?;
        let mut k = read()?;
        change(&mut k);
        let p = path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&k).map_err(|e| e.to_string())?;
        // Whole or not at all.
        let new = p.with_extension("json.new");
        std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, &p)).map_err(|e| format!("could not save the list: {e}"))?;
        Ok(k)
    }

    /// Hides `app`, or shows it again. The names it goes by now join those
    /// it went by before.
    fn hide(list: &mut Vec<App>, app: App, on: bool) {
        let same = |a: &App| a.id == app.id || a.names.contains(&app.id) || app.names.contains(&a.id);
        let before: Vec<String> = list.iter().filter(|a| same(a)).flat_map(|a| a.names.clone()).collect();
        list.retain(|a| !same(a));
        if on {
            let mut app = App { windows: 0, ..app };
            for n in before.into_iter().chain([app.id.clone()]) {
                if !app.names.contains(&n) {
                    app.names.push(n);
                }
            }
            list.push(app);
            list.sort_by_key(|a| a.name.to_lowercase());
        }
    }

    fn options(k: &Kept, monitor: Option<i32>, second: Option<i32>) -> Options {
        Options { hidden: k.hidden.iter().flat_map(|a| a.names.clone()).collect(), look: k.in_place, monitor, second }
    }

    // ---------- what is on ----------

    struct Live {
        sharing: Sharing,
        monitor: Option<i32>,
        second: Option<i32>,
        /// The copy's pictures for the page, while it asks for them.
        preview: Option<(Copy, Instant)>,
    }

    #[derive(Debug, Clone, Serialize)]
    struct OnTv {
        name: String,
        /// "starting", "playing" or "ending".
        phase: &'static str,
    }

    static LIVE: Mutex<Option<Live>> = Mutex::new(None);
    static TV: Mutex<Option<OnTv>> = Mutex::new(None);
    static TV_STOP: AtomicBool = AtomicBool::new(false);
    /// The last thing that went wrong or ended by itself, for the page.
    static NOTE: Mutex<Option<String>> = Mutex::new(None);

    fn live() -> MutexGuard<'static, Option<Live>> {
        LIVE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tv() -> MutexGuard<'static, Option<OnTv>> {
        TV.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note(text: Option<String>) {
        *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = text;
    }

    /// The TV the copy is on, for ordinary mirroring to keep away from.
    pub fn on_tv() -> Option<String> {
        tv().as_ref().map(|t| t.name.clone())
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Row {
        #[serde(flatten)]
        app: App,
        hidden: bool,
        /// Its icon, as a data: address.
        picture: Option<String>,
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct State {
        ready: Ready,
        on: bool,
        apps: Vec<Row>,
        in_place: InPlace,
        monitors: Vec<Monitor>,
        monitor: Option<i32>,
        second: Option<i32>,
        tv: Option<OnTv>,
        title: &'static str,
        note: Option<String>,
    }

    fn state(app: &AppHandle) -> Result<State, String> {
        let ready = ps::ready();
        let kept = read()?;
        let look = if ready == Ready::Yes { ps::look()? } else { ps::Look::default() };
        // Those open now, then those hidden before and not open.
        let mut apps: Vec<(App, bool)> = Vec::new();
        for a in look.apps {
            let hidden = kept.hidden.iter().any(|h| h.id == a.id || h.names.contains(&a.id));
            apps.push((a, hidden));
        }
        for h in &kept.hidden {
            if !apps.iter().any(|(a, _)| a.id == h.id || h.names.contains(&a.id)) {
                apps.push((h.clone(), true));
            }
        }
        apps.sort_by_key(|(a, _)| a.name.to_lowercase());
        let mut pictures = icons(app, apps.iter().map(|(a, _)| a.icon.clone()).collect());
        let (on, monitor, second) = live().as_ref().map_or((false, None, None), |l| (true, l.monitor, l.second));
        Ok(State {
            ready,
            on,
            apps: apps.into_iter().map(|(app, hidden)| Row { picture: pictures.remove(&app.icon).flatten(), app, hidden }).collect(),
            in_place: kept.in_place,
            monitors: look.monitors,
            monitor,
            second,
            tv: tv().clone(),
            title: ps::TITLE,
            note: NOTE.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        })
    }

    /// Runs on the window's own thread (GTK's), and waits for it.
    fn on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(f());
        })
        .ok()?;
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// The icons, as the desktop's own theme draws them.
    fn icons(app: &AppHandle, wanted: Vec<String>) -> HashMap<String, Option<String>> {
        static SEEN: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let seen = seen.get_or_insert_with(HashMap::new);
        let new: Vec<String> = wanted.iter().filter(|w| !w.is_empty() && !seen.contains_key(*w)).cloned().collect();
        if !new.is_empty() {
            let files = on_main(app, move || {
                use gtk::prelude::*;
                let theme = gtk::IconTheme::default();
                new.into_iter()
                    .map(|w| {
                        let file = gtk::gio::Icon::for_string(&w)
                            .ok()
                            .and_then(|i| theme.as_ref()?.lookup_by_gicon(&i, 64, gtk::IconLookupFlags::empty()))
                            .and_then(|i| i.filename());
                        (w, file)
                    })
                    .collect::<Vec<_>>()
            });
            for (w, file) in files.unwrap_or_default() {
                let data = file.and_then(|f| {
                    let kind = match f.extension()?.to_str()? {
                        "svg" => "svg+xml",
                        "png" => "png",
                        _ => return None,
                    };
                    let bytes = std::fs::read(&f).ok().filter(|b| b.len() < 512 * 1024)?;
                    Some(format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
                });
                seen.insert(w, data);
            }
        }
        wanted.into_iter().map(|w| (w.clone(), seen.get(&w).cloned().flatten())).collect()
    }

    fn changed(app: &AppHandle) {
        let _ = app.emit("private-changed", ());
    }

    // ---------- the page's commands ----------

    #[tauri::command]
    pub async fn private_state(app: AppHandle) -> Result<State, String> {
        blocking(move || state(&app)).await
    }

    /// Puts GNOME's part in place and turns it on in GNOME's settings; it
    /// loads at the next sign-in.
    #[tauri::command]
    pub async fn private_setup(app: AppHandle) -> Result<State, String> {
        blocking(move || {
            ps::install()?;
            on_main(&app, enable).ok_or("the desktop's settings did not answer")??;
            log("GNOME's part is in place; it loads at the next sign-in");
            state(&app)
        })
        .await
    }

    /// Adds the extension to those GNOME runs, leaving the others as they are.
    fn enable() -> Result<(), String> {
        use gtk::gio::prelude::*;
        const SHELL: &str = "org.gnome.shell";
        gtk::gio::SettingsSchemaSource::default().and_then(|s| s.lookup(SHELL, true)).ok_or("GNOME's settings were not found")?;
        let s = gtk::gio::Settings::new(SHELL);
        if s.boolean("disable-user-extensions") {
            return Err("GNOME's extensions are all turned off. Turn them on in the Extensions app, then try again.".into());
        }
        let list = |key: &str| s.strv(key).iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let off = list("disabled-extensions");
        if off.iter().any(|x| x == ps::UUID) {
            let kept: Vec<&str> = off.iter().map(String::as_str).filter(|x| *x != ps::UUID).collect();
            s.set_strv("disabled-extensions", kept).map_err(|e| e.to_string())?;
        }
        let on = list("enabled-extensions");
        if !on.iter().any(|x| x == ps::UUID) {
            let with: Vec<&str> = on.iter().map(String::as_str).chain([ps::UUID]).collect();
            s.set_strv("enabled-extensions", with).map_err(|e| e.to_string())?;
        }
        gtk::gio::Settings::sync();
        Ok(())
    }

    /// The list or the look, as it is now, to a copy that is on.
    fn apply(k: &Kept) -> Result<(), String> {
        match live().as_ref() {
            Some(l) => l.sharing.set(&options(k, l.monitor, l.second)),
            None => Ok(()),
        }
    }

    #[tauri::command]
    pub async fn private_hide(app: AppHandle, id: String, on: bool) -> Result<State, String> {
        blocking(move || {
            let known = ps::look().map(|l| l.apps).unwrap_or_default().into_iter().chain(read()?.hidden).find(|a| a.id == id);
            let one = known.ok_or("that app is not open now")?;
            let k = update(|k| hide(&mut k.hidden, one, on))?;
            applied(&app, &k)
        })
        .await
    }

    #[tauri::command]
    pub async fn private_in_place(app: AppHandle, what: InPlace) -> Result<State, String> {
        blocking(move || {
            let k = update(|k| k.in_place = what)?;
            applied(&app, &k)
        })
        .await
    }

    /// A list that could not reach the copy ends the copy: it would go on
    /// showing what the person just hid.
    fn applied(app: &AppHandle, k: &Kept) -> Result<State, String> {
        if let Err(e) = apply(k) {
            off(app, Some(format!("Private sharing stopped, because the change did not reach it: {e}")));
        }
        state(app)
    }

    fn on(app: &AppHandle, monitor: Option<i32>, second: Option<i32>) -> Result<(), String> {
        let mut l = live();
        if l.is_some() {
            return Ok(());
        }
        let k = read()?;
        if k.hidden.is_empty() {
            return Err("Choose an app to hide first.".into());
        }
        let sharing = ps::start(APP_ID, &options(&k, monitor, second))?;
        log(&format!("on, {} app(s) hidden", k.hidden.len()));
        note(None);
        *l = Some(Live { sharing, monitor, second, preview: None });
        drop(l);
        watch(app.clone());
        Ok(())
    }

    /// Off: the TV first, then the copy.
    fn off(app: &AppHandle, why: Option<String>) {
        TV_STOP.store(true, Ordering::SeqCst);
        let was = live().take();
        if was.is_some() {
            log(why.as_deref().unwrap_or("off"));
            note(why);
        }
        drop(was);
        changed(app);
    }

    /// Hears when the desktop ends the copy, and lets go of the page's
    /// pictures once it stops asking.
    fn watch(app: AppHandle) {
        let _ = std::thread::Builder::new().name("kagaz-private-watch".into()).spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let why = {
                let mut l = live();
                let Some(l) = l.as_mut() else { return };
                if l.preview.as_ref().is_some_and(|(_, asked)| asked.elapsed() > Duration::from_secs(4)) {
                    l.preview = None;
                }
                l.sharing.ended()
            };
            if let Some(why) = why {
                let why = if why.is_empty() { "The desktop ended it.".to_string() } else { why };
                off(&app, Some(format!("Private sharing stopped. {why}")));
                return;
            }
        });
    }

    #[tauri::command]
    pub async fn private_start(app: AppHandle, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            on(&app, monitor, None)?;
            state(&app)
        })
        .await
    }

    #[tauri::command]
    pub async fn private_stop(app: AppHandle) -> Result<State, String> {
        blocking(move || {
            off(&app, None);
            state(&app)
        })
        .await
    }

    /// The copy over a second monitor (a room's screen on a cable), or no
    /// longer (`None`).
    #[tauri::command]
    pub async fn private_second(app: AppHandle, second: Option<i32>, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            if second.is_some() {
                on(&app, monitor, None)?;
            }
            if let Some(l) = live().as_mut() {
                l.sharing.set(&options(&read()?, l.monitor, second))?;
                l.second = second;
            }
            state(&app)
        })
        .await
    }

    // ---------- on a TV ----------

    /// The copy on the TV called `name`: the picture only. The computer's
    /// sound stays here, as it would carry the hidden apps' sounds too.
    #[tauri::command]
    pub async fn private_tv(app: AppHandle, name: String, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            if let Some(t) = tvs::tv_showing() {
                return Err(format!("Your whole screen is on {t} now. Stop mirroring there first."));
            }
            if let Some(t) = on_tv() {
                return Err(format!("It is already on {t}."));
            }
            on(&app, monitor, None)?;
            *tv() = Some(OnTv { name: name.clone(), phase: "starting" });
            TV_STOP.store(false, Ordering::SeqCst);
            let a = app.clone();
            let spawned = std::thread::Builder::new().name("kagaz-private-tv".into()).spawn(move || {
                log(&format!("to {name}"));
                let result = session(&a, &name);
                *tv() = None;
                match &result {
                    Ok(l) => log(&format!("[ended] {l}")),
                    Err(e) => {
                        log(&format!("[failed] {e}"));
                        note(Some(format!("It did not go on to {name}: {e}")));
                    }
                }
                changed(&a);
            });
            if let Err(e) = spawned {
                *tv() = None;
                return Err(e.to_string());
            }
            state(&app)
        })
        .await
    }

    #[tauri::command]
    pub async fn private_tv_stop(app: AppHandle) -> Result<State, String> {
        blocking(move || {
            if let Some(t) = tv().as_mut() {
                t.phase = "ending";
            }
            TV_STOP.store(true, Ordering::SeqCst);
            state(&app)
        })
        .await
    }

    fn session(app: &AppHandle, name: &str) -> Result<String, String> {
        use kagaz_core::tv::miracast::{video, Options};
        let engine = video::Engine::from_settings();
        let mut pictures = match live().as_ref() {
            Some(l) => l.sharing.pictures(engine.wants_gpu_pictures())?,
            None => return Err("private sharing is off".into()),
        };
        let opts = Options {
            name: "Kagaz".into(),
            max_height: 1080,
            engine,
            priority: video::Priority::from_settings(),
            length: None,
            wait: Duration::from_secs(30),
        };
        let mut noted = None::<Instant>;
        let typed = tvs::typed_address(name);
        let report = send::mirror_named(typed.as_deref().unwrap_or(name), None, &opts, &mut pictures, &TV_STOP, |s| match s {
            Said::Line(l) => log(&l),
            Said::Event(e) => {
                if matches!(e, Event::Playing(_)) {
                    if let Some(t) = tv().as_mut().filter(|t| t.phase == "starting") {
                        t.phase = "playing";
                    }
                    changed(app);
                }
                // Its running numbers, every half a minute.
                let numbers = matches!(e, Event::Progress { .. });
                if !numbers || noted.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                    if numbers {
                        noted = Some(Instant::now());
                    }
                    if let Some(l) = send::describe(&e) {
                        log(l.trim());
                    }
                }
            }
        })?;
        Ok(send::ended(&report))
    }

    // ---------- what the others see ----------

    /// The copy as it is now, small, as a data: address; `None` when off.
    #[tauri::command]
    pub async fn private_preview() -> Result<Option<String>, String> {
        blocking(|| {
            let mut l = live();
            let Some(l) = l.as_mut() else { return Ok(None) };
            let (mut copy, _) = match l.preview.take() {
                Some(p) => p,
                None => (l.sharing.pictures(true)?, Instant::now()),
            };
            let (w, h) = l.sharing.size();
            let (w, h) = (640, (640 * h / w.max(1)).max(1) & !1);
            let rgb: Vec<u8> = copy.picture(Duration::ZERO, w as usize, h as usize).chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            l.preview = Some((copy, Instant::now()));
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
                .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))))
        })
        .await
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn app(id: &str, names: &[&str]) -> App {
            App { id: id.into(), name: id.into(), names: names.iter().map(|n| n.to_string()).collect(), icon: String::new(), windows: 2 }
        }

        #[test]
        fn an_app_is_hidden_by_every_name_it_has_had() {
            let mut list = Vec::new();
            // First seen before GNOME knew its launcher, then after.
            hide(&mut list, app("class:chat", &["class:chat"]), true);
            hide(&mut list, app("chat.desktop", &["chat.desktop", "class:chat"]), true);
            hide(&mut list, app("notes.desktop", &["notes.desktop"]), true);
            hide(&mut list, app("chat.desktop", &["chat.desktop"]), true);
            assert_eq!(list.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["chat.desktop", "notes.desktop"]);
            let k = Kept { hidden: list.clone(), in_place: InPlace::Gone };
            let names = options(&k, None, None).hidden;
            assert!(names.contains(&"class:chat".to_string()) && names.contains(&"chat.desktop".to_string()));
            hide(&mut list, app("chat.desktop", &["chat.desktop"]), false);
            assert_eq!(list.len(), 1);
        }

        /// The set-up as the page's button does it, only in the sealed test
        /// desktop (kagaz-core tests/private-share/run.sh setup).
        #[test]
        #[ignore]
        fn sealed_setup() {
            use gtk::gio::prelude::*;
            assert!(std::env::var_os("KAGAZ_TEST_SESSION").is_some(), "only in the sealed test desktop");
            let list = || gtk::gio::Settings::new("org.gnome.shell").strv("enabled-extensions").iter().map(|x| x.to_string()).collect::<Vec<_>>();
            assert_eq!(list(), ["another@example.org"]);
            assert_eq!(ps::ready(), Ready::Missing);
            ps::install().unwrap();
            enable().unwrap();
            enable().unwrap();
            assert_eq!(list(), ["another@example.org", ps::UUID], "added once, the other kept");
            assert_eq!(ps::ready(), Ready::SignIn);
        }

        #[test]
        fn a_kept_list_is_read_back() {
            let k = Kept { hidden: vec![app("chat.desktop", &["chat.desktop"])], in_place: InPlace::Glass };
            let t = serde_json::to_string(&k).unwrap();
            let back: Kept = serde_json::from_str(&t).unwrap();
            assert_eq!(back.hidden, k.hidden);
            assert_eq!(back.in_place, InPlace::Glass);
        }
    }
}

//! Private sharing in the window (kagaz-core `private_share`): the apps the
//! person hides, kept in `<config>/private-sharing.json`; turning the copy
//! on for a meeting; and showing it on a TV or on a second monitor. Apart
//! from ordinary mirroring (tvs.rs): its own page, its own session, its own
//! switch. Off at every start.
//!
//! One list of the apps: each is in the picture or not, and heard by the
//! others or not. With no picture at all, a TV plays the sound and shows a
//! plain sign; a meeting hears it through a microphone of Kagaz's.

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
    not_here!(private_setup, private_hide, private_in_place, private_start, private_stop, private_second, private_tv, private_tv_stop, private_preview, private_screen, private_sound, private_voice);
}

#[cfg(target_os = "linux")]
mod linux {
    use super::super::{blocking, tvs};
    use base64::Engine as _;
    use kagaz_core::private_share::card::Shown;
    use kagaz_core::private_share::meeting::{self, Microphone};
    use kagaz_core::private_share::sound::{self, Fate, Rules, Sources, ToTv};
    use kagaz_core::private_share::{self as ps, App, Copy, InPlace, Monitor, Options, Ready, Sharing};
    use kagaz_core::tv::miracast::{external, Event, Pictures};
    use kagaz_core::tv::send::{self, Said, Via};
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard, OnceLock};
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
        /// Not in the picture.
        hidden: Vec<App>,
        in_place: InPlace,
        /// No picture at all: a TV gets the sound only.
        no_screen: bool,
        /// Heard by the others, hidden from the picture or not.
        heard: Vec<App>,
        /// Every app is, but the hidden ones and those in `quiet`.
        all_heard: bool,
        quiet: Vec<App>,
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

    fn same(a: &App, b: &App) -> bool {
        a.id == b.id || a.names.contains(&b.id) || b.names.contains(&a.id)
    }

    fn within(list: &[App], app: &App) -> bool {
        list.iter().any(|a| same(a, app))
    }

    /// Hides `app`, or shows it again. The names it goes by now join those
    /// it went by before.
    fn hide(list: &mut Vec<App>, app: App, on: bool) {
        let before: Vec<String> = list.iter().filter(|a| same(a, &app)).flat_map(|a| a.names.clone()).collect();
        list.retain(|a| !same(a, &app));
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

    /// Whether an app's sound goes to the others, by the person's choice. With
    /// every app heard, a hidden one still is not unless they say so, and
    /// neither are Kagaz's own sounds (a doorbell's ring).
    fn heard(k: &Kept, app: &App) -> bool {
        within(&k.heard, app) || k.all_heard && !within(&k.hidden, app) && !within(&k.quiet, app) && !own(app)
    }

    fn own(app: &App) -> bool {
        app.id == format!("{APP_ID}.desktop")
    }

    fn rules(k: &Kept) -> Rules {
        let names = |list: Vec<App>| list.into_iter().map(|a| a.names.into_iter().chain([a.id]).collect()).collect::<Vec<Vec<String>>>();
        let without = |list: &[App], but: &[App]| list.iter().filter(|a| !within(but, a)).cloned().collect::<Vec<_>>();
        let kagaz = App { id: format!("{APP_ID}.desktop"), name: String::new(), names: vec![], icon: String::new(), windows: 0 };
        let off = [&k.hidden[..], &k.quiet[..], &[kagaz]].concat();
        Rules { on: names(k.heard.clone()), off: names(without(&off, &k.heard)), others: k.all_heard }
    }

    // ---------- what is on ----------

    struct Live {
        sharing: Sharing,
        monitor: Option<i32>,
        second: Option<i32>,
        /// Turned on for a meeting, not only for a TV or a second screen.
        meeting: bool,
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
    /// The TV gets no picture of the screen now.
    static NO_SCREEN: AtomicBool = AtomicBool::new(false);
    /// The apps' sound to the TV the session is on.
    static SOUND: Mutex<Option<ToTv>> = Mutex::new(None);
    /// The last thing that went wrong or ended by itself, for the page.
    static NOTE: Mutex<Option<String>> = Mutex::new(None);
    /// A meeting is on: with the copy, Kagaz's microphone, or both.
    static MEETING: AtomicBool = AtomicBool::new(false);
    /// The apps' sound and the person's voice, for the meeting.
    static MIC: Mutex<Option<Microphone>> = Mutex::new(None);

    fn live() -> MutexGuard<'static, Option<Live>> {
        LIVE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tv() -> MutexGuard<'static, Option<OnTv>> {
        TV.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sound_now() -> MutexGuard<'static, Option<ToTv>> {
        SOUND.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mic() -> MutexGuard<'static, Option<Microphone>> {
        MIC.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn can_mic() -> bool {
        static CAN: OnceLock<bool> = OnceLock::new();
        *CAN.get_or_init(meeting::available)
    }

    /// Whether any app's sound is on.
    fn any_heard(k: &Kept) -> bool {
        k.all_heard || !k.heard.is_empty()
    }

    /// Kagaz's microphone, once a meeting is on and an app's sound is. It
    /// then stays until the meeting is turned off: one that came and went
    /// would have to be chosen again there each time.
    fn mic_wanted(app: &AppHandle, k: &Kept) -> Result<(), String> {
        let mut m = mic();
        if let Some(m) = m.as_ref() {
            m.set(rules(k));
            return Ok(());
        }
        if !MEETING.load(Ordering::SeqCst) || !any_heard(k) {
            return Ok(());
        }
        if !can_mic() {
            return Err("this computer's sound system is too old for a microphone of Kagaz's own".into());
        }
        let a = app.clone();
        *m = Some(Microphone::start(rules(k), false, move || changed(&a))?);
        log("the meeting has Kagaz's microphone");
        Ok(())
    }

    fn end_meeting() {
        MEETING.store(false, Ordering::SeqCst);
        // Not while the lock is held: what it still says is heard first.
        let was = mic().take();
        if was.is_some() {
            log("Kagaz's microphone is gone");
        }
        drop(was);
    }

    fn can_sound() -> bool {
        static CAN: OnceLock<bool> = OnceLock::new();
        *CAN.get_or_init(sound::available)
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
        heard: bool,
        playing: bool,
        /// Its sound stays here although it is on: the app it cannot be told
        /// from.
        held: Option<String>,
        /// It listens to Kagaz's microphone: its sound is the others' own,
        /// and is not sent back to them.
        in_meeting: bool,
        /// Its icon, as a data: address.
        picture: Option<String>,
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct State {
        ready: Ready,
        on: bool,
        meeting: bool,
        /// A TV gets a picture, not the sound only.
        screen: bool,
        /// This computer can send its apps' sound.
        can_sound: bool,
        /// It can be a meeting's microphone.
        can_mic: bool,
        /// Kagaz's microphone, while it is there, and its name.
        mic: Option<meeting::Status>,
        mic_title: &'static str,
        all_heard: bool,
        /// Sounds playing now that are of no known app: they stay here.
        unknown: u32,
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
        let now = if can_sound() { sound::sources() } else { Ok(Sources::default()) };
        let now = now.unwrap_or_else(|e| {
            log(&e);
            Sources::default()
        });
        // Those open now, those with a sound, and those chosen before.
        let mut apps: Vec<App> = look.apps;
        for a in now.apps.iter().map(|s| &s.app).chain(&kept.hidden).chain(&kept.heard).chain(&kept.quiet) {
            if !within(&apps, a) {
                apps.push(a.clone());
            }
        }
        apps.sort_by_key(|a| a.name.to_lowercase());
        let pictures = icons(app, apps.iter().map(|a| a.icon.clone()).collect());
        let r = rules(&kept);
        let mic = mic().as_ref().map(Microphone::status);
        let row = |app: App| {
            let its = now.apps.iter().find(|s| same(&s.app, &app)).map(|s| (s.app.id.clone(), s.playing));
            let held = its.as_ref().filter(|(id, _)| now.fate(id, &r) == Some(Fate::Held)).and_then(|(id, _)| {
                kept.hidden.iter().chain(&kept.quiet).find(|h| !same(h, &app) && now.can_be(id, &h.names)).map(|h| h.name.clone())
            });
            Row {
                hidden: within(&kept.hidden, &app),
                heard: heard(&kept, &app),
                playing: its.is_some_and(|(_, playing)| playing),
                held,
                in_meeting: mic.as_ref().is_some_and(|m| within(&m.used_by, &app)),
                picture: pictures.get(&app.icon).cloned().flatten(),
                app,
            }
        };
        let (on, monitor, second) = live().as_ref().map_or((false, None, None), |l| (true, l.monitor, l.second));
        Ok(State {
            ready,
            on,
            meeting: MEETING.load(Ordering::SeqCst),
            screen: !kept.no_screen && ready == Ready::Yes,
            can_sound: can_sound(),
            can_mic: can_mic(),
            mic_title: meeting::TITLE,
            all_heard: kept.all_heard,
            unknown: now.unknown,
            apps: apps.into_iter().map(row).collect(),
            mic,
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
        // The sound first: it is shut until the change is in effect.
        if let Some(s) = sound_now().as_ref() {
            s.set(rules(k));
        }
        if let Some(m) = mic().as_ref() {
            m.set(rules(k));
        }
        match live().as_ref() {
            Some(l) => l.sharing.set(&options(k, l.monitor, l.second)),
            None => Ok(()),
        }
    }

    #[tauri::command]
    pub async fn private_hide(app: AppHandle, id: String, on: bool) -> Result<State, String> {
        blocking(move || {
            let one = known(&id)?;
            let k = update(|k| {
                // Hidden, it is not heard either, whatever was chosen before.
                if on {
                    hide(&mut k.heard, one.clone(), false);
                }
                hide(&mut k.hidden, one, on);
            })?;
            applied(&app, &k)
        })
        .await
    }

    /// The app of that name, open now, playing or chosen before.
    fn known(id: &str) -> Result<App, String> {
        let k = read()?;
        let open = ps::look().map(|l| l.apps).unwrap_or_default();
        let find = |mut list: Box<dyn Iterator<Item = App>>| list.find(|a| a.id == id);
        find(Box::new(open.into_iter().chain(k.hidden).chain(k.heard).chain(k.quiet)))
            .or_else(|| find(Box::new(sound::sources().ok()?.apps.into_iter().map(|s| s.app))))
            .ok_or_else(|| "that app is not open now".into())
    }

    /// One app's sound on the TV or here; every app's with no `id`.
    #[tauri::command]
    pub async fn private_sound(app: AppHandle, id: Option<String>, on: bool) -> Result<State, String> {
        blocking(move || {
            let one = id.as_deref().map(known).transpose()?;
            let k = update(|k| match one {
                None => {
                    k.all_heard = on;
                    k.quiet.clear();
                    // Off is off for all; on leaves a hidden app's own yes.
                    if !on {
                        k.heard.clear();
                    }
                }
                Some(one) => {
                    let by_itself = !within(&k.hidden, &one) && !own(&one) && k.all_heard;
                    hide(&mut k.heard, one.clone(), on && !by_itself);
                    hide(&mut k.quiet, one, !on && by_itself);
                }
            })?;
            if let Err(e) = mic_wanted(&app, &k) {
                note(Some(format!("The meeting hears no app: {e}.")));
            }
            applied(&app, &k)
        })
        .await
    }

    /// A picture for the TV, or the sound only. Turned off, the copy ends at
    /// once wherever it is; a TV plays on.
    #[tauri::command]
    pub async fn private_screen(app: AppHandle, on: bool, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            let meeting = MEETING.load(Ordering::SeqCst);
            if on && (on_tv().is_some() || meeting) {
                self::on(&app, monitor, meeting)?;
            }
            update(|k| k.no_screen = !on)?;
            NO_SCREEN.store(!on, Ordering::SeqCst);
            if !on {
                end_copy("the picture was turned off");
                // A meeting goes on with the sound, if it has that.
                if mic().is_none() {
                    MEETING.store(false, Ordering::SeqCst);
                }
                changed(&app);
            }
            state(&app)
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

    fn on(app: &AppHandle, monitor: Option<i32>, meeting: bool) -> Result<(), String> {
        let mut l = live();
        if let Some(l) = l.as_mut() {
            l.meeting |= meeting;
            return Ok(());
        }
        let k = read()?;
        if k.hidden.is_empty() {
            return Err("Turn off the screen of an app first. To show everything, use TVs & displays.".into());
        }
        let sharing = ps::start(APP_ID, &options(&k, monitor, None))?;
        log(&format!("on, {} app(s) hidden", k.hidden.len()));
        note(None);
        *l = Some(Live { sharing, monitor, second: None, meeting, preview: None });
        drop(l);
        watch(app.clone());
        Ok(())
    }

    fn end_copy(why: &str) {
        let was = live().take();
        if was.is_some() {
            log(&format!("the copy ended: {why}"));
        }
        drop(was);
    }

    /// The copy ends once nothing shows it: no meeting, TV or second screen.
    fn end_unused() {
        if on_tv().is_none() && live().as_ref().is_some_and(|l| !l.meeting && l.second.is_none()) {
            end_copy("nothing shows it now");
        }
    }

    /// Off: the TV first, then the copy.
    fn off(app: &AppHandle, why: Option<String>) {
        TV_STOP.store(true, Ordering::SeqCst);
        let was = live().take();
        if mic().is_none() {
            MEETING.store(false, Ordering::SeqCst);
        }
        if was.is_some() {
            log(why.as_deref().unwrap_or("off"));
            let still = if MEETING.load(Ordering::SeqCst) { " The meeting still hears you and the apps you chose." } else { "" };
            note(why.map(|w| w + still));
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

    fn picture_wanted() -> Result<(), String> {
        if read()?.no_screen {
            return Err("The screen is off for all apps. Turn it on first.".into());
        }
        Ok(())
    }

    /// For a meeting: the copy as a window to share there, unless the screen
    /// is off for all apps, and Kagaz's microphone, if an app's sound is on.
    #[tauri::command]
    pub async fn private_start(app: AppHandle, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            let k = read()?;
            let no_screen = k.no_screen || ps::ready() != Ready::Yes;
            if no_screen && !any_heard(&k) {
                return Err("Turn on the sound of an app first.".into());
            }
            note(None);
            if !no_screen {
                on(&app, monitor, true)?;
            }
            MEETING.store(true, Ordering::SeqCst);
            if let Err(e) = mic_wanted(&app, &k) {
                if no_screen {
                    MEETING.store(false, Ordering::SeqCst);
                    return Err(e);
                }
                note(Some(format!("The meeting sees the picture, but hears no app: {e}.")));
            }
            state(&app)
        })
        .await
    }

    /// The person's voice in the meeting; the apps go on.
    #[tauri::command]
    pub async fn private_voice(app: AppHandle, on: bool) -> Result<State, String> {
        blocking(move || {
            mic().as_ref().ok_or("Kagaz's microphone is not on")?.mute(!on);
            state(&app)
        })
        .await
    }

    #[tauri::command]
    pub async fn private_stop(app: AppHandle) -> Result<State, String> {
        blocking(move || {
            if let Some(l) = live().as_mut() {
                l.meeting = false;
            }
            end_meeting();
            end_unused();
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
                picture_wanted()?;
                on(&app, monitor, false)?;
            }
            if let Some(l) = live().as_mut() {
                l.sharing.set(&options(&read()?, l.monitor, second))?;
                l.second = second;
            }
            end_unused();
            state(&app)
        })
        .await
    }

    // ---------- on a TV ----------

    /// The copy, or only the chosen apps' sound, on the TV called `name`.
    #[tauri::command]
    pub async fn private_tv(app: AppHandle, name: String, monitor: Option<i32>) -> Result<State, String> {
        blocking(move || {
            if let Some(t) = tvs::tv_showing() {
                return Err(format!("Your whole screen is on {t} now. Stop mirroring there first."));
            }
            if let Some(t) = on_tv() {
                return Err(format!("It is already on {t}."));
            }
            let k = read()?;
            let no_screen = k.no_screen || ps::ready() != Ready::Yes;
            if !no_screen {
                on(&app, monitor, false)?;
            } else if !can_sound() {
                return Err("this computer's sound system cannot send one app's sound".into());
            } else if k.heard.is_empty() && !k.all_heard {
                return Err("Turn on the sound of an app first.".into());
            }
            NO_SCREEN.store(no_screen, Ordering::SeqCst);
            note(None);
            *tv() = Some(OnTv { name: name.clone(), phase: "starting" });
            TV_STOP.store(false, Ordering::SeqCst);
            let a = app.clone();
            let spawned = std::thread::Builder::new().name("kagaz-private-tv".into()).spawn(move || {
                log(&format!("to {name}"));
                let result = session(&a, &name);
                // The apps' sound comes back here.
                drop(sound_now().take());
                *tv() = None;
                end_unused();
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
                end_unused();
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
        let k = read()?;
        let sound_only = NO_SCREEN.load(Ordering::SeqCst);
        let gpu = engine.wants_gpu_pictures();
        let copy = match live().as_ref() {
            _ if sound_only => None,
            Some(l) => Some(l.sharing.pictures(gpu)?),
            None => return Err("private sharing is off".into()),
        };
        let mut pictures = Shown::new(copy, &NO_SCREEN, || live().as_ref().and_then(|l| l.sharing.pictures(gpu).map_err(|e| log(&e)).ok()))?;
        // Offered with every picture, as a TV cannot be asked later: the
        // switch then works while it is on.
        if can_sound() {
            match ToTv::start(rules(&k)) {
                Ok(s) => *sound_now() = Some(s),
                Err(e) if sound_only => return Err(e),
                Err(e) => note(Some(format!("The picture goes without sound: {e}"))),
            }
            // Chosen anew while it started.
            if let (Some(s), Ok(k)) = (sound_now().as_ref(), read()) {
                s.set(rules(&k));
            }
        }
        let opts = Options {
            name: "Kagaz".into(),
            max_height: 1080,
            engine,
            // The sign needs no more.
            priority: if sound_only { video::Priority::Battery } else { video::Priority::from_settings() },
            length: None,
            wait: Duration::from_secs(30),
        };
        // Only Google Cast takes sound from Kagaz.
        let via = sound_only.then_some(Via::Cast);
        let mut why = None;
        let mut noted = None::<Instant>;
        let typed = tvs::typed_address(name);
        let report = send::mirror_named(typed.as_deref().unwrap_or(name), via, &opts, &mut pictures, &TV_STOP, |s| match s {
            Said::Line(l) => log(&l),
            Said::Event(e) => {
                if matches!(e, Event::Playing(_)) {
                    if !external::sound_taken() && (sound_only || read().is_ok_and(|k| k.all_heard || !k.heard.is_empty())) {
                        let said = "this TV takes no sound from Kagaz";
                        if sound_only {
                            why = Some(said.to_string());
                            TV_STOP.store(true, Ordering::SeqCst);
                        } else {
                            note(Some(format!("The picture is on {name}, but {said}.")));
                        }
                    }
                    if let Some(t) = tv().as_mut().filter(|t| t.phase == "starting") {
                        t.phase = "playing";
                    }
                    changed(app);
                }
                // Its running numbers, every half a minute.
                let numbers = matches!(e, Event::Progress { .. });
                if let Some(e) = sound_now().as_ref().and_then(ToTv::failed).filter(|_| numbers && why.is_none()) {
                    note(Some(format!("The sound is back on this computer: {e}.")));
                    if sound_only {
                        TV_STOP.store(true, Ordering::SeqCst);
                    }
                    why.get_or_insert(e);
                    changed(app);
                }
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
        match why {
            Some(e) if sound_only => Err(e),
            _ => Ok(send::ended(&report)),
        }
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
            let k = Kept { hidden: list.clone(), ..Default::default() };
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
            let k = Kept { hidden: vec![app("chat.desktop", &["chat.desktop"])], in_place: InPlace::Glass, ..Default::default() };
            let t = serde_json::to_string(&k).unwrap();
            let back: Kept = serde_json::from_str(&t).unwrap();
            assert_eq!(back.hidden, k.hidden);
            assert_eq!(back.in_place, InPlace::Glass);
            // 1.4.0's list, which knew no sound: read, and silent.
            let old: Kept = serde_json::from_str(r#"{"hidden":[],"inPlace":"gone"}"#).unwrap();
            assert!(!old.no_screen && !old.all_heard && old.heard.is_empty());
            let r = rules(&old);
            assert!(r.on.is_empty() && !r.others);
        }

        #[test]
        fn whose_sound_is_chosen() {
            let (chat, slides, music) = (app("chat.desktop", &["class:chat"]), app("slides.desktop", &[]), app("music.desktop", &[]));
            let kagaz = app("kagaz-desktop.desktop", &[]);
            let mut k = Kept { hidden: vec![chat.clone(), music.clone()], ..Default::default() };
            assert!([&chat, &slides, &music, &kagaz].iter().all(|a| !heard(&k, a)), "none at first");
            // Its window hidden, its music heard, and nothing else.
            hide(&mut k.heard, music.clone(), true);
            let r = rules(&k);
            assert!(heard(&k, &music) && !heard(&k, &chat) && !heard(&k, &slides));
            assert!(!r.others && r.on.len() == 1 && r.off.iter().any(|n| n.contains(&"class:chat".into())));
            assert!(r.off.iter().all(|n| !n.contains(&"music.desktop".into())));
            // Every app: not the hidden one, nor Kagaz.
            k.all_heard = true;
            assert!(rules(&k).others && heard(&k, &slides) && heard(&k, &music) && !heard(&k, &chat) && !heard(&k, &kagaz));
            hide(&mut k.quiet, slides.clone(), true);
            assert!(!heard(&k, &slides) && rules(&k).off.iter().any(|n| n.contains(&"slides.desktop".into())));
        }
    }
}

//! Modes in the window (kagaz-core `lights::modes`): looks with a name that
//! the person turns on and off. A light in one has an entry in the modes'
//! file until it is back as it was, so that holds though Kagaz was closed
//! meanwhile. Whoever changes a light otherwise, here or elsewhere, has it:
//! it leaves its mode and is not put back.

use super::*;
use kagaz_core::lights::modes::{Held, Look as ModeLook, Mode, Modes, Shade, What};

/// Read once. Not held while a light is spoken to.
static MODES: Mutex<Option<Modes>> = Mutex::new(None);
/// Turning on, turning off and each step of moving lights: one at a time.
static BUSY: Mutex<()> = Mutex::new(());
/// Whether Kagaz is moving lights.
static MOVING: Mutex<bool> = Mutex::new(false);
/// How long a light out of reach may still go back once it is there again.
const WAITED_FOR: i64 = 24 * 3600;

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Look, change, save in one go.
fn with<T>(run: impl FnOnce(&mut Modes) -> T) -> Result<T, String> {
    let mut all = held(&MODES);
    if all.is_none() {
        *all = Some(Modes::load(&Modes::default_path()).map_err(|e| e.to_string())?);
    }
    let Some(now) = all.as_mut() else { return Err("the modes cannot be read".into()) };
    let before = now.clone();
    let out = run(now);
    if *now != before {
        if let Err(e) = now.save(&Modes::default_path()) {
            *now = before;
            return Err(e.to_string());
        }
    }
    Ok(out)
}

/// Whether a mode has the light, or has yet to give it back.
pub(super) fn has(id: &str) -> bool {
    with(|m| m.held.contains_key(id)).unwrap_or(false)
}

/// Someone changed the light: it is theirs.
pub(super) fn left(id: &str) {
    let _ = with(|m| m.held.remove(id));
}

/// It is off Kagaz's list.
pub(super) fn forget(id: &str) -> Result<(), String> {
    with(|m| {
        m.held.remove(id);
        m.own.remove(id);
        m.modes.iter_mut().for_each(|m| m.lights.retain(|l| l != id));
    })
}

fn note(id: &str, state: &State) {
    let _list = LIST.lock();
    let _ = Lights::update(&Lights::default_path(), |l| {
        l.note_state(id, state);
        Ok(())
    });
}

/// Whether a light told to move by itself does; it may say at first what it
/// was before.
fn plays(id: &str) -> bool {
    (0..4).any(|go| {
        std::thread::sleep(Duration::from_millis(if go == 0 { 150 } else { 400 }));
        tell(id, &Command::Read).is_ok_and(|s| s.mode == lights::Mode::Scene)
    })
}

/// One light into the mode, as its `n`th. It is out of any show first.
fn put_in(mode: &Mode, n: usize, id: &str) -> Result<(), String> {
    let follow = followed(id);
    let mut follow = follow.as_ref().map(|f| held(f));
    if let Some(show) = show_now().filter(|s| s.has(id)) {
        show.release(id);
    }
    let now = reach(id, &Command::Read).map_err(|e| e.text)?.state;
    let before = with(|m| {
        let before = m.held.get(id).cloned();
        m.take(mode, n, id, &now);
        before
    })?;
    let say = |shade: Shade| reach(id, &Command::Look(shade)).map_err(|e| e.text);
    let by_kagaz = || say(Shade { on: Some(true), ..mode.at(n, 0.0).unwrap_or_else(|| mode.shade(n)) });
    let moving = matches!(mode.look, ModeLook::Moving { .. });
    let told = if !moving {
        say(mode.shade(n))
    } else if now.colour.is_none() {
        by_kagaz()
    } else {
        match say(mode.shade(n)) {
            Ok(t) if t.through.is_some() || plays(id) => Ok(t),
            // Through an account it can only move by itself.
            Err(e) if tell(id, &Command::Read).is_err() => Err(e),
            _ => by_kagaz().and_then(|t| {
                if t.through.is_some() {
                    return Err("this light cannot move through its account".into());
                }
                with(|m| m.held.get_mut(id).map(|h| h.moved = true))?;
                Ok(t)
            }),
        }
    };
    match told {
        Ok(t) => {
            note(id, &t.state);
            if let Some(f) = follow.as_deref_mut() {
                f.lost();
            }
            Ok(())
        }
        Err(e) => {
            with(|m| match before {
                Some(h) => m.held.insert(id.into(), h),
                None => m.held.remove(id),
            })?;
            Err(e)
        }
    }
}

/// A light back to how it was before its mode, unless someone changed it.
/// One that cannot be reached is tried again later ([`tend`]).
fn put_back(id: &str, here_only: bool) {
    let follow = followed(id);
    let mut follow = follow.as_ref().map(|f| held(f));
    let Ok(Some((h, mode))) = with(|m| m.held.get(id).cloned().map(|h| (h.clone(), m.find(&h.mode).cloned()))) else { return };
    if let Some(show) = show_now().filter(|s| s.has(id)) {
        show.release(id);
    }
    let say = |c: &Command| match here_only {
        true => tell(id, c).map_err(|e| matches!(e, Trouble::Away)),
        false => reach(id, c).map(|t| t.state).map_err(|e| e.why == "away" || e.why == "offline"),
    };
    let ours = |s: &State| mode.as_ref().map_or(s.on, |m| m.shown_by(s));
    let back = || -> Result<Option<State>, bool> {
        // An old answer is not taken for a change.
        if !ours(&say(&Command::Read)?) {
            std::thread::sleep(Duration::from_millis(400));
            if !ours(&say(&Command::Read)?) {
                return Ok(None);
            }
        }
        let s = say(&Command::Look(h.was.clone()))?;
        // And the scene it kept. Not taken now, it is given again ([`give_back`]).
        if let (Ok(Some(own)), false) = (with(|m| m.own.get(id).cloned()), matches!(h.was.what, What::Scene { .. })) {
            let _ = say(&Command::Keep(own.scene));
        }
        Ok(Some(s))
    };
    match back() {
        Err(true) => return,
        Ok(Some(s)) => note(id, &s),
        _ => {}
    }
    left(id);
    if let Some(f) = follow.as_deref_mut() {
        f.lost();
    }
}

/// Every one of them at the same time, so one out of reach does not hold up
/// the others. Brings those that could not be.
fn put_all_in(mode: &Mode) -> Vec<String> {
    let known = Lights::load(&Lights::default_path()).unwrap_or_default();
    let missed = std::thread::scope(|s| {
        let each: Vec<_> = mode.lights.iter().enumerate().filter(|(_, id)| known.find(id).is_some()).map(|(n, id)| (id, s.spawn(move || put_in(mode, n, id)))).collect();
        each.into_iter().filter_map(|(id, t)| (!matches!(t.join(), Ok(Ok(())))).then(|| id.clone())).collect()
    });
    keep_moving();
    missed
}

fn put_all_back(ids: &[String], here_only: bool) {
    let since = unix_now();
    let _ = with(|m| {
        for id in ids {
            if let Some(h) = m.held.get_mut(id) {
                h.leaving.get_or_insert(since);
            }
        }
    });
    std::thread::scope(|s| {
        for id in ids {
            s.spawn(move || put_back(id, here_only));
        }
    });
}

/// Each minute: lights that were out of reach when their mode was turned
/// off go back once they are there, and those Kagaz moves go on after it was
/// closed.
pub(super) fn tend() {
    let now = unix_now();
    let Ok(late) = with(|m| {
        m.held.retain(|_, h| h.leaving.is_none_or(|t| now - t < WAITED_FOR));
        m.held.iter().filter(|(_, h)| h.leaving.is_some()).map(|(id, _)| id.clone()).collect::<Vec<_>>()
    }) else { return };
    if !late.is_empty() {
        let _busy = held(&BUSY);
        put_all_back(&late, true);
    }
    give_back();
    keep_moving();
}

/// Lights that still keep a scene of Kagaz's and are out of its mode, by
/// whoever changed them, get their own again. On this network only: what an
/// account says of a light can be long past.
fn give_back() {
    static REST: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let Ok(all) = with(|m| m.own.keys().cloned().collect::<Vec<_>>()) else { return };
    let busy = |id: &String| show_now().is_some_and(|s| s.has(id)) || held(&RETURNING).contains(id) || held(&REST).as_ref().and_then(|r| r.get(id)).is_some_and(|t| t.elapsed() < Duration::from_secs(600));
    let all: Vec<String> = all.into_iter().filter(|id| !busy(id)).collect();
    if all.is_empty() {
        return;
    }
    let _busy = held(&BUSY);
    std::thread::scope(|s| {
        for id in &all {
            s.spawn(move || match tell(id, &Command::Read) {
                Ok(s) => {
                    held(&REST).get_or_insert_default().remove(id);
                    if let Ok(Some(scene)) = with(|m| m.due(id, &s)) {
                        let _ = tell(id, &Command::Keep(scene));
                    }
                }
                Err(_) => {
                    held(&REST).get_or_insert_default().insert(id.clone(), Instant::now());
                }
            });
        }
    });
}

/// What Kagaz knows of a light it moves.
#[derive(Default)]
struct Moved {
    /// Out of reach: not before then.
    rest: Option<Instant>,
    looked: Option<Instant>,
    /// It was something else at the last look.
    strange: bool,
}

/// One step of a light that does not move by itself.
fn step(id: &str, h: &Held, mode: &Mode, seconds: f64, m: &mut Moved) {
    if m.rest.is_some_and(|t| Instant::now() < t) {
        return;
    }
    // A show has it for now: it needs the light's one connection.
    if show_now().is_some_and(|s| s.has(id)) || held(&RETURNING).iter().any(|r| r == id) {
        if let Ok(mut talk) = slot(id).try_lock() {
            *talk = None;
        }
        m.rest = Some(Instant::now() + Duration::from_secs(2));
        return;
    }
    // Is it still to move? Someone may have switched it off elsewhere.
    if m.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
        m.looked = Some(Instant::now());
        match tell(id, &Command::Read) {
            Ok(s) if mode.shown_by(&s) => m.strange = false,
            Ok(_) if std::mem::replace(&mut m.strange, true) => return left(id),
            Ok(_) => return m.looked = None,
            Err(_) => return m.rest = Some(Instant::now() + Duration::from_secs(20)),
        }
    }
    if let Some(shade) = mode.at(h.n, seconds) {
        if tell(id, &Command::Look(shade)).is_err() {
            m.rest = Some(Instant::now() + Duration::from_secs(20));
        }
    }
}

/// Moves the lights that do not by themselves, while there are any.
fn keep_moving() {
    let those = || with(|m| m.held.iter().filter(|(_, h)| h.moved && h.leaving.is_none()).filter_map(|(id, h)| Some((id.clone(), h.clone(), m.find(&h.mode)?.clone()))).collect::<Vec<_>>()).unwrap_or_default();
    let mut moving = held(&MOVING);
    if *moving || those().is_empty() {
        return;
    }
    *moving = true;
    std::thread::spawn(move || {
        let (start, mut known) = (Instant::now(), HashMap::<String, Moved>::new());
        loop {
            {
                let _busy = held(&BUSY);
                let now = {
                    let mut moving = held(&MOVING);
                    let now = those();
                    if now.is_empty() {
                        *moving = false;
                        return;
                    }
                    now
                };
                known.retain(|id, _| now.iter().any(|n| n.0 == *id));
                now.iter().for_each(|n| { known.entry(n.0.clone()).or_default(); });
                let seconds = start.elapsed().as_secs_f64();
                std::thread::scope(|s| {
                    for (id, m) in known.iter_mut() {
                        let Some((_, h, mode)) = now.iter().find(|n| n.0 == *id) else { continue };
                        s.spawn(move || step(id, h, mode, seconds, m));
                    }
                });
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// The modes, and who is in them.
#[derive(Serialize)]
pub struct ModesView {
    modes: Vec<Mode>,
    /// The lights that show a mode now, by the mode's id.
    on: HashMap<String, Vec<String>>,
    /// Of these, the ones that stop moving when Kagaz closes.
    moved: Vec<String>,
}

fn modes_view() -> Result<ModesView, String> {
    let known = Lights::load(&Lights::default_path()).map_err(|e| e.to_string())?;
    with(|m| {
        let (mut on, mut moved) = (HashMap::<String, Vec<String>>::new(), Vec::new());
        for (id, h) in m.held.iter().filter(|(_, h)| h.leaving.is_none()) {
            // Changed elsewhere since: off in Alexa, say.
            let shows = m.find(&h.mode).is_some_and(|mode| known.find(id).is_some_and(|l| l.last_state.as_ref().is_none_or(|s| mode.shown_by(s))));
            if shows {
                on.entry(h.mode.clone()).or_default().push(id.clone());
                moved.extend(h.moved.then(|| id.clone()));
            }
        }
        ModesView { modes: m.modes.clone(), on, moved }
    })
}

/// How all is after a mode was turned on or off.
#[derive(Serialize)]
pub struct Changed {
    view: View,
    modes: ModesView,
    /// The lights it could not take: out of reach.
    missed: Vec<String>,
}

fn changed(missed: Vec<String>) -> Result<Changed, String> {
    Ok(Changed { view: lights_saved()?, modes: modes_view()?, missed })
}

#[tauri::command]
pub fn lights_modes() -> Result<ModesView, String> {
    modes_view()
}

fn turn_on(mode: &Mode) -> Result<Changed, String> {
    if mode.lights.is_empty() {
        return Err("choose at least one light".into());
    }
    changed(put_all_in(mode))
}

/// Keeps a mode, new (without an id) or changed. One that is on shows the
/// change at once; `start` turns it on.
#[tauri::command]
pub async fn lights_mode_save(mode: Mode, start: bool) -> Result<Changed, String> {
    blocking(move || {
        let mut mode = mode.tidy()?;
        if mode.id.is_empty() {
            mode.id = uuid::Uuid::new_v4().to_string();
        }
        let _busy = held(&BUSY);
        let inside = with(|m| {
            m.clone().put(mode.clone())?;
            Ok::<_, String>(m.of(&mode.id))
        })??;
        let out: Vec<String> = inside.iter().filter(|id| !mode.lights.contains(id)).cloned().collect();
        put_all_back(&out, false);
        // The lights are told first: how the mode was says whether a light
        // is still as it left it.
        let done = if (start || inside.len() > out.len()) && !mode.lights.is_empty() { Some(put_all_in(&mode)) } else { None };
        with(|m| m.put(mode))??;
        changed(done.unwrap_or_default())
    })
    .await
}

/// Turns it off first, if it is on.
#[tauri::command]
pub async fn lights_mode_remove(id: String) -> Result<Changed, String> {
    blocking(move || {
        let _busy = held(&BUSY);
        put_all_back(&with(|m| m.of(&id))?, false);
        with(|m| m.modes.retain(|m| m.id != id))?;
        changed(vec![])
    })
    .await
}

#[tauri::command]
pub async fn lights_mode_set(id: String, on: bool) -> Result<Changed, String> {
    blocking(move || {
        let _busy = held(&BUSY);
        let mode = with(|m| m.find(&id).cloned())?.ok_or("that mode is not there any more")?;
        if on {
            return turn_on(&mode);
        }
        put_all_back(&with(|m| m.of(&id))?, false);
        changed(vec![])
    })
    .await
}

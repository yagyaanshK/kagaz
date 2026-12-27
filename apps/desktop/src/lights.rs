//! Smart lights in the window (kagaz-core `lights`): the ones the person
//! added, the ones on the network, and their controls. A light's
//! connection is kept while it is in use, so a slider feels at hand, and
//! closed after half a minute; nothing runs when the page is not in use.
//! The lights' keys stay on this side: the page only hears whether Kagaz
//! has one.

use super::blocking;
use kagaz_core::lights::connect::{self, Haul, QrSignIn, Refused};
use kagaz_core::lights::store::{Keys, StoreError};
use kagaz_core::lights::wire::Trouble;
use kagaz_core::lights::{self, Command, Found, Lights, State, Talk};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Every change to the list or the keys is load, change, save in one go.
static LIST: Mutex<()> = Mutex::new(());
type Slot = Arc<Mutex<Option<Talk>>>;
/// The kept connections, one light each, so lights do not wait on each other.
static TALKS: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);
/// The sign-in whose code is on the page.
static SIGN_IN: Mutex<Option<QrSignIn>> = Mutex::new(None);
const IDLE: Duration = Duration::from_secs(30);

#[derive(Serialize)]
pub struct View {
    #[serde(flatten)]
    list: Lights,
    /// The listed lights Kagaz can talk to (it has their keys).
    connected: Vec<String>,
}

#[derive(Serialize)]
pub struct Around {
    #[serde(flatten)]
    view: View,
    /// Listed lights heard on the network now.
    here: Vec<String>,
    /// Those not on the list.
    found: Vec<Found>,
}

/// What went wrong with a light: "away", "key" (set up again since) or
/// "other", and the words for it.
#[derive(Serialize)]
pub struct Failed {
    why: &'static str,
    text: String,
}

fn view(list: Lights) -> Result<View, String> {
    let keys = Keys::load(&Keys::default_path()).map_err(|e| e.to_string())?;
    let connected = list.lights.iter().filter(|l| keys.get(&l.id).is_some()).map(|l| l.id.clone()).collect();
    Ok(View { list, connected })
}

fn update(change: impl FnOnce(&mut Lights) -> Result<(), StoreError>) -> Result<View, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    view(Lights::update(&Lights::default_path(), change).map_err(|e| e.to_string())?)
}

#[tauri::command]
pub fn lights_saved() -> Result<View, String> {
    update(|_| Ok(()))
}

/// Listens for lights on the network; the listed ones' addresses are
/// brought up to date.
#[tauri::command]
pub async fn lights_scan(seconds: f32) -> Result<Around, String> {
    blocking(move || {
        let heard = lights::scan(Duration::from_secs_f32(seconds.clamp(1.0, 20.0))).map_err(|e| e.to_string())?;
        let view = update(|l| {
            l.note_found(&heard);
            Ok(())
        })?;
        let (known, found): (Vec<Found>, Vec<Found>) = heard.into_iter().partition(|f| view.list.find(&f.id).is_some());
        Ok(Around { view, here: known.into_iter().map(|f| f.id).collect(), found })
    })
    .await
}

// ---------- connecting ----------

/// What connecting brought.
#[derive(Serialize)]
pub struct Connected {
    #[serde(flatten)]
    view: View,
    /// How many lights now have their keys.
    lights_now: usize,
    /// Devices of other kinds in the same account.
    others: usize,
}

/// Keeps the keys, and lists the lights not listed yet by the names and
/// rooms they have in their app. The person's own names here stay.
fn take(haul: Haul) -> Result<Connected, String> {
    let good: Vec<_> = {
        let _list = LIST.lock().map_err(|e| e.to_string())?;
        let at = Keys::default_path();
        let mut keys = Keys::load(&at).map_err(|e| e.to_string())?;
        let good = haul.lights.into_iter().filter(|l| keys.set(&l.id, &l.key)).collect();
        keys.save(&at).map_err(|e| e.to_string())?;
        good
    };
    // A connection made with an old key is of no use.
    if let Some(talks) = TALKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        talks.retain(|id, _| !good.iter().any(|l| &l.id == id));
    }
    let view = update(|list| {
        for l in &good {
            if list.find(&l.id).is_none() {
                list.add(&l.id, &l.name, &l.room);
            }
        }
        Ok(())
    })?;
    Ok(Connected { view, lights_now: good.len(), others: haul.others })
}

/// Starts a sign-in for the account with this user code: the picture for
/// that account's app to scan. "code" when Tuya does not know the code.
#[tauri::command]
pub async fn lights_qr_start(user_code: String) -> Result<String, String> {
    blocking(move || {
        *SIGN_IN.lock().map_err(|e| e.to_string())? = None;
        let s = QrSignIn::begin(&user_code, &connect::fetch).map_err(|e| match e {
            Refused::Code => "code".to_string(),
            Refused::Other(t) => t,
        })?;
        let picture = picture(&s.says())?;
        *SIGN_IN.lock().map_err(|e| e.to_string())? = Some(s);
        Ok(picture)
    })
    .await
}

/// A code as a drawing, dark on white with the white edge it needs.
fn picture(says: &str) -> Result<String, String> {
    use base64::Engine;
    let code = qrcode::QrCode::with_error_correction_level(says, qrcode::EcLevel::M).map_err(|e| e.to_string())?;
    let n = code.width();
    let mut path = String::new();
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                path.push_str(&format!("M{} {}h1v1h-1z", x + 4, y + 4));
            }
        }
    }
    let w = n + 8;
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {w}" shape-rendering="crispEdges"><rect width="{w}" height="{w}" fill="#fff"/><path d="{path}"/></svg>"##);
    Ok(format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg)))
}

/// Whether the code has been scanned: None until then, after that the
/// lights, with Kagaz signed out of the account again.
#[tauri::command]
pub async fn lights_qr_check() -> Result<Option<Connected>, String> {
    blocking(|| {
        let Some(s) = SIGN_IN.lock().map_err(|e| e.to_string())?.clone() else { return Ok(None) };
        let Some(account) = s.done(&connect::fetch)? else { return Ok(None) };
        *SIGN_IN.lock().map_err(|e| e.to_string())? = None;
        let haul = account.lights(&connect::fetch);
        account.leave(&connect::fetch);
        take(haul?).map(Some)
    })
    .await
}

#[tauri::command]
pub fn lights_qr_stop() {
    if let Ok(mut s) = SIGN_IN.lock() {
        *s = None;
    }
}

/// The lights of the person's own Tuya developer project.
#[tauri::command]
pub async fn lights_project(id: String, secret: String) -> Result<Connected, String> {
    blocking(move || take(connect::project(&id, &secret, &connect::fetch)?)).await
}

/// One light by a key the person has.
#[tauri::command]
pub fn light_key(id: String, key: String) -> Result<Connected, String> {
    let l = connect::Known { id, name: String::new(), room: String::new(), key: key.trim().into() };
    let c = take(Haul { lights: vec![l], others: 0 })?;
    if c.lights_now == 0 {
        return Err("a light's key is 16 characters long".into());
    }
    Ok(c)
}

fn slot(id: &str) -> Slot {
    let mut talks = TALKS.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = talks.is_none();
    let s = talks.get_or_insert_with(HashMap::new).entry(id.to_string()).or_default().clone();
    if fresh {
        // Closes what is not in use, and ends with the last of them.
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(5));
            let mut talks = TALKS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(map) = talks.as_mut() {
                map.retain(|_, s| s.try_lock().map_or(true, |t| t.as_ref().is_some_and(|t| t.idle() < IDLE)));
                if map.is_empty() {
                    *talks = None;
                    return;
                }
            }
        });
    }
    s
}

fn tell(id: &str, command: &Command) -> Result<State, Trouble> {
    let other = |e: String| Trouble::Other(e);
    let (light, key) = {
        let _list = LIST.lock().map_err(|e| other(e.to_string()))?;
        let list = Lights::load(&Lights::default_path()).map_err(|e| other(e.to_string()))?;
        let keys = Keys::load(&Keys::default_path()).map_err(|e| other(e.to_string()))?;
        let light = list.find(id).cloned().ok_or_else(|| other(StoreError::Unknown.to_string()))?;
        (light, keys.get(id).ok_or(Trouble::WrongKey)?)
    };
    let slot = slot(id);
    let mut talk = slot.lock().unwrap_or_else(|e| e.into_inner());
    // A kept connection may have been closed by the light meanwhile: then
    // once more on a new one.
    if let Some(t) = talk.as_mut() {
        match t.send(command) {
            Err(Trouble::Away | Trouble::WrongKey) => *talk = None,
            done => return done,
        }
    }
    let mut t = Talk::open(&light, &key)?;
    let state = t.send(command)?;
    *talk = Some(t);
    Ok(state)
}

/// Tells a listed light something (or asks, with `read`); how it is then.
#[tauri::command]
pub async fn light_send(id: String, command: Command) -> Result<State, Failed> {
    let done = blocking(move || {
        let r = tell(&id, &command);
        if let Ok(s) = &r {
            let _list = LIST.lock().map_err(|e| e.to_string())?;
            let _ = Lights::update(&Lights::default_path(), |l| {
                l.note_state(&id, s);
                Ok(())
            });
        }
        Ok(r)
    })
    .await;
    match done {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(Failed {
            why: match e {
                Trouble::Away => "away",
                Trouble::WrongKey => "key",
                Trouble::Other(_) => "other",
            },
            text: e.to_string(),
        }),
        Err(text) => Err(Failed { why: "other", text }),
    }
}

#[tauri::command]
pub fn light_rename(id: String, name: String) -> Result<View, String> {
    update(|l| l.rename(&id, &name))
}

#[tauri::command]
pub fn light_set_room(id: String, room: String) -> Result<View, String> {
    update(|l| l.set_room(&id, &room))
}

/// Takes the light off the list, and its key with it.
#[tauri::command]
pub fn light_forget(id: String) -> Result<View, String> {
    {
        let _list = LIST.lock().map_err(|e| e.to_string())?;
        let at = Keys::default_path();
        let mut keys = Keys::load(&at).map_err(|e| e.to_string())?;
        keys.forget(&id);
        keys.save(&at).map_err(|e| e.to_string())?;
    }
    update(|l| l.forget(&id))
}

#[tauri::command]
pub fn light_room_rename(old: String, new: String) -> Result<View, String> {
    update(|l| l.room_rename(&old, &new))
}

#[tauri::command]
pub fn light_room_remove(name: String) -> Result<View, String> {
    update(|l| {
        l.room_remove(&name);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    /// The drawing, read back by a reader of such codes.
    #[test]
    fn the_code_shown_can_be_scanned() {
        let says = "tuyaSmart--qrLogin?token=AbCdEf0123456789-x";
        let url = super::picture(says).unwrap();
        let svg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/svg+xml;base64,").unwrap()).unwrap();
        let svg = String::from_utf8(svg).unwrap();
        let between = |a: &str, b: &str| svg.split_once(a).unwrap().1.split_once(b).unwrap().0.to_string();
        let w: usize = between("viewBox=\"0 0 ", " ").parse().unwrap();
        const BIG: usize = 6;
        let mut grey = vec![255u8; w * BIG * w * BIG];
        for m in between("<path d=\"M", "\"").split('M') {
            let (x, y) = m.strip_suffix("h1v1h-1z").unwrap().split_once(' ').unwrap();
            let (x, y): (usize, usize) = (x.parse().unwrap(), y.parse().unwrap());
            for dy in 0..BIG {
                let at = (y * BIG + dy) * w * BIG + x * BIG;
                grey[at..at + BIG].fill(0);
            }
        }
        let mut reader = quircs::Quirc::new();
        let read = reader.identify(w * BIG, w * BIG, &grey).next().unwrap().unwrap().decode().unwrap();
        assert_eq!(read.payload, says.as_bytes());
    }
}

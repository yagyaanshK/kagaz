//! The person's places and rooms in the window (kagaz-core `places`): one
//! list all kinds of device share, kept in step with the room names the
//! lights and fans carry in their own lists.

use super::blocking;
use kagaz_core::fans::Fans;
use kagaz_core::lights::schedule::{Schedules, Target};
use kagaz_core::lights::store::StoreError;
use kagaz_core::lights::Lights;
use kagaz_core::places::{network_now, Here, PlaceError, Places, Room, Spot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Taken before the lights' and the fans' own, always in that order.
static LIST: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub struct PlaceView {
    id: String,
    name: String,
    rooms: Vec<Room>,
    /// Kagaz knows a network of this place, so it can tell when it is there.
    known: bool,
}

#[derive(Serialize)]
pub struct View {
    places: Vec<PlaceView>,
    devices: BTreeMap<String, Spot>,
    /// What the change made: a new place's or room's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<String>,
}

/// One change to the places, as the page asks for it.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Change {
    PlaceAdd { name: String },
    PlaceRename { place: String, name: String },
    PlaceRemove { place: String },
    /// The network this device is on now is this place's.
    PlaceHere { place: String },
    RoomAdd { place: String, name: String, #[serde(default)] floor: String },
    RoomSet { place: String, room: String, name: String, #[serde(default)] floor: String },
    RoomRemove { place: String, room: String },
    RoomOrder { place: String, order: Vec<String> },
    Put { key: String, place: String, #[serde(default)] room: String },
}

fn words(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Loads the lists, takes in what the lights' and fans' say, makes the
/// change and saves what it touched, in one go.
fn with<T>(at: &str, others: &[String], change: impl FnOnce(&mut Places) -> Result<T, String>) -> Result<(T, Places), String> {
    let _places = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let _lights = super::lights::list_lock().lock().unwrap_or_else(|e| e.into_inner());
    let _fans = super::fans::list_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut lights = Lights::load(&Lights::default_path()).map_err(words)?;
    let mut fans = Fans::load(&Fans::default_path()).map_err(words)?;
    let mut places = Places::load(&Places::default_path()).map_err(words)?;
    let before = places.clone();
    places.settle(at, &lights, &fans, others);
    let out = change(&mut places)?;
    let (lights_changed, fans_changed) = places.share(&mut lights, &mut fans);
    if places != before {
        places.save(&Places::default_path()).map_err(words)?;
    }
    if lights_changed {
        Lights::update(&Lights::default_path(), |l| {
            *l = lights;
            Ok::<(), StoreError>(())
        })
        .map_err(words)?;
    }
    if fans_changed {
        fans.save(&Fans::default_path()).map_err(words)?;
    }
    Ok((out, places))
}

fn view(places: Places, made: Option<String>) -> View {
    View {
        places: places
            .places
            .into_iter()
            .map(|p| PlaceView { known: !p.networks.is_empty(), id: p.id, name: p.name, rooms: p.rooms })
            .collect(),
        devices: places.devices,
        made,
    }
}

/// The schedules of a room follow its new name.
fn schedules_follow(place: &str, first: bool, old: &str, new: &str) -> Result<(), String> {
    let _lights = super::lights::list_lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = Schedules::default_path();
    let mut all = Schedules::load(&path).map_err(words)?;
    let mut changed = false;
    for s in &mut all.list {
        if s.place == place || (s.place.is_empty() && first) {
            if let Target::Room(name) = &mut s.target {
                if name == old {
                    *name = new.into();
                    changed = true;
                }
            }
        }
    }
    if changed {
        all.save(&path).map_err(words)?;
    }
    Ok(())
}

/// The places as they are, with the devices the page knows of (their
/// keys) put at `at` when they are nowhere yet.
#[tauri::command]
pub async fn places_settle(at: String, keys: Vec<String>) -> Result<View, String> {
    blocking(move || with(&at, &keys, |_| Ok(())).map(|((), p)| view(p, None))).await
}

/// Which place this device is at, by its network.
#[tauri::command]
pub async fn places_here() -> Result<Here, String> {
    blocking(|| {
        let net = network_now();
        let _places = LIST.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Places::load(&Places::default_path()).map_err(words)?.here(net.as_ref()))
    })
    .await
}

#[tauri::command]
pub async fn place_change(change: Change) -> Result<View, String> {
    blocking(move || {
        let net = matches!(change, Change::PlaceHere { .. }).then(network_now).flatten();
        let mut renamed = None;
        let (made, places) = with("", &[], |p| {
            let e = |e: PlaceError| e.to_string();
            Ok(match change {
                Change::PlaceAdd { name } => Some(p.place_add(&name).map_err(e)?),
                Change::PlaceRename { place, name } => p.place_rename(&place, &name).map(|()| None).map_err(e)?,
                Change::PlaceRemove { place } => p.place_remove(&place).map(|()| None).map_err(e)?,
                Change::PlaceHere { place } => {
                    let net = net.ok_or_else(|| e(PlaceError::NoNetwork))?;
                    p.claim(&place, &net).map(|()| None).map_err(e)?
                }
                Change::RoomAdd { place, name, floor } => Some(p.room_add(&place, &name, &floor).map_err(e)?),
                Change::RoomSet { place, room, name, floor } => {
                    if let Some(old) = p.room_set(&place, &room, &name, &floor).map_err(e)? {
                        let first = p.places.first().is_some_and(|x| x.id == place);
                        renamed = Some((place, first, old, name.trim().to_string()));
                    }
                    None
                }
                Change::RoomRemove { place, room } => p.room_remove(&place, &room).map(|()| None).map_err(e)?,
                Change::RoomOrder { place, order } => p.room_order(&place, &order).map(|()| None).map_err(e)?,
                Change::Put { key, place, room } => p.put(&key, &place, &room).map(|()| None).map_err(e)?,
            })
        })?;
        if let Some((place, first, old, new)) = renamed {
            schedules_follow(&place, first, &old, &new)?;
        }
        Ok(view(places, made))
    })
    .await
}

/// These devices answered on this network just now: the place they are at
/// is known by it from here on, unless another is already.
pub(crate) fn answered(keys: &[String]) {
    if let Some(net) = network_now().filter(|n| n.sure && !keys.is_empty()) {
        let _ = with("", &[], |p| Ok(p.learn(keys, &net)));
    }
}

/// The lights a room's schedule is for: those in the room, at its place.
pub(crate) fn at_place(list: &Lights, place: &str, room: &str) -> Vec<String> {
    let _places = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let places = Places::load(&Places::default_path()).unwrap_or_default();
    let place = if place.is_empty() { places.places.first().map(|p| p.id.as_str()).unwrap_or("") } else { place };
    list.lights
        .iter()
        .filter(|l| l.room == room)
        .filter(|l| places.devices.get(&format!("lights:{}", l.id)).is_none_or(|s| s.place == place))
        .map(|l| l.id.clone())
        .collect()
}

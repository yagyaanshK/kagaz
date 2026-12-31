//! The person's places (home, an office, a parent's home), each with its
//! rooms and the networks it is known by, and where every device is.
//! Kept in `<config>/places.toml`.
//!
//! Lights and fans had room lists of their own before places came. They
//! still carry their room's name (their pages, schedules and the command
//! line go by it), so the two are kept in step: [`Places::settle`] takes in
//! what those lists say, and [`Places::share`] writes the shared rooms back.

use crate::fans::Fans;
use crate::lights::store::{self, StoreError};
use crate::lights::Lights;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The place of a device that goes along or is reached from anywhere.
pub const ANYWHERE: &str = "*";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub id: String,
    pub name: String,
    /// "Ground floor"; empty when the person does not use floors.
    #[serde(default)]
    pub floor: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub id: String,
    pub name: String,
    /// The networks this place is known by ([`Network::id`]).
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub rooms: Vec<Room>,
}

/// Where a device is: a place, and a room there ("" for none yet).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    pub place: String,
    #[serde(default)]
    pub room: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Places {
    #[serde(default)]
    pub places: Vec<Place>,
    /// By the device's key: its kind and id ("lights:ab12", "tvs:Den TV").
    #[serde(default)]
    pub devices: BTreeMap<String, Spot>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    #[error("type a name first")]
    EmptyName,
    #[error("there is already a place called \"{0}\"")]
    PlaceExists(String),
    #[error("there is already a room called \"{0}\" here")]
    RoomExists(String),
    #[error("that place is no longer on the list")]
    NoPlace,
    #[error("that room is no longer on the list")]
    NoRoom,
    #[error("the last place cannot be removed")]
    LastPlace,
    #[error("Kagaz cannot tell which network this is")]
    NoNetwork,
}

/// The network this device is on, as a place is known by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub id: String,
    /// By the router's own hardware address. Otherwise by its address on
    /// the network alone, which many homes share.
    pub sure: bool,
}

/// Which place this device is at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Here {
    pub place: Option<String>,
    pub sure: bool,
    /// On a network no place is known by.
    pub unknown: bool,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn fresh_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

impl Place {
    pub fn room(&self, id: &str) -> Option<&Room> {
        self.rooms.iter().find(|r| r.id == id)
    }

    /// The room of this name, made when there is none; "" for no name.
    fn room_named(&mut self, name: &str) -> String {
        let name = name.trim();
        if name.is_empty() {
            return String::new();
        }
        if let Some(r) = self.rooms.iter().find(|r| same(&r.name, name)) {
            return r.id.clone();
        }
        let id = fresh_id();
        self.rooms.push(Room { id: id.clone(), name: name.into(), floor: String::new() });
        id
    }
}

impl Places {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("places.toml")
    }

    pub fn load(path: &Path) -> Result<Places, StoreError> {
        store::read(path)
    }

    /// Readable by this user only: it says which network is whose home.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        store::write(path, self)
    }

    pub fn place(&self, id: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.id == id)
    }

    fn get(&mut self, id: &str) -> Result<&mut Place, PlaceError> {
        self.places.iter_mut().find(|p| p.id == id).ok_or(PlaceError::NoPlace)
    }

    /// `id` when it is a place on the list, else the first one.
    fn or_first(&self, id: &str) -> String {
        if self.place(id).is_some() {
            return id.into();
        }
        self.places.first().map(|p| p.id.clone()).unwrap_or_default()
    }

    /// Takes in what is known elsewhere: the lights and fans as their own
    /// lists have them (their word on their rooms counts), and the keys of
    /// the other devices. A device not placed yet goes to `at`; one that
    /// is reached from anywhere (a computer) to [`ANYWHERE`].
    pub fn settle(&mut self, at: &str, lights: &Lights, fans: &Fans, others: &[String]) {
        if self.places.is_empty() {
            self.places.push(Place { id: "home".into(), name: "Home".into(), ..Place::default() });
        }
        let at = self.or_first(at);
        let known: BTreeSet<String> = self.places.iter().map(|p| p.id.clone()).collect();
        for s in self.devices.values_mut() {
            if s.place != ANYWHERE && !known.contains(&s.place) {
                *s = Spot { place: at.clone(), room: String::new() };
            }
        }
        // Rooms made on a page of their own, in the order they have there.
        for name in fans.rooms.iter().chain(&lights.rooms) {
            if !self.places.iter().any(|p| p.rooms.iter().any(|r| same(&r.name, name))) {
                if let Ok(p) = self.get(&at) {
                    p.room_named(name);
                }
            }
        }
        let own = lights
            .lights
            .iter()
            .map(|l| (format!("lights:{}", l.id), l.room.as_str()))
            .chain(fans.fans.iter().map(|f| (format!("fans:{}", f.id), f.room.as_str())));
        for (key, room) in own {
            let place = match self.devices.get(&key) {
                Some(s) if s.place != ANYWHERE => s.place.clone(),
                _ => at.clone(),
            };
            let Ok(p) = self.get(&place) else { continue };
            let room = p.room_named(room);
            self.devices.insert(key, Spot { place, room });
        }
        for key in others {
            if key.starts_with("lights:") || key.starts_with("fans:") || self.devices.contains_key(key) {
                continue;
            }
            let place = if key.starts_with("remote:") { ANYWHERE.into() } else { at.clone() };
            self.devices.insert(key.clone(), Spot { place, room: String::new() });
        }
        // A room gone from its place leaves its devices in none.
        for s in self.devices.values_mut() {
            let there = self.places.iter().any(|p| p.id == s.place && p.room(&s.room).is_some());
            if !there {
                s.room.clear();
            }
        }
    }

    /// Writes the shared rooms into the lights' and fans' own lists. True
    /// for each list that changed.
    pub fn share(&self, lights: &mut Lights, fans: &mut Fans) -> (bool, bool) {
        let mut names: Vec<String> = Vec::new();
        for r in self.places.iter().flat_map(|p| &p.rooms) {
            if !names.contains(&r.name) {
                names.push(r.name.clone());
            }
        }
        let (was_lights, was_fans) = (lights.clone(), fans.clone());
        for l in &mut lights.lights {
            l.room = self.room_name(&format!("lights:{}", l.id));
        }
        for f in &mut fans.fans {
            f.room = self.room_name(&format!("fans:{}", f.id));
        }
        // An app with no lights (or fans) keeps no list of rooms for them.
        if !lights.lights.is_empty() || !lights.rooms.is_empty() {
            lights.rooms = names.clone();
        }
        if !fans.fans.is_empty() || !fans.rooms.is_empty() {
            fans.rooms = names;
        }
        (*lights != was_lights, *fans != was_fans)
    }

    fn room_name(&self, key: &str) -> String {
        let Some(s) = self.devices.get(key) else { return String::new() };
        self.place(&s.place).and_then(|p| p.room(&s.room)).map(|r| r.name.clone()).unwrap_or_default()
    }

    // ---------- the person's changes ----------

    pub fn place_add(&mut self, name: &str) -> Result<String, PlaceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PlaceError::EmptyName);
        }
        if self.places.iter().any(|p| same(&p.name, name)) {
            return Err(PlaceError::PlaceExists(name.into()));
        }
        let id = fresh_id();
        self.places.push(Place { id: id.clone(), name: name.into(), ..Place::default() });
        Ok(id)
    }

    pub fn place_rename(&mut self, id: &str, name: &str) -> Result<(), PlaceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PlaceError::EmptyName);
        }
        if self.places.iter().any(|p| p.id != id && same(&p.name, name)) {
            return Err(PlaceError::PlaceExists(name.into()));
        }
        self.get(id)?.name = name.into();
        Ok(())
    }

    /// The place goes; its devices stay in Kagaz, at the first place left.
    pub fn place_remove(&mut self, id: &str) -> Result<(), PlaceError> {
        self.get(id)?;
        if self.places.len() == 1 {
            return Err(PlaceError::LastPlace);
        }
        self.places.retain(|p| p.id != id);
        let first = self.or_first("");
        for s in self.devices.values_mut().filter(|s| s.place == id) {
            *s = Spot { place: first.clone(), room: String::new() };
        }
        Ok(())
    }

    pub fn room_add(&mut self, place: &str, name: &str, floor: &str) -> Result<String, PlaceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PlaceError::EmptyName);
        }
        let p = self.get(place)?;
        if p.rooms.iter().any(|r| same(&r.name, name)) {
            return Err(PlaceError::RoomExists(name.into()));
        }
        let id = p.room_named(name);
        if let Some(r) = p.rooms.iter_mut().find(|r| r.id == id) {
            r.floor = floor.trim().into();
        }
        Ok(id)
    }

    /// Gives the room its name and floor. The old name, when it changed.
    pub fn room_set(&mut self, place: &str, id: &str, name: &str, floor: &str) -> Result<Option<String>, PlaceError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PlaceError::EmptyName);
        }
        let p = self.get(place)?;
        if p.rooms.iter().any(|r| r.id != id && same(&r.name, name)) {
            return Err(PlaceError::RoomExists(name.into()));
        }
        let r = p.rooms.iter_mut().find(|r| r.id == id).ok_or(PlaceError::NoRoom)?;
        let old = std::mem::replace(&mut r.name, name.into());
        r.floor = floor.trim().into();
        Ok((old != name).then_some(old))
    }

    /// The room goes; its devices stay at the place, in no room.
    pub fn room_remove(&mut self, place: &str, id: &str) -> Result<(), PlaceError> {
        let p = self.get(place)?;
        p.room(id).ok_or(PlaceError::NoRoom)?;
        p.rooms.retain(|r| r.id != id);
        for s in self.devices.values_mut().filter(|s| s.place == place && s.room == id) {
            s.room.clear();
        }
        Ok(())
    }

    /// The rooms in this order; those not named follow as they were.
    pub fn room_order(&mut self, place: &str, order: &[String]) -> Result<(), PlaceError> {
        let at = |r: &Room| order.iter().position(|id| *id == r.id).unwrap_or(usize::MAX);
        self.get(place)?.rooms.sort_by_key(at);
        Ok(())
    }

    /// Puts a device somewhere: a place (or [`ANYWHERE`]) and a room there.
    pub fn put(&mut self, key: &str, place: &str, room: &str) -> Result<(), PlaceError> {
        if place != ANYWHERE {
            let p = self.place(place).ok_or(PlaceError::NoPlace)?;
            if !room.is_empty() && p.room(room).is_none() {
                return Err(PlaceError::NoRoom);
            }
        }
        let room = if place == ANYWHERE { "" } else { room };
        self.devices.insert(key.into(), Spot { place: place.into(), room: room.into() });
        Ok(())
    }

    // ---------- which place this is ----------

    pub fn here(&self, net: Option<&Network>) -> Here {
        let Some(net) = net else { return Here::default() };
        let mut at = self.places.iter().filter(|p| p.networks.contains(&net.id));
        match (at.next(), at.next()) {
            (Some(p), None) => Here { place: Some(p.id.clone()), sure: net.sure, unknown: false },
            // Two homes whose routers have the same address: not told apart.
            (Some(_), Some(_)) => Here::default(),
            _ => Here { place: None, sure: false, unknown: true },
        }
    }

    /// The person said this network is that place's (`net` is on it).
    pub fn claim(&mut self, place: &str, net: &Network) -> Result<(), PlaceError> {
        self.get(place)?;
        if net.sure {
            self.places.iter_mut().for_each(|p| p.networks.retain(|n| *n != net.id));
        }
        let p = self.get(place)?;
        if !p.networks.contains(&net.id) {
            p.networks.push(net.id.clone());
        }
        Ok(())
    }

    /// These devices answered on this network: when all are of one place
    /// and no place has the network yet, it is that place's.
    pub fn learn(&mut self, answered: &[String], net: &Network) -> bool {
        if !net.sure || answered.is_empty() || self.places.iter().any(|p| p.networks.contains(&net.id)) {
            return false;
        }
        let mut at = answered.iter().filter_map(|k| self.devices.get(k)).map(|s| s.place.clone());
        let Some(first) = at.next() else { return false };
        first != ANYWHERE && at.all(|p| p == first) && self.claim(&first, net).is_ok()
    }
}

/// The network this device is on now, by its router. None with no router.
pub fn network_now() -> Option<Network> {
    let gateway = crate::nearby::gateway()?;
    Some(match crate::cameras::local::neighbours().get(&gateway) {
        Some(mac) => Network { id: format!("router:{}", crate::cameras::local::normalise_mac(mac)), sure: true },
        None => Network { id: format!("address:{gateway}"), sure: false },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lights(of: &[(&str, &str)]) -> Lights {
        let mut l = Lights::default();
        for (id, room) in of {
            l.add(id, id, room);
        }
        l
    }
    fn fans(of: &[(&str, &str)]) -> Fans {
        let list: Vec<String> = of.iter().map(|(id, room)| format!("[[fans]]\nid = \"{id}\"\nname = \"{id}\"\nroom = \"{room}\"\n")).collect();
        toml::from_str(&list.join("\n")).unwrap()
    }
    fn room<'a>(p: &'a Places, key: &str) -> &'a str {
        let s = &p.devices[key];
        p.place(&s.place).and_then(|x| x.room(&s.room)).map(|r| r.name.as_str()).unwrap_or("")
    }

    #[test]
    fn the_first_time_the_rooms_of_lights_and_fans_become_one_list() {
        let (mut l, mut f) = (lights(&[("a", "bedroom"), ("b", "Study"), ("c", "")]), fans(&[("x", "Bedroom")]));
        f.rooms = vec!["Bedroom".into(), "Hall".into()];
        let mut p = Places::default();
        p.settle("", &l, &f, &["tvs:Den TV".into(), "remote:r1".into()]);
        assert_eq!(p.places.len(), 1);
        let names: Vec<&str> = p.places[0].rooms.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Bedroom", "Hall", "Study"]);
        // The lamp and the fan are in the same room, spelt the same.
        assert_eq!((room(&p, "lights:a"), room(&p, "fans:x"), room(&p, "lights:c")), ("Bedroom", "Bedroom", ""));
        assert_eq!((p.devices["tvs:Den TV"].place.as_str(), p.devices["remote:r1"].place.as_str()), ("home", ANYWHERE));
        assert_eq!(p.share(&mut l, &mut f), (true, true));
        assert_eq!((l.find("a").unwrap().room.as_str(), &l.rooms, &f.rooms), ("Bedroom", &f.rooms.clone(), &l.rooms.clone()));
        // Settled: once more changes nothing.
        let was = p.clone();
        p.settle("", &l, &f, &["tvs:Den TV".into()]);
        assert_eq!(p, was);
        assert_eq!(p.share(&mut l, &mut f), (false, false));
    }

    #[test]
    fn a_change_made_on_the_lights_page_counts_and_a_shared_one_reaches_it() {
        let (mut l, mut f) = (lights(&[("a", "Bedroom")]), fans(&[("x", "Bedroom")]));
        let mut p = Places::default();
        p.settle("", &l, &f, &[]);
        l.set_room("a", "Porch").unwrap();
        p.settle("", &l, &f, &[]);
        assert_eq!((room(&p, "lights:a"), room(&p, "fans:x")), ("Porch", "Bedroom"));
        let id = p.devices["fans:x"].room.clone();
        assert_eq!(p.room_set("home", &id, "Main bedroom", "Upstairs").unwrap().as_deref(), Some("Bedroom"));
        p.share(&mut l, &mut f);
        assert_eq!((f.fans[0].room.as_str(), l.find("a").unwrap().room.as_str()), ("Main bedroom", "Porch"));
        assert!(!l.rooms.contains(&"Bedroom".to_string()));
        assert_eq!(p.room_set("home", &id, "porch", ""), Err(PlaceError::RoomExists("porch".into())));
        p.room_remove("home", &id).unwrap();
        p.share(&mut l, &mut f);
        p.settle("", &l, &f, &[]);
        assert_eq!((f.fans[0].room.as_str(), p.places[0].rooms.len()), ("", 1));
    }

    #[test]
    fn two_places_may_each_have_a_bedroom() {
        let (mut l, mut f) = (lights(&[("a", "Bedroom"), ("b", "")]), Fans::default());
        let mut p = Places::default();
        p.settle("", &l, &f, &[]);
        let flat = p.place_add("Parents' home").unwrap();
        assert_eq!(p.place_add("parents' HOME"), Err(PlaceError::PlaceExists("parents' HOME".into())));
        let theirs = p.room_add(&flat, "Bedroom", "").unwrap();
        p.put("lights:b", &flat, &theirs).unwrap();
        p.share(&mut l, &mut f);
        assert_eq!(l.find("b").unwrap().room, "Bedroom");
        p.settle("", &l, &f, &[]);
        assert_eq!((p.devices["lights:b"].place.as_str(), p.devices["lights:b"].room.as_str()), (flat.as_str(), theirs.as_str()));
        // Renaming theirs leaves this home's as it is.
        p.room_set(&flat, &theirs, "Guest room", "").unwrap();
        p.share(&mut l, &mut f);
        assert_eq!((l.find("a").unwrap().room.as_str(), l.find("b").unwrap().room.as_str()), ("Bedroom", "Guest room"));
        // A new device goes to the place looked at; a place that goes
        // leaves its devices in Kagaz.
        p.settle(&flat, &l, &f, &["tvs:T".into()]);
        assert_eq!(p.devices["tvs:T"].place, flat);
        p.place_remove(&flat).unwrap();
        assert_eq!((p.devices["tvs:T"].place.as_str(), p.devices["lights:b"].room.as_str()), ("home", ""));
        assert_eq!(p.place_remove("home"), Err(PlaceError::LastPlace));
        assert_eq!(p.put("tvs:T", &flat, ""), Err(PlaceError::NoPlace));
    }

    #[test]
    fn a_place_is_known_by_its_router_and_never_guessed_between_two() {
        let router = |n: &str| Network { id: format!("router:{n}"), sure: true };
        let vague = Network { id: "address:192.0.2.1".into(), sure: false };
        let mut p = Places::default();
        p.settle("", &lights(&[("a", ""), ("b", "")]), &Fans::default(), &["remote:r".into()]);
        let office = p.place_add("Office").unwrap();
        p.put("lights:b", &office, "").unwrap();
        assert_eq!(p.here(None), Here::default());
        assert!(p.here(Some(&router("01"))).unknown);
        // Learnt only from devices of one place, that are at a place.
        assert!(!p.learn(&["lights:a".into(), "lights:b".into()], &router("01")));
        assert!(!p.learn(&["remote:r".into()], &router("01")) && !p.learn(&["lights:a".into()], &vague));
        assert!(p.learn(&["lights:a".into()], &router("01")));
        assert_eq!(p.here(Some(&router("01"))), Here { place: Some("home".into()), sure: true, unknown: false });
        // The person's word moves it.
        p.claim(&office, &router("01")).unwrap();
        assert_eq!(p.here(Some(&router("01"))).place.as_ref(), Some(&office));
        assert!(!p.learn(&["lights:a".into()], &router("01")));
        // The same address at both: neither.
        p.claim("home", &vague).unwrap();
        assert_eq!((p.here(Some(&vague)).place.as_deref(), p.here(Some(&vague)).sure), (Some("home"), false));
        p.claim(&office, &vague).unwrap();
        assert_eq!(p.here(Some(&vague)), Here::default());
    }

    #[test]
    fn the_list_survives_being_written() {
        let mut p = Places::default();
        p.settle("", &lights(&[("a", "Bedroom")]), &Fans::default(), &["tvs:Den \"TV\" = 1".into()]);
        let order = p.room_add("home", "Attic", "Top").unwrap();
        p.room_order("home", &[order]).unwrap();
        assert_eq!(p.places[0].rooms[0].name, "Attic");
        assert_eq!(toml::from_str::<Places>(&toml::to_string_pretty(&p).unwrap()).unwrap(), p);
    }
}

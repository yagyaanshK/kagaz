//! The lights the person added, by room, with how each was last seen, in
//! `<config>/lights.toml`; and each light's key, apart from it in
//! `<config>/light-keys.toml`, which only this user can read. A light out
//! of reach stays listed, as a remembered printer does.

use super::{Found, State};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Light {
    pub id: String,
    /// The name the person gave it.
    pub name: String,
    /// The room it is in; empty for none.
    #[serde(default)]
    pub room: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub product: String,
    /// What it advertises itself as over Bluetooth, from the account; empty
    /// until it has been connected. Not a secret, so it is kept here.
    #[serde(default)]
    pub uuid: String,
    /// The account it came from (`accounts::Account::id`); empty when it was
    /// added without one, by a code or its own key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_state: Option<State>,
    /// When it last answered (seconds since the epoch), 0 for never.
    #[serde(default)]
    pub last_seen: u64,
}

/// A light the person took off the list while its account still has it: a
/// sync leaves it off until they bring it back, by its old name and room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub room: String,
    pub account: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lights {
    /// Rooms in the order they are shown.
    #[serde(default)]
    pub rooms: Vec<String>,
    #[serde(default)]
    pub lights: Vec<Light>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Removed>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot read or write {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is not a list Kagaz can read: {reason}")]
    Format { path: PathBuf, reason: String },
    #[error("that light is not on the list")]
    Unknown,
    #[error("there is already a room called \"{0}\"")]
    RoomExists(String),
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub(crate) fn read<T: Default + for<'a> Deserialize<'a>>(path: &Path) -> Result<T, StoreError> {
    match std::fs::read_to_string(path) {
        Ok(t) => toml::from_str(&t).map_err(|e| StoreError::Format { path: path.into(), reason: e.message().to_string() }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(source) => Err(StoreError::Io { path: path.into(), source }),
    }
}

/// Written beside and moved into place, readable by this user only.
pub(crate) fn write<T: Serialize>(path: &Path, what: &T) -> Result<(), StoreError> {
    let io = |source| StoreError::Io { path: path.into(), source };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let text = toml::to_string_pretty(what).map_err(|e| StoreError::Format { path: path.into(), reason: e.to_string() })?;
    let fresh = path.with_extension("toml.new");
    let _ = std::fs::remove_file(&fresh);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&fresh).map_err(io)?;
    io::Write::write_all(&mut f, text.as_bytes()).map_err(io)?;
    drop(f);
    std::fs::rename(&fresh, path).map_err(io)
}

impl Lights {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("lights.toml")
    }

    /// The list of accounts lights came from (`accounts::Accounts`).
    pub fn accounts_path() -> PathBuf {
        crate::paths::config_dir().join("light-accounts.toml")
    }

    pub fn load(path: &Path) -> Result<Lights, StoreError> {
        read(path)
    }

    /// Changes the list as it is on disk now and saves it.
    pub fn update(path: &Path, change: impl FnOnce(&mut Lights) -> Result<(), StoreError>) -> Result<Lights, StoreError> {
        let mut l = Lights::load(path)?;
        let before = l.clone();
        change(&mut l)?;
        if l != before {
            write(path, &l)?;
        }
        Ok(l)
    }

    pub fn find(&self, id: &str) -> Option<&Light> {
        self.lights.iter().find(|l| l.id == id)
    }

    fn get(&mut self, id: &str) -> Result<&mut Light, StoreError> {
        self.lights.iter_mut().find(|l| l.id == id).ok_or(StoreError::Unknown)
    }

    /// Adds a light, or brings its name and room up to date.
    pub fn add(&mut self, id: &str, name: &str, room: &str) {
        let room = room.trim();
        self.removed.retain(|r| r.id != id);
        self.room_add(room);
        let i = self.lights.iter().position(|l| l.id == id).unwrap_or_else(|| {
            self.lights.push(Light { id: id.to_string(), ..Light::default() });
            self.lights.len() - 1
        });
        let l = &mut self.lights[i];
        l.name = if name.trim().is_empty() { "Light".into() } else { name.trim().into() };
        l.room = room.into();
    }

    /// Remembers what a listed light advertises over Bluetooth (from the
    /// account). An empty uuid never clobbers one already known.
    pub fn set_uuid(&mut self, id: &str, uuid: &str) {
        if !uuid.is_empty() {
            if let Ok(l) = self.get(id) {
                l.uuid = uuid.into();
            }
        }
    }

    /// This account has the light now. One brought in without an account
    /// (empty) stays with the account it was in.
    pub fn set_account(&mut self, id: &str, account: &str) {
        if !account.is_empty() {
            if let Ok(l) = self.get(id) {
                l.account = account.into();
            }
        }
    }

    /// Takes a light off the list. One from an account is remembered, or
    /// the account's next sync would put it straight back.
    pub fn forget(&mut self, id: &str) -> Result<(), StoreError> {
        let l = self.get(id)?;
        let was = Removed { id: l.id.clone(), name: l.name.clone(), room: l.room.clone(), account: l.account.clone() };
        self.lights.retain(|l| l.id != id);
        if !was.account.is_empty() {
            self.removed.retain(|r| r.id != id);
            self.removed.push(was);
        }
        Ok(())
    }

    /// Whether the person took this light off the list.
    pub fn is_removed(&self, id: &str) -> bool {
        self.removed.iter().any(|r| r.id == id)
    }

    /// Puts a removed light back as it was. Its key comes with the next sync
    /// of its account.
    pub fn bring_back(&mut self, id: &str) -> Result<(), StoreError> {
        let was = self.removed.iter().find(|r| r.id == id).cloned().ok_or(StoreError::Unknown)?;
        self.add(id, &was.name, &was.room);
        self.set_account(id, &was.account);
        Ok(())
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), StoreError> {
        let l = self.get(id)?;
        if !name.trim().is_empty() {
            l.name = name.trim().into();
        }
        Ok(())
    }

    pub fn set_room(&mut self, id: &str, room: &str) -> Result<(), StoreError> {
        let room = room.trim();
        self.get(id)?.room = room.into();
        self.room_add(room);
        Ok(())
    }

    pub fn room_add(&mut self, room: &str) {
        let room = room.trim();
        if !room.is_empty() && !self.rooms.iter().any(|r| r == room) {
            self.rooms.push(room.into());
        }
    }

    pub fn room_rename(&mut self, old: &str, new: &str) -> Result<(), StoreError> {
        let new = new.trim();
        if new.is_empty() || new == old {
            return Ok(());
        }
        if self.rooms.iter().any(|r| r == new) {
            return Err(StoreError::RoomExists(new.into()));
        }
        self.rooms.iter_mut().filter(|r| *r == old).for_each(|r| *r = new.into());
        self.lights.iter_mut().filter(|l| l.room == old).for_each(|l| l.room = new.into());
        Ok(())
    }

    /// The room goes; its lights stay, in none.
    pub fn room_remove(&mut self, room: &str) {
        self.rooms.retain(|r| r != room);
        self.lights.iter_mut().filter(|l| l.room == room).for_each(|l| l.room.clear());
    }

    /// These were heard on the network: the listed ones' addresses.
    pub fn note_found(&mut self, found: &[Found]) {
        for f in found {
            if let Ok(l) = self.get(&f.id) {
                (l.address, l.version, l.product) = (f.address.clone(), f.version.clone(), f.product.clone());
            }
        }
    }

    /// This one answered.
    pub fn note_state(&mut self, id: &str, state: &State) {
        if let Ok(l) = self.get(id) {
            l.last_state = Some(state.clone());
            l.last_seen = now();
        }
    }
}

/// The lights' keys, by id.
#[derive(Default, Serialize, Deserialize)]
pub struct Keys {
    #[serde(default)]
    keys: BTreeMap<String, String>,
}

impl Keys {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("light-keys.toml")
    }
    pub fn load(path: &Path) -> Result<Keys, StoreError> {
        read(path)
    }
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        write(path, self)
    }
    pub fn get(&self, id: &str) -> Option<super::wire::Key> {
        self.keys.get(id)?.as_bytes().try_into().ok()
    }
    pub fn valid_key(key: &str) -> bool {
        key.len() == 16 && key.bytes().all(|b| b.is_ascii_graphic())
    }
    /// False: not a light's key (16 plain characters).
    pub fn set(&mut self, id: &str, key: &str) -> bool {
        let good = Self::valid_key(key);
        if good {
            self.keys.insert(id.into(), key.into());
        }
        good
    }
    pub fn forget(&mut self, id: &str) {
        self.keys.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_and_the_keys_are_kept_apart_and_only_for_this_user() {
        let dir = std::env::temp_dir().join(format!("kagaz-lights-{}", uuid::Uuid::new_v4()));
        let (list, keys) = (dir.join("lights.toml"), dir.join("light-keys.toml"));
        assert_eq!(Lights::load(&list).unwrap(), Lights::default());
        let l = Lights::update(&list, |l| {
            l.add("a", " Desk lamp ", "Study");
            l.add("b", "", "");
            l.note_found(&[Found { id: "a".into(), address: "192.0.2.7".into(), version: "3.5".into(), product: "p".into() }]);
            Ok(())
        })
        .unwrap();
        assert_eq!((l.lights[0].name.as_str(), l.lights[1].name.as_str(), l.rooms.len()), ("Desk lamp", "Light", 1));
        assert_eq!(Lights::load(&list).unwrap(), l);
        let mut k = Keys::default();
        assert!(k.set("a", "0123456789abcde!") && !k.set("b", "short"));
        k.save(&keys).unwrap();
        assert_eq!(Keys::load(&keys).unwrap().get("a"), Some(*b"0123456789abcde!"));
        assert!(!std::fs::read_to_string(&list).unwrap().contains("0123456789abcde!"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_list_from_before_accounts_still_loads() {
        let l: Lights = toml::from_str("[[lights]]\nid = \"a\"\nname = \"One\"\n").unwrap();
        assert_eq!(l.lights[0].account, "");
    }

    #[test]
    fn a_removed_light_of_an_account_is_remembered_and_comes_back_as_it_was() {
        let mut l = Lights::default();
        l.add("a", "Reading lamp", "Study");
        l.set_account("a", "wipro:home@example.test");
        l.add("b", "By its key", "");
        l.forget("a").unwrap();
        l.forget("b").unwrap();
        // One added without an account has nothing that would put it back.
        assert!(l.is_removed("a") && !l.is_removed("b") && l.lights.is_empty());
        let l2: Lights = toml::from_str(&toml::to_string_pretty(&l).unwrap()).unwrap();
        assert_eq!(l2, l);
        l.bring_back("a").unwrap();
        let back = l.find("a").unwrap();
        assert_eq!((back.name.as_str(), back.room.as_str(), back.account.as_str()), ("Reading lamp", "Study", "wipro:home@example.test"));
        assert!(l.removed.is_empty() && l.bring_back("a").is_err());
        assert!(!toml::to_string_pretty(&l).unwrap().contains("removed"));
    }

    #[test]
    fn rooms_move_with_their_lights() {
        let mut l = Lights::default();
        l.add("a", "One", "Hall");
        l.add("b", "Two", "Study");
        l.room_rename("Hall", "Lobby").unwrap();
        assert_eq!(l.find("a").unwrap().room, "Lobby");
        assert!(l.room_rename("Lobby", "Study").is_err());
        l.room_remove("Study");
        assert_eq!((l.find("b").unwrap().room.as_str(), l.rooms.len()), ("", 1));
        l.set_room("b", "Porch").unwrap();
        assert_eq!(l.rooms, ["Lobby", "Porch"]);
        assert!(l.forget("zz").is_err() && l.rename("zz", "x").is_err());
    }
}

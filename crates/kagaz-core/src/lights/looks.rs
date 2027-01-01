//! How each light stood before a show ([`music`](super::music) or
//! [`theatre`](super::theatre)) took it, kept on disk until it is back so. A
//! show may be cut off, by an update, a crash or an empty battery: Kagaz puts
//! the lights back then when it runs again.

use super::seat::{back_far, put_back};
use super::store::{read, write};
use super::wire::{Link, Points, Trouble, Version};
use super::{seat::Place, Numbers, State};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// After a day, in seconds, nobody waits for a light to go back.
const OLD: u64 = 24 * 3600;

#[derive(Serialize, Deserialize)]
struct Look {
    since: u64,
    points: BTreeMap<String, Value>,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    looks: BTreeMap<String, Look>,
}

/// Where they are kept.
#[derive(Debug, Clone)]
pub struct Looks(PathBuf);

/// One change of the file at a time.
static FILE: Mutex<()> = Mutex::new(());

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether a light is as a show leaves it: on, and in a colour. If not,
/// someone changed it since.
fn as_in_show(n: &Numbers, now: &Points) -> bool {
    now.get(n.on) == Some(&json!(true)) && now.get(n.mode).is_none_or(|m| m == "colour")
}

impl Looks {
    pub fn at(path: PathBuf) -> Looks {
        Looks(path)
    }
    pub fn default_place() -> Looks {
        Looks(crate::paths::config_dir().join("light-looks.toml"))
    }
    fn open(&self) -> (MutexGuard<'static, ()>, Kept) {
        let file = FILE.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept: Kept = read(&self.0).unwrap_or_default();
        kept.looks.retain(|_, l| now().saturating_sub(l.since) < OLD);
        (file, kept)
    }

    /// The lights that are not back yet, those of a show that goes on too.
    pub fn waiting(&self) -> Vec<String> {
        self.open().1.looks.into_keys().collect()
    }
    /// It is back, or someone changed it: nothing is to be put back any more.
    pub fn forget(&self, id: &str) {
        let (_file, mut kept) = self.open();
        if kept.looks.remove(id).is_some() {
            let _ = write(&self.0, &kept);
        }
    }
    /// A show takes the light, which says `now` of itself. Brings how it is to
    /// be put back: as now, or as it was before a show that was cut off.
    pub(super) fn take(&self, id: &str, n: &Numbers, now_is: Points) -> Points {
        let (_file, mut kept) = self.open();
        if let Some(l) = kept.looks.get(id).filter(|_| as_in_show(n, &now_is)) {
            return l.points.clone().into_iter().collect();
        }
        // What `put_back` needs; of the rest a light may say what no file takes.
        let of_use = [n.on, n.mode, n.bright, n.cool, n.colour, "25"];
        let points = now_is.iter().filter(|(k, v)| of_use.contains(&k.as_str()) && !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
        kept.looks.insert(id.into(), Look { since: now(), points });
        let _ = write(&self.0, &kept);
        now_is
    }

    /// Puts a light back that a show left behind; None if nothing was to be
    /// done, as when someone changed it since.
    pub fn put_back(&self, p: &Place) -> Result<Option<State>, Trouble> {
        let Some(was) = self.open().1.looks.remove(&p.id).map(|l| l.points.into_iter().collect::<Points>()) else { return Ok(None) };
        let v = Version::read(&p.version).ok_or(Trouble::Away)?;
        let mut link = match (p.at().ok_or(Trouble::Away).and_then(|at| Link::open(at, &p.id, v, &p.key)), &p.far) {
            (Ok(l), _) => l,
            (Err(_), Some(far)) => {
                let state = match far.read()? {
                    now_is if Numbers::of(&now_is).is_some_and(|n| as_in_show(&n, &now_is)) => {
                        Numbers::of(&was).map_or(Ok(None), |n| back_far(&**far, &n, &was, false))?
                    }
                    _ => None,
                };
                self.forget(&p.id);
                return Ok(state);
            }
            (Err(e), None) => return Err(e),
        };
        let now_is = link.read()?;
        let state = match Numbers::of(&now_is) {
            Some(n) if as_in_show(&n, &now_is) => put_back(&mut link, &n, &was)?,
            _ => None,
        };
        self.forget(&p.id);
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::stand_in;
    use super::*;

    /// A folder of its own, gone at the end.
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Folder {
            let name: String = super::super::wire::random::<8>().iter().map(|b| format!("{b:02x}")).collect();
            let at = std::env::temp_dir().join(format!("kagaz-looks-{name}"));
            std::fs::create_dir(&at).unwrap();
            Folder(at)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const KEY: [u8; 16] = *b"0123456789abcdef";

    #[test]
    fn a_light_of_a_show_cut_off_goes_back_unless_someone_changed_it() {
        let dir = Folder::new();
        let looks = Looks::at(dir.0.join("looks.toml"));
        let was = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8", "26": 0, "99": null });
        let colour = json!({ "20": true, "21": "colour", "24": "000a03e803e8" });
        let points = |v: &Value| v.as_object().unwrap().clone();
        let n = Numbers::of(&points(&was)).unwrap();
        let b = stand_in::bulb(Version::V35, KEY, was.clone());
        let place = Place { id: "a".into(), address: b.at.to_string(), version: "3.5".into(), key: KEY, far: None };
        let show = || {
            assert_eq!(looks.take("a", &n, points(&was)), points(&was));
            b.points.lock().unwrap().extend(points(&colour));
            assert_eq!(looks.waiting(), ["a"]);
        };
        // Cut off: back as it was, once.
        show();
        let s = looks.put_back(&place).unwrap().unwrap();
        assert_eq!((s.brightness, looks.waiting().len()), (super::super::state(&points(&was)).unwrap().brightness, 0));
        assert_eq!(Value::Object(b.points.lock().unwrap().clone()), was);
        assert_eq!(looks.put_back(&place), Ok(None));
        // Another show after one cut off: the first look counts.
        show();
        let now = b.points.lock().unwrap().clone();
        let first = looks.take("a", &n, now);
        assert_eq!((&first["21"], &first["22"]), (&json!("white"), &json!(505)));
        // Someone switched it off, or to white: that is what they want.
        for (k, v) in [("20", json!(false)), ("21", json!("white"))] {
            looks.forget("a");
            b.points.lock().unwrap().extend(points(&was));
            show();
            b.points.lock().unwrap().insert(k.into(), v.clone());
            let told = b.told.lock().unwrap().len();
            assert_eq!(looks.put_back(&place), Ok(None));
            assert_eq!((b.told.lock().unwrap().len(), looks.waiting().len()), (told, 0));
        }
        // Out of reach: it stays kept.
        b.points.lock().unwrap().extend(points(&was));
        show();
        let gone = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap();
        let place = Place { address: gone.to_string(), ..place };
        assert!(looks.put_back(&place).is_err());
        assert_eq!(looks.waiting(), ["a"]);
        // Through its account, if there is one; as above, only if nobody
        // changed it since.
        let account = std::sync::Arc::new(Account(Mutex::new(points(&was))));
        account.0.lock().unwrap().extend(points(&colour));
        let place = Place { far: Some(account.clone()), ..place };
        assert!(looks.put_back(&place).unwrap().is_some_and(|s| s.on));
        assert_eq!((Value::Object(account.0.lock().unwrap().clone()), looks.waiting().len()), (was.clone(), 0));
        show();
        account.0.lock().unwrap().insert("20".into(), json!(false));
        assert_eq!(looks.put_back(&place), Ok(None));
        assert_eq!((account.0.lock().unwrap()["20"].clone(), looks.waiting().len()), (json!(false), 0));
    }

    struct Account(Mutex<Points>);
    impl super::super::seat::Far for Account {
        fn elsewhere(&self) -> bool {
            true
        }
        fn read(&self) -> Result<Points, Trouble> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn tell(&self, p: &Points) -> Result<(), Trouble> {
            self.0.lock().unwrap().extend(p.clone());
            Ok(())
        }
        fn pace(&self) -> std::time::Duration {
            std::time::Duration::from_millis(50)
        }
    }

    #[test]
    fn an_old_look_is_no_longer_waited_for() {
        let dir = Folder::new();
        let at = dir.0.join("looks.toml");
        std::fs::write(&at, "[looks.a]\nsince = 1000\n[looks.a.points]\n20 = true\n").unwrap();
        assert!(Looks::at(at.clone()).waiting().is_empty());
        std::fs::write(&at, "not a list").unwrap();
        assert!(Looks::at(at).waiting().is_empty());
    }
}

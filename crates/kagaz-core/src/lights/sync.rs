//! Folding an account's current lights into Kagaz's own stores.
//!
//! After an account sign-in ([`wipro::Session`](super::wipro::Session)) hands
//! back the lights it holds, `absorb` writes their keys and brings the saved
//! list up to date: new lights are added, and every light's key and Bluetooth
//! uuid are refreshed (a re-paired bulb's key changes). A light the user has
//! already named or placed in a room keeps that name and room — the account
//! does not overwrite the user's own labels. A light the user took off the
//! list stays off. Nothing is ever taken off the list here, so several accounts can be folded in one after another; each light
//! is marked with the account that last had it.
//!
//! This is the shared heart of both the one-off command-line sign-in and the
//! app's background sync, so the two always reconcile the same way.

use super::connect::Haul;
use super::store::{Keys, Lights, StoreError};

/// What a sync changed, by light name — for a short "added 2, updated 5" note.
#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct Report {
    pub added: Vec<String>,
    pub updated: Vec<String>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty()
    }
}

/// Writes the account's light keys and folds its lights into the saved list.
/// New lights land in `default_room`; existing ones keep their name and room.
/// `account` is the account's id (`accounts::id`), or empty for none.
pub fn absorb(haul: &Haul, default_room: &str, account: &str) -> Result<Report, StoreError> {
    let list = Lights::load(&Lights::default_path())?;
    let keys_path = Keys::default_path();
    let mut keys = Keys::load(&keys_path)?;
    for k in haul.lights.iter().filter(|k| !list.is_removed(&k.id)) {
        keys.set(&k.id, &k.key);
    }
    keys.save(&keys_path)?;

    let mut report = Report::default();
    Lights::update(&Lights::default_path(), |list| {
        report = merge(list, haul, default_room, account);
        Ok(())
    })?;
    Ok(report)
}

/// The list side of a sync, apart from disk so it can be tested on its own.
fn merge(list: &mut Lights, haul: &Haul, default_room: &str, account: &str) -> Report {
    let mut report = Report::default();
    for k in &haul.lights {
        if list.is_removed(&k.id) {
            continue;
        }
        if list.find(&k.id).is_none() {
            list.add(&k.id, &k.name, default_room);
            report.added.push(k.name.clone());
        } else {
            report.updated.push(k.name.clone());
        }
        list.set_uuid(&k.id, &k.uuid);
        list.set_account(&k.id, account);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::connect::Known;

    fn known(id: &str, name: &str, uuid: &str) -> Known {
        Known {
            id: id.into(),
            name: name.into(),
            room: String::new(),
            key: "0123456789abcdef".into(),
            uuid: uuid.into(),
        }
    }

    #[test]
    fn new_lights_are_added_and_existing_ones_keep_their_name_and_room() {
        let mut list = Lights::default();
        // A light the user already has, renamed and placed in a room.
        list.add("aaaaaaaaaaaaaaaa", "Reading lamp", "Study");
        // The account reports that same light (under a different name) plus a new one.
        let haul = Haul {
            lights: vec![
                known("aaaaaaaaaaaaaaaa", "Wipro Bulb 1", "1111111111111111"),
                known("bbbbbbbbbbbbbbbb", "Wipro Bulb 2", "2222222222222222"),
            ],
            others: 0,
        };

        let report = merge(&mut list, &haul, "Lights", "wipro:home@example.test");

        assert_eq!(report.added, vec!["Wipro Bulb 2"]);
        assert_eq!(report.updated, vec!["Wipro Bulb 1"]);
        // The existing light kept the user's name and room; uuid was refreshed.
        let kept = list.find("aaaaaaaaaaaaaaaa").unwrap();
        assert_eq!(kept.name, "Reading lamp");
        assert_eq!(kept.room, "Study");
        assert_eq!(kept.uuid, "1111111111111111");
        // The new light arrived in the default room.
        let fresh = list.find("bbbbbbbbbbbbbbbb").unwrap();
        assert_eq!(fresh.name, "Wipro Bulb 2");
        assert_eq!(fresh.room, "Lights");
        assert_eq!(fresh.uuid, "2222222222222222");
        assert!(list.lights.iter().all(|l| l.account == "wipro:home@example.test"));
    }

    #[test]
    fn a_light_the_user_removed_stays_off_the_list_until_brought_back() {
        let home = "wipro:home@example.test";
        let haul = Haul { lights: vec![known("a", "One", ""), known("b", "Two", "")], others: 0 };
        let mut list = Lights::default();
        merge(&mut list, &haul, "", home);
        list.forget("a").unwrap();
        let report = merge(&mut list, &haul, "", home);
        assert_eq!((report.added.len(), report.updated, list.lights.len()), (0, vec!["Two".to_string()], 1));
        list.bring_back("a").unwrap();
        merge(&mut list, &haul, "", home);
        assert_eq!(list.lights.len(), 2);
    }

    #[test]
    fn a_second_account_joins_the_first_and_leaves_its_lights_alone() {
        let (home, office) = ("wipro:home@example.test", "wipro:office@example.test");
        let mut list = Lights::default();
        let of = |ids: &[&str]| Haul { lights: ids.iter().map(|id| known(id, id, "")).collect(), others: 0 };
        merge(&mut list, &of(&["a", "b"]), "", home);
        merge(&mut list, &of(&["c"]), "", office);
        let whose = |list: &Lights, id: &str| list.find(id).unwrap().account.clone();
        assert_eq!((whose(&list, "a"), whose(&list, "b"), whose(&list, "c")), (home.into(), home.into(), office.into()));
        // Set up again under the other account: it moves there, once.
        merge(&mut list, &of(&["b", "c"]), "", office);
        assert_eq!((whose(&list, "b"), list.lights.len()), (office.into(), 3));
        // Brought in without an account: it stays where it was.
        merge(&mut list, &of(&["a"]), "", "");
        assert_eq!(whose(&list, "a"), home);
    }
}

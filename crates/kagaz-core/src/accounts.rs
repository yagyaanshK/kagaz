//! The accounts devices came from: several of one brand side by side, each
//! with the name the person gave it. Which kind of device they hold does not
//! matter here; each kind keeps a list of its own (the lights' is
//! `<config>/light-accounts.toml`), and its devices carry the account's
//! [`id`](Account::id).
//!
//! No password is ever here: that is in the system's own password store. An
//! account that was signed out stays on the list *folded*: its devices are
//! kept and still work, tucked away, until the person signs in again.

use crate::lights::store::{read, write, StoreError};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// The brand, lower case ("wipro").
    pub brand: String,
    /// What the person signs in with: an email, for most brands.
    pub login: String,
    /// The name the person gave it; empty shows the login.
    #[serde(default)]
    pub label: String,
    /// Signed out, its devices kept and folded away.
    #[serde(default)]
    pub folded: bool,
    /// The dialling code it signs in with.
    #[serde(default)]
    pub country: String,
    /// The room its new devices go in; empty for none.
    #[serde(default)]
    pub room: String,
}

impl Account {
    /// What its devices are marked with. The same login written in other
    /// letters, or with spaces around it, is the same account.
    pub fn id(&self) -> String {
        id(&self.brand, &self.login)
    }
}

pub fn id(brand: &str, login: &str) -> String {
    format!("{brand}:{}", login.trim().to_lowercase())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accounts {
    #[serde(default)]
    pub accounts: Vec<Account>,
}

impl Accounts {
    pub fn load(path: &Path) -> Result<Accounts, StoreError> {
        read(path)
    }

    /// Changes the list as it is on disk now and saves it.
    pub fn update(path: &Path, change: impl FnOnce(&mut Accounts)) -> Result<Accounts, StoreError> {
        let mut a = Accounts::load(path)?;
        let before = a.clone();
        change(&mut a);
        if a != before {
            write(path, &a)?;
        }
        Ok(a)
    }

    pub fn find(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id() == id)
    }

    /// The ones that are signed in, in the order they were added.
    pub fn signed_in(&self) -> impl Iterator<Item = &Account> {
        self.accounts.iter().filter(|a| !a.folded)
    }

    /// Signed in: a new account, or one that was here before, unfolded with
    /// the name it had.
    pub fn sign_in(&mut self, brand: &str, login: &str, country: &str, room: &str) {
        let is = id(brand, login);
        let i = self.accounts.iter().position(|a| a.id() == is).unwrap_or_else(|| {
            self.accounts.push(Account { brand: brand.into(), login: login.trim().into(), ..Account::default() });
            self.accounts.len() - 1
        });
        let a = &mut self.accounts[i];
        a.folded = false;
        a.country = country.trim().into();
        a.room = room.trim().into();
    }

    /// Signed out: its devices are folded away, not removed.
    pub fn fold(&mut self, id: &str) {
        self.accounts.iter_mut().filter(|a| a.id() == id).for_each(|a| a.folded = true);
    }

    /// An empty name goes back to showing the login.
    pub fn rename(&mut self, id: &str, label: &str) {
        self.accounts.iter_mut().filter(|a| a.id() == id).for_each(|a| a.label = label.trim().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_accounts_of_a_brand_stand_side_by_side() {
        let mut a = Accounts::default();
        a.sign_in("wipro", "home@example.test", "91", "");
        a.sign_in("wipro", "office@example.test", "91", "Office");
        assert_eq!(a.accounts.len(), 2);
        assert_ne!(a.accounts[0].id(), a.accounts[1].id());
        // The same login at another brand is another account.
        assert_ne!(id("wipro", "home@example.test"), id("other", "home@example.test"));
    }

    #[test]
    fn signing_in_again_unfolds_the_same_account_with_its_name() {
        let mut a = Accounts::default();
        a.sign_in("wipro", "home@example.test", "91", "");
        a.sign_in("wipro", "office@example.test", "91", "");
        let home = a.accounts[0].id();
        a.rename(&home, " Home ");
        a.fold(&home);
        assert_eq!(a.signed_in().map(|x| x.login.as_str()).collect::<Vec<_>>(), ["office@example.test"]);
        // Other letters, the same account.
        a.sign_in("wipro", " Home@Example.test ", "91", "Hall");
        assert_eq!(a.accounts.len(), 2);
        let back = a.find(&home).unwrap();
        assert_eq!((back.folded, back.label.as_str(), back.room.as_str()), (false, "Home", "Hall"));
    }

    #[test]
    fn the_list_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("kagaz-accounts-{}", uuid::Uuid::new_v4()));
        let path = dir.join("light-accounts.toml");
        assert_eq!(Accounts::load(&path).unwrap(), Accounts::default());
        let a = Accounts::update(&path, |a| a.sign_in("wipro", "home@example.test", "91", "Hall")).unwrap();
        assert_eq!(Accounts::load(&path).unwrap(), a);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

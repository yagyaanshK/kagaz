//! The passwords of the Wipro / Smart Life accounts that stay signed in, one
//! entry for each, held only in the operating system vault (on Android:
//! sealed with a key kept in the Android Keystore), so the app can sync their
//! lights on its own. A password never enters views, command errors, logs, or
//! Kagaz's config files; which accounts there are is in the list of accounts
//! (kagaz-core `accounts`).

use serde::Deserialize;

const UNAVAILABLE: &str = "Could not access your system's password store. Unlock it and try again.";
/// The one entry from before Kagaz kept several accounts.
#[cfg(target_os = "android")]
const OLD: &str = "wipro-remembered-account";
#[cfg(not(target_os = "android"))]
const OLD: &str = "remembered-account";

/// The vault's name for an account's entry. The same login in other letters
/// is the same account.
fn name(login: &str) -> String {
    let login = login.trim().to_lowercase();
    if cfg!(target_os = "android") {
        format!("wipro-account:{login}")
    } else {
        login
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod vault {
    use super::UNAVAILABLE;
    fn entry(name: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("app.kagaz.wipro", name).map_err(|_| UNAVAILABLE.to_string())
    }
    pub fn get(name: &str) -> Result<Option<String>, String> {
        match entry(name)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
    pub fn set(name: &str, secret: &str) -> Result<(), String> {
        entry(name)?.set_password(secret).map_err(|_| UNAVAILABLE.to_string())
    }
    pub fn delete(name: &str) -> Result<(), String> {
        match entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
}

#[cfg(target_os = "android")]
mod vault {
    use super::UNAVAILABLE;
    use super::super::mobile;
    pub fn get(name: &str) -> Result<Option<String>, String> {
        mobile::secret_get(name).map_err(|_| UNAVAILABLE.to_string())
    }
    pub fn set(name: &str, secret: &str) -> Result<(), String> {
        mobile::secret_set(name, secret).map_err(|_| UNAVAILABLE.to_string())
    }
    pub fn delete(name: &str) -> Result<(), String> {
        mobile::secret_delete(name).map_err(|_| UNAVAILABLE.to_string())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows", target_os = "android")))]
mod vault {
    pub fn get(_: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn set(_: &str, _: &str) -> Result<(), String> {
        Err("Remembering credentials is not available on this platform yet.".into())
    }
    pub fn delete(_: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The account's password, or None when it is not remembered.
pub(super) fn read(login: &str) -> Result<Option<String>, String> {
    vault::get(&name(login))
}

pub(super) fn save(login: &str, password: &str) -> Result<(), String> {
    vault::set(&name(login), password)
}

pub(super) fn forget(login: &str) -> Result<(), String> {
    vault::delete(&name(login))
}

/// The one sign-in kept before there could be several.
// Deliberately no Debug implementation.
#[derive(Deserialize)]
pub(super) struct OldLogin {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub room: String,
}

pub(super) fn read_old() -> Result<Option<OldLogin>, String> {
    vault::get(OLD)?.map(|secret| decode(&secret)).transpose()
}

pub(super) fn forget_old() -> Result<(), String> {
    vault::delete(OLD)
}

fn decode(secret: &str) -> Result<OldLogin, String> {
    let old: OldLogin = serde_json::from_str(secret).map_err(|_| "The saved sign-in could not be read.".to_string())?;
    if old.email.trim().is_empty() || old.password.is_empty() {
        return Err("The saved sign-in is incomplete.".into());
    }
    Ok(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incomplete_or_invalid_records_without_echoing_secrets() {
        let bad = "private-value-not-json";
        let error = decode(bad).err().unwrap();
        assert!(!error.contains(bad));
        assert!(decode(r#"{"email":"test@example.test","password":"","country":"91","room":""}"#).is_err());
    }

    #[test]
    fn the_record_from_before_several_accounts_is_read() {
        let old = decode(r#"{"email":"home@example.test","password":"synthetic","country":"91","room":"Study"}"#).unwrap();
        assert_eq!((old.email.as_str(), old.password.as_str(), old.country.as_str(), old.room.as_str()), ("home@example.test", "synthetic", "91", "Study"));
    }

    #[test]
    fn each_account_has_an_entry_of_its_own() {
        assert_eq!(name(" Home@Example.test"), name("home@example.test"));
        assert_ne!(name("home@example.test"), name("office@example.test"));
        // Never the old single entry's name.
        assert_ne!(name("home@example.test"), OLD);
    }
}

//! One remembered Wipro / Smart Life account, held only in the operating
//! system vault (on Android: sealed with a key kept in the Android Keystore),
//! so the app can keep itself signed in and sync the account's lights on its
//! own. The password never enters views, command errors, logs, or Kagaz's
//! config files. Mirrors `onetouch_credentials` deliberately.

use serde::{Deserialize, Serialize};

// Deliberately no Debug implementation.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedLogin {
    pub email: String,
    pub password: String,
    /// Phone-code country for the sign-in (e.g. "91"); defaults applied by the
    /// caller when empty.
    #[serde(default)]
    pub country: String,
    /// The room new lights from this account land in; empty means none.
    #[serde(default)]
    pub room: String,
}

pub(super) const SUPPORTED: bool = cfg!(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
));
#[cfg(target_os = "android")]
const NAME: &str = "wipro-remembered-account";
const UNAVAILABLE: &str = "Could not access your system's password store. Unlock it and try again.";

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new("app.kagaz.wipro", "remembered-account").map_err(|_| UNAVAILABLE.to_string())
}

pub(super) fn read() -> Result<Option<SavedLogin>, String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        match entry()?.get_password() {
            Ok(secret) => decode(&secret).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
    #[cfg(target_os = "android")]
    {
        match super::mobile::secret_get(NAME).map_err(|_| UNAVAILABLE.to_string())? {
            Some(secret) => decode(&secret).map(Some),
            None => Ok(None),
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    )))]
    {
        Ok(None)
    }
}

fn decode(secret: &str) -> Result<SavedLogin, String> {
    let saved: SavedLogin = serde_json::from_str(secret).map_err(|_| {
        "The saved sign-in could not be read. Forget it and sign in again.".to_string()
    })?;
    if saved.email.is_empty() || saved.password.is_empty() {
        return Err("The saved sign-in is incomplete. Forget it and sign in again.".into());
    }
    Ok(saved)
}

pub(super) fn save(saved: &SavedLogin) -> Result<(), String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let secret =
            serde_json::to_string(saved).map_err(|_| "Could not prepare the saved sign-in.")?;
        entry()?.set_password(&secret).map_err(|_| UNAVAILABLE.to_string())
    }
    #[cfg(target_os = "android")]
    {
        let secret =
            serde_json::to_string(saved).map_err(|_| "Could not prepare the saved sign-in.")?;
        super::mobile::secret_set(NAME, &secret).map_err(|_| UNAVAILABLE.to_string())
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    )))]
    {
        let _ = saved;
        Err("Remembering credentials is not available on this platform yet.".into())
    }
}

pub(super) fn forget() -> Result<(), String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
    #[cfg(target_os = "android")]
    {
        super::mobile::secret_delete(NAME).map_err(|_| UNAVAILABLE.to_string())
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    )))]
    {
        Ok(())
    }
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
    fn a_complete_record_round_trips_through_json() {
        let saved = SavedLogin {
            email: "resident@example.test".into(),
            password: "synthetic-test-secret".into(),
            country: "91".into(),
            room: "Study".into(),
        };
        let text = serde_json::to_string(&saved).unwrap();
        let back = decode(&text).unwrap();
        assert_eq!(back.email, saved.email);
        assert_eq!(back.password, saved.password);
        assert_eq!(back.country, "91");
        assert_eq!(back.room, "Study");
    }
}

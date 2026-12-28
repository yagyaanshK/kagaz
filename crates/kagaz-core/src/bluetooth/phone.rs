//! The general Bluetooth sweep on Android, through the phone's Bluetooth from
//! Kotlin (KagazBle.kt), offering the same [`sweep`] the desktop backend does.
//! The app installs a [`Radio`] that speaks to Kotlin; this module turns what
//! it hears into [`Seen`]s through the one shared classifier, exactly as the
//! fans do with their own radio.

use super::{classify, sort_seen, Advert, BtError, Seen};
use std::sync::OnceLock;

/// The phone's Bluetooth, as the app reaches it.
pub trait Radio: Send + Sync {
    /// Devices heard advertising over `seconds`. Without `ask`, no question to
    /// the person (permission, turning Bluetooth on): a [`BtError`] instead.
    fn sweep(&self, seconds: f32, ask: bool) -> Result<Vec<Advert>, BtError>;
}

static RADIO: OnceLock<Box<dyn Radio>> = OnceLock::new();

/// Install the phone's radio once, at startup.
pub fn install(radio: Box<dyn Radio>) {
    let _ = RADIO.set(radio);
}

fn radio() -> Result<&'static dyn Radio, BtError> {
    RADIO
        .get()
        .map(|b| b.as_ref())
        .ok_or_else(|| BtError::Other("the phone's Bluetooth is not ready".into()))
}

/// Listen for `seconds` and return every device heard, named and placed,
/// strongest and recognised first.
pub fn sweep(seconds: f32, ask: bool) -> Result<Vec<Seen>, BtError> {
    let adverts = radio()?.sweep(seconds, ask)?;
    let mut out: Vec<Seen> = adverts.iter().map(classify).collect();
    sort_seen(&mut out);
    Ok(out)
}

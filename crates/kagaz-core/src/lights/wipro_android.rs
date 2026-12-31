//! The phone's Wipro [`Signer`](super::wipro::Signer). Where the desktop
//! runs Tuya's native signing code under an emulator in a helper process
//! (`wipro_sidecar`), the phone runs the real library directly: Kagaz's
//! Android half (`KagazWipro.kt`) loads it, feeds it a wrapped `Context`
//! whose certificate is Tuya's, and offers the three primitives. The app
//! installs a backend that reaches that Kotlin at startup; `wipro`'s
//! `Session` then signs in on the phone exactly as it does on a computer.

use super::wipro::Signer;
use std::sync::OnceLock;

/// The installed backend: the app's bridge to `KagazWipro.kt`. It is a
/// `Signer` of its own — the phone's — kept here so the sign-in flow can
/// reach it without the app passing it down every call.
static SIGNER: OnceLock<Box<dyn Signer + Send + Sync>> = OnceLock::new();

/// Reads the bundled `app-identity.toml` out of the app's assets.
static IDENTITY: OnceLock<fn() -> Result<String, String>> = OnceLock::new();

/// Called once at startup by the app (its `mobile` layer), with a signer
/// that calls through to Kotlin and the way to the bundled identity. A
/// second call is ignored.
pub fn install(signer: Box<dyn Signer + Send + Sync>, identity: fn() -> Result<String, String>) {
    let _ = SIGNER.set(signer);
    let _ = IDENTITY.set(identity);
}

/// The text of the bundled `app-identity.toml` (`AppIdentity::load`).
pub(super) fn identity() -> Result<String, String> {
    IDENTITY.get().ok_or("the phone cannot sign in to Wipro yet (its signer is not ready)")?().map_err(|e| format!("the Wipro app identity is missing ({e})"))
}

/// The phone's signer, or an error if the app has not wired it yet.
pub fn signer() -> Result<&'static (dyn Signer + Send + Sync), String> {
    SIGNER.get().map(|b| b.as_ref()).ok_or_else(|| "the phone cannot sign in to Wipro yet (its signer is not ready)".into())
}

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

/// Called once at startup by the app (its `mobile` layer), with a signer
/// that calls through to Kotlin. A second call is ignored.
pub fn install(signer: Box<dyn Signer + Send + Sync>) {
    let _ = SIGNER.set(signer);
}

/// The phone's signer, or an error if the app has not wired it yet.
pub fn signer() -> Result<&'static (dyn Signer + Send + Sync), String> {
    SIGNER.get().map(|b| b.as_ref()).ok_or_else(|| "the phone cannot sign in to Wipro yet (its signer is not ready)".into())
}

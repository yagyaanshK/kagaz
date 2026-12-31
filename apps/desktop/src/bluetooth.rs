//! The nearby list's Bluetooth part, one command: a general sweep of the
//! Bluetooth LE devices in range (kagaz-core `bluetooth`), the counterpart of
//! Home's look around the network. It only listens to advertisements, so it
//! never touches a device; it shares the fans' adapter lock so a sweep and a
//! fan exchange never fight over the one Bluetooth adapter.

use super::blocking;
use super::fans::adapter_lock;
use kagaz_core::bluetooth::Seen;

/// Devices heard advertising over `seconds` (held to 1–30), named and placed,
/// the ones Kagaz knows and the strongest signals first. `quiet` asks the
/// person nothing (no Bluetooth-permission or "turn Bluetooth on?" prompt),
/// for Home's unattended look around.
#[tauri::command]
pub async fn ble_nearby(seconds: f32, quiet: Option<bool>) -> Result<Vec<Seen>, String> {
    let ask = !quiet.unwrap_or(false);
    blocking(move || {
        let _bt = adapter_lock().lock().map_err(|e| e.to_string())?;
        kagaz_core::bluetooth::sweep(seconds.clamp(1.0, 30.0), ask).map_err(|e| e.to_string())
    })
    .await
}

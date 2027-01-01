//! May Kagaz reach devices on the network this device is on? Android 17
//! wants the person's leave for that (`KagazLan.kt`; the page's
//! `lan-access.js` explains and asks). Nothing else Kagaz runs on does.

#[tauri::command]
pub async fn lan_allowed() -> bool {
    #[cfg(target_os = "android")]
    return super::mobile::lan_allowed();
    #[cfg(not(target_os = "android"))]
    true
}

/// Asks with Android's own question: "ok", "no", or "blocked" when Android
/// does not ask any more.
#[tauri::command]
pub async fn lan_ask() -> Result<String, String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(super::mobile::lan_ask).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok("ok".into())
}

/// Opens Kagaz's page in Android's settings.
#[tauri::command]
pub async fn lan_settings() -> Result<(), String> {
    #[cfg(target_os = "android")]
    return super::mobile::lan_settings();
    #[cfg(not(target_os = "android"))]
    Ok(())
}

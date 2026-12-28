//! The general Bluetooth sweep on desktop, through this computer's own adapter
//! with [`btleplug`] (BlueZ on Linux, WinRT on Windows, CoreBluetooth on
//! macOS). It only listens to advertisements — it never connects — so it is
//! quick and leaves every device untouched.

use super::{classify, sort_seen, uuid16, Advert, BtError, Seen};
use btleplug::api::{AddressType, Central, CentralState, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::{Adapter, Manager};
use std::time::Duration;

fn bt(e: btleplug::Error) -> BtError {
    match e {
        btleplug::Error::PermissionDenied => BtError::PermissionDenied,
        other => BtError::Other(other.to_string()),
    }
}

async fn adapter() -> Result<Adapter, BtError> {
    let manager = Manager::new().await.map_err(bt)?;
    let adapters = manager.adapters().await.map_err(bt)?;
    let adapter = adapters.into_iter().next().ok_or(BtError::NoAdapter)?;
    if let Ok(CentralState::PoweredOff) = adapter.adapter_state().await {
        return Err(BtError::Off);
    }
    Ok(adapter)
}

fn runtime() -> Result<tokio::runtime::Runtime, BtError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| BtError::Other(e.to_string()))
}

/// Listen for `seconds` (held to 1–60) and return every device heard, named
/// and placed, strongest and recognised first. `ask` matches the fans' scan:
/// on macOS and iOS, without it, Kagaz does not raise the system Bluetooth
/// permission dialog and returns nothing instead.
pub fn sweep(seconds: f32, ask: bool) -> Result<Vec<Seen>, BtError> {
    if !ask && cfg!(any(target_os = "macos", target_os = "ios")) {
        return Ok(Vec::new());
    }
    runtime()?.block_on(async {
        let adapter = adapter().await?;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(bt)?;
        tokio::time::sleep(Duration::from_secs_f32(seconds.clamp(1.0, 60.0))).await;
        let _ = adapter.stop_scan().await;

        let mut out = Vec::new();
        for p in adapter.peripherals().await.map_err(bt)? {
            let props = match p.properties().await.map_err(bt)? {
                Some(props) => props,
                None => continue,
            };
            let mut company_ids: Vec<u16> = props.manufacturer_data.keys().copied().collect();
            company_ids.sort_unstable();
            let service_ids: Vec<u16> = props
                .services
                .iter()
                .filter_map(|u| uuid16(u.as_u128()))
                .collect();
            out.push(classify(&Advert {
                address: props.address.to_string().to_ascii_uppercase(),
                random: props.address_type == Some(AddressType::Random),
                local_name: props.local_name,
                advertisement_name: props.advertisement_name,
                appearance: props.appearance,
                rssi: props.rssi,
                company_ids,
                service_ids,
            }));
        }
        sort_seen(&mut out);
        Ok(out)
    })
}

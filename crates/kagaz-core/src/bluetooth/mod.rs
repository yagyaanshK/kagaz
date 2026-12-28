//! A general sweep of the Bluetooth LE devices in range: everything
//! advertising nearby, not only the fans Kagaz already controls. This is the
//! Bluetooth counterpart of [`crate::nearby`] (the network sweep) — for each
//! device it gives the address, the name it broadcasts, how strong its signal
//! is, who made it (read from the advertised company id), and a guess at what
//! it is. It only listens to advertisements; it never connects, so it is quick
//! and costs a device nothing.
//!
//! The adapter work differs by platform, so the backend is chosen at compile
//! time: this computer's own adapter through [`btleplug`] on desktop
//! ([`desktop`]), the phone's Bluetooth through Kotlin on Android ([`phone`]),
//! exactly as [`crate::fans::ble`] does. Both build a backend-neutral
//! [`Advert`] from what they heard and hand it to [`classify`], so the way a
//! device is named and sorted is one shared, tested path.

#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(not(target_os = "android"))]
pub use desktop::sweep;

#[cfg(target_os = "android")]
mod phone;
#[cfg(target_os = "android")]
pub use phone::{install, sweep, Radio};

use serde::{Deserialize, Serialize};

/// Something went wrong reaching Bluetooth.
#[derive(Debug, thiserror::Error)]
pub enum BtError {
    #[error("this computer has no Bluetooth adapter")]
    NoAdapter,
    #[error("Bluetooth is turned off")]
    Off,
    #[error("Bluetooth permission has not been granted")]
    PermissionDenied,
    #[error("Bluetooth: {0}")]
    Other(String),
}

/// What one device told us about itself in its advertisement, before we make
/// anything of it. Both backends fill this in so [`classify`] is the single
/// place that turns raw advertising into a [`Seen`].
#[derive(Debug, Clone, Default)]
pub struct Advert {
    /// "AA:BB:CC:DD:EE:FF", upper-case.
    pub address: String,
    /// A made-up address of the kind phones and watches rotate for privacy,
    /// which says nothing of the maker. True when the address is random
    /// rather than the device's fixed public one.
    pub random: bool,
    /// The GAP local name, when it gives one.
    pub local_name: Option<String>,
    /// The advertised name, which can differ from the local name.
    pub advertisement_name: Option<String>,
    /// The GAP appearance value, when advertised: a hint at the kind.
    pub appearance: Option<u16>,
    /// Decibel-milliwatts; closer to zero means a stronger, nearer signal.
    pub rssi: Option<i16>,
    /// Manufacturer company ids heard in the advertisement.
    pub company_ids: Vec<u16>,
    /// Advertised 16-bit service ids (the short form of standard UUIDs).
    pub service_ids: Vec<u16>,
}

/// One device heard advertising, ready for the person to see.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Seen {
    pub address: String,
    /// A rotating privacy address, so the maker is unknown from it alone.
    pub private_address: bool,
    /// The best name it gave, if any.
    pub name: Option<String>,
    /// Signal strength in dBm; nearer zero is closer.
    pub rssi: Option<i16>,
    /// Who made it, read from the advertised company id, when we know the id.
    pub maker: Option<String>,
    /// The raw company ids it advertised, for the curious.
    pub company_ids: Vec<u16>,
    /// What it most likely is: "light", "fan", "phone", "computer", "watch",
    /// "clock", "tv", "remote", "headphones", "speaker", "tracker", "thermostat",
    /// "beacon", "tag", "smart-home" or "unknown". A guess from weak clues,
    /// never a certainty.
    pub kind: String,
    /// True when Kagaz recognises it as something it can already work with —
    /// a Tuya light or an Atomberg fan.
    pub known_to_kagaz: bool,
}

/// The base of the standard Bluetooth UUID range: a 16-bit id `x` is the full
/// UUID `0000x-0000-1000-8000-00805f9b34fb`.
const BASE_SUFFIX: u128 = 0x0000_1000_8000_00805f9b34fb;

/// The 16-bit id of a standard Bluetooth UUID, or `None` when it is a custom
/// (vendor) UUID, or a 32-bit one, outside the 16-bit standard range.
pub fn uuid16(u: u128) -> Option<u16> {
    let low96_mask: u128 = (1u128 << 96) - 1;
    if u & low96_mask != BASE_SUFFIX {
        return None;
    }
    let top32 = (u >> 96) as u32;
    if top32 & 0xffff_0000 != 0 {
        return None; // a 32-bit standard UUID, not a 16-bit one
    }
    Some(top32 as u16)
}

/// The maker behind a Bluetooth SIG company id, for the ids common on consumer
/// devices. Only ids we are confident about are named; the rest return `None`
/// so Kagaz never puts a wrong maker on a device.
pub fn maker_for(company_id: u16) -> Option<&'static str> {
    Some(match company_id {
        0x004C => "Apple",
        0x0006 => "Microsoft",
        0x00E0 => "Google",
        0x0075 => "Samsung",
        0x038F => "Xiaomi",
        0x07D0 => "Tuya",
        0x0157 => "Amazfit",
        0x012D => "Sony",
        0x009E => "Bose",
        0x0087 => "Garmin",
        0x0059 => "Nordic Semiconductor",
        0x0499 => "Ruuvi",
        0x02E5 => "Espressif",
        _ => return None,
    })
}

/// A guess at the kind from the GAP appearance value's category (its top ten
/// bits). `None` when the category says nothing useful.
pub fn kind_from_appearance(appearance: u16) -> Option<&'static str> {
    Some(match appearance >> 6 {
        0x001 => "phone",
        0x002 => "computer",
        0x003 => "watch",
        0x004 => "clock",
        0x005 => "tv",
        0x006 => "remote",
        0x00A => "speaker",
        0x00D | 0x011 | 0x012 => "tracker",
        0x040 => "wearable",
        0x041 => "headphones",
        _ => return None,
    })
}

/// Does any of these 16-bit service ids, or the Tuya company id, or the bare
/// name "TY", mark this as a Tuya device? Tuya smart-home devices (lights,
/// plugs, sensors) advertise company id `0x07D0` and service id `0xA201`.
fn is_tuya(a: &Advert) -> bool {
    a.company_ids.contains(&0x07D0)
        || a.service_ids.contains(&0xA201)
        || a.local_name.as_deref() == Some("TY")
        || a.advertisement_name.as_deref() == Some("TY")
}

/// Turn one raw advertisement into a [`Seen`]: name it, place the maker, and
/// guess the kind, recognising the devices Kagaz already works with.
pub fn classify(a: &Advert) -> Seen {
    let name = a
        .local_name
        .clone()
        .or_else(|| a.advertisement_name.clone())
        .filter(|n| !n.is_empty());

    // Recognised Kagaz devices first, by the surest clue.
    if is_tuya(a) {
        return Seen {
            address: a.address.clone(),
            private_address: a.random,
            // "TY" is Tuya's pairing-beacon name, not a device name.
            name: name.filter(|n| n != "TY"),
            rssi: a.rssi,
            maker: Some("Tuya".into()),
            company_ids: a.company_ids.clone(),
            kind: "smart-home".into(),
            known_to_kagaz: true,
        };
    }
    if let Some(n) = &name {
        if crate::fans::atomberg::parse_ble_name(n).is_some() {
            return Seen {
                address: a.address.clone(),
                private_address: a.random,
                name: Some(n.clone()),
                rssi: a.rssi,
                maker: Some("Atomberg".into()),
                company_ids: a.company_ids.clone(),
                kind: "fan".into(),
                known_to_kagaz: true,
            };
        }
    }

    // Otherwise: maker from the first company id we know, kind from the GAP
    // appearance when it offers one.
    let maker = a
        .company_ids
        .iter()
        .find_map(|id| maker_for(*id))
        .map(str::to_string);
    let kind = a
        .appearance
        .and_then(kind_from_appearance)
        .unwrap_or("unknown")
        .to_string();

    Seen {
        address: a.address.clone(),
        private_address: a.random,
        name,
        rssi: a.rssi,
        maker,
        company_ids: a.company_ids.clone(),
        kind,
        known_to_kagaz: false,
    }
}

/// Order a sweep's results the way the card shows them: the devices Kagaz
/// knows first, then named devices, then by signal strength (nearer first),
/// with anonymous beacons last and ties broken by address so the order is
/// steady between sweeps.
pub fn sort_seen(seen: &mut [Seen]) {
    seen.sort_by(|a, b| {
        b.known_to_kagaz
            .cmp(&a.known_to_kagaz)
            .then_with(|| b.name.is_some().cmp(&a.name.is_some()))
            .then_with(|| {
                b.rssi
                    .unwrap_or(i16::MIN)
                    .cmp(&a.rssi.unwrap_or(i16::MIN))
            })
            .then_with(|| a.address.cmp(&b.address))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advert(address: &str) -> Advert {
        Advert {
            address: address.into(),
            ..Default::default()
        }
    }

    #[test]
    fn uuid16_reads_standard_ids_and_rejects_custom() {
        // 0xA201 in the standard base range.
        let full = (0xA201u128 << 96) | BASE_SUFFIX;
        assert_eq!(uuid16(full), Some(0xA201));
        // A Nordic UART custom UUID is outside the range.
        let custom = 0x6e400001_b5a3_f393_e0a9_e50e24dcca9e;
        assert_eq!(uuid16(custom), None);
    }

    #[test]
    fn tuya_recognised_by_company_id_service_or_name() {
        let mut by_company = advert("AA:BB:CC:DD:EE:01");
        by_company.company_ids = vec![0x07D0];
        assert!(classify(&by_company).known_to_kagaz);
        assert_eq!(classify(&by_company).maker.as_deref(), Some("Tuya"));

        let mut by_service = advert("AA:BB:CC:DD:EE:02");
        by_service.service_ids = vec![0xA201];
        assert_eq!(classify(&by_service).kind, "smart-home");

        let mut by_name = advert("AA:BB:CC:DD:EE:03");
        by_name.local_name = Some("TY".into());
        let seen = classify(&by_name);
        assert!(seen.known_to_kagaz);
        // "TY" is a pairing beacon, not a useful device name.
        assert_eq!(seen.name, None);
    }

    #[test]
    fn apple_named_from_company_id_kind_from_appearance() {
        let mut a = advert("AA:BB:CC:DD:EE:04");
        a.company_ids = vec![0x004C];
        a.appearance = Some(0x00C0); // watch category (0x00C0 >> 6 == 0x003)
        a.local_name = Some("Someone's Watch".into());
        let seen = classify(&a);
        assert_eq!(seen.maker.as_deref(), Some("Apple"));
        assert_eq!(seen.kind, "watch");
        assert!(!seen.known_to_kagaz);
    }

    #[test]
    fn unknown_company_leaves_maker_blank_not_wrong() {
        let mut a = advert("AA:BB:CC:DD:EE:05");
        a.company_ids = vec![0x169C]; // not in our confident table
        let seen = classify(&a);
        assert_eq!(seen.maker, None);
        assert_eq!(seen.company_ids, vec![0x169C]);
        assert_eq!(seen.kind, "unknown");
    }

    #[test]
    fn private_address_flag_passes_through() {
        let mut a = advert("AA:BB:CC:DD:EE:06");
        a.random = true;
        assert!(classify(&a).private_address);
    }

    #[test]
    fn sort_puts_known_then_named_then_strongest_first() {
        let mk = |addr: &str, known: bool, name: Option<&str>, rssi: Option<i16>| Seen {
            address: addr.into(),
            private_address: false,
            name: name.map(str::to_string),
            rssi,
            maker: None,
            company_ids: vec![],
            kind: "unknown".into(),
            known_to_kagaz: known,
        };
        let mut v = vec![
            mk("05", false, None, Some(-50)),          // anonymous, strong
            mk("04", false, Some("Weak Named"), Some(-90)),
            mk("03", false, Some("Strong Named"), Some(-40)),
            mk("02", true, None, Some(-95)),           // known, weak
            mk("01", false, Some("No Signal"), None),
        ];
        sort_seen(&mut v);
        let order: Vec<&str> = v.iter().map(|s| s.address.as_str()).collect();
        assert_eq!(order, vec!["02", "03", "04", "01", "05"]);
    }
}

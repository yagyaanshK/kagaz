//! Smart lights on the home network: finding them, how each one is, and
//! its controls (on and off, brightness, warm to cool white, colour). The
//! first family is Tuya's, which Wipro, Smart Life and many other brands'
//! Wi-Fi lights are: they are controlled on the home network itself,
//! nothing goes through a server. Each needs its own key, which the app it
//! was set up with holds (`store` keeps it). The one exception is a light
//! that is not on this network, whose account is signed in: `afar`.

pub mod connect;
/// Signing in to a Wipro / Smart Life account for its lights' keys (the
/// app's own classic sign-in, beside `connect`'s two borrowed ways).
pub mod wipro;
/// Lights that are not on this network, reached through their account.
pub mod afar;
/// The desktop signer for `wipro`: Tuya's native signature, run under an
/// emulator in a helper process. Not on Android, which loads the real
/// library through JNI instead.
#[cfg(not(target_os = "android"))]
pub mod wipro_sidecar;
/// The phone's signer for `wipro`: the real native library, through Kotlin.
#[cfg(target_os = "android")]
pub mod wipro_android;
/// Lights that move with the sound.
pub mod music;
/// Lights that take on the colours of a film.
pub mod theatre;
pub mod looks;
mod beat;
mod seat;
pub use seat::{Far, Place, Standing};
/// Lights that follow the sun.
pub mod daylight;
/// Looks with a name, still or moving.
pub mod modes;
pub mod store;
/// Folding an account's current lights into the saved stores (the shared
/// reconcile behind the one-off sign-in and the app's background sync).
pub mod sync;
/// Onboarding a new bulb into the signed-in account (the pairing flow).
pub mod pair;
pub mod schedule;
pub mod wire;
/// The same lights over Bluetooth, from this computer's own adapter. Not on
/// Android, where the phone's Bluetooth is Kotlin's side.
#[cfg(not(target_os = "android"))]
pub mod ble;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};
use wire::{Link, Points, Trouble, Version};

pub use store::{Light, Lights};

/// A light heard on the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub id: String,
    pub address: String,
    pub version: String,
    /// The maker's code for this kind of light: the same for alike ones.
    #[serde(default)]
    pub product: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    White,
    Colour,
    /// A scene or music of the light's own app.
    Scene,
}

/// How a light is, and what it can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub on: bool,
    pub mode: Mode,
    /// 1 to 100, as its own app shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    /// 0 the warmest to 100 the coolest white; None: one white only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cool: Option<u8>,
    /// Hue 0 to 359 and strength 0 to 100; None: no colours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Colour>,
    /// The scene it plays by itself in [`Mode::Scene`]. It keeps one scene,
    /// also while it shows something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colour {
    pub hue: u16,
    pub strength: u8,
}

/// What a light can be told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum Command {
    /// Only ask how it is.
    Read,
    Power(bool),
    Brightness(u8),
    Cool(u8),
    Colour(Colour),
    /// A tone of the day, all at once; a light that is off stays off unless
    /// `wake`.
    Daylight { tone: daylight::Tone, wake: bool },
    /// A mode's look, all at once, or back from it.
    Look(modes::Shade),
    /// Keeps this scene again in place of one Kagaz gave it, and goes on
    /// showing what it shows; not while it plays one.
    Keep(String),
}

/// The two numberings Tuya lights use: the present one (20 and up) and
/// the one before it (1 and up), with their own ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Numbers {
    on: &'static str,
    mode: &'static str,
    bright: &'static str,
    cool: &'static str,
    colour: &'static str,
    least: u32,
    most: u32,
    /// The colour also carries itself as red, green and blue.
    rgb: bool,
}

const NOW: Numbers = Numbers { on: "20", mode: "21", bright: "22", cool: "23", colour: "24", least: 10, most: 1000, rgb: false };
const BEFORE: Numbers = Numbers { on: "1", mode: "2", bright: "3", cool: "4", colour: "5", least: 25, most: 255, rgb: true };

impl Numbers {
    fn of(p: &Points) -> Option<Numbers> {
        if p.get("20").is_some_and(Value::is_boolean) {
            return Some(NOW);
        }
        // A plug also has 1: a light has its mode or its brightness too.
        (p.get("1").is_some_and(Value::is_boolean) && (p.get("2").is_some_and(Value::is_string) || p.get("3").is_some_and(Value::is_u64))).then_some(BEFORE)
    }

    fn percent(&self, v: u32) -> u8 {
        let v = v.clamp(self.least, self.most) - self.least;
        (1 + (v * 99 + (self.most - self.least) / 2) / (self.most - self.least)) as u8
    }
    fn raw(&self, percent: u8) -> u32 {
        let p = percent.clamp(1, 100) as u32 - 1;
        self.least + (p * (self.most - self.least) + 49) / 99
    }

    /// Hue, strength and brightness (these two of 1000) from its text.
    fn colour(&self, s: &str) -> Option<(u16, u32, u32)> {
        let n = |a: usize, b: usize| u32::from_str_radix(s.get(a..b)?, 16).ok();
        if self.rgb {
            Some((n(6, 10)? as u16, (n(10, 12)? * 1000 + 127) / 255, (n(12, 14)? * 1000 + 127) / 255))
        } else {
            Some((n(0, 4)? as u16, n(4, 8)?, n(8, 12)?))
        }
    }
    fn colour_text(&self, hue: u16, strength: u32, bright: u32) -> String {
        if !self.rgb {
            return format!("{hue:04x}{strength:04x}{bright:04x}");
        }
        let (h, s, v) = (hue as f64 / 60.0, strength as f64 / 1000.0, bright as f64 / 1000.0);
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let full = |f: f64| ((f + v - c) * 255.0).round() as u8;
        let of = |n: u32| (n * 255 + 500) / 1000;
        format!("{:02x}{:02x}{:02x}{hue:04x}{:02x}{:02x}", full(r), full(g), full(b), of(strength), of(bright))
    }
}

/// How a light is, from what it reports. None: it is not a light.
pub fn state(p: &Points) -> Option<State> {
    let n = Numbers::of(p)?;
    let whole = |k: &str| p.get(k).and_then(Value::as_u64).map(|v| v as u32);
    let mode = match p.get(n.mode).and_then(Value::as_str) {
        None | Some("white") => Mode::White,
        Some("colour") => Mode::Colour,
        Some(_) => Mode::Scene,
    };
    let colour = p.get(n.colour).and_then(Value::as_str).and_then(|s| n.colour(s));
    let brightness = match (mode, colour) {
        (Mode::Colour, Some((_, _, v))) => Some((v.clamp(10, 1000) / 10) as u8),
        _ => whole(n.bright).map(|v| n.percent(v)),
    };
    let cool = whole(n.cool).map(|v| ((v.min(n.most) * 100 + n.most / 2) / n.most) as u8);
    Some(State {
        on: p[n.on] == true,
        mode,
        brightness,
        cool,
        colour: colour.map(|(hue, s, _)| Colour { hue: hue % 360, strength: (s.min(1000) / 10) as u8 }),
        scene: p.get("25").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string),
    })
}

/// A mode's look. Unlike other orders it switches a light on only if it says so.
fn look(now: &Points, n: &Numbers, s: &State, shade: &modes::Shade) -> Result<Points, Trouble> {
    use modes::What;
    let mut out = Points::new();
    if let Some(on) = shade.on {
        out.insert(n.on.into(), json!(on));
    }
    let has_modes = now.contains_key(n.mode);
    let mut mode = |name: &str| {
        if has_modes {
            out.insert(n.mode.into(), json!(name));
        }
    };
    let bright = shade.brightness.or(s.brightness).unwrap_or(100).clamp(1, 100);
    match &shade.what {
        What::Scene { scene } => {
            if !has_modes || n.rgb || !now.contains_key("25") {
                return Err(Trouble::Other("this light does not move by itself".into()));
            }
            mode("scene");
            out.insert("25".into(), json!(scene));
        }
        What::Colour { colour: c } if s.colour.is_some() => {
            mode("colour");
            out.insert(n.colour.into(), json!(n.colour_text(c.hue % 360, c.strength.min(100) as u32 * 10, bright as u32 * 10)));
        }
        What::Colour { .. } | What::White { .. } => {
            mode("white");
            if now.contains_key(n.bright) {
                out.insert(n.bright.into(), json!(n.raw(bright)));
            }
            if let (What::White { cool: Some(cool) }, Some(_)) = (&shade.what, s.cool) {
                out.insert(n.cool.into(), json!(((*cool).min(100) as u32 * n.most + 50) / 100));
            }
        }
    }
    Ok(out)
}

/// What to tell a light that reports `now`. Anything but switching it off
/// also switches it on: a change is made to be seen.
fn orders(now: &Points, command: &Command) -> Result<Points, Trouble> {
    let odd = || Trouble::Other("this is not a light Kagaz knows how to control".into());
    let cannot = |what: &str| Trouble::Other(format!("this light has no {what}"));
    let n = Numbers::of(now).ok_or_else(odd)?;
    let s = state(now).ok_or_else(odd)?;
    let mut out = Points::new();
    if let Command::Power(on) = command {
        out.insert(n.on.into(), json!(on));
        return Ok(out);
    }
    if let Command::Look(shade) = command {
        return look(now, &n, &s, shade);
    }
    if let Command::Keep(scene) = command {
        if s.mode == Mode::Scene && s.on || !now.contains_key("25") {
            return Ok(out);
        }
        let shown: &[&str] = match s.mode {
            Mode::White => &[n.mode, n.bright, n.cool],
            Mode::Colour => &[n.mode, n.colour],
            Mode::Scene => &[],
        };
        out.extend(shown.iter().filter_map(|k| Some((k.to_string(), now.get(*k)?.clone()))));
        // One that is off is told to stay so; none is switched on.
        if !s.on {
            out.insert(n.on.into(), json!(false));
        }
        out.insert("25".into(), json!(scene));
        return Ok(out);
    }
    if !s.on && matches!(command, Command::Daylight { wake: false, .. }) {
        return Ok(out);
    }
    if !s.on {
        out.insert(n.on.into(), json!(true));
    }
    let last = now.get(n.colour).and_then(Value::as_str).and_then(|t| n.colour(t));
    let has_modes = now.contains_key(n.mode);
    match command {
        Command::Read | Command::Power(_) | Command::Look(_) | Command::Keep(_) => {}
        Command::Daylight { tone, .. } => {
            let mode = |out: &mut Points, m: Mode, name: &str| {
                if s.mode != m && has_modes {
                    out.insert(n.mode.into(), json!(name));
                }
            };
            if let (Some(c), Some(_)) = (tone.amber, last) {
                mode(&mut out, Mode::Colour, "colour");
                out.insert(n.colour.into(), json!(n.colour_text(c.hue % 360, c.strength.min(100) as u32 * 10, tone.brightness.clamp(1, 100) as u32 * 10)));
            } else {
                mode(&mut out, Mode::White, "white");
                if s.brightness.is_some() {
                    out.insert(n.bright.into(), json!(n.raw(tone.brightness)));
                }
                if s.cool.is_some() {
                    out.insert(n.cool.into(), json!((tone.cool.min(100) as u32 * n.most + 50) / 100));
                }
            }
        }
        Command::Brightness(p) => match (s.mode, last) {
            (Mode::Colour, Some((h, st, _))) => {
                out.insert(n.colour.into(), json!(n.colour_text(h, st, (*p).clamp(1, 100) as u32 * 10)));
            }
            _ => {
                s.brightness.ok_or_else(|| cannot("brightness to set"))?;
                if s.mode == Mode::Scene && has_modes {
                    out.insert(n.mode.into(), json!("white"));
                }
                out.insert(n.bright.into(), json!(n.raw(*p)));
            }
        },
        Command::Cool(p) => {
            s.cool.ok_or_else(|| cannot("warm and cool white"))?;
            if s.mode != Mode::White && has_modes {
                out.insert(n.mode.into(), json!("white"));
            }
            out.insert(n.cool.into(), json!(((*p).min(100) as u32 * n.most + 50) / 100));
        }
        Command::Colour(c) => {
            let (_, _, v) = last.ok_or_else(|| cannot("colours"))?;
            // Coming from white it stays as bright as it was.
            let bright = if s.mode == Mode::Colour { v.clamp(10, 1000) } else { s.brightness.unwrap_or(100) as u32 * 10 };
            if s.mode != Mode::Colour {
                out.insert(n.mode.into(), json!("colour"));
            }
            out.insert(n.colour.into(), json!(n.colour_text(c.hue % 360, c.strength.min(100) as u32 * 10, bright)));
        }
    }
    Ok(out)
}

/// What to say right after `order`: a light given a scene to keep may begin to
/// play it, so it is told once more what it is to show.
fn then(command: &Command, mut order: Points) -> Option<Points> {
    (matches!(command, Command::Keep(_)) && order.remove("25").is_some() && !order.is_empty()).then_some(order)
}

/// A light one can talk to: its connection, kept for the next command.
pub struct Talk {
    link: Link,
    now: Option<Points>,
}

impl Talk {
    pub fn open(light: &Light, key: &wire::Key) -> Result<Talk, Trouble> {
        let ip: IpAddr = light.address.parse().map_err(|_| Trouble::Away)?;
        Talk::open_at(SocketAddr::new(ip, wire::PORT), &light.id, &light.version, key)
    }

    fn open_at(at: SocketAddr, id: &str, version: &str, key: &wire::Key) -> Result<Talk, Trouble> {
        let v = Version::read(version).ok_or_else(|| Trouble::Other(format!("this light speaks version {version}, which Kagaz does not yet")))?;
        Ok(Talk { link: Link::open(at, id, v, key)?, now: None })
    }

    pub fn idle(&self) -> Duration {
        self.link.idle()
    }

    /// All it last said of itself, with what it was told since.
    pub fn points(&self) -> Option<&Points> {
        self.now.as_ref()
    }

    /// Carries out `command`; how the light then says it is.
    pub fn send(&mut self, command: &Command) -> Result<State, Trouble> {
        let now = match (command, self.now.take()) {
            // On a kept connection the last reading will do to work out a
            // change (its app may have changed it since: `tell` reads anew).
            (Command::Read, _) | (_, None) => self.link.read()?,
            (_, Some(n)) => n,
        };
        let now = match command {
            Command::Read => now,
            // Nothing to order: a light that is off, and is to stay so.
            _ => match orders(&now, command)? {
                o if o.is_empty() => now,
                // It took the order, yet says at times what it was a moment
                // ago: a bar would jump back under the finger.
                o => {
                    let mut all = self.link.tell(&o)?;
                    if let Some(again) = then(command, o.clone()) {
                        all = self.link.tell(&again)?;
                    }
                    all.extend(o);
                    all
                }
            },
        };
        let s = state(&now).ok_or_else(|| Trouble::Other("this is not a light Kagaz knows how to control".into()))?;
        self.now = Some(now);
        Ok(s)
    }
}

/// Listens for lights for about `wait`; each once. They announce
/// themselves every few seconds, and are asked to now and then.
pub fn scan(wait: Duration) -> std::io::Result<Vec<Found>> {
    let open = |port: u16| -> std::io::Result<UdpSocket> {
        let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None)?;
        let _ = s.set_reuse_address(true);
        #[cfg(unix)]
        let _ = s.set_reuse_port(true);
        s.bind(&SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port).into())?;
        let s: UdpSocket = s.into();
        s.set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(s)
    };
    // 6667 is where they announce themselves, 6666 where older ones do,
    // 7000 where some of the newest answer.
    let ears: Vec<UdpSocket> = [6667, 7000, 6666].into_iter().filter_map(|p| open(p).ok()).collect();
    if ears.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another program holds the lights' ports"));
    }
    let nets = crate::nearby::local_networks();
    let (end, mut asked) = (Instant::now() + wait, None::<Instant>);
    let mut found: Vec<Found> = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            asked = Some(Instant::now());
            for (me, _) in &nets {
                if let Ok(s) = UdpSocket::bind((*me, 0)) {
                    let _ = s.set_broadcast(true);
                    let _ = s.send_to(&wire::call(*me), (Ipv4Addr::BROADCAST, 7000));
                }
            }
        }
        for ear in &ears {
            let Ok((n, from)) = ear.recv_from(&mut buf) else { continue };
            let Some(f) = wire::announced(&buf[..n]) else { continue };
            // What it says of its address must be where it speaks from.
            if from.ip().to_string() != f.address {
                continue;
            }
            match found.iter_mut().find(|x| x.id == f.id) {
                Some(x) => *x = f,
                None => found.push(f),
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(v: Value) -> Points {
        v.as_object().unwrap().clone()
    }
    fn now_light() -> Points {
        points(json!({ "20": true, "21": "white", "22": 1000, "23": 0, "24": "000003e803e8", "26": 0 }))
    }

    #[test]
    fn a_light_is_read_in_both_numberings() {
        let s = state(&now_light()).unwrap();
        assert_eq!((s.on, s.mode, s.brightness, s.cool), (true, Mode::White, Some(100), Some(0)));
        assert_eq!(s.colour, Some(Colour { hue: 0, strength: 100 }));
        let s = state(&points(json!({ "20": true, "21": "colour", "22": 1000, "23": 0, "24": "00f001f401f4" }))).unwrap();
        assert_eq!((s.mode, s.brightness, s.colour), (Mode::Colour, Some(50), Some(Colour { hue: 240, strength: 50 })));
        let s = state(&points(json!({ "1": false, "2": "white", "3": 25, "4": 255, "5": "ff00000000ffff" }))).unwrap();
        assert_eq!((s.on, s.brightness, s.cool, s.colour), (false, Some(1), Some(100), Some(Colour { hue: 0, strength: 100 })));
        // One white, no colours; and a plug, which is not a light.
        let s = state(&points(json!({ "20": true, "22": 505 }))).unwrap();
        assert_eq!((s.cool, s.colour, s.brightness), (None, None, Some(51)));
        assert_eq!(state(&points(json!({ "1": true, "9": 0, "18": 12 }))), None);
    }

    #[test]
    fn every_percent_comes_back_as_it_was_set() {
        for n in [NOW, BEFORE] {
            for p in 1..=100 {
                assert_eq!(n.percent(n.raw(p)), p, "{}", n.on);
            }
            assert_eq!((n.raw(1), n.raw(100)), (n.least, n.most));
        }
    }

    #[test]
    fn orders_say_only_what_changes() {
        let on = now_light();
        let get = |p: &Points, c: Command| Value::Object(orders(p, &c).unwrap());
        assert_eq!(get(&on, Command::Power(false)), json!({ "20": false }));
        assert_eq!(get(&on, Command::Brightness(50)), json!({ "22": NOW.raw(50) }));
        assert_eq!(get(&on, Command::Cool(100)), json!({ "23": 1000 }));
        let blue = Command::Colour(Colour { hue: 240, strength: 100 });
        assert_eq!(get(&on, blue.clone()), json!({ "21": "colour", "24": "00f003e803e8" }));
        // In colour the brightness is part of the colour.
        let mut p = on.clone();
        p.extend(points(json!({ "21": "colour", "24": "00f003e803e8" })));
        assert_eq!(get(&p, Command::Brightness(20)), json!({ "24": "00f003e800c8" }));
        assert_eq!(get(&p, Command::Cool(30)), json!({ "21": "white", "23": 300 }));
        // Off: a change also switches it on, switching off does not.
        p.insert("20".into(), json!(false));
        assert_eq!(get(&p, blue.clone()), json!({ "20": true, "24": "00f003e803e8" }));
        // A tone of the day goes at once; a light that is off stays off.
        let tone = |cool, amber, brightness, wake| Command::Daylight { tone: daylight::Tone { cool, amber, brightness }, wake };
        let amber = Some(Colour { hue: 30, strength: 80 });
        assert_eq!(get(&p, tone(50, None, 40, false)), json!({}));
        assert_eq!(get(&p, tone(0, amber, 3, true)), json!({ "20": true, "24": "001e0320001e" }));
        assert_eq!(get(&on, tone(50, None, 40, false)), json!({ "22": NOW.raw(40), "23": 500 }));
        assert_eq!(get(&on, tone(0, amber, 3, false)), json!({ "21": "colour", "24": "001e0320001e" }));
        assert_eq!(get(&points(json!({ "20": true, "22": 500 })), tone(0, amber, 3, false)), json!({ "22": NOW.raw(3) }));
        // What a light lacks is said, not sent.
        let plain = points(json!({ "20": true, "22": 500 }));
        assert!(orders(&plain, &blue).is_err() && orders(&plain, &Command::Cool(1)).is_err());
        let old = points(json!({ "1": true, "2": "white", "3": 255, "4": 0, "5": "ff00000000ffff" }));
        assert_eq!(get(&old, blue), json!({ "2": "colour", "5": "0000ff00f0ffff" }));
    }

    #[test]
    fn a_light_does_as_told_over_the_network() {
        let key = *b"0123456789abcdef";
        let b = wire::stand_in::bulb(Version::V35, key, Value::Object(now_light()));
        let mut t = Talk::open_at(b.at, "light1", "3.5", &key).unwrap();
        assert!(t.send(&Command::Read).unwrap().on);
        assert_eq!(t.send(&Command::Brightness(30)).unwrap().brightness, Some(30));
        let s = t.send(&Command::Colour(Colour { hue: 120, strength: 80 })).unwrap();
        assert_eq!((s.mode, s.colour, s.brightness), (Mode::Colour, Some(Colour { hue: 120, strength: 80 }), Some(30)));
        // What it was told counts, not what it says it was a moment ago.
        b.behind.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(t.send(&Command::Brightness(70)).unwrap().brightness, Some(70));
        b.behind.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(!t.send(&Command::Power(false)).unwrap().on);
        let tone = daylight::Tone { cool: 100, amber: None, brightness: 90 };
        assert!(!t.send(&Command::Daylight { tone, wake: false }).unwrap().on);
        assert!(tone.shown_by(&t.send(&Command::Daylight { tone, wake: true }).unwrap()));
        assert!(!t.send(&Command::Power(false)).unwrap().on);
        assert_eq!(b.points.lock().unwrap()["20"], false);
        assert!(matches!(Talk::open_at(b.at, "x", "3.1", &key).err(), Some(Trouble::Other(_))));
    }

    /// With real lights on this network: they are found. Nothing about
    /// them is printed but how many.
    #[test]
    #[ignore = "needs Tuya lights on the network"]
    fn real_lights_are_found() {
        let f = scan(Duration::from_secs(9)).unwrap();
        println!("{} lights, versions {:?}", f.len(), f.iter().map(|x| x.version.as_str()).collect::<Vec<_>>());
        assert!(!f.is_empty());
    }
}

//! Schedules for lights: at a clock time or at sunrise/sunset (with an
//! offset), on chosen weekdays, set a light or a room to a scene. The maths
//! here is pure and works in Unix seconds, so the engine can be tested
//! without a clock; the desktop layer feeds it the real time, the home's
//! latitude and longitude, and applies the scenes it returns.
//!
//! A schedule runs only while Kagaz is open and on the lights' network;
//! there is no always-on server. Away-from-home firing would need the
//! cloud and is not done here.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use super::store::StoreError;
use super::{Colour, Command};

const RAD: f64 = PI / 180.0;

// ---------- the sunrise equation ----------

/// Days from 1970-01-01 to the given civil date (Howard Hinnant's method).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as i64 + 2) / 5 + d as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

/// 0 = Sunday … 6 = Saturday, for a day count from `days_from_civil`.
pub fn weekday(days: i64) -> u32 {
    (days.rem_euclid(7) as u32 + 4) % 7
}

/// Sunrise and sunset as Unix seconds for the UTC calendar date `(y, m, d)`
/// at a place, or `None` on a day with no sunrise or no sunset (polar).
/// `lat`, `lon` are degrees, north and east positive.
pub fn sun_events(y: i64, m: u32, d: u32, lat: f64, lon: f64) -> SunDay {
    // Whole days from 2000-01-01 (day 10957 in Unix days), then mean solar
    // noon, with west longitude adding to the day fraction.
    let n = (days_from_civil(y, m, d) - 10957) as f64;
    let mean_noon = n + 0.0009 - lon / 360.0; // J*
    let anomaly = (357.5291 + 0.98560028 * mean_noon).rem_euclid(360.0);
    let (sa, s2a, s3a) = ((anomaly * RAD).sin(), (2.0 * anomaly * RAD).sin(), (3.0 * anomaly * RAD).sin());
    let centre = 1.9148 * sa + 0.0200 * s2a + 0.0003 * s3a;
    let ecliptic = (anomaly + centre + 180.0 + 102.9372).rem_euclid(360.0);
    let transit = 2451545.0 + mean_noon + 0.0053 * sa - 0.0069 * (2.0 * ecliptic * RAD).sin();
    let decl = ((ecliptic * RAD).sin() * (23.4397 * RAD).sin()).asin();
    let cos_w = ((-0.833 * RAD).sin() - (lat * RAD).sin() * decl.sin()) / ((lat * RAD).cos() * decl.cos());
    let noon = julian_to_unix(transit);
    if cos_w > 1.0 {
        return SunDay { sunrise: None, sunset: None, noon }; // sun never rises
    }
    if cos_w < -1.0 {
        return SunDay { sunrise: None, sunset: None, noon }; // sun never sets
    }
    let w = cos_w.acos() / RAD; // hour angle, degrees
    SunDay {
        sunrise: Some(julian_to_unix(transit - w / 360.0)),
        sunset: Some(julian_to_unix(transit + w / 360.0)),
        noon,
    }
}

fn julian_to_unix(jd: f64) -> i64 {
    ((jd - 2440587.5) * 86400.0).round() as i64
}

/// A day's sun, in Unix seconds (UTC instants).
#[derive(Debug, Clone, Copy)]
pub struct SunDay {
    pub sunrise: Option<i64>,
    pub sunset: Option<i64>,
    pub noon: i64,
}

// ---------- a schedule ----------

/// When a schedule fires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "lowercase")]
pub enum When {
    /// Minutes since local midnight (0..1440).
    Clock { minute: u16 },
    /// At sunrise, shifted by `offset` minutes (may be negative).
    Sunrise { offset: i16 },
    /// At sunset, shifted by `offset` minutes.
    Sunset { offset: i16 },
}

/// What a schedule sets a light to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Scene {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub brightness: Option<u8>,
    /// White tint, warm (0) to cool (100).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub white: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub colour: Option<Colour>,
}

impl Scene {
    /// The orders that put a light into this scene.
    pub fn commands(&self) -> Vec<Command> {
        if !self.on {
            return vec![Command::Power(false)];
        }
        let mut out = vec![Command::Power(true)];
        if let Some(c) = self.colour {
            out.push(Command::Colour(c));
        } else if let Some(w) = self.white {
            out.push(Command::Cool(w));
        }
        if let Some(b) = self.brightness {
            out.push(Command::Brightness(b));
        }
        out
    }
}

/// What a schedule acts on: a light by id, or every light in a room.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "of", content = "name", rename_all = "lowercase")]
pub enum Target {
    Light(String),
    Room(String),
}

/// One schedule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// The place a room's schedule is for, as two may have a room of the
    /// same name; empty for the first one (schedules from before places).
    #[serde(default)]
    pub place: String,
    pub target: Target,
    pub when: When,
    /// Bit 0 = Sunday … bit 6 = Saturday. 0 means every day.
    pub days: u8,
    pub scene: Scene,
    #[serde(default = "yes")]
    pub on: bool,
}
fn yes() -> bool {
    true
}

impl Schedule {
    /// The Unix second this schedule fires on the local date that contains
    /// `local_midnight` (itself a Unix second), or `None` if it does not run
    /// that weekday or the sun event does not happen. `offset_sec` is the
    /// place's offset from UTC (local = UTC + offset).
    pub fn fire_on(&self, local_midnight: i64, offset_sec: i64, lat: f64, lon: f64) -> Option<i64> {
        let day = (local_midnight + offset_sec).div_euclid(86400);
        if self.days != 0 && self.days & (1 << weekday(day)) == 0 {
            return None;
        }
        match &self.when {
            When::Clock { minute } => Some(local_midnight + *minute as i64 * 60),
            When::Sunrise { offset } | When::Sunset { offset } => {
                let (y, m, d) = civil_from_days(day);
                let sun = sun_events(y, m, d, lat, lon);
                let base = if matches!(self.when, When::Sunrise { .. }) { sun.sunrise } else { sun.sunset }?;
                Some(base + *offset as i64 * 60)
            }
        }
    }
}

/// Civil date from a day count (inverse of `days_from_civil`).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------- which schedules are due ----------

/// A schedule that has come due, with the scene to apply.
#[derive(Debug, Clone)]
pub struct Due {
    pub schedule: Schedule,
    pub at: i64,
}

/// The window after a fire time in which a tick still counts it, so a
/// coarse tick does not miss one. Wider than the engine's tick spacing.
pub const WINDOW: i64 = 150;

/// Schedules due at `now` (Unix seconds), given the place's `offset_sec`
/// from UTC and its `lat`/`lon`. `fired` maps a schedule id to the fire
/// second it last ran, so none runs twice; it is updated for those that fire.
pub fn due(schedules: &[Schedule], now: i64, offset_sec: i64, lat: f64, lon: f64, fired: &mut HashMap<String, i64>) -> Vec<Due> {
    let mut out = vec![];
    let today = ((now + offset_sec).div_euclid(86400)) * 86400 - offset_sec; // local midnight, as Unix secs
    for s in schedules {
        if !s.on {
            continue;
        }
        // Today and yesterday, so a sunrise just before local midnight or a
        // small negative offset is not lost at the day boundary.
        for midnight in [today, today - 86400] {
            let Some(at) = s.fire_on(midnight, offset_sec, lat, lon) else { continue };
            if now >= at && now < at + WINDOW && fired.get(&s.id) != Some(&at) {
                fired.insert(s.id.clone(), at);
                out.push(Due { schedule: s.clone(), at });
                break;
            }
        }
    }
    out
}

// ---------- storage ----------

/// The saved schedules, in `<config>/light-schedules.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Schedules {
    #[serde(default, rename = "schedule")]
    pub list: Vec<Schedule>,
}

impl Schedules {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("light-schedules.toml")
    }
    pub fn load(path: &Path) -> Result<Schedules, StoreError> {
        let io = |source| StoreError::Io { path: path.into(), source };
        match std::fs::read_to_string(path) {
            Ok(t) => toml::from_str(&t).map_err(|e| StoreError::Format { path: path.into(), reason: e.to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Schedules::default()),
            Err(e) => Err(io(e)),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |source| StoreError::Io { path: path.into(), source };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let text = toml::to_string(self).map_err(|e| StoreError::Format { path: path.into(), reason: e.to_string() })?;
        std::fs::write(path, text).map_err(io)
    }
    /// Adds or replaces by id; returns the stored schedule.
    pub fn put(&mut self, s: Schedule) {
        if let Some(old) = self.list.iter_mut().find(|x| x.id == s.id) {
            *old = s;
        } else {
            self.list.push(s);
        }
    }
    pub fn remove(&mut self, id: &str) {
        self.list.retain(|s| s.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Seconds past local midnight UTC of a Unix instant.
    fn hms(t: i64) -> (i64, i64) {
        let s = t.rem_euclid(86400);
        (s / 3600, (s % 3600) / 60)
    }

    #[test]
    fn civil_round_trips() {
        for &(y, m, d) in &[(1970, 1, 1), (2000, 2, 29), (2026, 12, 28), (1999, 12, 31)] {
            let z = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(z), (y, m, d));
        }
        // 2026-12-28 is a Monday.
        assert_eq!(weekday(days_from_civil(2026, 12, 28)), 1);
        // 1970-01-01 is a Thursday.
        assert_eq!(weekday(0), 4);
    }

    #[test]
    fn equinox_on_the_equator_is_a_six_to_six_day() {
        // At (0,0) on the equinox the sun rises near 06:00 and sets near
        // 18:00 UTC. Solar noon is ~12:07 that day (the equation of time), so
        // both events sit a few minutes later, a touch over twelve hours apart.
        let s = sun_events(2026, 3, 20, 0.0, 0.0);
        let (rh, rm) = hms(s.sunrise.unwrap());
        let (th, tm) = hms(s.sunset.unwrap());
        assert_eq!(rh, 6, "sunrise hour {rh}:{rm:02}");
        assert!(rm <= 10, "sunrise {rh}:{rm:02}");
        assert_eq!(th, 18, "sunset hour {th}:{tm:02}");
        assert!((3..=14).contains(&tm), "sunset {th}:{tm:02}");
        // Just over twelve hours of daylight.
        let day = s.sunset.unwrap() - s.sunrise.unwrap();
        assert!((12 * 3600..=12 * 3600 + 400).contains(&day), "day length {day}s");
        // Symmetric about solar noon.
        assert!((s.sunrise.unwrap() + s.sunset.unwrap() - 2 * s.noon).abs() <= 60);
    }

    #[test]
    fn higher_latitude_in_summer_has_a_longer_day() {
        let day = |lat: f64| {
            let s = sun_events(2026, 6, 21, lat, 0.0);
            s.sunset.unwrap() - s.sunrise.unwrap()
        };
        assert!(day(60.0) > day(20.0));
        // Above the Arctic circle in midsummer the sun does not set.
        assert!(sun_events(2026, 6, 21, 80.0, 0.0).sunset.is_none());
    }

    #[test]
    fn a_known_place_matches_an_almanac() {
        // London, 2026-06-21: published sunrise 03:43, sunset 20:21 UTC
        // (BST 04:43 / 21:21). Within a few minutes for refraction/elevation.
        let s = sun_events(2026, 6, 21, 51.5074, -0.1278);
        let near = |t: i64, h: i64, m: i64| ((t.rem_euclid(86400)) - (h * 3600 + m * 60)).abs() <= 4 * 60;
        assert!(near(s.sunrise.unwrap(), 3, 43), "sunrise {:?}", hms(s.sunrise.unwrap()));
        assert!(near(s.sunset.unwrap(), 20, 21), "sunset {:?}", hms(s.sunset.unwrap()));
    }

    fn clock(id: &str, minute: u16, days: u8) -> Schedule {
        Schedule { id: id.into(), name: String::new(), place: String::new(), target: Target::Light("x".into()), when: When::Clock { minute }, days, scene: Scene { on: true, brightness: Some(50), white: None, colour: None }, on: true }
    }

    #[test]
    fn a_clock_schedule_fires_once_in_its_window() {
        // IST is +5:30. 07:00 local on 2026-12-28.
        let off = 5 * 3600 + 1800;
        let midnight = days_from_civil(2026, 12, 28) * 86400 - off;
        let seven = midnight + 7 * 3600;
        let s = [clock("a", 7 * 60, 0)];
        let mut fired = HashMap::new();
        assert!(due(&s, seven - 1, off, 0.0, 0.0, &mut fired).is_empty());
        assert_eq!(due(&s, seven, off, 0.0, 0.0, &mut fired).len(), 1);
        // Again a tick later, inside the window: not twice.
        assert!(due(&s, seven + 60, off, 0.0, 0.0, &mut fired).is_empty());
    }

    #[test]
    fn weekday_mask_is_respected() {
        let off = 0;
        // 2026-12-28 is Monday (bit 1). A Tuesday-only schedule (bit 2) skips it.
        let midnight = days_from_civil(2026, 12, 28) * 86400;
        let s = [clock("a", 0, 1 << 2)];
        let mut fired = HashMap::new();
        assert!(due(&s, midnight, off, 0.0, 0.0, &mut fired).is_empty());
        // A Monday-only schedule (bit 1) fires.
        let s = [clock("a", 0, 1 << 1)];
        assert_eq!(due(&s, midnight, off, 0.0, 0.0, &mut HashMap::new()).len(), 1);
    }

    #[test]
    fn a_sunset_schedule_with_an_offset_fires_near_dusk() {
        let off = 0;
        let s = Schedule { when: When::Sunset { offset: -15 }, ..clock("s", 0, 0) };
        let noon = sun_events(2026, 6, 21, 51.5074, -0.1278).sunset.unwrap() - 15 * 60;
        let mut fired = HashMap::new();
        // Search the day for the tick that fires.
        let midnight = (noon.div_euclid(86400)) * 86400;
        let hits: usize = (0..288).filter(|k| !due(std::slice::from_ref(&s), midnight + k * 300, off, 51.5074, -0.1278, &mut fired).is_empty()).count();
        assert_eq!(hits, 1);
        assert_eq!(*fired.get("s").unwrap(), noon);
    }

    #[test]
    fn a_scene_turns_a_light_on_and_sets_it() {
        let warm = Scene { on: true, brightness: Some(30), white: Some(10), colour: None };
        assert_eq!(warm.commands(), vec![Command::Power(true), Command::Cool(10), Command::Brightness(30)]);
        assert_eq!(Scene { on: false, ..Default::default() }.commands(), vec![Command::Power(false)]);
        let c = Colour { hue: 120, strength: 80 };
        let col = Scene { on: true, brightness: Some(60), white: None, colour: Some(c) };
        assert_eq!(col.commands(), vec![Command::Power(true), Command::Colour(c), Command::Brightness(60)]);
    }

    #[test]
    fn schedules_round_trip_through_toml() {
        let mut s = Schedules::default();
        s.put(Schedule { when: When::Sunrise { offset: 10 }, target: Target::Room("Bedroom".into()), ..clock("a", 0, 0) });
        s.put(clock("b", 1320, 0b0111110));
        let text = toml::to_string(&s).unwrap();
        let back: Schedules = toml::from_str(&text).unwrap();
        assert_eq!(back.list, s.list);
        s.remove("a");
        assert_eq!(s.list.len(), 1);
    }
}

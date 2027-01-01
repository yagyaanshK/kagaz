//! Lights that follow the sun: warm and low at sunrise, cool and bright at
//! noon, warm again by sunset; then warmer and dimmer until bedtime, and a
//! very dim amber until the sun rises. [`Day::tone`] is that curve, at any
//! moment; it has no jumps, so nobody sees it move.
//!
//! [`Follow::next`] decides what one light is told at each look: a light
//! that is off stays off (but for sunrise, if so chosen), and one that
//! someone changed keeps that change for as long as the person chose.

use super::schedule::{civil_from_days, sun_events};
use super::store::StoreError;
use super::{Colour, Mode, State};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How long a light someone changed keeps that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hold {
    #[default]
    Sunrise,
    Hour,
}

/// What the person chose, in `<config>/light-daylight.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Daylight {
    pub on: bool,
    /// The ids of the lights that follow.
    pub lights: Vec<String>,
    /// Minutes since local midnight.
    pub bedtime: u16,
    /// Lights that are off come on at sunrise, at their dimmest.
    pub wake: bool,
    pub hold: Hold,
    /// The brightness at noon and at night, in percent.
    pub most: u8,
    pub least: u8,
    /// Lights that keep someone's change, and until when (Unix seconds).
    pub paused: BTreeMap<String, i64>,
}

impl Default for Daylight {
    fn default() -> Daylight {
        Daylight { on: false, lights: vec![], bedtime: 22 * 60 + 30, wake: true, hold: Hold::Sunrise, most: 100, least: 3, paused: BTreeMap::new() }
    }
}

impl Daylight {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("light-daylight.toml")
    }
    pub fn load(path: &Path) -> Result<Daylight, StoreError> {
        super::store::read(path)
    }
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        super::store::write(path, self)
    }
    /// Within range, whatever was asked.
    pub fn tidy(mut self) -> Daylight {
        self.bedtime %= 1440;
        self.most = self.most.clamp(20, 100);
        self.least = self.least.clamp(1, 15);
        self.lights.sort();
        self.lights.dedup();
        self.paused.retain(|id, _| self.lights.contains(id));
        self
    }
    pub fn follows(&self, id: &str) -> bool {
        self.on && self.lights.iter().any(|l| l == id)
    }
    /// When a change someone makes at `now` gives way again.
    pub fn until(&self, now: i64, day: &Day) -> i64 {
        match self.hold {
            Hold::Hour => now + 3600,
            Hold::Sunrise => day.next_sunrise,
        }
    }
}

/// How a light looks at a moment: a white, or below the warmest white of
/// such bulbs an amber.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tone {
    /// 0 the warmest to 100 the coolest white.
    pub cool: u8,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub amber: Option<Colour>,
    pub brightness: u8,
}

/// The part of the day around a moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Day {
    pub sunrise: i64,
    pub noon: i64,
    pub sunset: i64,
    pub bedtime: i64,
    pub next_sunrise: i64,
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Day {
    /// The day that began with the last sunrise before `now`. `offset_sec`
    /// is the place's distance from UTC, `bedtime` in minutes of its clock.
    pub fn around(now: i64, offset_sec: i64, lat: f64, lon: f64, bedtime: u16) -> Day {
        let today = (now + offset_sec).div_euclid(86400);
        let sun = |day: i64| {
            let (y, m, d) = civil_from_days(day);
            let s = sun_events(y, m, d, lat, lon);
            // Where the sun does not rise or set, a day of twelve hours.
            (s.sunrise.unwrap_or(s.noon - 6 * 3600), s.noon, s.sunset.unwrap_or(s.noon + 6 * 3600))
        };
        let first = (-1..=1).rev().map(|d| today + d).find(|d| sun(*d).0 <= now).unwrap_or(today - 1);
        let ((sunrise, noon, sunset), next_sunrise) = (sun(first), sun(first + 1).0);
        // The first bedtime after sunset. One that has no room before the
        // sun rises again (a summer far north) is an hour after sunset.
        let of_day = (sunset + offset_sec).rem_euclid(86400);
        let wait = (bedtime as i64 * 60 - of_day).rem_euclid(86400);
        let bed = if wait > 14 * 3600 || sunset + wait >= next_sunrise { sunset + 3600 } else { sunset + wait.max(1800) };
        Day { sunrise, noon, sunset, bedtime: bed.min(next_sunrise), next_sunrise }
    }

    /// The tone at `now`, a moment of this day, between `least` and `most`.
    pub fn tone(&self, now: i64, most: u8, least: u8) -> Tone {
        let (lo, hi) = (least as f64, most.max(least) as f64);
        // At sunset it is still bright enough to live by.
        let evening = lo + 0.6 * (hi - lo);
        let amber = |deep: f64| Some(Colour { hue: (34.0 - 8.0 * deep).round() as u16, strength: (60.0 + 35.0 * deep).round() as u8 });
        let (cool, amber, bright) = if now < self.sunset {
            // How high the sun stands, 0 at the horizon and 1 at noon: the
            // sun's height is a cosine of the hour, less its value at rising.
            let half = |edge: i64| ((edge - self.noon).abs() as f64 / 86400.0 * 360.0).to_radians();
            let edge = half(if now < self.noon { self.sunrise } else { self.sunset }).cos();
            let high = ((half(now).cos() - edge) / (1.0 - edge)).clamp(0.0, 1.0);
            // Daylight is near its full colour well before noon.
            let full = smooth((high * 1.25).min(1.0) * 0.5) * 2.0;
            let least_now = if now < self.noon { lo } else { evening };
            // The first minutes of the morning are amber still.
            let dawn = (now - self.sunrise) as f64 / 1200.0;
            let deep = (now < self.noon && dawn < 1.0).then(|| amber(1.0 - dawn)).flatten();
            (100.0 * full, deep, least_now + (hi - least_now) * full)
        } else if now < self.bedtime {
            let t = (now - self.sunset) as f64 / (self.bedtime - self.sunset) as f64;
            (0.0, (t > 0.5).then(|| amber(2.0 * t - 1.0)).flatten(), evening + (lo - evening) * smooth(t))
        } else {
            (0.0, amber(1.0), lo)
        };
        Tone { cool: cool.round() as u8, amber, brightness: bright.round().clamp(1.0, 100.0) as u8 }
    }
}

impl Tone {
    /// On the way to this tone from the white a light shows as `s`, `x` of 0
    /// to 1 along. None: there is no smooth way, or it is near already.
    pub fn from(&self, s: &State, x: f64) -> Option<Tone> {
        let (b, c) = (s.brightness? as f64, s.cool.unwrap_or(self.cool) as f64);
        let far = (b - self.brightness as f64).abs().max((c - self.cool as f64).abs());
        if s.mode != Mode::White || self.amber.is_some() || far < 8.0 {
            return None;
        }
        let part = |a: f64, to: u8| (a + (to as f64 - a) * x).round() as u8;
        Some(Tone { cool: part(c, self.cool), amber: None, brightness: part(b, self.brightness) })
    }
    /// Whether a light that says `s` shows this, as near as it can.
    pub fn shown_by(&self, s: &State) -> bool {
        let near = |a: u16, b: u16, by: u16| a.abs_diff(b) <= by;
        let bright = s.brightness.is_none_or(|b| near(b.into(), self.brightness.into(), 2));
        bright
            && match (self.amber, s.colour) {
                (Some(want), Some(c)) => s.mode == Mode::Colour && near(c.hue, want.hue, 3) && near(c.strength.into(), want.strength.into(), 4),
                _ => s.mode == Mode::White && s.cool.is_none_or(|c| near(c.into(), self.cool.into(), 3)),
            }
    }
}

/// What to do about one light after a look at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Nothing,
    Set(Tone),
    /// Switch it on, in this tone.
    Wake(Tone),
    /// Someone changed it elsewhere: let it be.
    Pause,
}

/// How long after sunrise a light may still be switched on for it: it may
/// be out of reach, or Kagaz just opened.
const DAWN: i64 = 600;

/// What is known of one light from the looks before.
#[derive(Debug, Clone, Default)]
pub struct Follow {
    /// The last two tones it was told. A light says at times what it was a
    /// moment ago, so the one before also counts as ours.
    told: [Option<Tone>; 2],
    /// It showed something else at the last look.
    strange: bool,
    off: bool,
    /// The sunrise that was already seen to.
    woken: i64,
}

impl Follow {
    /// It was told `t`.
    pub fn told(&mut self, t: Tone) {
        if self.told[0] != Some(t) {
            self.told = [Some(t), self.told[0]];
        }
        (self.strange, self.off) = (false, false);
    }
    /// What it shows is not known to be ours: out of reach or in the music.
    pub fn lost(&mut self) {
        self.told = [None; 2];
        self.strange = false;
    }

    /// The light says `s` at `now`. `paused`: it keeps someone's change.
    /// Second value: that pause is over, the light was off meanwhile.
    pub fn next(&mut self, s: &State, now: i64, day: &Day, chosen: &Daylight, paused: bool) -> (Do, bool) {
        let tone = day.tone(now, chosen.most, chosen.least);
        let dawn = (0..DAWN).contains(&(now - day.sunrise)) && self.woken != day.sunrise;
        if dawn {
            self.woken = day.sunrise;
        }
        if !s.on {
            self.lost();
            self.off = true;
            return (if dawn && chosen.wake { Do::Wake(tone) } else { Do::Nothing }, true);
        }
        let was_off = std::mem::take(&mut self.off);
        if paused && !was_off {
            return (Do::Nothing, false);
        }
        let ours = self.told.iter().flatten().any(|t| t.shown_by(s));
        if was_off || ours || self.told[0].is_none() {
            self.strange = false;
            // Told anew only when there is something new to tell.
            let same = !was_off && self.told[0] == Some(tone) && tone.shown_by(s);
            return (if same { Do::Nothing } else { Do::Set(tone) }, was_off);
        }
        // Twice in a row, so an old answer is not taken for a change.
        if std::mem::replace(&mut self.strange, true) {
            self.lost();
            return (Do::Pause, false);
        }
        (Do::Nothing, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-30 00:00 UTC.
    const MIDNIGHT: i64 = 1_798_588_800;
    const BED: u16 = 22 * 60 + 30;
    const PLACES: [(f64, f64, i64); 5] = [(0.0, 0.0, 0), (25.0, 80.0, 19800), (51.5, -0.1, 0), (-45.0, 170.0, 46800), (68.0, 20.0, 3600)];

    #[test]
    fn a_day_goes_from_dim_and_warm_to_bright_and_cool_and_back() {
        let d = Day::around(MIDNIGHT + 12 * 3600, 0, 0.0, 0.0, BED);
        let tone = |t| d.tone(t, 100, 3);
        assert_eq!(tone(d.noon), Tone { cool: 100, amber: None, brightness: 100 });
        let (rise, set, bed) = (tone(d.sunrise), tone(d.sunset), tone(d.bedtime));
        assert_eq!((rise.brightness, bed.brightness), (3, 3));
        assert!(rise.amber.is_some() && bed.amber.is_some());
        // Warm at sunset, and bright enough to live by.
        assert_eq!((set.cool, set.amber), (0, None));
        assert!((55..=65).contains(&set.brightness), "{set:?}");
        assert!(tone(d.bedtime + 3600) == bed);
        // Rising all morning, falling all afternoon and evening.
        for t in (d.sunrise..d.noon).step_by(60) {
            assert!(tone(t).brightness <= tone(t + 60).brightness && tone(t).cool <= tone(t + 60).cool);
        }
        for t in (d.noon..d.bedtime).step_by(60) {
            assert!(tone(t).brightness >= tone(t + 60).brightness && tone(t).cool >= tone(t + 60).cool);
        }
        // An hour after sunrise it is day, two hours before noon nearly noon.
        assert!((10..=45).contains(&tone(d.sunrise + 3600).brightness), "{:?}", tone(d.sunrise + 3600));
        assert!(tone(d.noon - 7200).cool >= 85, "{:?}", tone(d.noon - 7200));
    }

    #[test]
    fn it_never_jumps_anywhere_on_earth_any_day_of_the_year() {
        for (lat, lon, off) in PLACES {
            for bed in [20 * 60, BED, 30] {
                for day in (0..365).step_by(13) {
                    let mut last: Option<Tone> = None;
                    for m in 0..1440 {
                        let now = MIDNIGHT + day * 86400 + m * 60;
                        let d = Day::around(now, off, lat, lon, bed);
                        assert!(d.sunrise <= now && now < d.next_sunrise && d.sunset <= d.bedtime && d.bedtime <= d.next_sunrise, "{lat} {day} {m} {d:?}");
                        let t = d.tone(now, 100, 3);
                        assert!((3..=100).contains(&t.brightness));
                        if let Some(l) = last {
                            assert!(l.brightness.abs_diff(t.brightness) <= 5 && l.cool.abs_diff(t.cool) <= 5, "{lat} {bed} {day} {m}: {l:?} {t:?}");
                            // Between white and amber only at its palest.
                            if l.amber.is_some() != t.amber.is_some() {
                                assert!(l.amber.or(t.amber).unwrap().strength <= 66, "{lat} {bed} {day} {m}: {l:?} {t:?}");
                            }
                        }
                        last = Some(t);
                    }
                }
            }
        }
    }

    /// Today's curve for a drawing of the page. By hand, with KAGAZ_CURVE a file.
    #[test]
    #[ignore = "writes a file"]
    fn the_curve_is_written_out() {
        let at = |q: i64| (MIDNIGHT - 19800 + q * 900, 19800);
        let c: Vec<Tone> = (0..96).map(|q| Day::around(at(q).0, at(q).1, 25.0, 80.0, BED).tone(at(q).0, 100, 3)).collect();
        std::fs::write(std::env::var("KAGAZ_CURVE").unwrap(), serde_json::to_string(&c).unwrap()).unwrap();
    }

    #[test]
    fn bedtime_may_be_after_midnight() {
        // Sunset on the equator is just after 18:00.
        let d = Day::around(MIDNIGHT + 23 * 3600, 0, 0.0, 0.0, 30);
        assert_eq!(d.bedtime, MIDNIGHT + 86400 + 30 * 60);
        // And the same evening is still going on after midnight.
        assert_eq!(Day::around(MIDNIGHT + 86400 + 600, 0, 0.0, 0.0, 30), d);
    }

    fn day() -> Day {
        Day::around(MIDNIGHT + 12 * 3600, 0, 0.0, 0.0, BED)
    }
    fn showing(t: Tone) -> State {
        match t.amber {
            Some(c) => State { on: true, mode: Mode::Colour, brightness: Some(t.brightness), cool: Some(0), colour: Some(c), scene: None },
            None => State { on: true, mode: Mode::White, brightness: Some(t.brightness), cool: Some(t.cool), colour: Some(Colour { hue: 200, strength: 100 }), scene: None },
        }
    }
    fn chosen() -> Daylight {
        Daylight { on: true, lights: vec!["a".into()], ..Daylight::default() }
    }

    #[test]
    fn a_light_that_is_off_stays_off_but_for_sunrise() {
        let (d, c) = (day(), chosen());
        let off = State { on: false, ..showing(d.tone(d.noon, 100, 3)) };
        let mut f = Follow::default();
        assert_eq!(f.next(&off, d.noon, &d, &c, false), (Do::Nothing, true));
        // Switched on: the tone of that moment, though it was paused before.
        let on = State { on: true, ..off.clone() };
        let t = d.tone(d.sunset, 100, 3);
        assert_eq!(f.next(&on, d.sunset, &d, &c, true), (Do::Set(t), true));

        // At sunrise it comes on, once: switched off again it stays off.
        let mut f = Follow::default();
        let (Do::Wake(t), _) = f.next(&off, d.sunrise + 30, &d, &c, false) else { panic!() };
        assert!(t.brightness <= 5);
        assert_eq!(f.next(&off, d.sunrise + 90, &d, &c, false).0, Do::Nothing);
        // Not when that was not chosen, nor long after.
        let quiet = Daylight { wake: false, ..chosen() };
        assert_eq!(Follow::default().next(&off, d.sunrise + 30, &d, &quiet, false).0, Do::Nothing);
        assert_eq!(Follow::default().next(&off, d.sunrise + 3600, &d, &c, false).0, Do::Nothing);
    }

    #[test]
    fn a_change_made_elsewhere_is_left_but_an_old_answer_is_not_one() {
        let (d, c) = (day(), chosen());
        let mut f = Follow::default();
        let t0 = d.sunrise + 5400;
        let Do::Set(a) = f.next(&showing(d.tone(d.noon, 100, 3)), t0, &d, &c, false).0 else { panic!() };
        f.told(a);
        // It keeps up.
        let Do::Set(b) = f.next(&showing(a), t0 + 600, &d, &c, false).0 else { panic!() };
        assert!(b.brightness > a.brightness);
        f.told(b);
        // Still telling the one before: ours.
        assert!(matches!(f.next(&showing(a), t0 + 610, &d, &c, false).0, Do::Set(_)));
        // Something else once: wait. Twice: someone's.
        let blue = State { on: true, mode: Mode::Colour, brightness: Some(50), cool: Some(0), colour: Some(Colour { hue: 240, strength: 100 }), scene: None };
        assert_eq!(f.next(&blue, t0 + 660, &d, &c, false).0, Do::Nothing);
        assert_eq!(f.next(&blue, t0 + 720, &d, &c, false).0, Do::Pause);
        assert_eq!(f.next(&blue, t0 + 780, &d, &c, true), (Do::Nothing, false));
        // The pause is over: it goes on.
        assert!(matches!(f.next(&blue, t0 + 4400, &d, &c, false).0, Do::Set(_)));
    }

    #[test]
    fn nothing_is_sent_while_nothing_changes() {
        let (d, c) = (day(), chosen());
        let mut f = Follow::default();
        let night = d.bedtime + 1800;
        let Do::Set(t) = f.next(&showing(d.tone(d.noon, 100, 3)), night, &d, &c, false).0 else { panic!() };
        f.told(t);
        for m in 1..60 {
            assert_eq!(f.next(&showing(t), night + m * 60, &d, &c, false).0, Do::Nothing);
        }
    }

    #[test]
    fn a_pause_lasts_as_chosen_and_the_choice_is_kept() {
        let d = day();
        assert_eq!(chosen().until(d.noon, &d), d.next_sunrise);
        assert_eq!(Daylight { hold: Hold::Hour, ..chosen() }.until(d.noon, &d), d.noon + 3600);
        let mut c = Daylight { paused: [("a".to_string(), 5), ("gone".to_string(), 6)].into(), least: 90, most: 0, ..chosen() }.tidy();
        assert_eq!((c.least, c.most, c.paused.len()), (15, 20, 1));
        c.bedtime = 30;
        let text = toml::to_string(&c).unwrap();
        assert_eq!(toml::from_str::<Daylight>(&text).unwrap(), c);
        assert_eq!(toml::from_str::<Daylight>("").unwrap(), Daylight::default());
        assert!(!Daylight::default().on);
    }
}

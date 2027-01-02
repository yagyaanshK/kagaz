//! Looks the person gives a name: "Night", "Party". A mode has its lights, a
//! brightness, and a white, a colour, or several colours the lights move
//! through. Turned off, each light goes back to how it was before.
//!
//! A light moves by itself: Tuya lights play a scene, colours with a speed,
//! and go on with Kagaz closed. Which scene it was given is in its data point
//! 25 ([`scene`]). One that does not take it is moved by Kagaz
//! ([`Mode::at`]), for as long as that runs.
//!
//! A light keeps one scene only. What it kept before ([`Own`]) may be what an
//! Alexa routine or its own app plays by a word, so it is given back: when the
//! mode is turned off, and when someone takes the light out of it.
//!
//! How often the colour changes and how long it fades are the person's to
//! choose, over all the light can do. Fast coloured light can bring on
//! seizures: the page says so where they choose it, and what a mode begins with
//! is slow. The brightness stays as it is.

use super::store::{read, write, StoreError};
use super::{Colour, Mode as Kind, State};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The most colours a light's own scene holds is 8; more than 6 cannot be
/// told apart in a room.
pub const COLOURS: usize = 6;
/// Seconds from one colour to the next, at the slowest and the quickest.
const SLOWEST: f64 = 30.0;
const QUICKEST: f64 = 1.5;

/// What a light shows in a mode, or is put back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shade {
    /// None: as it is now; a light that is off is not to come on by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum What {
    /// From warm (0) to cool (100); None: the one white it has.
    White {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cool: Option<u8>,
    },
    Colour { colour: Colour },
    /// A scene the light plays by itself, as its data point 25 has it.
    Scene { scene: String },
}

impl Shade {
    /// What puts a light back to how it says it is now.
    pub fn of(s: &State) -> Shade {
        let what = match (s.mode, s.colour, &s.scene) {
            (Kind::Colour, Some(c), _) => What::Colour { colour: c },
            (Kind::Scene, _, Some(t)) => What::Scene { scene: t.clone() },
            _ => What::White { cool: s.cool },
        };
        Shade { on: Some(s.on), brightness: s.brightness, what }
    }
}

/// How a mode looks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Look {
    White { cool: u8 },
    Colour { colour: Colour },
    /// From each colour to the next, and round again.
    Moving {
        colours: Vec<Colour>,
        /// How often the colour changes, 1 to 100.
        speed: u8,
        /// How each fades into the next, from softly (1) to sharply (100).
        #[serde(default = "soft")]
        fade: u8,
        /// All lights the same colour; if not, each begins at another.
        together: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub brightness: u8,
    /// The ids of its lights.
    #[serde(default)]
    pub lights: Vec<String>,
    pub look: Look,
}

/// The fade that looked smoothest on real bulbs (the owner, 2027-01-02).
fn soft() -> u8 {
    55
}

fn mix(a: Colour, b: Colour, x: f64) -> Colour {
    // The short way round the circle.
    let way = (b.hue as f64 - a.hue as f64 + 540.0).rem_euclid(360.0) - 180.0;
    Colour {
        hue: (a.hue as f64 + way * x).round().rem_euclid(360.0) as u16 % 360,
        strength: (a.strength as f64 + (b.strength as f64 - a.strength as f64) * x).round() as u8,
    }
}

/// A scene as data point 25 has it: its number, then for each colour how
/// soon the next comes and how long it fades (0 to 100, more is quicker),
/// how it changes (2: fading), hue, strength and brightness, and the white's
/// brightness and tint.
fn scene(colours: &[Colour], speed: u8, fade: u8, brightness: u8) -> String {
    let (pace, fade) = (pace(speed), pace(fade));
    let each = colours.iter().map(|c| format!("{pace:02x}{fade:02x}02{:04x}{:04x}{:04x}00000000", c.hue % 360, c.strength.min(100) as u16 * 10, brightness.clamp(1, 100) as u16 * 10));
    format!("08{}", each.collect::<String>())
}
/// The hues of such a scene, in its order.
fn hues_in(scene: &str) -> Vec<u16> {
    (0..).map_while(|i| scene.get(2 + i * 26..28 + i * 26)).filter_map(|c| u16::from_str_radix(&c[6..10], 16).ok()).collect()
}
/// The light's own number for a speed of 1 to 100: all of its range, with most
/// of the way for the slow ones. 15 was seen to fade smoothly and 45 to look
/// abrupt.
fn pace(speed: u8) -> u8 {
    1 + (99.0 * (f64::from(speed.clamp(1, 100) - 1) / 99.0).powf(3.2)).round() as u8
}

impl Mode {
    /// Within range, whatever was asked.
    pub fn tidy(mut self) -> Result<Mode, String> {
        self.name = self.name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
        if self.name.is_empty() {
            return Err("give the mode a name".into());
        }
        self.brightness = self.brightness.clamp(1, 100);
        self.lights.sort();
        self.lights.dedup();
        let whole = |c: &mut Colour| *c = Colour { hue: c.hue % 360, strength: c.strength.min(100) };
        match &mut self.look {
            Look::White { cool } => *cool = (*cool).min(100),
            Look::Colour { colour } => whole(colour),
            Look::Moving { colours, speed, fade, .. } => {
                if colours.len() < 2 {
                    return Err("choose at least two colours to move through".into());
                }
                colours.truncate(COLOURS);
                colours.iter_mut().for_each(whole);
                *speed = (*speed).clamp(1, 100);
                *fade = (*fade).clamp(1, 100);
            }
        }
        Ok(self)
    }

    /// The colours in the order the light that is its `n`th goes through them.
    fn turned(&self, n: usize) -> Vec<Colour> {
        let Look::Moving { colours, together, .. } = &self.look else { return vec![] };
        let mut all = colours.clone();
        if !together && !all.is_empty() {
            let by = n % all.len();
            all.rotate_left(by);
        }
        all
    }

    /// What its `n`th light is told; a moving one, to move by itself.
    pub fn shade(&self, n: usize) -> Shade {
        let what = match &self.look {
            Look::White { cool } => What::White { cool: Some(*cool) },
            Look::Colour { colour } => What::Colour { colour: *colour },
            Look::Moving { speed, fade, .. } => What::Scene { scene: scene(&self.turned(n), *speed, *fade, self.brightness) },
        };
        Shade { on: Some(true), brightness: Some(self.brightness), what }
    }

    /// The colour of its `n`th light `seconds` after the start, for one that
    /// does not move by itself. None: this look does not move.
    pub fn at(&self, n: usize, seconds: f64) -> Option<Shade> {
        let Look::Moving { speed, fade, .. } = &self.look else { return None };
        let all = self.turned(n);
        let of = |v: &u8| f64::from(v.clamp(&1, &100) - 1) / 99.0;
        let each = SLOWEST * (QUICKEST / SLOWEST).powf(of(speed));
        let along = (seconds / each).rem_euclid(all.len().max(1) as f64);
        let (a, b) = (*all.get(along as usize)?, *all.get((along as usize + 1) % all.len())?);
        // The sharper, the longer a colour stays before it goes on to the next.
        let stays = of(fade) * 0.8;
        let x = ((along.fract() - stays) / (1.0 - stays)).max(0.0);
        Some(Shade { on: None, brightness: Some(self.brightness), what: What::Colour { colour: mix(a, b, x) } })
    }

    /// Whether the scene is one this mode gives, whichever colour it begins
    /// with and however fast.
    fn made(&self, scene: &str) -> bool {
        let Look::Moving { colours, .. } = &self.look else { return false };
        let has = hues_in(scene);
        scene.starts_with("08") && has.len() == colours.len() && colours.iter().all(|c| has.contains(&c.hue))
    }

    /// Whether a light that says `s` is as this mode left it. If not, someone
    /// changed it since, and it is theirs.
    pub fn shown_by(&self, s: &State) -> bool {
        let near = |a: u16, b: u16, by: u16| a.abs_diff(b) <= by || 360 - a.abs_diff(b) <= by;
        s.on && match (&self.look, s.mode) {
            (Look::Moving { colours, .. }, Kind::Scene) => {
                // A scene of other colours is someone else's.
                let has = s.scene.as_deref().map(hues_in).unwrap_or_default();
                has.is_empty() || has.len() == colours.len() && colours.iter().all(|c| has.contains(&c.hue))
            }
            // Moved by Kagaz it is somewhere between two of them.
            (Look::Moving { colours, .. }, Kind::Colour) => s.colour.is_none_or(|x| {
                let way = |from: u16, to: u16| (i32::from(to) - i32::from(from) + 540).rem_euclid(360) - 180;
                colours.iter().zip(colours.iter().cycle().skip(1)).any(|(a, b)| {
                    let (all, here) = (way(a.hue, b.hue), way(a.hue, x.hue));
                    (all.min(0) - 6..=all.max(0) + 6).contains(&here)
                })
            }),
            (Look::Colour { colour: c }, Kind::Colour) => s.colour.is_some_and(|x| near(x.hue, c.hue, 4) && x.strength.abs_diff(c.strength) <= 5),
            // A light without colours shows its white for them.
            (Look::Colour { .. } | Look::Moving { .. }, Kind::White) => s.colour.is_none(),
            (Look::White { cool }, Kind::White) => s.cool.is_none_or(|x| x.abs_diff(*cool) <= 4),
            _ => false,
        }
    }
}

/// The scene a light kept before Kagaz gave it one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Own {
    pub scene: String,
    /// The last one Kagaz gave it.
    pub gave: String,
    /// How often it was given its own back.
    #[serde(default)]
    pub tries: u8,
}

/// A light a mode has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The mode's id.
    pub mode: String,
    /// Which of the mode's lights it is.
    pub n: usize,
    /// It does not move by itself: Kagaz moves it.
    #[serde(default)]
    pub moved: bool,
    /// The mode was turned off, but the light could not be reached: since
    /// when, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaving: Option<i64>,
    /// It showed something else at the last look.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strange: bool,
    /// How it was before.
    pub was: Shade,
}

/// The modes, and the lights that are in one, in `<config>/light-modes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modes {
    #[serde(default)]
    pub modes: Vec<Mode>,
    /// By the light's id.
    #[serde(default)]
    pub held: BTreeMap<String, Held>,
    /// Scenes to give back, by the light's id.
    #[serde(default)]
    pub own: BTreeMap<String, Own>,
}

/// To begin with: none has lights yet, so none does anything.
impl Default for Modes {
    fn default() -> Modes {
        let c = |hue, strength| Colour { hue, strength };
        let mode = |id: &str, name: &str, brightness, look| Mode { id: id.into(), name: name.into(), brightness, lights: vec![], look };
        Modes {
            modes: vec![
                mode("night", "Night", 10, Look::Colour { colour: c(28, 100) }),
                mode("day", "Day", 100, Look::White { cool: 80 }),
                mode("party", "Party", 80, Look::Moving { colours: vec![c(315, 90), c(265, 90), c(215, 100), c(170, 90), c(40, 100)], speed: 55, fade: 55, together: false }),
            ],
            held: BTreeMap::new(),
            own: BTreeMap::new(),
        }
    }
}

impl Modes {
    pub fn default_path() -> PathBuf {
        crate::paths::config_dir().join("light-modes.toml")
    }
    pub fn load(path: &Path) -> Result<Modes, StoreError> {
        read(path)
    }
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        write(path, self)
    }
    pub fn find(&self, id: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == id)
    }
    /// Adds it, or replaces the one of its id where that stands.
    pub fn put(&mut self, mode: Mode) -> Result<(), String> {
        if self.modes.iter().any(|m| m.id != mode.id && m.name.to_lowercase() == mode.name.to_lowercase()) {
            return Err(format!("there is already a mode called \u{201c}{}\u{201d}", mode.name));
        }
        match self.modes.iter_mut().find(|m| m.id == mode.id) {
            Some(m) => *m = mode,
            None => self.modes.push(mode),
        }
        Ok(())
    }
    /// The mode takes its `n`th light, which says `s`. How it was before is
    /// kept: from before the mode it was in until now, if it still shows that.
    pub fn take(&mut self, mode: &Mode, n: usize, light: &str, s: &State) {
        let before = self.held.remove(light).filter(|h| h.leaving.is_some() || self.find(&h.mode).is_some_and(|m| m.shown_by(s)) || h.mode == mode.id && mode.shown_by(s));
        let was = before.map_or_else(|| Shade::of(s), |h| h.was);
        self.held.insert(light.into(), Held { mode: mode.id.clone(), n, moved: false, leaving: None, strange: false, was });
        if let (What::Scene { scene: gave }, Some(has)) = (mode.shade(n).what, &s.scene) {
            if !self.ours(light, has) && !mode.made(has) {
                self.own.insert(light.into(), Own { scene: has.clone(), gave, tries: 0 });
            } else if let Some(own) = self.own.get_mut(light) {
                (own.gave, own.tries) = (gave, 0);
            }
        }
    }
    /// Whether the light has this scene from Kagaz.
    fn ours(&self, light: &str, scene: &str) -> bool {
        self.own.get(light).is_some_and(|o| o.gave == scene) || self.modes.iter().any(|m| m.made(scene))
    }
    /// The scene to give back to a light that says `s`, if it is time. Asked
    /// now and then: one that shows something else than its moving mode twice
    /// has left it.
    pub fn due(&mut self, light: &str, s: &State) -> Option<String> {
        self.own.get(light)?;
        if let Some(h) = self.held.get(light) {
            let (leaving, before) = (h.leaving.is_some(), h.strange);
            let moving = self.find(&h.mode).filter(|m| matches!(m.look, Look::Moving { .. }));
            let strange = moving.is_some_and(|m| !m.shown_by(s));
            if leaving || moving.is_some() && !(strange && before) {
                self.held.get_mut(light)?.strange = strange;
                return None;
            }
            if strange {
                self.held.remove(light);
            }
        }
        // It has it again, or someone gave it another.
        if !s.scene.as_ref().is_some_and(|t| self.ours(light, t)) {
            self.own.remove(light);
            return None;
        }
        if s.on && s.mode == Kind::Scene {
            return None;
        }
        let own = self.own.get_mut(light)?;
        own.tries += 1;
        let scene = own.scene.clone();
        // One that does not take it is not asked for ever.
        if own.tries >= 3 {
            self.own.remove(light);
        }
        Some(scene)
    }
    /// The lights that are in the mode now.
    pub fn of(&self, mode: &str) -> Vec<String> {
        self.held.iter().filter(|(_, h)| h.mode == mode && h.leaving.is_none()).map(|(id, _)| id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::{stand_in, Points, Version};
    use super::super::{orders, state, Command, Talk};
    use super::*;
    use serde_json::{json, Value};

    const KEY: [u8; 16] = *b"0123456789abcdef";
    fn points(v: &Value) -> Points {
        v.as_object().unwrap().clone()
    }
    fn new_one() -> Value {
        json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000a03e803e8", "25": "020e0d0000000000000003e803e8" })
    }
    fn text(v: Version) -> &'static str {
        if v == Version::V33 { "3.3" } else { "3.5" }
    }
    fn party() -> Mode {
        Modes::default().modes.remove(2)
    }

    #[test]
    fn a_moving_mode_is_a_scene_the_light_can_play() {
        let What::Scene { scene: s } = party().shade(0).what else { panic!() };
        // Its number, then 13 bytes for each colour.
        assert_eq!(s.len(), 2 + 5 * 26);
        assert_eq!(&s[..28], "080f0f02013b0384032000000000");
        let What::Scene { scene: next } = party().shade(1).what else { panic!() };
        assert_eq!((&next[2..28], next.len()), (&s[28..54], s.len()));
        // Each of the two by itself, over all the light can do; always fading.
        let fast = Mode { look: Look::Moving { colours: vec![Colour { hue: 1, strength: 1 }; 2], speed: 100, fade: 55, together: true }, ..party() };
        let What::Scene { scene: s } = fast.shade(3).what else { panic!() };
        assert_eq!(&s[2..8], "640f02");
        assert!((1..100).all(|v| pace(v) <= pace(v + 1)) && (pace(1), pace(100)) == (1, 100));
        assert_eq!(fast.shade(3), fast.shade(0));
    }

    #[test]
    fn moved_by_kagaz_it_fades_as_softly_as_chosen() {
        // Degrees in a tenth of a second, at most.
        for (speed, fade, most) in [(1, 1, 2), (55, 1, 5), (55, 55, 10), (100, 1, 14), (100, 100, 65)] {
            let m = Mode { look: Look::Moving { colours: vec![Colour { hue: 350, strength: 100 }, Colour { hue: 170, strength: 80 }, Colour { hue: 20, strength: 90 }], speed, fade, together: true }, ..party() };
            let mut last = None::<Colour>;
            for i in 0..600 {
                let s = m.at(0, i as f64 / 10.0).unwrap();
                assert_eq!((s.on, s.brightness), (None, Some(80)));
                let What::Colour { colour: c } = s.what else { panic!() };
                if let Some(l) = last {
                    let d = c.hue.abs_diff(l.hue);
                    assert!(d.min(360 - d) <= most, "{speed} {fade}: {l:?} {c:?}");
                }
                last = Some(c);
            }
        }
        // Each light begins at the next colour; together, all at the same.
        let m = party();
        assert_ne!(m.at(0, 0.0), m.at(1, 0.0));
        assert_eq!(m.at(0, 0.0), m.at(5, 0.0));
        assert!(Modes::default().modes[0].at(0, 1.0).is_none());
    }

    #[test]
    fn a_moving_light_given_another_look_is_out_of_its_mode() {
        let (m, s) = (party(), state(&points(&new_one())).unwrap());
        let scene = |of: &Mode, n| match of.shade(n).what { What::Scene { scene } => State { mode: Kind::Scene, scene: Some(scene), ..s.clone() }, _ => panic!() };
        // Whichever colour it began with, and at any speed.
        let slow = Mode { look: match m.look.clone() { Look::Moving { colours, together, .. } => Look::Moving { colours, together, speed: 3, fade: 90 }, l => l }, ..m.clone() };
        assert!((0..5).all(|n| m.shown_by(&scene(&m, n)) && m.shown_by(&scene(&slow, n))));
        let other = Mode { look: Look::Moving { colours: vec![Colour { hue: 1, strength: 90 }, Colour { hue: 100, strength: 90 }], speed: 55, fade: 55, together: true }, ..m.clone() };
        assert!(!m.shown_by(&scene(&other, 0)) && !m.shown_by(&State { scene: Some("000e0d0000000000000000c80000".into()), ..scene(&m, 0) }));
        // Moved by Kagaz: anywhere on its way, not elsewhere.
        let colour = |hue| State { mode: Kind::Colour, colour: Some(Colour { hue, strength: 90 }), ..s.clone() };
        assert!([315, 290, 190, 0, 40].iter().all(|h| m.shown_by(&colour(*h))));
        assert!(!m.shown_by(&State { mode: Kind::White, cool: Some(3), ..s.clone() }));
        assert!(other.shown_by(&colour(50)) && !other.shown_by(&colour(200)));
    }

    #[test]
    fn a_light_goes_into_each_mode_and_back_to_how_it_was() {
        for v in [Version::V33, Version::V35] {
            for was in [
                new_one(),
                json!({ "20": false, "21": "white", "22": 505, "23": 400, "24": "000a03e803e8", "25": "00" }),
                json!({ "20": true, "21": "colour", "22": 505, "23": 400, "24": "00f0032001f4", "25": "00" }),
                json!({ "20": true, "21": "scene", "22": 505, "23": 400, "24": "00f0032001f4", "25": "020e0d0000000000000003e803e8" }),
                json!({ "1": true, "2": "white", "3": 140, "4": 100, "5": "ff0000000003e8ff" }),
            ] {
                let b = stand_in::bulb(v, KEY, was.clone());
                let mut t = Talk::open_at(b.at, "a", text(v), &KEY).unwrap();
                let first = t.send(&Command::Read).unwrap();
                for m in Modes::default().modes {
                    let s = match t.send(&Command::Look(m.shade(0))) {
                        Ok(s) => s,
                        // The old kind has no such scene: it is moved.
                        Err(e) => {
                            assert!(was.get("1").is_some() && m.id == "party", "{e}");
                            t.send(&Command::Look(Shade { on: Some(true), ..m.at(0, 0.0).unwrap() })).unwrap()
                        }
                    };
                    assert!(m.shown_by(&s) && m.shown_by(&t.send(&Command::Read).unwrap()), "{} {s:?}", m.name);
                    assert!(!m.shown_by(&State { on: false, ..s }));
                }
                t.send(&Command::Look(Shade::of(&first))).unwrap();
                if let Some(own) = first.scene.clone().filter(|_| first.mode != Kind::Scene) {
                    t.send(&Command::Keep(own)).unwrap();
                    // It may play what it is given: what it is to show is the last word.
                    let told = b.told.lock().unwrap();
                    let [.., with, last] = &told[..] else { panic!() };
                    assert!(with.contains_key("25") && !last.contains_key("25"));
                    assert_eq!((&last["21"], last.get("20")), (&was["21"], (!first.on).then_some(&json!(false))));
                }
                let now = t.send(&Command::Read).unwrap();
                assert_eq!((now.on, now.mode, &now.scene), (first.on, first.mode, &first.scene));
                // A scene has its own.
                assert!(now.mode == Kind::Scene || now.brightness == first.brightness);
                match now.mode {
                    Kind::Colour => assert_eq!(now.colour, first.colour),
                    Kind::White => assert_eq!(now.cool, first.cool),
                    Kind::Scene => {}
                }
            }
        }
    }

    #[test]
    fn a_light_told_its_next_colour_is_not_switched_on_by_it() {
        let mut off = points(&new_one());
        off.insert("20".into(), json!(false));
        let o = orders(&off, &Command::Look(party().at(0, 1.0).unwrap())).unwrap();
        assert!(!o.contains_key("20") && o.contains_key("24"));
        // One that is off goes back to off in one word, so it does not light up.
        let back = orders(&points(&new_one()), &Command::Look(Shade::of(&state(&off).unwrap()))).unwrap();
        assert_eq!((&back["20"], &back["22"]), (&json!(false), &json!(510)));
    }

    #[test]
    fn a_light_without_colours_shows_its_white() {
        let plain = points(&json!({ "20": true, "21": "white", "22": 1000 }));
        let m = &Modes::default().modes[0];
        let o = orders(&plain, &Command::Look(m.shade(0))).unwrap();
        assert_eq!(o.keys().collect::<Vec<_>>(), ["20", "21", "22"]);
        let mut now = plain.clone();
        now.extend(o);
        assert!(m.shown_by(&state(&now).unwrap()));
        assert!(orders(&plain, &Command::Look(party().shade(0))).is_err());
    }

    #[test]
    fn how_it_was_lasts_through_several_modes_unless_someone_changed_it() {
        let mut all = Modes::default();
        let [night, _, party]: [Mode; 3] = all.modes.clone().try_into().unwrap();
        let (before, was) = (state(&points(&new_one())).unwrap(), |m: &Modes| m.held["a"].was.clone());
        let as_night = State { mode: Kind::Colour, colour: Some(Colour { hue: 28, strength: 100 }), ..before.clone() };
        all.take(&night, 0, "a", &before);
        all.take(&party, 0, "a", &as_night);
        assert_eq!((was(&all), all.of("night").len(), all.of("party")), (Shade::of(&before), 0, vec!["a".to_string()]));
        // Someone chose blue since: that is how it was.
        let blue = State { mode: Kind::White, cool: Some(90), ..before.clone() };
        all.take(&night, 0, "a", &blue);
        assert_eq!(was(&all), Shade::of(&blue));
    }

    /// What an Alexa routine plays by a word is that one scene.
    #[test]
    fn the_scene_a_light_kept_is_given_back() {
        const NIGHT: &str = "000e0d0000000000000000c80000";
        let fresh = || {
            let mut all = Modes::default();
            all.modes.push(Mode { id: "m".into(), name: "Slow".into(), look: Look::Moving { colours: vec![Colour { hue: 30, strength: 90 }, Colour { hue: 8, strength: 90 }], speed: 1, fade: 1, together: true }, ..party() });
            all
        };
        let white = State { scene: Some(NIGHT.into()), ..state(&points(&new_one())).unwrap() };
        let plays = |m: &Mode| match m.shade(0).what { What::Scene { scene } => State { mode: Kind::Scene, scene: Some(scene), ..white.clone() }, _ => panic!() };
        let mut all = fresh();
        let (day, party, slow) = (all.modes[1].clone(), all.modes[2].clone(), all.modes[3].clone());
        // Nothing to give back where no scene was given.
        all.take(&day, 0, "a", &white);
        assert!(all.own.is_empty());
        // From one moving mode to the next it is still the light's own.
        all.take(&party, 0, "a", &white);
        all.take(&slow, 0, "a", &plays(&party));
        assert_eq!((all.own["a"].scene.as_str(), Some(&all.own["a"].gave)), (NIGHT, plays(&slow).scene.as_ref()));
        // While it moves it is left alone; an old answer changes nothing.
        for s in [&plays(&slow), &white, &plays(&slow), &white, &plays(&slow)] {
            assert_eq!(all.due("a", s), None);
        }
        assert!(all.own.contains_key("a") && all.held.contains_key("a"));
        // Alexa made it white: out of the mode, and it is given back.
        let theirs = State { scene: plays(&slow).scene, ..white.clone() };
        assert_eq!((all.due("a", &theirs), all.due("a", &theirs)), (None, Some(NIGHT.into())));
        assert!(!all.held.contains_key("a"));
        // Until it says so, a few times at most.
        let mut deaf = all.clone();
        assert_eq!((0..5).filter(|_| deaf.due("a", &theirs).is_some()).count(), 2);
        assert_eq!((all.due("a", &white), all.own.is_empty()), (None, true));
        // Switched off while it moved, or put into a mode that stands still.
        for (then, s) in [(None, State { on: false, ..plays(&party) }), (Some(&day), theirs.clone())] {
            let mut all = fresh();
            all.take(&party, 0, "a", &white);
            match then {
                Some(m) => all.take(m, 0, "a", &plays(&party)),
                None => assert_eq!(all.due("a", &s), None),
            }
            let s = State { scene: plays(&party).scene, ..s };
            assert_eq!(all.due("a", &s), Some(NIGHT.into()));
            assert_eq!(all.held.contains_key("a"), then.is_some());
        }
        // Someone gave it a scene of theirs: that stays.
        let mut all = fresh();
        all.take(&party, 0, "a", &white);
        let other = State { mode: Kind::Scene, scene: Some("020e0d0000000000000003e803e8".into()), ..white.clone() };
        assert_eq!((all.due("a", &other), all.due("a", &other), all.own.is_empty()), (None, None, true));
        // Kagaz's own scene, from before this was kept, is not taken for the light's.
        all.take(&party, 0, "b", &plays(&party));
        assert!(all.own.is_empty());
    }

    #[test]
    fn a_light_given_its_scene_to_keep_shows_what_it_showed() {
        let keep = Command::Keep("00".into());
        let told = |more: Value| {
            let mut p = points(&new_one());
            p.extend(points(&more));
            orders(&p, &keep).unwrap()
        };
        assert_eq!(told(json!({})), points(&json!({ "21": "white", "22": 505, "23": 400, "25": "00" })));
        assert_eq!(told(json!({ "21": "colour" })), points(&json!({ "21": "colour", "24": "000a03e803e8", "25": "00" })));
        assert_eq!(told(json!({ "20": false, "21": "scene" })), points(&json!({ "20": false, "25": "00" })));
        // Not one that plays, nor one that has none.
        assert!(told(json!({ "21": "scene" })).is_empty());
        assert!(orders(&points(&json!({ "20": true, "21": "white", "22": 1000 })), &keep).unwrap().is_empty());
    }

    #[test]
    fn what_is_kept_is_read_again_and_put_in_range() {
        let dir = std::env::temp_dir().join(format!("kagaz-modes-{}", super::super::wire::random::<8>().iter().map(|b| format!("{b:02x}")).collect::<String>()));
        let at = dir.join("light-modes.toml");
        let mut all = Modes::load(&at).unwrap();
        assert_eq!(all, Modes::default());
        let mine = Mode { id: "x".into(), name: "  Film   night ".into(), brightness: 0, lights: vec!["b".into(), "a".into(), "a".into()], look: Look::Moving { colours: vec![Colour { hue: 400, strength: 200 }; 9], speed: 0, fade: 255, together: true } }.tidy().unwrap();
        assert_eq!((mine.name.as_str(), mine.brightness, mine.lights.len()), ("Film night", 1, 2));
        assert!(matches!(&mine.look, Look::Moving { colours, speed: 1, fade: 100, .. } if colours.len() == COLOURS && colours[0] == Colour { hue: 40, strength: 100 }));
        all.put(mine.clone()).unwrap();
        for s in [new_one(), json!({ "20": true, "21": "scene", "24": "000a03e803e8", "25": "00" })] {
            all.take(&mine, 1, "a", &state(&points(&s)).unwrap());
            all.save(&at).unwrap();
            assert_eq!(Modes::load(&at).unwrap(), all);
        }
        // One from before the fade could be chosen still loads.
        let old: Look = toml::from_str("kind = \"moving\"\nspeed = 40\ntogether = true\ncolours = [{ hue = 1, strength = 2 }]").unwrap();
        assert!(matches!(old, Look::Moving { speed: 40, fade: 55, .. }));
        // All deleted stays so.
        all.modes.clear();
        all.held.clear();
        all.save(&at).unwrap();
        assert!(Modes::load(&at).unwrap().modes.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        // Refused: no name, one colour, the name of another.
        assert!(Mode { name: " ".into(), ..mine.clone() }.tidy().is_err());
        assert!(Mode { look: Look::Moving { colours: vec![Colour { hue: 1, strength: 1 }], speed: 5, fade: 5, together: true }, ..mine.clone() }.tidy().is_err());
        assert!(Modes::default().put(Mode { name: "night".into(), ..mine }).is_err());
    }
}

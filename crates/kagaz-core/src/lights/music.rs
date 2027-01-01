//! Lights that move with the sound: what this computer or phone plays, or what
//! its microphone hears. The sound is only listened to: nothing of it is kept
//! or sent. It runs from when the person starts it to when they stop it,
//! and each light is then put back as it was.
//!
//! Each room has its own [`Look`], and only the lights chosen take part; the
//! others are not touched.
//!
//! Three parts. [`Ear`] makes of the sound how loud it is, how its bass,
//! middle and treble stand and how high it lies, each against the last
//! few seconds, so quiet and loud music do the same.
//! [`Lamp`] makes of that a colour and a brightness for each light, from the
//! [`Colours`] chosen. A
//! thread for each light sends it the newest of them, without waiting for
//! its answer as an ordinary change does.
//!
//! Music has a beat ([`beat`](super::beat)), and that is what people move to:
//! brightness rises on it and colours change on it, as much as is asked for.
//!
//! Fast or flashing coloured light can bring on seizures (the owner,
//! 2026-12-30, on seeing a first version on real bulbs). So unless the person
//! switches that off ([`Look::safe`], the owner's choice, 2027-01-02) there
//! are bounds that no sound and no setting can pass: colours turn and
//! brightness goes no faster than Rave's ([`FASTEST`]), and in every mood no
//! light brightens more than twice a second (accessibility guidance, WCAG
//! 2.3.1, sets the bound for flashing at three). Red harms most: a light comes
//! and goes from it slowly enough that it cannot flash red either
//! ([`RED_TURN`]). The bounds are applied in one place, last of all, in
//! [`Lamp::step`].

use super::beat::{part as part_of, Beat, Beats, PARTS};
use super::looks::Looks;
use super::seat::{held, Answer, lifted, wheel, Calm, Place, Seat, Shade, Stage, Standing, RED_NEAR, STEP};
use super::State;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
/// The sound looked at in one go, 43 ms.
const WINDOW: usize = 2048;
/// How far on the next look is, 20 ms.
const HOP: usize = RATE / 50;
/// Near to red ([`RED_NEAR`]) a hue turns no faster than this a second: to red
/// and away again then takes over half a second.
const RED_TURN: f32 = 90.0;
/// With seizure safety on, the fastest a hue turns, in degrees a second, the
/// fastest brightness changes, of 1000 a second, and the least time to follow.
const FASTEST: (f32, f32, f32) = (200.0, 1600.0, 0.12);
/// With it on, beats nearer than this are followed every second time: between
/// two brightenings there has to be as much.
const TOO_NEAR: f32 = 0.62;
/// From a sound to when it is known here and on its way to a light: half a
/// window, the system's own time, half a tick of the lights' clock.
const HEARD_AFTER: f32 = 0.1;
/// How many colours Random has.
const STAIRS: f32 = 10.0;
/// How much of its time to follow a change a light takes when the sound
/// rises.
const RISE: f32 = 0.1;

/// How the lights feel, from the calmest to the strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    /// Warm and subtle, drifting.
    Relaxed,
    /// Livelier colours at a middling pace.
    Party,
    /// Full colours, fast.
    Rave,
}

/// Which colours, whatever the mood; how strong they are stays the mood's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colours {
    /// The mood's own.
    #[default]
    Mood,
    /// Amber, red-orange, pink.
    Sunset,
    /// Teal, blue, violet.
    Ocean,
    /// From red for the lowest to violet for the highest.
    Rainbow,
    /// Those of [`Look::own`].
    Own,
}

/// Hues in degrees. They may lie below 0 or above 360, so that going from one
/// to the next is always a plain way up or down.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hues {
    /// For the lowest, the middle and the highest pitch; the others between.
    path: [f32; 3],
    /// For bass, middle and treble.
    bands: [f32; 3],
}

impl Hues {
    fn at(&self, pitch: f32) -> f32 {
        let [a, b, c] = self.path;
        if pitch < 0.5 { a + (b - a) * pitch * 2.0 } else { b + (c - b) * (pitch * 2.0 - 1.0) }
    }
    /// The least and the most.
    fn ends(&self) -> (f32, f32) {
        let all = || self.path.into_iter().chain(self.bands);
        (all().fold(f32::MAX, f32::min), all().fold(f32::MIN, f32::max))
    }
}

/// What a mood keeps to.
struct Bounds {
    hues: Hues,
    /// How strong its colours are, of 1000.
    colour: u16,
    /// Brightness, of 1000.
    bright: (f32, f32),
    /// And while nothing plays.
    rest: f32,
    /// The fastest its hue turns, in degrees a second.
    turn: f32,
    /// The fastest its brightness changes, of 1000 a second.
    glide: f32,
    /// How long it takes to follow a change, in seconds.
    ease: f32,
}

impl Mood {
    fn bounds(self) -> Bounds {
        match self {
            // Candle to gold.
            Mood::Relaxed => Bounds { hues: Hues { path: [24.0, 35.0, 46.0], bands: [24.0, 35.0, 46.0] }, colour: 600, bright: (350.0, 600.0), rest: 380.0, turn: 6.0, glide: 60.0, ease: 0.8 },
            // Teal, violet, pink.
            Mood::Party => Bounds { hues: Hues { path: [170.0, 242.5, 315.0], bands: [315.0, 170.0, 265.0] }, colour: 800, bright: (300.0, 800.0), rest: 380.0, turn: 90.0, glide: 600.0, ease: 0.25 },
            // Green, blue, hot pink.
            Mood::Rave => Bounds { hues: Hues { path: [120.0, 220.0, 320.0], bands: [320.0, 120.0, 230.0] }, colour: 1000, bright: (150.0, 1000.0), rest: 380.0, turn: 200.0, glide: 1600.0, ease: 0.12 },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// What this computer plays, on whichever output it plays it.
    Computer,
    Microphone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Every light the same: its colour by how high the sound lies, its
    /// brightness by how loud it is.
    Pitch,
    /// The lights take turns at bass, middle and treble, a colour for each.
    Bands,
    /// Every light the same: how loud it is picks one of ten colours, at once.
    /// Any noise makes it hop, as in the lights' own app.
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub style: Style,
    pub mood: Mood,
    #[serde(default)]
    pub colours: Colours,
    /// Hues of one's own for bass, middle and treble, in degrees.
    #[serde(default)]
    pub own: [u16; 3],
    /// By pitch, more of the low sounds' colours (to -100) or of the high
    /// ones' (to 100).
    #[serde(default)]
    pub shift: i8,
    /// Dimmer (to -100) or brighter (to 100) than the mood is.
    #[serde(default)]
    pub bright: i8,
    /// How much of it goes by the beat: 0 none, 100 all.
    #[serde(default = "half")]
    pub beat: u8,
    /// Colours change slower (to -100) or faster (to 100) than the mood's.
    #[serde(default)]
    pub speed: i8,
    /// They fade softer (to -100) or sharper (to 100) than the mood's.
    #[serde(default)]
    pub fade: i8,
    /// Seizure safety: nothing goes past the bounds.
    #[serde(default = "yes")]
    pub safe: bool,
}

fn half() -> u8 {
    50
}
fn yes() -> bool {
    true
}

/// What a look shows, for the page to draw.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scale {
    /// The hues for its sounds, from the lowest to the highest: many by pitch,
    /// else one each for bass, middle and treble.
    pub hues: Vec<u16>,
    /// Its least and most brightness, in percent.
    pub bright: (u8, u8),
}

impl Look {
    /// Its mood's bounds, with what was chosen; safe ones unless that is
    /// switched off.
    fn bounds(&self) -> Bounds {
        let mut b = self.mood.bounds();
        if self.style == Style::Random {
            // It is there to hop, in the calmest mood too.
            (b.turn, b.glide, b.ease) = (b.turn.max(FASTEST.0), b.glide.max(Mood::Party.bounds().glide), b.ease.min(FASTEST.2));
        }
        let most = if self.safe { 4.0f32 } else { 16.0 };
        let times = |v: i8| if v >= 0 { most.powf(f32::from(v.min(100)) / 100.0) } else { 4.0f32.powf(f32::from(v.max(-100)) / 100.0) };
        // Without bounds the strong moods are what they would be.
        let wild = match self.mood {
            _ if self.safe => 1.0,
            Mood::Relaxed => 1.0,
            Mood::Party => 2.0,
            Mood::Rave => 4.0,
        };
        b.turn *= times(self.speed) * wild;
        b.glide *= times(self.fade) * wild;
        b.ease /= times(self.fade) * wild;
        if self.safe {
            (b.turn, b.glide, b.ease) = (b.turn.min(FASTEST.0), b.glide.min(FASTEST.1), b.ease.max(FASTEST.2));
        }
        // The dim end goes less far up, so that the music still shows.
        b.bright = (lifted(b.bright.0, self.bright, 0.7), lifted(b.bright.1, self.bright, 1.0));
        b.rest = lifted(b.rest, self.bright, 0.7);
        let path = match self.colours {
            // All round the wheel.
            Colours::Mood if self.style == Style::Random => [0.0, 162.0, 324.0],
            Colours::Mood => return b,
            Colours::Sunset => [38.0, 8.0, -35.0],
            Colours::Ocean => [170.0, 215.0, 270.0],
            Colours::Rainbow => [0.0, 140.0, 280.0],
            Colours::Own => {
                // From each to the next the short way round.
                let [a, m, t] = self.own.map(|h| (h % 360) as f32);
                let way = |from: f32, to: f32| (to - from + 180.0).rem_euclid(360.0) - 180.0;
                [a, a + way(a, m), a + way(a, m) + way(m, t)]
            }
        };
        // Relaxed's own strength is for its candlelight; a red would be pink.
        Bounds { hues: Hues { path, bands: path }, colour: b.colour.max(800), ..b }
    }
    /// Where a pitch from 0 to 1 stands once shifted; the ends stay.
    fn shifted(&self, pitch: f32) -> f32 {
        let half = 0.5 + 0.35 * f32::from(self.shift.clamp(-100, 100)) / 100.0;
        pitch / ((1.0 / half - 2.0) * (1.0 - pitch) + 1.0)
    }
    /// How many beats a colour stays.
    fn beats(&self) -> f64 {
        let own = match self.mood {
            Mood::Relaxed => 3.0,
            Mood::Party => 1.0,
            Mood::Rave => 0.0,
        };
        // Twice as often for each half of the way up.
        (own - f64::from(self.speed.clamp(-100, 100)) / 50.0).round().clamp(0.0, 5.0).exp2()
    }
    pub fn scale(&self) -> Scale {
        let Bounds { hues, bright, .. } = self.bounds();
        let hues = match self.style {
            Style::Pitch => (0..=48).map(|i| wheel(hues.at(self.shifted(i as f32 / 48.0)))).collect(),
            Style::Bands => hues.bands.map(wheel).to_vec(),
            Style::Random => (0..STAIRS as usize).map(|i| wheel(hues.at(i as f32 / (STAIRS - 1.0)))).collect(),
        };
        let percent = |v: f32| (v / 10.0).round() as u8;
        Scale { hues, bright: (percent(bright.0), percent(bright.1)) }
    }
}

// ---------- listening ----------

/// What the sound is like now; all but the pitch from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Heard {
    /// Nothing to speak of is playing.
    quiet: bool,
    level: f32,
    /// Bass, middle, treble.
    bands: [f32; 3],
    /// How high it lies, in octaves.
    pitch: f32,
    /// None without one.
    beat: Option<Beat>,
}

/// Where a value stands between the least and the most of the last seconds.
struct Range {
    ends: Option<(f32, f32)>,
    /// The least distance between the ends, so a steady sound does not have
    /// its smallest wavering blown up.
    span: f32,
}

impl Range {
    fn new(span: f32) -> Range {
        Range { ends: None, span }
    }
    fn place(&mut self, v: f32) -> f32 {
        let (lo, hi) = self.ends.unwrap_or((v, v));
        // Both ends come in by about half in six seconds.
        let give = (hi - lo) * STEP * 0.12;
        let (lo, hi) = (v.min(lo + give), v.max(hi - give));
        self.ends = Some((lo, hi));
        let short = (self.span - (hi - lo)).max(0.0) / 2.0;
        ((v - lo + short) / (hi - lo + 2.0 * short)).clamp(0.0, 1.0)
    }
}

struct Ear {
    window: VecDeque<f32>,
    hann: Vec<f32>,
    turns: Vec<(f32, f32)>,
    /// Below this loudness it is quiet: a microphone always hears the room.
    hush: f32,
    level: Range,
    bands: [Range; 3],
    beats: Beats,
}

impl Ear {
    fn new(source: Source) -> Ear {
        let circle = |i: usize| 2.0 * std::f32::consts::PI * i as f32 / WINDOW as f32;
        Ear {
            window: std::iter::repeat_n(0.0, WINDOW).collect(),
            hann: (0..WINDOW).map(|i| 0.5 - 0.5 * circle(i).cos()).collect(),
            turns: (0..WINDOW / 2).map(|i| (circle(i).cos(), -circle(i).sin())).collect(),
            hush: match source {
                Source::Computer => 0.0005,
                // A phone's own level for speech recognition: 90 dB in the
                // room is 0.076 (Android's compatibility rules), so this is
                // about 52 dB, a quiet talk.
                Source::Microphone if cfg!(target_os = "android") => 0.001,
                Source::Microphone => 0.004,
            },
            // In decibels.
            level: Range::new(9.0),
            bands: [Range::new(9.0), Range::new(9.0), Range::new(9.0)],
            beats: Beats::new(),
        }
    }

    /// The next [`HOP`] of sound, left and right in turn.
    fn hear(&mut self, sound: &[i16]) -> Heard {
        for lr in sound.chunks_exact(2) {
            self.window.pop_front();
            self.window.push_back((lr[0] as f32 + lr[1] as f32) / 65536.0);
        }
        let loud = (self.window.iter().map(|x| x * x).sum::<f32>() / WINDOW as f32).sqrt();
        if loud < self.hush {
            self.beats.hear(None);
            return Heard { quiet: true, ..Heard::default() };
        }
        let mut wave: Vec<(f32, f32)> = self.window.iter().zip(&self.hann).map(|(x, h)| (x * h, 0.0)).collect();
        fourier(&mut wave, &self.turns);
        let (mut power, mut high, mut all, mut parts) = ([0.0f32; 3], 0.0f32, 0.0f32, [0.0f32; PARTS]);
        for (i, (re, im)) in wave[..WINDOW / 2].iter().enumerate() {
            let hz = i as f32 * RATE as f32 / WINDOW as f32;
            let band = match hz {
                h if h < 30.0 => continue,
                h if h < 250.0 => 0,
                h if h < 2000.0 => 1,
                h if h < 10_000.0 => 2,
                _ => break,
            };
            let p = re * re + im * im;
            power[band] += p;
            if let Some(i) = part_of(hz) {
                parts[i] += p;
            }
            high += hz.log2() * p.sqrt();
            all += p.sqrt();
        }
        let db = |p: f32| 10.0 * (p + 1e-9).log10();
        let [b, m, t] = &mut self.bands;
        Heard {
            quiet: false,
            level: self.level.place(db(loud * loud)),
            bands: [b.place(db(power[0])), m.place(db(power[1])), t.place(db(power[2]))],
            pitch: high / all.max(1e-9),
            beat: self.beats.hear(Some(&parts)),
        }
    }
}

/// The Fourier transform in place, of a power of two of points.
fn fourier(v: &mut [(f32, f32)], turns: &[(f32, f32)]) {
    let n = v.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            v.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        for start in (0..n).step_by(size) {
            for k in 0..size / 2 {
                let (c, s) = turns[k * (n / size)];
                let (a, b) = (v[start + k], v[start + k + size / 2]);
                let t = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                v[start + k] = (a.0 + t.0, a.1 + t.1);
                v[start + k + size / 2] = (a.0 - t.0, a.1 - t.1);
            }
        }
        size *= 2;
    }
}

// ---------- what the lights do ----------

/// Where a pitch stands among those of the last while: 0.5 with half of them
/// below it. Music mostly stays near its own middle; taken so, each colour has
/// its turn, about as long as the others.
struct Standings {
    now: Option<f32>,
    /// One each [`Standings::EACH`] steps.
    past: VecDeque<f32>,
    step: usize,
}

impl Standings {
    const EACH: usize = 5;

    fn new() -> Standings {
        Standings { now: None, past: VecDeque::new(), step: 0 }
    }
    /// The next step's pitch, smoothed over `over` seconds first: only what is
    /// left after that can be seen, so that is what is compared.
    fn place(&mut self, pitch: f32, over: f32) -> f32 {
        let was = self.now.unwrap_or(pitch);
        let v = was + (pitch - was) * (1.0 - (-STEP / over).exp());
        self.now = Some(v);
        if self.step.is_multiple_of(Self::EACH) {
            self.past.push_back(v);
        }
        self.step += 1;
        let keep = ((over * 8.0).clamp(10.0, 90.0) / STEP) as usize / Self::EACH;
        self.past.drain(..self.past.len().saturating_sub(keep));
        let n = self.past.len() as f32;
        let mean = self.past.iter().sum::<f32>() / n;
        let spread = (self.past.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt();
        // A steady sound does not have its smallest wavering blown up.
        let near = (spread * 0.15).max(0.03);
        self.past.iter().map(|x| 0.5 + 0.5 * ((v - x) / near).tanh()).sum::<f32>() / n
    }
}

struct Lamp {
    pitch: Standings,
    hue: f32,
    strength: f32,
    bright: f32,
    /// Where it is heading, itself smoothed, so it eases into each turn.
    to: (f32, f32),
    calm: Calm,
    /// The place among the colours, 0 to 1, it keeps until the music has gone
    /// on by some beats, and which of those it is from.
    kept: Option<(f32, i64)>,
}

/// What the lights rest at while nothing plays: low, in the mood's middle.
fn rest(b: &Bounds) -> (f32, f32) {
    (b.hues.path[1], b.rest)
}

impl Lamp {
    fn new(look: &Look) -> Lamp {
        let b = look.bounds();
        let (hue, bright) = rest(&b);
        Lamp { pitch: Standings::new(), hue, bright, strength: b.colour as f32, to: (hue, bright), calm: Calm::at(bright), kept: None }
    }

    /// The next [`STEP`] seconds, for the light `at` of the `of` in its room.
    fn step(&mut self, h: &Heard, look: &Look, at: usize, of: usize) -> Shade {
        let b = look.bounds();
        let ends = b.hues.ends();
        // The same hue, counted from where the colours now are: from others
        // it goes the short way round.
        let middle = (ends.0 + ends.1) / 2.0;
        let round = if (self.hue - middle).abs() > 181.0 { ((self.hue - middle) / 360.0).round() * 360.0 } else { 0.0 };
        self.hue -= round;
        self.to.0 -= round;
        // Wide colours at a slow mood take a while to go through, so it is
        // the sound over that while that counts.
        let over = b.ease.max((ends.1 - ends.0) / b.turn / 4.0);
        let beat = h.beat.filter(|_| look.beat > 0 && look.style != Style::Random);
        // Which stretch of beats it is, each with its own colour.
        // It stays long enough for a light to get there.
        let least = f64::from((ends.1 - ends.0) / b.turn / 2.0);
        let stretch = beat.map(|t| {
            let mut beats = look.beats();
            while beats * f64::from(t.period) < least && beats < 256.0 {
                beats *= 2.0;
            }
            (t.at / beats).floor() as i64
        });
        let at = at + stretch.filter(|_| of > 1).map_or(0, |s| s.rem_euclid(3) as usize);
        let low_high = if h.quiet || look.style != Style::Pitch { 0.0 } else { self.pitch.place(h.pitch, over) };
        let (mut hue, mut loud, mut ease) = match look.style {
            _ if h.quiet => (0.0, 0.0, b.ease),
            // Smoothed already; the rest rounds the corners, and keeps a slow
            // mood from being pushed on to one end and left there.
            Style::Pitch => (b.hues.at(look.shifted(low_high)), h.level, over / 3.0),
            // One light alone shows whichever stands out.
            Style::Bands if of == 1 => {
                let w = h.bands.map(|v| (v + 0.05).powi(4));
                (w.iter().zip(b.hues.bands).map(|(w, hue)| w * hue).sum::<f32>() / w.iter().sum::<f32>(), h.level, b.ease)
            }
            Style::Bands => (b.hues.bands[at % 3], h.bands[at % 3], b.ease),
            Style::Random => {
                let stair = (h.level * STAIRS).floor().min(STAIRS - 1.0) / (STAIRS - 1.0);
                // Held back it gets to one colour before it takes the next,
                // or it would stay about the middle.
                let stair = self.kept.filter(|k| look.safe && (b.hues.at(k.0) - self.hue).abs() > 3.0).map_or(stair, |k| k.0);
                self.kept = Some((stair, 0));
                (b.hues.at(stair), stair, b.ease)
            }
        };
        match (beat, stretch) {
            (Some(t), Some(now)) if !h.quiet => {
                if look.style == Style::Pitch {
                    // A colour comes on a beat and stays for some; one too
                    // like the last goes on to the other side. The beat put
                    // right a little is still the same.
                    let place = match self.kept {
                        Some((kept, from)) if (from - 1..=from).contains(&now) => (kept, from),
                        Some((kept, _)) if (low_high - kept).abs() < 0.25 => (if kept <= 0.6 { kept + 0.4 } else { kept - 0.4 }, now),
                        _ => (low_high, now),
                    };
                    self.kept = Some(place);
                    hue = b.hues.at(look.shifted(place.0));
                    ease = b.ease;
                }
                // Full on the beat, and down until the next.
                let each = if look.safe && t.period < TOO_NEAR { 2.0 } else { 1.0 };
                let gone = (t.at / each).rem_euclid(1.0) as f32;
                let much = f32::from(look.beat.min(100)) / 100.0;
                loud += ((-3.0 * gone).exp() * (0.5 + 0.5 * h.level) - loud) * much;
            }
            _ if look.style == Style::Random => {}
            _ => self.kept = None,
        }
        let (hue, bright) = if h.quiet { rest(&b) } else { (hue, b.bright.0 + (b.bright.1 - b.bright.0) * loud) };
        let near = |ease: f32| 1.0 - (-STEP / ease).exp();
        self.to.0 += (hue - self.to.0) * if look.style == Style::Random && !h.quiet { 1.0 } else { near(ease) };
        // Up at once, down gently: a beat is seen when it is heard. How fast
        // the light itself goes stays within the bounds below.
        self.to.1 += (bright - self.to.1) * near(if bright > self.to.1 { b.ease * RISE } else { b.ease });
        // The bounds, whatever came before. Coming from other colours a light
        // glides over at Party's pace, never jumps.
        let outside = |v: f32, (lo, hi): (f32, f32)| v < lo - 0.5 || v > hi + 0.5;
        let turn = if outside(self.hue, ends) { b.turn.max(60.0) } else { b.turn };
        let from_red = (self.hue + 180.0).rem_euclid(360.0) - 180.0;
        let turn = match look.safe {
            true if from_red.abs() < RED_NEAR => turn.min(RED_TURN) * STEP,
            // No way between: the next colour is there at once.
            false if look.style == Style::Random => f32::MAX,
            _ => turn * STEP,
        };
        let glide = if outside(self.bright, b.bright) { b.glide.max(300.0) } else { b.glide } * STEP;
        self.hue += (self.to.0 - self.hue).clamp(-turn, turn);
        self.strength += (b.colour as f32 - self.strength).clamp(-300.0 * STEP, 300.0 * STEP);
        let bright = self.bright + (self.to.1 - self.bright).clamp(-glide, glide);
        self.bright = if look.safe { self.calm.let_through(bright) } else { bright };
        if !look.safe {
            self.calm = Calm::at(bright);
        }
        Shade { hue: wheel(self.hue), strength: self.strength.round() as u16, bright: self.bright.round() as u16 }
    }
}

// ---------- all of it ----------

/// One light to take part, and how its room looks.
pub struct Part {
    pub room: String,
    pub look: Look,
    pub light: Place,
}

/// What a light's place in the music holds.
struct Player {
    room: Mutex<(String, Look)>,
    lamp: Mutex<Lamp>,
}

/// The sound on its way from the system to the ear, and how the listening
/// stands. Whoever listens fills it.
#[derive(Default)]
pub struct Sound {
    queue: Mutex<VecDeque<i16>>,
    kept: AtomicBool,
    ended: Mutex<Option<String>>,
}

impl Sound {
    /// More sound: 48000 a second, left and right in turn.
    pub fn push(&self, sound: &[i16]) {
        let mut q = held(&self.queue);
        q.extend(sound);
        // A quarter of a second waiting is old: the lights follow the present.
        let most = RATE / 2;
        if q.len() > most {
            let extra = q.len() - most;
            q.drain(..extra);
        }
    }

    /// Whether the app that plays keeps its sound from others (on a phone).
    pub fn keep(&self, kept: bool) {
        self.kept.store(kept, Ordering::Relaxed);
    }

    /// Nothing more comes, and `why`: the lights then go back.
    pub fn end(&self, why: &str) {
        held(&self.ended).get_or_insert_with(|| why.into());
    }
}

/// A room taking part, and how it looks. The lights in none are "".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Room {
    pub room: String,
    #[serde(flatten)]
    pub look: Look,
}

#[derive(Debug, Clone, Serialize)]
pub struct Doing {
    pub source: Source,
    pub rooms: Vec<Room>,
    pub lights: Vec<(String, Standing)>,
    /// How each answers, once that is known.
    pub answers: Vec<Answer>,
    /// Nothing is playing (or nothing reaches the microphone).
    pub quiet: bool,
    /// The app that plays lets no other hear it (on a phone).
    pub kept: bool,
    /// 0 to 1, for the page's meter.
    pub level: f32,
    /// Beats a minute, when there is a beat.
    pub tempo: Option<u16>,
}

struct Shared {
    source: Source,
    heard: Mutex<Heard>,
    sound: Arc<Sound>,
    /// Why it ended, when nobody here stopped it.
    why: Mutex<Option<String>>,
    stage: Stage<Player>,
}

/// The lights moving with the sound, until [`Music::stop`] or its drop.
pub struct Music {
    shared: Arc<Shared>,
}

/// Whether this computer can do it: so far, one with PipeWire. (A phone's
/// sound comes from its own side of the app, to [`Music::start_with`].)
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    return crate::tv::pw::loads_source();
    #[cfg(not(target_os = "linux"))]
    false
}

/// Listens until what it gives is dropped.
fn listen(source: Source, to: Arc<Sound>) -> Result<Box<dyn Send>, String> {
    #[cfg(target_os = "linux")]
    return crate::tv::pw::VideoStream::sound_heard(source == Source::Computer, move |s| to.push(s)).map(|s| Box::new(s) as Box<dyn Send>);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, to);
        Err("Kagaz cannot listen to the sound on this device yet".into())
    }
}

impl Music {
    pub fn start(parts: Vec<Part>, source: Source, looks: Option<Looks>) -> Result<Music, String> {
        let sound = Arc::new(Sound::default());
        let listening = listen(source, sound.clone())?;
        Music::start_with(parts, source, sound, listening, looks)
    }

    /// With `sound` that someone else fills for as long as `listening` is kept.
    pub fn start_with(parts: Vec<Part>, source: Source, sound: Arc<Sound>, listening: Box<dyn Send>, looks: Option<Looks>) -> Result<Music, String> {
        if parts.is_empty() {
            return Err("choose at least one light".into());
        }
        let shared = Arc::new(Shared { source, heard: Mutex::new(Heard { quiet: true, ..Heard::default() }), sound, why: Mutex::new(None), stage: Stage::new(looks) });
        let music = Music { shared: shared.clone() };
        music.set(parts)?;
        std::thread::Builder::new()
            .name("kagaz-music".into())
            .spawn(move || {
                conduct(&shared);
                drop(listening);
            })
            .map_err(|e| e.to_string())?;
        Ok(music)
    }

    pub fn source(&self) -> Source {
        self.shared.source
    }

    /// Who takes part from now on, and how each room looks: see [`Stage::set`].
    pub fn set(&self, parts: Vec<Part>) -> Result<bool, String> {
        let parts = parts.into_iter().map(|p| {
            let lamp = Mutex::new(Lamp::new(&p.look));
            (p.light, Player { room: Mutex::new((p.room, p.look)), lamp })
        });
        self.shared.stage.set(parts.collect(), |now, new| *held(&now.room) = held(&new.room).clone())
    }

    pub fn doing(&self) -> Doing {
        let h = *held(&self.shared.heard);
        let seats = self.shared.stage.seats();
        let mut rooms: Vec<Room> = Vec::new();
        for s in seats.iter().filter(|s| !s.left() && !s.done()) {
            let (room, look) = held(&s.own.room).clone();
            if !rooms.iter().any(|r| r.room == room) {
                rooms.push(Room { room, look });
            }
        }
        Doing { source: self.shared.source, rooms, lights: self.shared.stage.lights(), answers: self.shared.stage.answers(), quiet: h.quiet, kept: self.shared.sound.kept.load(Ordering::Relaxed), level: h.level, tempo: h.beat.map(|b| (60.0 / b.period).round() as u16) }
    }

    /// Why it ended, when nobody here stopped it.
    pub fn why(&self) -> Option<String> {
        held(&self.shared.why).clone()
    }

    /// See [`Stage`] for these.
    pub fn has(&self, id: &str) -> bool {
        self.shared.stage.has(id)
    }
    pub fn over(&self) -> bool {
        self.shared.stage.over()
    }
    pub fn ended(&self) -> bool {
        self.shared.stage.ended()
    }
    pub fn release(&self, id: &str) {
        self.shared.stage.release(id)
    }
    pub fn stop(&self, wait: Duration) -> Vec<(String, State)> {
        self.shared.stage.stop(wait)
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.stop(Duration::ZERO);
    }
}

/// The look for a light told through its account, every second or two: no beat
/// can be met at that pace, so it only drifts along. Random may hop.
fn from_afar(look: Look) -> Look {
    if look.style == Style::Random { look } else { Look { beat: 0, speed: -100, fade: -100, safe: true, ..look } }
}

/// Turns the sound into shades for the lights until the end.
fn conduct(shared: &Shared) {
    let mut ear = Ear::new(shared.source);
    let mut last = Instant::now();
    loop {
        let Some(seats) = shared.stage.playing() else { return };
        if let Some(why) = held(&shared.sound.ended).clone() {
            *held(&shared.why) = Some(why);
            shared.stage.stop(Duration::ZERO);
            return;
        }
        sleep(Duration::from_millis(10));
        let mut hops = Vec::new();
        {
            let mut q = held(&shared.sound.queue);
            while q.len() >= HOP * 2 {
                hops.push(q.drain(..HOP * 2).collect::<Vec<i16>>());
            }
        }
        let mut now: Vec<Heard> = hops.iter().map(|h| ear.hear(h)).collect();
        if !now.is_empty() {
            last = Instant::now();
        } else if last.elapsed() > Duration::from_millis(500) {
            // The system may send nothing at all while nothing plays.
            now.push(Heard { quiet: true, ..Heard::default() });
            sleep(Duration::from_millis(10));
        }
        // Each light's turn among those of its room.
        let answers = shared.stage.answers();
        let rooms: Vec<(String, Look)> = seats.iter().map(|s: &Arc<Seat<Player>>| {
            let (room, look) = held(&s.own.room).clone();
            (room, if answers.iter().any(|a| a.far && a.id == s.id) { from_afar(look) } else { look })
        }).collect();
        let turn = |i: usize| (rooms[..i].iter().filter(|r| r.0 == rooms[i].0).count(), rooms.iter().filter(|r| r.0 == rooms[i].0).count());
        Stage::in_step(&seats, |own| held(&own.room).0.clone());
        let time = Instant::now();
        // A beat is told of before it comes, by what it takes to be heard here
        // and for the slowest light waited for to show it.
        let slow = answers.iter().filter(|a| !a.late && !a.far).filter_map(|a| a.ms).max().unwrap_or(0);
        let ahead = HEARD_AFTER + f32::from(slow.min(200)) / 1000.0;
        for mut heard in now {
            if let Some(b) = &mut heard.beat {
                b.at += f64::from(ahead / b.period);
            }
            *held(&shared.heard) = heard;
            for (i, seat) in seats.iter().enumerate() {
                let (at, of) = turn(i);
                let shade = held(&seat.own.lamp).step(&heard, &rooms[i].1, at, of);
                seat.tell(time, shade);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::seat::NOTABLE;
    use super::super::wire::{stand_in, Key, Version};
    use super::*;
    use serde_json::{json, Value};
    use std::net::SocketAddr;
    use std::sync::atomic::Ordering;

    const FULL: Look = plain(Style::Pitch, Mood::Rave);
    const fn plain(style: Style, mood: Mood) -> Look {
        Look { style, mood, colours: Colours::Mood, own: [0; 3], shift: 0, bright: 0, beat: 50, speed: 0, fade: 0, safe: true }
    }
    /// Every set of colours, and some of one's own: red among others, one all
    /// round the wheel, one there and back.
    fn sets() -> Vec<Look> {
        let own = [[0, 60, 0], [0, 180, 0], [350, 120, 240], [10, 200, 30], [359, 1, 359]];
        let of = |colours, own| Look { colours, own, ..FULL };
        [Colours::Mood, Colours::Sunset, Colours::Ocean, Colours::Rainbow].map(|c| of(c, [0; 3])).into_iter().chain(own.map(|o| of(Colours::Own, o))).collect()
    }
    /// The hues one after another as a way without breaks at 0 and 360.
    fn way(l: &[Shade]) -> Vec<f32> {
        let mut at = l[0].hue as f32;
        l.iter().map(|s| { at += (s.hue as f32 - at + 180.0).rem_euclid(360.0) - 180.0; at }).collect()
    }
    fn from_red(hue: f32) -> f32 {
        ((hue + 180.0).rem_euclid(360.0) - 180.0).abs()
    }
    /// The most times it comes to red from well away within any one second.
    fn reddenings(l: &[Shade]) -> usize {
        let (mut away, mut came) = (false, Vec::new());
        for (i, s) in l.iter().enumerate() {
            match from_red(s.hue as f32) {
                r if r > RED_NEAR => away = true,
                r if r < 10.0 && std::mem::take(&mut away) => came.push(i),
                _ => {}
            }
        }
        came.iter().map(|a| came.iter().filter(|b| *b >= a && **b < a + (1.0 / STEP) as usize).count()).max().unwrap_or(0)
    }
    /// So many lights of one room.
    struct Show(Vec<Lamp>);
    impl Show {
        fn new(lamps: usize, look: &Look) -> Show {
            Show((0..lamps).map(|_| Lamp::new(look)).collect())
        }
        fn step(&mut self, h: &Heard, look: &Look) -> Vec<Shade> {
            let of = self.0.len();
            self.0.iter_mut().enumerate().map(|(i, l)| l.step(h, look, i, of)).collect()
        }
    }
    const MOODS: [Mood; 3] = [Mood::Relaxed, Mood::Party, Mood::Rave];

    /// A tone, `loud` of 1, as the system gives it, from sample `from` on.
    fn tone(hz: f32, loud: f32, from: usize) -> Vec<i16> {
        (0..HOP).flat_map(|i| [((from + i) as f32 * hz * 2.0 * std::f32::consts::PI / RATE as f32).sin() * loud * 32000.0; 2]).map(|v| v as i16).collect()
    }

    #[test]
    fn each_band_hears_its_own_tone() {
        for (hz, band) in [(80.0, 0), (700.0, 1), (5000.0, 2)] {
            let mut ear = Ear::new(Source::Computer);
            // All three quietly, then one of them loud.
            for i in 0..100 {
                let all: Vec<i16> = [80.0, 700.0, 5000.0].map(|f| tone(f, 0.02, i * HOP)).into_iter().reduce(|a, b| a.iter().zip(b).map(|(x, y)| x + y).collect()).unwrap();
                ear.hear(&all);
            }
            let mut h = Heard::default();
            for i in 100..110 {
                let all: Vec<i16> = [80.0, 700.0, 5000.0].map(|f| tone(f, if f == hz { 0.3 } else { 0.02 }, i * HOP)).into_iter().reduce(|a, b| a.iter().zip(b).map(|(x, y)| x + y).collect()).unwrap();
                h = ear.hear(&all);
            }
            assert!(h.bands[band] > 0.9, "{hz}: {h:?}");
            assert!((0..3).filter(|b| *b != band).all(|b| h.bands[b] < 0.7), "{hz}: {h:?}");
        }
    }

    #[test]
    fn higher_sound_is_a_higher_pitch_and_silence_is_quiet() {
        let mut ear = Ear::new(Source::Computer);
        let mut pitch = |hz: f32| (0..50).map(|i| ear.hear(&tone(hz, 0.2, i * HOP))).last().unwrap().pitch;
        let (low, high) = (pitch(150.0), pitch(3000.0));
        assert!((low - 150f32.log2()).abs() < 0.5 && (high - 3000f32.log2()).abs() < 0.5, "{low} {high}");
        let h = (0..10).map(|_| ear.hear(&[0; HOP * 2])).last().unwrap();
        assert!(h.quiet);
        // The room's own murmur is quiet to a microphone, not to the computer.
        let murmur = |s| (0..10).map(|i| Ear::hear(&mut Ear::new(s), &tone(300.0, 0.003, i * HOP))).last().unwrap().quiet;
        assert!(murmur(Source::Microphone) && !murmur(Source::Computer));
    }

    /// The most a light changes within any one second.
    fn most(l: &[f32]) -> f32 {
        l.windows((1.0 / STEP) as usize + 1).map(|w| w.iter().copied().fold(f32::MIN, f32::max) - w.iter().copied().fold(f32::MAX, f32::min)).fold(0.0, f32::max)
    }
    /// The most times it gets brighter by a tenth within any one second.
    fn brightenings(l: &[Shade]) -> usize {
        let (mut end, mut rising, mut rises) = (l[0].bright, false, Vec::new());
        for (i, s) in l.iter().enumerate() {
            if (rising && s.bright > end) || (!rising && s.bright < end) {
                end = s.bright;
            } else if s.bright.abs_diff(end) > NOTABLE as u16 + 1 {
                (end, rising) = (s.bright, !rising);
                if rising {
                    rises.push(i);
                }
            }
        }
        rises.iter().map(|a| rises.iter().filter(|b| *b >= a && **b < a + (1.0 / STEP) as usize).count()).max().unwrap_or(0)
    }
    /// The worst sound there could be, jumping between nothing and all of it
    /// at every pace, with silences; the look by `look`.
    fn worst(look: impl Fn(usize) -> Look, check: impl Fn(&[Shade])) {
        for every in [1, 2, 3, 5, 8, 13, 17, 25, 50, 100] {
            for lamps in [1, 4] {
                let mut show = Show::new(lamps, &look(0));
                let mut seen: Vec<Vec<Shade>> = vec![Vec::new(); lamps];
                for i in 0..3000 {
                    let v = if i / every % 2 == 0 { 1.0 } else { 0.0 };
                    // And at times a beat, of every tempo.
                    let period = [0.32, 0.5, 0.61, 0.63, 0.99][i / 600];
                    let beat = (i / 150 % 2 == 1).then_some(Beat { at: f64::from(i as f32 * STEP / period), period });
                    let h = Heard { quiet: i / every % 7 == 6, level: v, bands: [v, 1.0 - v, v], pitch: 7.0 + 5.0 * v, beat };
                    for (l, s) in show.step(&h, &look(i)).into_iter().enumerate() {
                        seen[l].push(s);
                    }
                }
                seen.iter().for_each(|l| check(l));
            }
        }
    }

    #[test]
    fn every_mood_keeps_to_its_bounds_whatever_the_sound() {
        std::thread::scope(|t| {
            for mood in MOODS {
                for (set, bright) in sets().into_iter().flat_map(|s| [-100, 0, 100].map(|b| (s, b))) {
                    t.spawn(move || {
                        let of = |i: usize| Look { mood, style: if i / 400 % 2 == 0 { Style::Pitch } else { Style::Bands }, shift: [0, 100, -100][i / 700 % 3], beat: [50, 100, 0][i / 500 % 3], bright, ..set };
                        let (b, told) = (of(0).bounds(), format!("{:?}", of(0)));
                        let (lo, hi) = b.hues.ends();
                        worst(of, |l| {
                            assert!(l.iter().all(|s| (s.hue as f32 - lo + 0.5).rem_euclid(360.0) <= hi - lo + 1.0), "{told}");
                            assert!(l.iter().all(|s| (b.bright.0.floor() as u16..=b.bright.1.ceil() as u16).contains(&s.bright)), "{told}");
                            assert!(most(&way(l)) <= b.turn + 1.0 && most(&l.iter().map(|s| s.bright as f32).collect::<Vec<_>>()) <= b.glide + 1.0, "{told}");
                            assert!(brightenings(l) <= 2 && reddenings(l) <= 2, "{told}: {} {}", brightenings(l), reddenings(l));
                        });
                    });
                }
            }
        });
    }

    #[test]
    fn with_safety_on_no_setting_passes_the_bounds() {
        std::thread::scope(|t| {
            for (mood, style) in MOODS.into_iter().flat_map(|m| [Style::Pitch, Style::Bands, Style::Random].map(|s| (m, s))) {
                for (speed, fade) in [(100, 100), (-100, 100), (100, -100), (-100, -100)] {
                    for colours in [Colours::Mood, Colours::Sunset, Colours::Rainbow] {
                        t.spawn(move || {
                            let of = |i: usize| Look { mood, style, speed, fade, colours, beat: [100, 50, 0][i / 500 % 3], ..FULL };
                            worst(of, |l| {
                                assert!(most(&way(l)) <= FASTEST.0 + 1.0 && most(&l.iter().map(|s| s.bright as f32).collect::<Vec<_>>()) <= FASTEST.1 + 1.0, "{:?}", of(0));
                                assert!(brightenings(l) <= 2 && reddenings(l) <= 2, "{:?}: {} {}", of(0), brightenings(l), reddenings(l));
                            });
                        });
                    }
                }
            }
        });
    }

    #[test]
    fn with_safety_off_it_goes_as_fast_as_the_music() {
        let tune = tune_at(170.0, 30, 8.0);
        let of = |look: Look| {
            let mut show = Show::new(1, &look);
            tune.iter().map(|h| show.step(h, &look)[0]).skip(750).collect::<Vec<_>>()
        };
        let wild = Look { beat: 100, safe: false, ..FULL };
        let (safe, full) = (of(Look { safe: true, ..wild }), of(wild));
        println!("brightenings {} and {}", brightenings(&safe), brightenings(&full));
        assert!(brightenings(&safe) <= 2 && brightenings(&full) >= 3);
        // Back on, it holds from the first moment.
        let mut show = Show::new(1, &wild);
        for h in &tune[..750] {
            show.step(h, &wild);
        }
        let after: Vec<Shade> = tune[750..].iter().map(|h| show.step(h, &Look { safe: true, ..wild })[0]).collect();
        assert!(brightenings(&after) <= 2);
    }

    #[test]
    fn random_hops_through_its_ten_colours_by_loudness() {
        let look = Look { style: Style::Random, safe: false, ..FULL };
        let scale = look.scale().hues;
        assert_eq!((scale.len(), scale[0], scale[9]), (10, 0, 324));
        let mut show = Show::new(3, &look);
        for (i, hue) in scale.iter().enumerate() {
            let h = Heard { level: (i as f32 + 0.5) / 10.0, ..Heard::default() };
            // At once, and all lights the same.
            assert!(show.step(&h, &look).iter().all(|s| s.hue == *hue), "{i}");
        }
        // With a tune it goes all over the place; safe, it still changes.
        let tune = tune(40, 8.0);
        for safe in [true, false] {
            let look = Look { safe, ..look };
            let mut show = Show::new(1, &look);
            let seen: std::collections::BTreeSet<u16> = tune.iter().map(|h| show.step(h, &look)[0].hue / 36).collect();
            assert!(seen.len() >= 5, "{safe} {seen:?}");
        }
    }

    #[test]
    fn the_tempo_is_found_and_the_beat_is_where_the_drum_is() {
        for tempo in [72.0, 90.0, 100.0, 120.0, 128.0, 140.0, 174.0f32] {
            let heard = tune_at(tempo, 30, 8.0);
            let (mut found, mut off) = (0, Vec::new());
            for (i, h) in heard.iter().enumerate().skip(500) {
                let Some(b) = h.beat else { continue };
                let times = tempo * b.period / 60.0;
                // Its tempo, or half or twice: people differ about that too.
                if [0.5, 1.0, 2.0].iter().any(|x| (times / x - 1.0).abs() < 0.04) {
                    found += 1;
                }
                // Whole just when a drum is heard; at twice the tempo also
                // half way between two.
                let each = if times < 0.75 { 30.0 / tempo } else { 60.0 / tempo };
                let now = i as f32 * STEP / each;
                if (b.at.rem_euclid(1.0) as f32) < STEP / b.period {
                    off.push((now - now.round()).abs() * each);
                }
            }
            let of = (heard.len() - 500) as f32;
            let late = off.iter().sum::<f32>() / off.len().max(1) as f32;
            println!("{tempo}: known {:.0}% of the time, {:?}, off by {:.0} ms", found as f32 / of * 100.0, heard.last().unwrap().beat.map(|b| 60.0 / b.period), late * 1000.0);
            assert!(found as f32 > of * 0.9, "{tempo}");
            assert!(late < 0.06, "{tempo}: {late}");
        }
    }

    #[test]
    fn without_a_beat_none_is_made_up() {
        let mut noise = 1u32;
        let mut hiss = || { noise = noise.wrapping_mul(1664525).wrapping_add(1013904223); ((noise >> 16) as i16) / 8 };
        for which in ["held", "noise"] {
            let mut ear = Ear::new(Source::Computer);
            let n = (0..1000).filter(|i| {
                let sound = if which == "held" { tone(330.0, 0.3, i * HOP) } else { (0..HOP * 2).map(|_| hiss()).collect() };
                ear.hear(&sound).beat.is_some()
            }).count();
            println!("{which}: {n} of 1000");
            assert!(n < 100, "{which} {n}");
        }
    }

    #[test]
    fn a_light_is_brightest_on_the_beat_and_changes_colour_there() {
        let heard = tune_at(90.0, 40, 8.0);
        for (mood, speed) in [(Mood::Party, 0), (Mood::Rave, 0), (Mood::Relaxed, 100)] {
            let look = Look { mood, speed, beat: 100, ..FULL };
            let (mut show, mut up, mut down, mut colours) = (Show::new(1, &look), 0.0, 0.0, 0);
            let mut kept = None;
            for h in &heard[1000..] {
                let s = show.step(h, &look)[0];
                let Some(b) = h.beat else { continue };
                let gone = b.at.rem_euclid(1.0);
                if (0.1..0.4).contains(&gone) { up += f32::from(s.bright) } else if (0.65..0.95).contains(&gone) { down += f32::from(s.bright) }
                if kept != show.0[0].kept {
                    kept = show.0[0].kept;
                    colours += 1;
                    assert!(gone < 0.1 || colours == 1, "{mood:?} {gone}");
                }
            }
            println!("{mood:?}: on {up:.0}, off {down:.0}, {colours} colours");
            // Relaxed is too gentle to pulse.
            assert!((up > down * 1.02 || mood == Mood::Relaxed) && colours >= 5, "{mood:?}");
        }
        // Faster is more often.
        let beats = |speed| Look { mood: Mood::Party, speed, ..FULL }.beats();
        assert_eq!([-100, -50, 0, 50, 100].map(beats), [8.0, 4.0, 2.0, 1.0, 1.0]);
    }

    #[test]
    fn changing_the_mood_or_the_colours_glides() {
        let sets = sets();
        for every in [30, 77, 200, 500] {
            worst(|i| Look { mood: MOODS[i / every % 3], bright: [0, 100, -100, 60][i / every % 4], ..sets[i / every % sets.len()] }, |l| {
                assert!(way(l).windows(2).all(|w| (w[0] - w[1]).abs() <= 5.0));
                assert!(l.windows(2).all(|w| w[0].bright.abs_diff(w[1].bright) <= 33 && w[0].strength.abs_diff(w[1].strength) <= 7));
                assert!(brightenings(l) <= 2 && reddenings(l) <= 2);
            });
        }
    }

    /// A made-up tune: a drum on each beat, a cymbal between, a melody and a
    /// chord, in parts of so many seconds by turns low and high.
    fn tune(seconds: usize, part: f32) -> Vec<Heard> {
        tune_at(120.0, seconds, part)
    }
    fn tune_at(tempo: f32, seconds: usize, part: f32) -> Vec<Heard> {
        let each = 60.0 / tempo;
        let mut ear = Ear::new(Source::Computer);
        let notes = [220.0, 262.0, 330.0, 440.0, 392.0, 330.0, 294.0, 523.0f32];
        let mut noise = 1u32;
        (0..seconds * 50).map(|hop| {
            let sound: Vec<i16> = (0..HOP).flat_map(|i| {
                let t = (hop * HOP + i) as f32 / RATE as f32;
                let (beat, off) = (t % each, (t + each / 2.0) % each);
                let wave = |hz: f32| (t * hz * 2.0 * std::f32::consts::PI).sin();
                noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                let hiss = (noise >> 16) as f32 / 32768.0 - 1.0;
                let note = notes[(t / each) as usize * 5 % 8] * if t % (2.0 * part) > part { 2.0 } else { 1.0 };
                let v = 0.4 * wave(60.0) * (-beat * 12.0).exp() + 0.1 * hiss * (-off * 25.0).exp() + 0.12 * (wave(note) + 0.5 * wave(note * 2.0) + 0.3 * wave(note * 3.0)) + 0.05 * (wave(110.0) + wave(165.0));
                [(v * 30000.0) as i16; 2]
            }).collect();
            ear.hear(&sound)
        }).collect()
    }

    #[test]
    fn a_tune_shows_all_the_colours() {
        let (quick, slow) = (tune(150, 8.0), tune(200, 25.0));
        for (mood, colours) in MOODS.into_iter().flat_map(|m| [(m, Colours::Mood), (m, Colours::Sunset), (m, Colours::Rainbow)]) {
            let look = Look { mood, colours, ..FULL };
            let of = |look: Look| {
                let mut lamp = Lamp::new(&look);
                let (lo, hi) = look.bounds().hues.ends();
                let tune = if (mood, colours) == (Mood::Relaxed, Colours::Rainbow) { &slow } else { &quick };
                let mut thirds = [0.0f32; 3];
                // Once it knows the tune.
                for (i, h) in tune.iter().enumerate() {
                    lamp.step(h, &look, 0, 1);
                    if i >= 2500 {
                        thirds[(((lamp.hue - lo) / (hi - lo) * 3.0) as usize).min(2)] += 1.0 / (tune.len() - 2500) as f32;
                    }
                }
                if look.bounds().hues.path[0] > look.bounds().hues.path[2] { thirds.reverse() }
                thirds
            };
            let plain = of(look);
            println!("{mood:?} {colours:?}: {plain:.2?}, low {:.2?}, high {:.2?}", of(Look { shift: -100, ..look }), of(Look { shift: 100, ..look }));
            // At six degrees a second Relaxed gets about half round the wheel
            // in one part of a tune: it is only not to stay in one place.
            if (mood, colours) == (Mood::Relaxed, Colours::Rainbow) {
                assert!(plain.iter().all(|t| *t < 0.7), "{look:?} {plain:?}");
            } else {
                assert!(plain.iter().all(|t| *t > 0.1), "{look:?} {plain:?}");
            }
            assert!(of(Look { shift: -100, ..look })[0] > plain[0] + 0.1 && of(Look { shift: 100, ..look })[2] > plain[2] + 0.1, "{look:?}");
        }
    }

    #[test]
    fn brighter_is_brighter_in_every_mood_and_dimmer_dimmer() {
        let of = |mood, bright| Look { mood, bright, ..FULL };
        assert_eq!(MOODS.map(|m| of(m, 0).scale().bright), [(35, 60), (30, 80), (15, 100)]);
        assert_eq!(MOODS.map(|m| of(m, 100).scale().bright), [(81, 100), (79, 100), (75, 100)]);
        for mood in MOODS {
            for w in [-100, -50, -1, 0, 1, 50, 100].windows(2) {
                let (a, b) = (of(mood, w[0]).bounds(), of(mood, w[1]).bounds());
                assert!(a.bright.0 < b.bright.0 && a.bright.1 <= b.bright.1 && a.rest < b.rest, "{mood:?} {w:?}");
                assert!(b.bright.0 < b.rest && b.rest < b.bright.1 && a.glide == b.glide, "{mood:?} {w:?}");
            }
        }
        // Turned up while it goes on, the lights glide there and stay.
        let mut show = Show::new(1, &of(Mood::Party, 0));
        let loud = Heard { level: 1.0, ..Heard::default() };
        let at = |show: &mut Show, bright| (0..300).map(|_| show.step(&loud, &of(Mood::Party, bright))[0].bright).last().unwrap();
        assert!(at(&mut show, 0) <= 800 && at(&mut show, 100) >= 990 && at(&mut show, -100) <= 201);
    }

    #[test]
    fn the_scale_goes_from_low_to_high() {
        let look = |colours, own, style| Look { colours, own, style, ..FULL };
        let ends = |l: Look| { let s = l.scale().hues; (s[0], s[24], s[48]) };
        assert_eq!(ends(look(Colours::Rainbow, [0; 3], Style::Pitch)), (0, 140, 280));
        assert_eq!(ends(look(Colours::Sunset, [0; 3], Style::Pitch)), (38, 8, 325));
        // From blue to red the short way, past violet.
        let own = look(Colours::Own, [240, 0, 60], Style::Pitch);
        assert_eq!((ends(own), own.scale().hues[12]), ((240, 0, 60), 300));
        assert_eq!(look(Colours::Own, [240, 0, 60], Style::Bands).scale().hues, [240, 0, 60]);
        let (low, high) = (Look { shift: -100, ..own }, Look { shift: 100, ..own });
        assert_eq!((ends(low).0, ends(low).2, ends(high).0, ends(high).2), (240, 60, 240, 60));
        assert!(ends(low).1 < 300 && ends(high).1 > 30 && ends(high).1 < 60);
        // What was kept before there were colours to choose still does.
        let old: Look = serde_json::from_str(r#"{"style":"pitch","mood":"rave"}"#).unwrap();
        assert_eq!(old, FULL);
    }

    #[test]
    fn the_moods_grow_from_calm_to_strong() {
        let b = MOODS.map(Mood::bounds);
        for w in b.windows(2) {
            assert!(w[0].turn < w[1].turn && w[0].glide < w[1].glide && w[0].colour < w[1].colour && w[0].ease > w[1].ease);
            assert!(w[0].bright.1 - w[0].bright.0 < w[1].bright.1 - w[1].bright.0);
        }
        // Relaxed's own are warm all through.
        assert!(b[0].hues.ends().0 >= 20.0 && b[0].hues.ends().1 <= 50.0);
    }

    /// How long after the sound jumps a light has visibly moved (5% of full),
    /// and how far it goes along with a beat twice a second.
    fn answer(look: &Look) -> (f32, f32) {
        let at = |v: f32| Heard { quiet: false, level: v, bands: [v; 3], pitch: 7.0 + v, beat: None };
        let mut show = Show::new(1, look);
        let low = (0..1000).map(|_| show.step(&at(0.0), look)[0]).last().unwrap().bright;
        let soon = (0..500).position(|_| show.step(&at(1.0), look)[0].bright >= low + 50).unwrap();
        let mut show = Show::new(1, look);
        let beat: Vec<u16> = (0..2000).map(|i| show.step(&at((-((i % 25) as f32) * STEP * 8.0).exp()), look)[0].bright).skip(1000).collect();
        let swing: Vec<f32> = beat.chunks(50).map(|c| (c.iter().max().unwrap() - c.iter().min().unwrap()) as f32).collect();
        (soon as f32 * STEP, swing.iter().sum::<f32>() / swing.len() as f32)
    }
    #[test]
    fn a_beat_is_seen_when_it_is_heard() {
        for (mood, by, far) in [(Mood::Relaxed, 1.0, 12.0), (Mood::Party, 0.15, 100.0), (Mood::Rave, 0.05, 200.0)] {
            let (soon, swing) = answer(&plain(Style::Pitch, mood));
            println!("{mood:?}: after {soon:.2} s, {swing:.0} of 1000 with the beat");
            assert!(soon <= by && swing >= far, "{mood:?} {soon} {swing}");
        }
    }

    #[test]
    fn it_moves_with_the_sound_and_rests_without() {
        for mood in MOODS {
            let (b, look) = (mood.bounds(), plain(Style::Bands, mood));
            let mut show = Show::new(3, &look);
            let bass = Heard { quiet: false, level: 1.0, bands: [1.0, 0.0, 0.0], pitch: 1.0, beat: None };
            let s = (0..1000).map(|_| show.step(&bass, &look)).last().unwrap();
            assert!(s[0].bright as f32 > b.bright.1 - 3.0 && (s[1].bright as f32) < b.bright.0 + 3.0, "{s:?}");
            assert!(s.iter().zip(b.hues.bands).all(|(s, h)| (s.hue as f32 - h).abs() <= 1.0), "{s:?}");
            let s = (0..1500).map(|_| show.step(&Heard { quiet: true, ..Heard::default() }, &look)).last().unwrap();
            assert!(s.iter().all(|s| (s.hue as f32 - rest(&b).0).abs() <= 1.0 && s.bright.abs_diff(380) <= 1), "{s:?}");
        }
    }

    const KEY: Key = *b"0123456789abcdef";

    fn part(id: &str, at: SocketAddr, version: &str) -> Part {
        Part { room: String::new(), look: FULL, light: Place { id: id.into(), address: at.to_string(), version: version.into(), key: KEY, far: None } }
    }
    /// Music of pretend sound: a tone that comes and goes.
    fn play(parts: Vec<Part>) -> Music {
        play_to(parts, Arc::default())
    }
    fn play_to(parts: Vec<Part>, sound: Arc<Sound>) -> Music {
        let q = sound.clone();
        std::thread::spawn(move || {
            for i in 0..500 {
                q.push(&tone(if i / 20 % 2 == 0 { 100.0 } else { 3000.0 }, 0.4, i * HOP));
                sleep(Duration::from_millis(20));
            }
        });
        Music::start_with(parts, Source::Computer, sound, Box::new(()), None).unwrap()
    }

    #[test]
    fn when_the_sound_is_taken_away_it_says_why_and_the_lights_go_back() {
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let b = stand_in::bulb(Version::V35, KEY, white.clone());
        let sound = Arc::new(Sound::default());
        let m = play_to(vec![part("a", b.at, "3.5")], sound.clone());
        sound.keep(true);
        for _ in 0..50 {
            sleep(Duration::from_millis(50));
            if b.points.lock().unwrap()["21"] == json!("colour") {
                break;
            }
        }
        assert_eq!(b.points.lock().unwrap()["21"], json!("colour"));
        assert!(m.doing().kept && m.why().is_none());
        sound.end("no longer shared");
        sound.end("something later");
        for _ in 0..100 {
            sleep(Duration::from_millis(50));
            if m.over() {
                break;
            }
        }
        assert_eq!((m.over(), m.ended(), m.why().as_deref()), (true, true, Some("no longer shared")));
        assert_eq!(Value::Object(b.points.lock().unwrap().clone()), white);
    }
    #[test]
    fn old_sound_is_left_out() {
        let sound = Sound::default();
        for i in 0..100 {
            sound.push(&[i; HOP * 2]);
        }
        let q = held(&sound.queue);
        assert_eq!((q.len(), q.back()), (RATE / 2, Some(&99)));
    }

    #[test]
    fn lights_follow_and_are_put_back_as_they_were() {
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let blue = json!({ "20": true, "21": "colour", "22": 505, "23": 400, "24": "00f003e801f4" });
        let off = json!({ "20": false, "21": "white", "22": 100, "23": 0, "24": "000003e803e8" });
        let plain = json!({ "20": true, "21": "white", "22": 505 });
        let bulbs: Vec<_> = [(Version::V33, &white), (Version::V34, &blue), (Version::V35, &off), (Version::V35, &plain)].map(|(v, p)| stand_in::bulb(v, KEY, p.clone())).into();
        let m = play(bulbs.iter().zip(["3.3", "3.4", "3.5", "3.5"]).enumerate().map(|(i, (b, v))| part(&i.to_string(), b.at, v)).collect());
        let mut colours = std::collections::BTreeSet::new();
        for _ in 0..30 {
            sleep(Duration::from_millis(100));
            colours.insert(bulbs[0].points.lock().unwrap()["24"].to_string());
        }
        for b in &bulbs[..3] {
            let p = b.points.lock().unwrap().clone();
            assert_eq!((&p["20"], &p["21"]), (&json!(true), &json!("colour")));
        }
        assert!(colours.len() > 4, "it moved: {}", colours.len());
        let orders = bulbs[0].told.lock().unwrap().len();
        println!("{orders} orders in 3 s");
        assert!(orders > 18, "one that answers at once is told more than five times a second: {orders}");
        let d = m.doing();
        assert_eq!(d.lights.iter().map(|l| l.1).collect::<Vec<_>>(), [Standing::Playing, Standing::Playing, Standing::Playing, Standing::Plain]);
        assert!(!d.quiet);
        // One is taken out, and back as it was; the others go on.
        m.release("1");
        assert!(!m.has("1") && m.has("0") && !m.has("3") && !m.over());
        assert_eq!(Value::Object(bulbs[1].points.lock().unwrap().clone()), blue);
        let after = m.stop(Duration::from_secs(5));
        assert_eq!(after.len(), 3);
        assert!(m.over());
        // The one that was off never showed its white on the way.
        let told = bulbs[2].told.lock().unwrap();
        assert!(told.iter().any(|p| p.get("21") == Some(&json!("white"))));
        assert!(told.iter().filter(|p| p.get("21") != Some(&json!("colour")) && p.contains_key("21")).all(|p| p.get("20") == Some(&json!(false))));
        drop(told);
        for (b, was) in bulbs.iter().zip([&white, &blue, &off, &plain]) {
            let p = b.points.lock().unwrap();
            for k in ["20", "21", "22", "23", "24"] {
                assert_eq!(p.get(k), was.get(k), "{k}");
            }
        }
    }

    #[test]
    fn each_room_keeps_its_own_mood_and_comes_and_goes_alone() {
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let bulbs: Vec<_> = (0..3).map(|_| stand_in::bulb(Version::V33, KEY, white.clone())).collect();
        // Bulbs 0 and 1 in the hall, 2 in the bedroom.
        let parts = |rooms: &[(&str, Mood)]| -> Vec<Part> {
            rooms.iter().flat_map(|(room, mood)| {
                let of = if *room == "Hall" { 0..2 } else { 2..3 };
                bulbs[of.clone()].iter().zip(of).map(|(b, i)| Part { room: room.to_string(), look: plain(Style::Pitch, *mood), ..part(&i.to_string(), b.at, "3.3") }).collect::<Vec<_>>()
            }).collect()
        };
        let hue = |i: usize| {
            let p = bulbs[i].points.lock().unwrap();
            (p["21"] == "colour").then(|| u16::from_str_radix(&p["24"].as_str().unwrap()[..4], 16).unwrap())
        };
        let warm = |i: usize| hue(i).is_some_and(|h| (24..=46).contains(&h));
        let cold = |i: usize| hue(i).is_some_and(|h| (170..=315).contains(&h));
        let soon = |what: &str, f: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            while !f() {
                assert!(Instant::now() < end, "{what}");
                sleep(Duration::from_millis(30));
            }
        };
        let m = play(parts(&[("Hall", Mood::Party), ("Bedroom", Mood::Relaxed)]));
        soon("a mood each", &|| cold(0) && cold(1) && warm(2));
        assert_eq!(m.doing().rooms.iter().map(|r| (r.room.as_str(), r.look.mood)).collect::<Vec<_>>(), [("Hall", Mood::Party), ("Bedroom", Mood::Relaxed)]);
        // The hall is switched off: it is as it was, the bedroom goes on.
        assert!(m.set(parts(&[("Bedroom", Mood::Relaxed)])).unwrap());
        soon("the hall back", &|| (0..2).all(|i| Value::Object(bulbs[i].points.lock().unwrap().clone()) == white));
        assert!(warm(2) && m.doing().rooms.len() == 1);
        // And on again, at once, in another mood.
        assert!(m.set(parts(&[("Hall", Mood::Relaxed), ("Bedroom", Mood::Party)])).unwrap());
        soon("the other way round", &|| warm(0) && warm(1) && cold(2));
        // One switched off by someone is not switched on by a change of mood.
        bulbs[0].points.lock().unwrap().insert("20".into(), json!(false));
        soon("it left", &|| !m.has("0"));
        assert!(m.set(parts(&[("Hall", Mood::Party), ("Bedroom", Mood::Party)])).unwrap());
        soon("the hall's other", &|| cold(1));
        assert_eq!(bulbs[0].points.lock().unwrap()["20"], false);
        assert_eq!(m.stop(Duration::from_secs(5)).len(), 2);
        for b in &bulbs[1..] {
            assert_eq!(Value::Object(b.points.lock().unwrap().clone()), white);
        }
        assert!(m.over() && m.ended());
    }

    #[test]
    fn a_light_out_of_reach_at_the_end_is_put_back_once_it_answers() {
        for was in [json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "00f003e802c7" }), json!({ "20": false, "21": "scene", "22": 505, "23": 400, "24": "00f003e802c7", "25": "000e0d0000000000000000c80000" })] {
            let b = stand_in::bulb(Version::V35, KEY, was.clone());
            let m = play(vec![part("a", b.at, "3.5")]);
            let end = Instant::now() + Duration::from_secs(5);
            while b.points.lock().unwrap()["21"] != "colour" && Instant::now() < end {
                sleep(Duration::from_millis(20));
            }
            // Its Wi-Fi drops every connection, half way through too.
            b.weak.store(9, Ordering::Relaxed);
            m.stop(Duration::from_millis(100));
            assert!(m.has("a") && m.ended());
            let end = Instant::now() + Duration::from_secs(25);
            while !m.over() && Instant::now() < end {
                sleep(Duration::from_millis(50));
            }
            assert!(m.over());
            assert_eq!(Value::Object(b.points.lock().unwrap().clone()), was);
        }
    }

    #[test]
    fn a_light_switched_off_elsewhere_stays_off() {
        let b = stand_in::bulb(Version::V35, KEY, json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" }));
        let m = play(vec![part("a", b.at, "3.5")]);
        sleep(Duration::from_millis(800));
        assert!(m.has("a"));
        b.points.lock().unwrap().insert("20".into(), json!(false));
        let end = Instant::now() + Duration::from_secs(6);
        while !m.over() && Instant::now() < end {
            sleep(Duration::from_millis(50));
        }
        assert!(m.over());
        assert_eq!(b.points.lock().unwrap()["20"], false);
    }

    /// The real sound of this computer: a tone far too soft to hear comes
    /// in from what the default output plays, by itself. By hand:
    /// `cargo test -p kagaz-core music -- --ignored`.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn this_computers_own_sound_is_heard() {
        let most = Arc::new(std::sync::atomic::AtomicI32::new(0));
        let m = most.clone();
        let _s = crate::tv::pw::VideoStream::sound_heard(true, move |s| {
            m.fetch_max(s.iter().map(|v| (*v as i32).abs()).max().unwrap_or(0), Ordering::Relaxed);
        })
        .unwrap();
        sleep(Duration::from_millis(700));
        assert_eq!(most.swap(0, Ordering::Relaxed), 0, "something else is playing: try when it is not");
        let mut p = std::process::Command::new("pw-cat").args(["-p", "--raw", "--rate", "48000", "--channels", "2", "--format", "s16", "-"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let sound: Vec<u8> = (0..75).flat_map(|i| tone(440.0, 0.002, i * HOP)).flat_map(i16::to_le_bytes).collect();
        std::io::Write::write_all(p.stdin.as_mut().unwrap(), &sound).unwrap();
        drop(p.stdin.take());
        let _ = p.wait();
        let most = most.load(Ordering::Relaxed);
        assert!((40..=80).contains(&most), "{most}");
    }
}

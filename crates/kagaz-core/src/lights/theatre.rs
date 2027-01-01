//! Theatre: lights that take on the colours of a film while it plays. The
//! pictures are only looked at, a hundred pixels wide: nothing of them is kept
//! or sent. It runs from when the person starts it to when they stop it, and
//! each light is then put back as it was.
//!
//! Three parts. [`Pictures`] is where they come from: this computer's screen
//! ([`screen`]), and anything else that can give small pictures. [`Eye`] finds
//! in one the colour that stands out and how light it is, for the whole of it
//! and for each side. [`Lamp`] goes there: it crosses over through paler
//! colours, as one picture fades into the next, instead of round the colour
//! wheel, which would show colours that are not in the film.
//!
//! Films flash. What [`music`](super::music) says of seizures holds here too:
//! no light brightens more than twice a second or comes to a strong red more
//! than twice, whatever the pictures do. The bounds are applied last of all, in
//! [`Lamp::step`].

use super::looks::Looks;
use super::seat::{held, Answer, lifted, wheel, Calm, Place, Shade, Stage, Standing, RED_NEAR, STEP};
use super::State;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The size pictures are looked at in.
pub const WIDTH: usize = 96;
pub const HEIGHT: usize = 54;
/// Between two pictures looked at.
const LOOK: Duration = Duration::from_millis(100);
/// A picture that has stood still so long is a film paused.
const PAUSED: Duration = Duration::from_secs(6);
/// One black for so long is more likely one Kagaz is not allowed to see.
const BLACK: Duration = Duration::from_secs(12);
/// The most its colour goes near a strong red, of 1000 a second.
const RED_PACE: f32 = 700.0;

/// How the lights feel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Feel {
    /// Pale and slow, at the edge of what one notices.
    Subtle,
    /// The film's colours in full, close behind it.
    Vivid,
}

/// Which part of the picture a light shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Whole,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub feel: Feel,
    /// Dimmer (to -100) or brighter (to 100) than it is by itself.
    #[serde(default)]
    pub bright: i8,
}

/// What a look keeps to, all of 1000.
struct Bounds {
    colour: f32,
    /// For a black picture and for a bright one.
    bright: (f32, f32),
    /// The most its colour and its brightness change a second.
    pace: f32,
    glide: f32,
    /// How long it takes to follow a change, in seconds.
    ease: f32,
}

impl Look {
    fn bounds(&self) -> Bounds {
        let b = match self.feel {
            Feel::Subtle => Bounds { colour: 600.0, bright: (80.0, 450.0), pace: 500.0, glide: 250.0, ease: 0.8 },
            Feel::Vivid => Bounds { colour: 1000.0, bright: (50.0, 800.0), pace: 1800.0, glide: 800.0, ease: 0.25 },
        };
        // Dark scenes stay darker than bright ones.
        Bounds { bright: (lifted(b.bright.0, self.bright, 0.35), lifted(b.bright.1, self.bright, 1.0)), ..b }
    }
    /// Its least and most brightness, in percent.
    pub fn range(&self) -> (u8, u8) {
        let (lo, hi) = self.bounds().bright;
        ((lo / 10.0).round() as u8, (hi / 10.0).round() as u8)
    }
}

// ---------- looking ----------

/// The colour that stands out in a part of a picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Tint {
    /// In degrees.
    pub hue: f32,
    /// How much of a colour it is, 0 (grey) to 1.
    pub strength: f32,
    /// How light the part is as a whole, 0 to 1.
    pub light: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Tints {
    pub whole: Tint,
    pub left: Tint,
    pub right: Tint,
}

impl Tints {
    fn of(&self, side: Side) -> Tint {
        match side {
            Side::Whole => self.whole,
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }
}

/// What a picture is like next to the last one.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    tints: Tints,
    /// Another than the last.
    moved: bool,
    black: bool,
}

const BINS: usize = 36;

#[derive(Default)]
struct Eye {
    last: Vec<u8>,
    tints: Tints,
    /// The black bars, above and below and at the sides, and those that would
    /// be next, for how many pictures now.
    bars: (usize, usize),
    next: ((usize, usize), u32),
}

impl Eye {
    /// Looks at a picture, [`WIDTH`] by [`HEIGHT`], four bytes a pixel: red,
    /// green, blue and one unused.
    fn see(&mut self, rgba: &[u8]) -> Seen {
        let light = |p: &[u8]| (54 * p[0] as u32 + 183 * p[1] as u32 + 19 * p[2] as u32) / 256;
        let greys: Vec<u8> = rgba.chunks_exact(4).map(|p| light(p) as u8).collect();
        // A cursor or a clock that changes is not a film going on.
        let moved = self.last.len() != greys.len() || {
            let by: u32 = greys.iter().zip(&self.last).map(|(a, b)| a.abs_diff(*b) as u32).sum();
            by as f32 / greys.len() as f32 > 0.4
        };
        let black = greys.iter().all(|g| *g < 6);
        self.last = greys;
        if !black {
            self.find_bars(rgba);
        }
        let (above, beside) = self.bars;
        let (rows, wide) = (above..HEIGHT - above, WIDTH - 2 * beside);
        // The sides overlap a little in the middle.
        let part = |from: f32, to: f32| beside + (wide as f32 * from) as usize..beside + (wide as f32 * to) as usize;
        let was = self.tints;
        self.tints = Tints {
            whole: stands_out(rgba, rows.clone(), part(0.0, 1.0), was.whole),
            left: stands_out(rgba, rows.clone(), part(0.0, 0.55), was.left),
            right: stands_out(rgba, rows, part(0.45, 1.0), was.right),
        };
        Seen { tints: self.tints, moved, black }
    }

    /// The bars a film of another shape leaves: black, and the same on both
    /// sides. Subtitles in one do not hide it.
    fn find_bars(&mut self, rgba: &[u8]) {
        let lit = |x: usize, y: usize| rgba[(y * WIDTH + x) * 4..][..3].iter().any(|c| *c > 16);
        let row = |y: usize| (0..WIDTH).filter(|x| lit(*x, y)).count() * 8 < WIDTH;
        let col = |x: usize| (0..HEIGHT).filter(|y| lit(x, *y)).count() * 8 < HEIGHT;
        let above = (0..HEIGHT / 4).take_while(|i| row(*i) && row(HEIGHT - 1 - i)).count();
        let beside = (0..WIDTH / 4).take_while(|i| col(*i) && col(WIDTH - 1 - i)).count();
        let bars = (above, beside);
        // A picture where there was a bar: it is none. A new one has to stay
        // for three seconds, as a dark scene can look like it.
        self.bars = (self.bars.0.min(above), self.bars.1.min(beside));
        self.next = if self.next.0 == bars { (bars, self.next.1 + 1) } else { (bars, 1) };
        if self.next.1 >= 30 {
            self.bars = bars;
        }
    }
}

/// The colour of a part that stands out: not the average, which for most films
/// is a brown, but the hue with the most vivid and light pixels. Greys, skin and
/// shadows count little. Of two much the same it stays with the one before.
fn stands_out(rgba: &[u8], rows: std::ops::Range<usize>, cols: std::ops::Range<usize>, before: Tint) -> Tint {
    // For each hue, how much of it there is, its middle as a direction, and how
    // far from grey it is.
    let mut bins = [[0.0f32; 4]; BINS];
    let (mut light, mut n) = (0.0f32, 0.0f32);
    for y in rows {
        for x in cols.clone() {
            let p = &rgba[(y * WIDTH + x) * 4..][..3];
            let [r, g, b] = [p[0], p[1], p[2]].map(|c| c as f32 / 255.0);
            light += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            n += 1.0;
            let (most, least) = (r.max(g).max(b), r.min(g).min(b));
            let chroma = most - least;
            if most < 0.08 || chroma < 0.02 {
                continue;
            }
            let hue = 60.0 * if most == r { ((g - b) / chroma).rem_euclid(6.0) } else if most == g { (b - r) / chroma + 2.0 } else { (r - g) / chroma + 4.0 };
            let pure = chroma / most;
            let vivid = pure * pure * most;
            let bin = &mut bins[(hue / 360.0 * BINS as f32) as usize % BINS];
            for (b, v) in bin.iter_mut().zip([1.0, hue.to_radians().cos(), hue.to_radians().sin(), pure]) {
                *b += vivid * v;
            }
        }
    }
    let n = n.max(1.0);
    // With their neighbours, as no colour keeps to a bin.
    let around = |i: usize| (0..5).map(|k| bins[(i + BINS + k - 2) % BINS]).fold([0.0f32; 4], |a, b| std::array::from_fn(|n| a[n] + b[n]));
    let keeps = |i: usize| {
        let middle = (i as f32 + 0.5) * 360.0 / BINS as f32;
        if before.strength > 0.1 && apart(middle, before.hue) < 25.0 { 1.3 } else { 1.0 }
    };
    let best = (0..BINS).map(|i| (around(i), keeps(i))).max_by(|a, b| (a.0[0] * a.1).total_cmp(&(b.0[0] * b.1)));
    let ([much, x, y, pure], _) = best.expect("there are bins");
    // Half a film's light parts are at a quarter of white and below.
    let light = (light / n / 0.5).min(1.0).powf(0.8);
    if much <= 0.0 {
        return Tint { hue: before.hue, strength: 0.0, light };
    }
    // A pale colour stays pale however much of it there is, as a face near by.
    let (there, pure) = (much / n, (pure / much * 1.4).min(1.0));
    Tint { hue: y.atan2(x).to_degrees().rem_euclid(360.0), strength: there / (there + 0.03) * pure, light }
}

/// Between two hues, the short way, in degrees.
fn apart(a: f32, b: f32) -> f32 {
    ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs()
}

// ---------- what the lights do ----------

/// What the pictures are doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Now {
    /// No picture has come yet.
    #[default]
    Waiting,
    Playing,
    /// It has stood still for a while.
    Paused,
    /// Nothing but black: many streaming services do not let others see them.
    Black,
}

struct Lamp {
    /// Its colour as a point: the way from the middle is the hue, how far from
    /// it the strength.
    at: (f32, f32),
    bright: f32,
    /// Where it is heading, itself smoothed, so it eases into each change.
    to: ((f32, f32), f32),
    calm: Calm,
    hue: f32,
}

fn point(hue: f32, strength: f32) -> (f32, f32) {
    (strength * hue.to_radians().cos(), strength * hue.to_radians().sin())
}

/// A soft lamp, for a film that is paused.
const HOUSE: (f32, f32) = (32.0, 550.0);

impl Lamp {
    fn new(look: &Look) -> Lamp {
        let b = look.bounds();
        let bright = (b.bright.0 + b.bright.1) / 2.0;
        let at = point(HOUSE.0, HOUSE.1.min(b.colour));
        Lamp { at, bright, to: (at, bright), calm: Calm::at(bright), hue: HOUSE.0 }
    }

    /// The next [`STEP`] seconds.
    fn step(&mut self, now: Now, t: Tint, look: &Look) -> Shade {
        let b = look.bounds();
        let share = |v: f32| b.bright.0 + (b.bright.1 - b.bright.0) * v;
        let (colour, bright) = match now {
            Now::Playing => (point(t.hue, t.strength * b.colour), share(t.light)),
            Now::Waiting | Now::Paused | Now::Black => (point(HOUSE.0, HOUSE.1.min(b.colour)), share(0.6)),
        };
        // Lights come up slowly for a pause.
        let ease = if now == Now::Playing { b.ease } else { 1.5 };
        let near = 1.0 - (-STEP / ease).exp();
        let to = &mut self.to;
        to.0 .0 += (colour.0 - to.0 .0) * near;
        to.0 .1 += (colour.1 - to.0 .1) * near;
        to.1 += (bright - to.1) * near;
        // The bounds, whatever came before.
        let strength = self.at.0.hypot(self.at.1);
        let red = strength > 250.0 && apart(self.at.1.atan2(self.at.0).to_degrees(), 0.0) < RED_NEAR;
        let pace = if red { b.pace.min(RED_PACE) } else { b.pace } * STEP;
        let (dx, dy) = (to.0 .0 - self.at.0, to.0 .1 - self.at.1);
        let part = (pace / dx.hypot(dy).max(1e-6)).min(1.0);
        self.at = (self.at.0 + dx * part, self.at.1 + dy * part);
        let glide = b.glide * STEP;
        let bright = self.bright + (to.1 - self.bright).clamp(-glide, glide);
        self.bright = self.calm.let_through(bright);
        let strength = self.at.0.hypot(self.at.1).min(1000.0);
        // Next to white there is no hue to speak of: the last one stays.
        if strength > 15.0 {
            self.hue = self.at.1.atan2(self.at.0).to_degrees();
        }
        Shade { hue: wheel(self.hue), strength: strength.round() as u16, bright: self.bright.round() as u16 }
    }
}

// ---------- all of it ----------

/// Where the pictures come from.
pub trait Pictures: Send {
    /// The newest, [`WIDTH`] by [`HEIGHT`], four bytes a pixel (red, green,
    /// blue, one unused); none while the first is still to come. An error is
    /// the end of them, in words for the person.
    fn newest(&mut self) -> Result<Option<&[u8]>, String>;
}

/// One light to take part.
pub struct Part {
    pub room: String,
    pub look: Look,
    pub side: Side,
    pub light: Place,
}

/// What a light's place in the theatre holds.
struct Watcher {
    room: Mutex<(String, Look, Side)>,
    lamp: Mutex<Lamp>,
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
    pub rooms: Vec<Room>,
    pub lights: Vec<(String, Standing)>,
    /// How each answers, once that is known.
    pub answers: Vec<Answer>,
    /// Those that show one side only.
    pub sides: Vec<(String, Side)>,
    pub now: Now,
    /// For the page to show what is seen.
    pub tints: Tints,
}

struct Shared {
    seen: Mutex<(Now, Tints)>,
    /// Why it ended, when nobody here stopped it.
    why: Mutex<Option<String>>,
    stage: Stage<Watcher>,
}

/// The lights following a film, until [`Theatre::stop`] or its drop.
pub struct Theatre {
    shared: Arc<Shared>,
}

/// Whether this computer can do it: so far, one with Linux's screen sharing.
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    return crate::tv::pw::loads_source();
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(target_os = "linux")]
impl Pictures for crate::tv::capture::Screen {
    fn newest(&mut self) -> Result<Option<&[u8]>, String> {
        if self.ended() {
            return Err("the screen is no longer shared with Kagaz".into());
        }
        if self.arrived.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            return Ok(None);
        }
        Ok(Some(self.picture(WIDTH, HEIGHT)))
    }
}

/// This computer's screen, or a window of it: the desktop asks which in its own
/// dialog, each time, and can be told no.
#[cfg(target_os = "linux")]
pub fn screen() -> Result<Box<dyn Pictures>, String> {
    use crate::tv::capture::{Choice, Screen};
    Ok(Box::new(Screen::ask(Choice::Either, true)?))
}
#[cfg(not(target_os = "linux"))]
pub fn screen() -> Result<Box<dyn Pictures>, String> {
    Err("Kagaz cannot watch the screen for its lights on this device yet".into())
}

impl Theatre {
    pub fn start(parts: Vec<Part>, pictures: Box<dyn Pictures>, looks: Option<Looks>) -> Result<Theatre, String> {
        if parts.is_empty() {
            return Err("choose at least one light".into());
        }
        let shared = Arc::new(Shared { seen: Mutex::default(), why: Mutex::new(None), stage: Stage::new(looks) });
        let theatre = Theatre { shared: shared.clone() };
        theatre.set(parts)?;
        std::thread::Builder::new().name("kagaz-theatre".into()).spawn(move || watch(&shared, pictures)).map_err(|e| e.to_string())?;
        Ok(theatre)
    }

    /// Who takes part from now on, and how: see [`Stage::set`].
    pub fn set(&self, parts: Vec<Part>) -> Result<bool, String> {
        let parts = parts.into_iter().map(|p| {
            let lamp = Mutex::new(Lamp::new(&p.look));
            (p.light, Watcher { room: Mutex::new((p.room, p.look, p.side)), lamp })
        });
        self.shared.stage.set(parts.collect(), |now, new| *held(&now.room) = held(&new.room).clone())
    }

    pub fn doing(&self) -> Doing {
        let (mut rooms, mut sides) = (Vec::<Room>::new(), Vec::new());
        for s in self.shared.stage.seats().iter().filter(|s| !s.left() && !s.done()) {
            let (room, look, side) = held(&s.own.room).clone();
            if side != Side::Whole {
                sides.push((s.id.clone(), side));
            }
            if !rooms.iter().any(|r| r.room == room) {
                rooms.push(Room { room, look });
            }
        }
        let (now, tints) = *held(&self.shared.seen);
        Doing { rooms, lights: self.shared.stage.lights(), answers: self.shared.stage.answers(), sides, now, tints }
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

impl Drop for Theatre {
    fn drop(&mut self) {
        self.stop(Duration::ZERO);
    }
}

/// What the pictures are doing, by when they last moved and were not black.
struct Clock {
    moved: Instant,
    lit: Instant,
}

impl Clock {
    fn now(&mut self, s: &Seen, at: Instant) -> Now {
        if s.moved {
            self.moved = at;
        }
        if !s.black {
            self.lit = at;
        }
        // Black first: it stands still as well.
        if at - self.lit >= BLACK {
            Now::Black
        } else if !s.black && at - self.moved >= PAUSED {
            Now::Paused
        } else {
            Now::Playing
        }
    }
}

/// Turns the pictures into shades for the lights until the end.
fn watch(shared: &Shared, mut pictures: Box<dyn Pictures>) {
    let mut eye = Eye::default();
    let start = Instant::now();
    let mut clock = Clock { moved: start, lit: start };
    let (mut looked, mut steps) = (None::<Instant>, 0u64);
    while let Some(seats) = shared.stage.playing() {
        if looked.is_none_or(|t| t.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            match pictures.newest() {
                Ok(None) => {}
                Ok(Some(p)) if p.len() < WIDTH * HEIGHT * 4 => {}
                Ok(Some(p)) => {
                    let s = eye.see(p);
                    *held(&shared.seen) = (clock.now(&s, Instant::now()), s.tints);
                }
                Err(e) => {
                    *held(&shared.why) = Some(e);
                    shared.stage.stop(Duration::ZERO);
                    return;
                }
            }
        }
        let (now, tints) = *held(&shared.seen);
        // As many steps as time has gone by, whatever the sleeping made of it;
        // after a computer's sleep not all of the night's.
        Stage::in_step(&seats, |own| held(&own.room).0.clone());
        let time = Instant::now();
        let due = (time.duration_since(start).as_secs_f32() / STEP) as u64;
        for _ in 0..(due - steps).min(25) {
            for seat in &seats {
                let (_, look, side) = held(&seat.own.room).clone();
                let shade = held(&seat.own.lamp).step(now, tints.of(side), &look);
                seat.tell(time, shade);
            }
        }
        steps = due;
        sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::super::seat::NOTABLE;
    use super::super::wire::{stand_in, Version};
    use super::*;
    use serde_json::{json, Value};

    const LOOKS: [Look; 2] = [Look { feel: Feel::Subtle, bright: 0 }, Look { feel: Feel::Vivid, bright: 0 }];

    /// A picture by its pixels, red, green and blue.
    fn paint(f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))).flat_map(|(x, y)| { let [r, g, b] = f(x, y); [r, g, b, 255] }).collect()
    }
    fn see(p: &[u8]) -> Tints {
        Eye::default().see(p).tints
    }
    const RED: [u8; 3] = [210, 25, 20];
    const BLUE: [u8; 3] = [20, 60, 200];
    const SKIN: [u8; 3] = [200, 160, 135];
    const GREY: [u8; 3] = [120, 120, 120];

    #[test]
    fn the_vivid_colour_stands_out_and_not_the_average() {
        // A small blue sign in a room of grey and skin.
        let t = see(&paint(|x, y| if x < 20 && y < 24 { BLUE } else if x < 60 { SKIN } else { GREY })).whole;
        assert!(apart(t.hue, 226.0) < 8.0 && t.strength > 0.5, "{t:?}");
        // With nothing vivid there it is the skin's, and pale.
        let t = see(&paint(|x, _| if x < 60 { SKIN } else { GREY })).whole;
        assert!(apart(t.hue, 23.0) < 8.0 && t.strength < 0.5, "{t:?}");
        // Grey is no colour, black and white are not either.
        for c in [GREY, [0; 3], [255; 3]] {
            assert!(see(&paint(|_, _| c)).whole.strength < 0.01);
        }
        // On both sides of 0 it is still red.
        let t = see(&paint(|x, _| if x % 2 == 0 { [210, 20, 45] } else { [210, 45, 20] })).whole;
        assert!(apart(t.hue, 0.0) < 3.0 && t.strength > 0.9, "{t:?}");
    }

    #[test]
    fn each_side_has_its_own() {
        let t = see(&paint(|x, _| if x < WIDTH / 2 { RED } else { BLUE }));
        assert!(apart(t.left.hue, 2.0) < 8.0 && apart(t.right.hue, 226.0) < 8.0, "{t:?}");
    }

    #[test]
    fn lighter_pictures_are_lighter() {
        let light = [0, 20, 60, 120, 255].map(|v| see(&paint(|_, _| [v; 3])).whole.light);
        assert!(light.windows(2).all(|w| w[0] < w[1]) && light[0] == 0.0 && light[4] == 1.0, "{light:?}");
    }

    #[test]
    fn black_bars_count_for_nothing_but_a_dark_scene_does() {
        let film = |x: usize, y: usize| if !(7..HEIGHT - 7).contains(&y) { if y > HEIGHT - 4 && (44..52).contains(&x) { [255; 3] } else { [0; 3] } } else { [90, 90, 100] };
        let mut eye = Eye::default();
        let first = eye.see(&paint(film)).tints.whole.light;
        let then = (0..40).map(|_| eye.see(&paint(film)).tints.whole.light).last().unwrap();
        let without = see(&paint(|_, _| [90, 90, 100])).whole.light;
        assert_eq!(eye.bars.0, 7);
        assert!(first < without - 0.1 && (then - without).abs() < 0.01, "{first} {then} {without}");
        // The whole picture again: at once.
        eye.see(&paint(|_, _| GREY));
        assert_eq!(eye.bars, (0, 0));
        // A candle in the dark for a second is not a small film.
        for _ in 0..10 {
            eye.see(&paint(|x, y| if (44..52).contains(&x) && (20..34).contains(&y) { [255, 160, 60] } else { [0; 3] }));
        }
        assert_eq!(eye.bars, (0, 0));
    }

    #[test]
    fn of_two_much_the_same_it_stays_with_one() {
        let mut eye = Eye::default();
        let split = |at: usize| paint(move |x, _| if x < at { [200, 40, 40] } else { [40, 40, 200] });
        eye.see(&split(52));
        // A little less of it, then a little more: still red.
        assert!([46, 50, 46, 49, 45].iter().all(|at| apart(eye.see(&split(*at)).tints.whole.hue, 0.0) < 10.0));
        assert!(apart(eye.see(&split(25)).tints.whole.hue, 240.0) < 10.0);
    }

    #[test]
    fn it_tells_a_pause_and_a_picture_it_may_not_see() {
        let start = Instant::now();
        let mut clock = Clock { moved: start, lit: start };
        let mut at = |s: f32, moved, black| clock.now(&Seen { moved, black, ..Seen::default() }, start + Duration::from_secs_f32(s));
        assert_eq!(at(1.0, true, false), Now::Playing);
        assert_eq!(at(6.0, false, false), Now::Playing);
        assert_eq!(at(7.5, false, false), Now::Paused);
        assert_eq!(at(7.6, true, false), Now::Playing);
        // Fading to black for a while is still the film.
        assert_eq!(at(18.0, false, true), Now::Playing);
        assert_eq!(at(20.0, false, true), Now::Black);
        assert_eq!(at(20.1, true, false), Now::Playing);
        // A cursor is not a film going on.
        let mut eye = Eye::default();
        eye.see(&paint(|_, _| GREY));
        assert!(!eye.see(&paint(|x, y| if x < 3 && y < 3 { [255; 3] } else { GREY })).moved);
        assert!(eye.see(&paint(|x, _| if x < 40 { SKIN } else { GREY })).moved);
    }

    /// The most times within any one second that `what` begins.
    fn most(began: &[usize]) -> usize {
        began.iter().map(|a| began.iter().filter(|b| *b >= a && **b < a + (1.0 / STEP) as usize).count()).max().unwrap_or(0)
    }

    #[test]
    fn no_film_makes_the_lights_flash() {
        let tint = |hue: f32, strength: f32, light: f32| Tint { hue, strength, light };
        // Cuts between these two at every pace, the worst a film could do.
        let films = [
            (tint(0.0, 1.0, 1.0), tint(180.0, 1.0, 0.0)),
            (tint(0.0, 1.0, 1.0), tint(0.0, 0.0, 1.0)),
            (tint(0.0, 1.0, 0.2), tint(60.0, 1.0, 1.0)),
            (tint(350.0, 1.0, 0.5), tint(300.0, 0.6, 0.5)),
            (tint(120.0, 0.0, 1.0), tint(240.0, 0.0, 0.0)),
        ];
        for look in LOOKS.into_iter().flat_map(|l| [-100, 0, 100].map(|bright| Look { bright, ..l })) {
            let b = look.bounds();
            for (one, other) in films {
                for every in [1, 3, 5, 8, 12, 17, 25, 40, 75, 150] {
                    let mut lamp = Lamp::new(&look);
                    let (mut last, mut rises, mut reds) = (lamp.bright, Vec::new(), Vec::new());
                    let (mut end, mut rising, mut away) = (last, false, true);
                    for i in 0..3000 {
                        let now = if i / 700 % 4 == 3 { Now::Paused } else { Now::Playing };
                        let was = lamp.at;
                        let s = lamp.step(now, if i / every % 2 == 0 { one } else { other }, &look);
                        let v = s.bright as f32;
                        assert!(v >= b.bright.0.floor() && v <= b.bright.1.ceil() && s.strength as f32 <= b.colour + 1.0 && s.hue < 360, "{look:?} {s:?}");
                        assert!((v - last).abs() <= b.glide * STEP + 1.0 && (lamp.at.0 - was.0).hypot(lamp.at.1 - was.1) <= b.pace * STEP + 0.01);
                        last = v;
                        if (rising && v > end) || (!rising && v < end) {
                            end = v;
                        } else if (v - end).abs() > NOTABLE + 1.0 {
                            (end, rising) = (v, !rising);
                            if rising {
                                rises.push(i);
                            }
                        }
                        // To a strong red, from another colour or from pale.
                        let from_red = apart(s.hue as f32, 0.0);
                        if from_red > RED_NEAR || s.strength < 250 {
                            away = true;
                        } else if from_red < 10.0 && s.strength > 500 && std::mem::take(&mut away) {
                            reds.push(i);
                        }
                    }
                    assert!(most(&rises) <= 2 && most(&reds) <= 2, "{look:?} every {every}: {} {}", most(&rises), most(&reds));
                }
            }
        }
    }

    #[test]
    fn a_light_gets_to_the_colour_and_does_not_go_round_the_wheel() {
        for look in LOOKS {
            let b = look.bounds();
            let mut lamp = Lamp::new(&look);
            let to = |lamp: &mut Lamp, hue, n| (0..n).map(|_| lamp.step(Now::Playing, Tint { hue, strength: 1.0, light: 1.0 }, &look)).collect::<Vec<_>>();
            let s = *to(&mut lamp, 0.0, 400).last().unwrap();
            assert!(apart(s.hue as f32, 0.0) < 2.0 && s.strength as f32 > b.colour - 5.0 && s.bright as f32 > b.bright.1 - 5.0, "{s:?}");
            // From red to blue-green there is no green or blue on the way.
            let way = to(&mut lamp, 180.0, 400);
            assert!(way.iter().all(|s| s.strength < 60 || apart(s.hue as f32, 0.0) < 5.0 || apart(s.hue as f32, 180.0) < 5.0));
            assert!(apart(way.last().unwrap().hue as f32, 180.0) < 2.0);
            // Vivid is close behind a cut.
            let there = way.iter().position(|s| s.strength as f32 > b.colour * 0.5 && apart(s.hue as f32, 180.0) < 5.0).unwrap() as f32 * STEP;
            assert!(there < if look.feel == Feel::Vivid { 1.8 } else { 3.5 }, "{there}");
        }
        assert_eq!(LOOKS.map(|l| l.range()), [(8, 45), (5, 80)]);
        assert_eq!(LOOKS.map(|l| Look { bright: 100, ..l }.range().1), [100, 100]);
    }

    /// A film of one colour after another, that is taken away in the end.
    struct Reel(Arc<Mutex<Result<Vec<u8>, String>>>, Vec<u8>, u8);
    impl Pictures for Reel {
        fn newest(&mut self) -> Result<Option<&[u8]>, String> {
            self.1 = held(&self.0).clone()?;
            // Never quite the same, as a film is not.
            self.2 = self.2.wrapping_add(9);
            let by = self.2 % 20;
            self.1.iter_mut().for_each(|v| *v = v.saturating_add(by));
            Ok(Some(&self.1))
        }
    }

    #[test]
    fn lights_follow_a_film_and_are_put_back() {
        const KEY: super::super::wire::Key = *b"0123456789abcdef";
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let bulbs: Vec<_> = (0..3).map(|_| stand_in::bulb(Version::V33, KEY, white.clone())).collect();
        let parts = |sides: [Side; 3]| -> Vec<Part> {
            let light = |i: usize| Place { id: i.to_string(), address: bulbs[i].at.to_string(), version: "3.3".into(), key: KEY, far: None };
            (0..3).map(|i| Part { room: "Den".into(), look: LOOKS[1], side: sides[i], light: light(i) }).collect()
        };
        let hue = |i: usize| {
            let p = bulbs[i].points.lock().unwrap();
            (p["21"] == "colour").then(|| u16::from_str_radix(&p["24"].as_str().unwrap()[..4], 16).unwrap() as f32)
        };
        let soon = |what: &str, f: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !f() {
                assert!(Instant::now() < end, "{what}");
                sleep(Duration::from_millis(30));
            }
        };
        let film = Arc::new(Mutex::new(Ok(paint(|x, _| if x < WIDTH / 2 { RED } else { BLUE }))));
        let is = |i: usize, h: f32| hue(i).is_some_and(|v| apart(v, h) < 15.0);
        let t = Theatre::start(parts([Side::Left, Side::Right, Side::Whole]), Box::new(Reel(film.clone(), vec![], 0)), None).unwrap();
        soon("a side each", &|| is(0, 0.0) && is(1, 226.0) && hue(2).is_some());
        assert_eq!((t.doing().now, t.doing().rooms.len(), t.doing().sides.len()), (Now::Playing, 1, 2));
        // Another scene, and the sides changed while it goes on.
        *held(&film) = Ok(paint(|_, _| [30, 170, 40]));
        assert!(t.set(parts([Side::Whole; 3])).unwrap());
        soon("the next scene", &|| (0..3).all(|i| is(i, 124.0)));
        // The desktop's own Stop: it ends, says why, and puts the lights back.
        *held(&film) = Err("no longer shared".into());
        soon("it ends", &|| t.over());
        assert_eq!((t.ended(), t.why().as_deref()), (true, Some("no longer shared")));
        for b in &bulbs {
            assert_eq!(Value::Object(b.points.lock().unwrap().clone()), white);
        }
        assert!(!t.set(parts([Side::Whole; 3])).unwrap());
    }
}

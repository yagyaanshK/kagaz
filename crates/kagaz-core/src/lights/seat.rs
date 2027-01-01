//! What the shows, [`music`](super::music) and [`theatre`](super::theatre),
//! share: the lights taking part. A thread for each sends it the newest
//! [`Shade`] and at the end puts it back as it was, whatever the show; and the
//! bounds on brightening, which hold for all (see the top of `music`).
//!
//! The lights of a room change together. All are told on one clock what there
//! was to show at its tick; and since one light answers sooner than another,
//! the quick ones are told a little later, so that they change with the
//! slowest (see [`holds`]).

use super::wire::{Key, Link, Points, Trouble, Version, PORT};
use super::{looks::Looks, state, Numbers, State};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};

/// A show's step, in seconds.
pub(super) const STEP: f32 = 0.02;
/// The tick of the lights' clock: between two orders to one that keeps up.
const TICK: Duration = Duration::from_millis(100);
/// So many ticks for one that does not, as on a weak Wi-Fi: with more than
/// `BEHIND` orders not answered yet, more would only wait in line.
const SLOWER: u32 = 2;
const BEHIND: usize = 2;

/// The longest a light is held back for a slower one of its room, and by how
/// much a light may be slower than most there for them to wait for it.
const HELD: Duration = Duration::from_millis(100);
/// A light silent for this long is connected to anew.
const GONE: Duration = Duration::from_secs(6);
/// How fast that may change, from one order to the next: not to be seen.
const SLIDE: Duration = Duration::from_millis(4);
/// How long what was to be shown is remembered: longer than `HELD` and a tick.
const KEPT: Duration = Duration::from_millis(600);
/// A system wakes from listening some milliseconds late, from sleep it does not.
const SURE: Duration = Duration::from_millis(5);

/// How long each light is to be held back, by its room and its answer time:
/// until the slowest of its room has answered too. None for one that is too
/// slow to be waited for (waiting would delay all and it would still be late).
/// One whose time is not known is neither waited for nor held.
fn holds(lights: &[(String, Option<Duration>)]) -> Vec<Option<Duration>> {
    let of = |room: &str| {
        let mut l: Vec<Duration> = lights.iter().filter(|l| l.0 == room).filter_map(|l| l.1).collect();
        l.sort_unstable();
        let most = l.get(l.len().saturating_sub(1) / 2).map_or(HELD, |middle| *middle + HELD);
        (most, l.into_iter().rfind(|l| *l <= most).unwrap_or_default())
    };
    lights.iter().map(|(room, lag)| {
        let Some(lag) = *lag else { return Some(Duration::ZERO) };
        let (most, slowest) = of(room);
        (lag <= most).then(|| slowest.saturating_sub(lag).min(HELD))
    }).collect()
}

/// How a light that takes part answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    pub id: String,
    /// How long it takes, in milliseconds; None when it has fallen silent.
    pub ms: Option<u16>,
    /// Too slow for the others of its room to wait for it.
    pub late: bool,
}

/// The least time between two brightenings of a light, in seconds.
const APART: f32 = 0.6;
/// What counts as brightening or dimming, of 1000.
pub(super) const NOTABLE: f32 = 100.0;
/// This near to red, in degrees, a light changes colour more slowly.
pub(super) const RED_NEAR: f32 = 35.0;

/// What a light is told: its hue, and its strength and brightness of 1000.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shade {
    pub hue: u16,
    pub strength: u16,
    pub bright: u16,
}

/// A hue as a light takes it, from 0 to 359.
pub(super) fn wheel(hue: f32) -> u16 {
    hue.round().rem_euclid(360.0) as u16
}

/// A brightness of 1000, dimmer (`by` to -100) or brighter (to 100): brighter
/// goes `far` of the way to full, dimmer keeps the proportions.
pub(super) fn lifted(v: f32, by: i8, far: f32) -> f32 {
    let by = f32::from(by.clamp(-100, 100)) / 100.0;
    if by > 0.0 { v + (1000.0 - v) * far * by } else { (v * (1.0 + 0.75 * by)).max(20.0) }
}

/// Keeps a light from brightening too often: see the top of `music`.
pub(super) struct Calm {
    rising: bool,
    /// The most since it began to rise, or the least since it began to fall.
    end: f32,
    since: f32,
}

impl Calm {
    pub fn at(bright: f32) -> Calm {
        Calm { rising: false, end: bright, since: APART }
    }
    /// The next [`STEP`]: as near to `want` as is let through.
    pub fn let_through(&mut self, want: f32) -> f32 {
        self.since += STEP;
        if self.rising {
            self.end = self.end.max(want);
            if want < self.end - NOTABLE {
                (self.rising, self.end) = (false, want);
            }
            return want;
        }
        self.end = self.end.min(want);
        if want <= self.end + NOTABLE {
            return want;
        }
        if self.since < APART {
            return self.end + NOTABLE;
        }
        (self.rising, self.end, self.since) = (true, want, 0.0);
        want
    }
}

/// How a light is taking part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    Starting,
    Playing,
    /// Out of reach; tried again every few seconds.
    Away,
    /// Told to leave, and on its way back to how it was.
    Leaving,
    /// It has no colours to show.
    Plain,
    /// Taken out, or switched off elsewhere.
    Left,
}

/// A light to take part.
#[derive(Clone)]
pub struct Place {
    pub id: String,
    pub address: String,
    pub version: String,
    pub key: Key,
}

impl Place {
    /// An address with its port is a test's.
    pub(super) fn at(&self) -> Option<SocketAddr> {
        self.address.parse().ok().or_else(|| self.address.parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, PORT)))
    }
}

/// A light taking part, and what the show keeps for it (`own`).
pub(super) struct Seat<T> {
    pub id: String,
    pub own: T,
    at: Option<SocketAddr>,
    version: String,
    key: Key,
    /// The start of the clock all lights of the show are told by.
    clock: Instant,
    /// Where its look is kept, should the show be cut off.
    looks: Option<Looks>,
    /// What it was to show of late, and since when.
    want: Mutex<VecDeque<(Instant, Shade)>>,
    /// How long it takes to answer, once that is known.
    lag: Mutex<Option<Duration>>,
    /// It was told something and says nothing.
    silent: AtomicBool,
    /// How long it is to be held back, for the others of its room; None when
    /// they do not wait for it.
    hold: Mutex<Option<Duration>>,
    leave: AtomicBool,
    /// Someone waits for it to be out: little time to put it back.
    hurry: AtomicBool,
    /// Its room was switched off in the show, or it was: it may come back.
    out: AtomicBool,
    standing: Mutex<Standing>,
    /// How it stood once it was put back.
    after: Mutex<Option<State>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

pub(super) fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long a light that does not answer is tried to be put back.
const RETURN: Duration = Duration::from_secs(40);
const HURRIED: Duration = Duration::from_secs(5);

impl<T: Send + Sync + 'static> Seat<T> {
    /// Takes a light. Its thread begins once `first`, the one that had it
    /// before, has put it back.
    fn take(p: Place, own: T, clock: Instant, looks: Option<Looks>, first: Option<JoinHandle<()>>) -> Result<Arc<Seat<T>>, String> {
        let seat = Arc::new(Seat {
            at: p.at(),
            id: p.id,
            version: p.version,
            key: p.key,
            own,
            clock,
            looks,
            want: Mutex::default(),
            lag: Mutex::new(None),
            silent: AtomicBool::new(false),
            hold: Mutex::new(Some(Duration::ZERO)),
            leave: AtomicBool::new(false),
            hurry: AtomicBool::new(false),
            out: AtomicBool::new(false),
            standing: Mutex::new(Standing::Starting),
            after: Mutex::new(None),
            thread: Mutex::new(None),
        });
        let s = seat.clone();
        let thread = std::thread::Builder::new().name("kagaz-show-light".into()).spawn(move || {
            if let Some(f) = first {
                let _ = f.join();
            }
            s.play();
        });
        *held(&seat.thread) = Some(thread.map_err(|e| e.to_string())?);
        Ok(seat)
    }
    /// Its thread is done with it, the light put back (or given up).
    pub fn done(&self) -> bool {
        matches!(*held(&self.standing), Standing::Left | Standing::Plain)
    }
    /// What it is to show from `now` on.
    pub fn tell(&self, now: Instant, s: Shade) {
        let mut want = held(&self.want);
        // The last of the old ones still holds until the next begins.
        while want.get(1).is_some_and(|w| now.saturating_duration_since(w.0) > KEPT) {
            want.pop_front();
        }
        want.push_back((now, s));
    }
    /// What it was to show then.
    fn shade(&self, then: Instant) -> Option<Shade> {
        held(&self.want).iter().rev().find(|w| w.0 <= then).map(|w| w.1)
    }
    fn stands(&self, s: Standing) {
        *held(&self.standing) = s;
        if s != Standing::Playing {
            *held(&self.lag) = None;
            self.silent.store(false, Ordering::Relaxed);
        }
    }
    pub fn left(&self) -> bool {
        self.leave.load(Ordering::Relaxed)
    }
    fn open(&self) -> Result<Link, Trouble> {
        let v = Version::read(&self.version).ok_or(Trouble::Away)?;
        Link::open(self.at.ok_or(Trouble::Away)?, &self.id, v, &self.key)
    }

    /// It is as it was, or as someone wants it.
    fn back(&self) {
        if let Some(l) = &self.looks {
            l.forget(&self.id);
        }
    }

    /// The light's own thread, from taking it to putting it back.
    fn play(&self) {
        let mut before: Option<(Numbers, Points)> = None;
        while !self.left() {
            match self.turn(&mut before) {
                Ok(end) => {
                    self.back();
                    return self.stands(end);
                }
                Err(_) => {
                    self.stands(Standing::Away);
                    for _ in 0..20 {
                        if self.left() {
                            break;
                        }
                        sleep(Duration::from_millis(100));
                    }
                }
            }
        }
        // The connection broke before it was put back: on a weak Wi-Fi that is
        // common, and a light must not be left in the show's colour.
        if let Some((n, was)) = &before {
            self.stands(Standing::Leaving);
            let (end, mut soon) = (Instant::now() + RETURN, None);
            loop {
                if self.open().and_then(|mut l| self.put_back(&mut l, n, was)).is_ok() {
                    self.back();
                    break;
                }
                if self.hurry.load(Ordering::Relaxed) {
                    soon.get_or_insert(Instant::now() + HURRIED);
                }
                if Instant::now() >= soon.unwrap_or(end).min(end) {
                    break;
                }
                sleep(Duration::from_millis(500));
            }
        }
        self.stands(Standing::Left);
    }

    /// One connection's worth.
    fn turn(&self, before: &mut Option<(Numbers, Points)>) -> Result<Standing, Trouble> {
        let mut link = self.open()?;
        if before.is_none() {
            let p = link.read()?;
            match Numbers::of(&p) {
                Some(n) if p.get(n.colour).and_then(Value::as_str).is_some_and(|s| n.colour(s).is_some()) => {
                    let p = match &self.looks {
                        Some(l) => l.take(&self.id, &n, p),
                        None => p,
                    };
                    *before = Some((n, p));
                }
                _ => return Ok(Standing::Plain),
            }
        }
        let (n, was) = before.as_ref().expect("read above");
        let mut told: Option<(Shade, Instant)> = None;
        let ticks = || (self.clock.elapsed().as_millis() / TICK.as_millis()) as u32;
        let (mut tick, mut hold) = (ticks(), Duration::ZERO);
        while !self.left() {
            // The next tick, or a later one if this thread was kept from it.
            let step = if link.unanswered() > BEHIND { SLOWER } else { 1 };
            tick = ((tick / step) + 1) * step;
            let goal = held(&self.hold).unwrap_or_default();
            hold = goal.clamp(hold.saturating_sub(SLIDE), hold + SLIDE);
            let due = loop {
                let due = self.clock + TICK * tick + hold;
                if due >= Instant::now() {
                    break due;
                }
                tick += step;
            };
            while !self.left() && Instant::now() + SURE < due {
                let says = link.hear((due - SURE).min(Instant::now() + TICK))?;
                // Switched off by someone, at its app or by voice: that is
                // what they want, and it stays so.
                if told.is_some() && says.get(n.on) == Some(&json!(false)) {
                    return Ok(Standing::Left);
                }
            }
            if told.is_some() {
                let silent = link.silent();
                self.silent.store(silent.is_some(), Ordering::Relaxed);
                *held(&self.lag) = link.lag().filter(|_| silent.is_none());
                // Its connection may be dead without anyone having said so.
                if silent.is_some_and(|s| s >= GONE) {
                    return Err(Trouble::Away);
                }
            }
            sleep(due.saturating_duration_since(Instant::now()));
            let Some(want) = self.shade(self.clock + TICK * tick).filter(|_| !self.left() && link.room()) else { continue };
            if told.is_some_and(|(t, at)| t.hue.abs_diff(want.hue) < 2 && t.strength.abs_diff(want.strength) < 20 && t.bright.abs_diff(want.bright) < 12 && at.elapsed() < Duration::from_secs(5)) {
                continue;
            }
            let mut p = Points::new();
            if told.is_none() {
                p.insert(n.on.into(), json!(true));
                if was.contains_key(n.mode) {
                    p.insert(n.mode.into(), json!("colour"));
                }
            }
            p.insert(n.colour.into(), json!(n.colour_text(want.hue, want.strength as u32, want.bright as u32)));
            link.push(&p)?;
            told = Some((want, Instant::now()));
            self.stands(Standing::Playing);
        }
        self.stands(Standing::Leaving);
        self.put_back(&mut link, n, was)?;
        Ok(Standing::Left)
    }

    fn put_back(&self, link: &mut Link, n: &Numbers, was: &Points) -> Result<(), Trouble> {
        *held(&self.after) = put_back(link, n, was)?;
        Ok(())
    }
}

/// As it was before, and seen to be. The colour it remembers goes first,
/// on its own: a light told its colour shows it, so its mode has to come
/// after. All of it is written once whatever the light says of itself, which
/// may be old; after that only what still differs.
pub(super) fn put_back(link: &mut Link, n: &Numbers, was: &Points) -> Result<Option<State>, Trouble> {
    let mode = was.get(n.mode).and_then(Value::as_str);
    let keys: &[&str] = match mode {
        Some("colour") => &[n.mode, n.colour],
        Some("white") | None => &[n.mode, n.bright, n.cool],
        // A scene of its own app, with what the scene is.
        Some(_) => &[n.mode, "25"],
    };
    let on = was.get(n.on) == Some(&json!(true));
    // One that was off goes off with the first word: told its white first,
    // it would light up the room with it.
    let told = |mut p: Points| {
        if !on {
            p.insert(n.on.into(), json!(false));
        }
        p
    };
    let mut now = link.read()?;
    // A light that answers yet keeps to something else is left at that.
    for go in 0..3 {
        let differs = |now: &Points, k: &str| was.get(k).is_some_and(|v| now.get(k) != Some(v));
        if was.contains_key(n.colour) && (go == 0 || differs(&now, n.colour)) && mode != Some("colour") {
            now = link.tell(&told([(n.colour.to_string(), was[n.colour].clone())].into_iter().collect()))?;
        }
        if go == 0 || keys.iter().any(|k| differs(&now, k)) || now.get(n.on) != Some(&json!(on)) {
            let look: Points = keys.iter().filter_map(|k| Some((k.to_string(), was.get(*k)?.clone()))).collect();
            now = link.tell(&told(look))?;
        }
        // It says at times what it was a moment ago.
        sleep(Duration::from_millis(300));
        now = {
            let mut all = now;
            all.extend(link.read()?);
            all
        };
        if ![n.on, n.colour].iter().chain(keys).any(|k| differs(&now, k)) {
            break;
        }
    }
    Ok(state(&now))
}

/// The lights of a show, from its start to its end.
pub(super) struct Stage<T> {
    clock: Instant,
    looks: Option<Looks>,
    end: AtomicBool,
    /// None once it is over: no light can join any more.
    seats: Mutex<Option<Vec<Arc<Seat<T>>>>>,
}

impl<T: Send + Sync + 'static> Stage<T> {
    pub fn new(looks: Option<Looks>) -> Stage<T> {
        Stage { clock: Instant::now(), looks, end: AtomicBool::new(false), seats: Mutex::new(Some(Vec::new())) }
    }
    pub fn seats(&self) -> Vec<Arc<Seat<T>>> {
        held(&self.seats).clone().unwrap_or_default()
    }
    pub fn lights(&self) -> Vec<(String, Standing)> {
        self.seats().iter().map(|s| (s.id.clone(), *held(&s.standing))).collect()
    }

    /// How each light answers, of those of which it is known.
    pub fn answers(&self) -> Vec<Answer> {
        self.seats().iter().filter_map(|s| {
            let ms = held(&s.lag).map(|l| l.as_millis() as u16);
            (ms.is_some() || s.silent.load(Ordering::Relaxed)).then(|| Answer { id: s.id.clone(), ms, late: ms.is_some() && held(&s.hold).is_none() })
        }).collect()
    }

    /// Has the lights of each room change together: see [`holds`].
    pub fn in_step(seats: &[Arc<Seat<T>>], room: impl Fn(&T) -> String) {
        let lights: Vec<_> = seats.iter().map(|s| (room(&s.own), *held(&s.lag))).collect();
        for (s, hold) in seats.iter().zip(holds(&lights)) {
            *held(&s.hold) = hold;
        }
    }

    /// The lights to be told what to show now; none once the show is over,
    /// told to stop or left by every light.
    pub fn playing(&self) -> Option<Vec<Arc<Seat<T>>>> {
        let mut seats = held(&self.seats);
        let all = seats.as_ref()?;
        if self.end.load(Ordering::Relaxed) {
            return None;
        }
        if all.iter().all(|s| s.done()) {
            self.end.store(true, Ordering::Relaxed);
            *seats = None;
            return None;
        }
        Some(all.iter().filter(|s| !s.left() && !s.done()).cloned().collect())
    }

    /// Who takes part from now on; those going on do so without a break, taking
    /// what is new for them (`take`), those left out are put back. A light that
    /// left by itself, switched off or changed by someone, stays out until it
    /// has been left out here once. False: it is over, and has to be started
    /// anew.
    pub fn set(&self, parts: Vec<(Place, T)>, take: impl Fn(&T, &T)) -> Result<bool, String> {
        let mut seats = held(&self.seats);
        let Some(seats) = seats.as_mut().filter(|_| !self.ended()) else { return Ok(false) };
        for s in seats.iter().filter(|s| !parts.iter().any(|(p, _)| p.id == s.id)) {
            s.out.store(true, Ordering::Relaxed);
            s.leave.store(true, Ordering::Relaxed);
        }
        for (p, own) in parts {
            match seats.iter().position(|s| s.id == p.id) {
                Some(i) if seats[i].out.load(Ordering::Relaxed) => {
                    let first = held(&seats[i].thread).take();
                    seats[i] = Seat::take(p, own, self.clock, self.looks.clone(), first)?;
                }
                Some(i) => take(&seats[i].own, &own),
                None => seats.push(Seat::take(p, own, self.clock, self.looks.clone(), None)?),
            }
        }
        Ok(true)
    }

    /// Whether `id` is taking part now, or not yet back as it was.
    pub fn has(&self, id: &str) -> bool {
        self.seats().iter().any(|s| s.id == id && !s.done())
    }
    /// Whether every light has left: there is nothing more to do.
    pub fn over(&self) -> bool {
        self.seats().iter().all(|s| s.done())
    }
    /// Whether it was told to stop, though a light may not be back yet.
    pub fn ended(&self) -> bool {
        self.end.load(Ordering::Relaxed)
    }

    /// Takes one light out for someone who waits to change it: it is put
    /// back first, or given up after some seconds.
    pub fn release(&self, id: &str) {
        for s in self.seats().iter().filter(|s| s.id == id) {
            s.hurry.store(true, Ordering::Relaxed);
            s.leave.store(true, Ordering::Relaxed);
            let thread = held(&s.thread).take();
            if let Some(t) = thread {
                let _ = t.join();
            }
        }
    }

    /// Ends it: every light is put back as it was. Waits at most `wait` for
    /// them, and those not yet back go on being tried; brings how each then
    /// stood, of those that are.
    pub fn stop(&self, wait: Duration) -> Vec<(String, State)> {
        self.end.store(true, Ordering::Relaxed);
        let seats = self.seats();
        seats.iter().for_each(|s| s.leave.store(true, Ordering::Relaxed));
        let end = Instant::now() + wait;
        while Instant::now() < end && !seats.iter().all(|s| s.done()) {
            sleep(Duration::from_millis(20));
        }
        seats.iter().filter_map(|s| Some((s.id.clone(), held(&s.after).clone()?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::stand_in;
    use super::*;

    #[test]
    fn a_light_is_held_back_for_the_slowest_of_its_room() {
        let ms = Duration::from_millis;
        let of = |l: &[(&str, Option<u64>)]| holds(&l.iter().map(|(r, l)| (r.to_string(), l.map(ms))).collect::<Vec<_>>());
        let by = |l: u64| Some(ms(l));
        assert_eq!(of(&[("Hall", Some(20)), ("Hall", Some(90)), ("Study", Some(35))]), [by(70), by(0), by(0)]);
        // One not known yet, and one far slower than most, are not waited for.
        assert_eq!(of(&[("Hall", None), ("Hall", Some(20)), ("Hall", Some(60)), ("Hall", Some(900))]), [by(0), by(40), by(0), None]);
        assert_eq!(of(&[("Hall", Some(20)), ("Hall", Some(280))]), [by(0), None]);
        let real = [54, 51, 59, 61, 299].map(|l| ("Hall", Some(l)));
        assert_eq!(of(&real), [by(7), by(10), by(2), by(0), None]);
        // Most are slow: the quick one comes as near as it may.
        assert_eq!(of(&[("Hall", Some(20)), ("Hall", Some(280)), ("Hall", Some(290))]), [Some(HELD), by(10), by(0)]);
        assert!(of(&[]).is_empty());
    }

    #[test]
    fn what_was_to_be_shown_is_known_for_a_while() {
        let place = Place { id: "a".into(), address: String::new(), version: String::new(), key: [0; 16] };
        let (seat, ms) = (Seat::take(place, (), Instant::now(), None, None).unwrap(), Duration::from_millis);
        let (start, shade) = (Instant::now(), |hue| Shade { hue, strength: 1000, bright: 500 });
        assert_eq!(seat.shade(start), None);
        (0..200).for_each(|i| seat.tell(start + ms(20 * i), shade(i as u16)));
        assert_eq!(seat.shade(start + ms(3990)), Some(shade(199)));
        assert_eq!(seat.shade(start + ms(3650)), Some(shade(182)));
        assert!(held(&seat.want).len() < 40);
        // The last holds for as long as nothing else comes.
        assert_eq!(seat.shade(start + ms(60_000)), Some(shade(199)));
        seat.tell(start + ms(60_000), shade(7));
        assert_eq!(seat.shade(start + ms(59_900)), Some(shade(199)));
        seat.leave.store(true, Ordering::Relaxed);
    }

    #[test]
    fn the_lights_of_a_room_change_together_though_one_answers_later() {
        let key = *b"0123456789abcdef";
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let bulbs = [("Hall", 10), ("Hall", 80), ("Study", 10)].map(|(room, slow)| {
            let b = stand_in::bulb(Version::V35, key, white.clone());
            b.slow.store(slow, Ordering::Relaxed);
            (room, b)
        });
        let stage: Stage<String> = Stage::new(None);
        let parts = bulbs.iter().enumerate().map(|(i, (room, b))| (Place { id: i.to_string(), address: b.at.to_string(), version: "3.5".into(), key }, room.to_string()));
        assert!(stage.set(parts.collect(), |_, _| ()).unwrap());
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(5500) {
            let (seats, now) = (stage.playing().unwrap(), Instant::now());
            Stage::in_step(&seats, String::clone);
            let hue = (now.duration_since(start).as_millis() / 20 * 3 % 360) as u16;
            seats.iter().for_each(|s| s.tell(now, Shade { hue, strength: 1000, bright: 500 }));
            sleep(Duration::from_millis(10));
        }
        let lags: Vec<u16> = stage.answers().into_iter().filter_map(|a| a.ms).collect();
        println!("they answer after {lags:?} ms");
        assert!(lags.len() == 3 && (8..60).contains(&lags[0]) && (75..130).contains(&lags[1]), "{lags:?}");
        // By how much one was later than the other to show the same.
        let apart = |a: usize, b: usize| {
            let shown = |i: usize| -> Vec<(Instant, Value)> {
                let (when, told) = (bulbs[i].1.when.lock().unwrap(), bulbs[i].1.told.lock().unwrap());
                when.iter().zip(told.iter()).filter(|w| w.0.duration_since(start) > Duration::from_millis(3500)).map(|(w, t)| (*w, t["24"].clone())).collect()
            };
            let (a, b) = (shown(a), shown(b));
            let mut d: Vec<f32> = a.iter().filter_map(|(at, c)| b.iter().find(|(t, d)| d == c && t.max(at).duration_since(*t.min(at)) < Duration::from_secs(1)).map(|(t, _)| if t > at { (*t - *at).as_secs_f32() } else { -(*at - *t).as_secs_f32() } * 1000.0)).collect();
            assert!(d.len() > 8, "told the same at the same tick: {} of {}", d.len(), a.len());
            d.sort_by(f32::total_cmp);
            d[d.len() / 2]
        };
        let (hall, study) = (apart(0, 1), apart(2, 1));
        println!("the hall's lights {hall:.0} ms apart, another room's {study:.0} ms");
        assert!(hall.abs() < 25.0, "{hall}");
        assert!(study > 45.0, "one in another room is not held: {study}");
        stage.stop(Duration::from_secs(5));
        for (_, b) in &bulbs {
            assert_eq!(Value::Object(b.points.lock().unwrap().clone()), white);
        }
    }

    #[test]
    fn a_light_that_falls_silent_is_not_waited_for_and_comes_back() {
        let key = *b"0123456789abcdef";
        let white = json!({ "20": true, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" });
        let bulbs = [10, 70].map(|slow| {
            let b = stand_in::bulb(Version::V35, key, white.clone());
            b.slow.store(slow, Ordering::Relaxed);
            b
        });
        let stage: Stage<String> = Stage::new(None);
        let parts = bulbs.iter().enumerate().map(|(i, b)| (Place { id: i.to_string(), address: b.at.to_string(), version: "3.5".into(), key }, "Hall".to_string()));
        assert!(stage.set(parts.collect(), |_, _| ()).unwrap());
        let start = Instant::now();
        let play = |till: &dyn Fn(&[Answer]) -> bool, what: &str| {
            let end = Instant::now() + Duration::from_secs(8);
            while !till(&stage.answers()) {
                let (seats, now) = (stage.playing().unwrap(), Instant::now());
                assert!(now < end, "{what}: {:?}", stage.answers());
                Stage::in_step(&seats, String::clone);
                let hue = (now.duration_since(start).as_millis() / 20 * 3 % 360) as u16;
                seats.iter().for_each(|s| s.tell(now, Shade { hue, strength: 1000, bright: 500 }));
                sleep(Duration::from_millis(10));
            }
        };
        let hold = |i: usize| *held(&stage.seats()[i].hold);
        play(&|a| a.len() == 2 && a.iter().all(|a| a.ms.is_some()), "both answer");
        play(&|_| hold(0) > Some(Duration::from_millis(40)), "the quick one waits");
        // It hangs in the middle of an order for some seconds.
        bulbs[1].slow.store(3500, Ordering::Relaxed);
        play(&|a| a.iter().any(|a| a.id == "1" && a.ms.is_none()), "it is silent");
        play(&|_| hold(0) == Some(Duration::ZERO), "the quick one waits no more");
        bulbs[1].slow.store(20, Ordering::Relaxed);
        let before = bulbs[1].told.lock().unwrap().len();
        play(&|a| a.iter().all(|a| a.ms.is_some_and(|m| m < 60)) && a.len() == 2, "both again");
        // What had piled up was little.
        let when = bulbs[1].when.lock().unwrap()[before..].to_vec();
        let burst = when.iter().filter(|w| w.duration_since(when[0]) < Duration::from_millis(250)).count();
        assert!(burst <= 9, "{burst} at once");
        stage.stop(Duration::from_secs(5));
        for b in &bulbs {
            assert_eq!(Value::Object(b.points.lock().unwrap().clone()), white);
        }
    }
}

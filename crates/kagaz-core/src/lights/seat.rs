//! What the shows, [`music`](super::music) and [`theatre`](super::theatre),
//! share: the lights taking part. A thread for each sends it the newest
//! [`Shade`] and at the end puts it back as it was, whatever the show; and the
//! bounds on brightening, which hold for all (see the top of `music`).
//!
//! The lights of a room change together. All are told on one clock what there
//! was to show at its tick; and since one light answers sooner than another,
//! the quick ones are told a little later, so that they change with the
//! slowest (see [`holds`]).
//!
//! A light that is not on this network is told through its account ([`Far`]),
//! at a pace that account bears: all of its lights at once, every second or
//! more seldom.

use super::wire::{Key, Link, Points, Trouble, Version, PORT};
use super::{looks::Looks, state, Numbers, State};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
/// How often a light told through its account is looked at, in case someone
/// switched it off, and looked for on this network.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 30_000 });
/// From when on a light that says something else than it was told was changed
/// by someone: at first it may still say how it was.
const SETTLED: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 3000 });
/// A light's word may be about what it was told this long ago.
const ECHO: Duration = Duration::from_secs(10);
const ECHO_FAR: Duration = Duration::from_secs(60);
const SEEK: Duration = Duration::from_millis(if cfg!(test) { 1500 } else { 20_000 });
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
    /// It is told through its account.
    pub far: bool,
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
    /// Taken out, or changed elsewhere.
    Left,
}

/// What a light was told lately, to tell someone else's change from its echo.
struct Own {
    since: Instant,
    back: Duration,
    told: VecDeque<(Instant, Shade)>,
}
impl Own {
    fn new(back: Duration) -> Own {
        Own { since: Instant::now(), back, told: VecDeque::new() }
    }
    fn told(&mut self, shade: Shade) {
        self.told.push_back((Instant::now(), shade));
        while self.told.front().is_some_and(|(t, _)| t.elapsed() > self.back) {
            self.told.pop_front();
        }
    }
    /// What someone else made of the light, if that is what it says: another
    /// mode, or a colour it was not told. None while it is only an echo.
    fn others(&self, n: &Numbers, says: &Points) -> Option<Points> {
        if self.told.is_empty() || self.since.elapsed() < SETTLED {
            return None;
        }
        let of = |keys: &[&str]| -> Points { keys.iter().filter_map(|k| Some((k.to_string(), says.get(*k)?.clone()))).collect() };
        if let Some(mode) = says.get(n.mode).and_then(Value::as_str).filter(|m| *m != "colour") {
            return Some(if mode == "white" { of(&[n.mode, n.bright, n.cool]) } else { of(&[n.mode, "25"]) });
        }
        let (hue, strength, bright) = says.get(n.colour).and_then(Value::as_str).and_then(|c| n.colour(c))?;
        let near = |t: &Shade| {
            let turn = t.hue.abs_diff(hue);
            turn.min(360u16.saturating_sub(turn)) <= 12 && u32::from(t.strength).abs_diff(strength) <= 120 && u32::from(t.bright).abs_diff(bright) <= 120
        };
        if self.told.iter().any(|(_, t)| near(t)) {
            return None;
        }
        let mut p = of(&[n.colour]);
        p.insert(n.mode.into(), json!("colour"));
        Some(p)
    }
}

/// The way to a light that is not on this network: its account's server.
pub trait Far: Send + Sync {
    /// Whether it is already known not to be here, so that it is not looked
    /// for first.
    fn elsewhere(&self) -> bool;
    /// What the server last heard the light say of itself.
    fn read(&self) -> Result<Points, Trouble>;
    /// What of that it heard only since so long ago. Nothing, if it does not
    /// say when.
    fn news(&self, _since: Duration) -> Points {
        Points::new()
    }
    /// Has the server pass this on.
    fn tell(&self, points: &Points) -> Result<(), Trouble>;
    /// How often a light may be told something now. The same for all lights
    /// of an account, so that they change together.
    fn pace(&self) -> Duration;
}

/// A light to take part.
#[derive(Clone)]
pub struct Place {
    pub id: String,
    pub address: String,
    pub version: String,
    pub key: Key,
    /// None: it can be reached on this network only.
    pub far: Option<Arc<dyn Far>>,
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
    far: Option<Arc<dyn Far>>,
    /// How often in a row it did not answer here, and whether it ever did.
    misses: AtomicUsize,
    met: AtomicBool,
    /// How long its server takes, while it is told through that.
    far_lag: Mutex<Option<Duration>>,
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
            far: p.far,
            misses: AtomicUsize::new(0),
            met: AtomicBool::new(false),
            far_lag: Mutex::new(None),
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
        if s == Standing::Playing {
            self.misses.store(0, Ordering::Relaxed);
        } else {
            (*held(&self.lag), *held(&self.far_lag)) = (None, None);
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
        let mut afar = self.far.as_ref().filter(|f| f.elsewhere());
        while !self.left() {
            let end = match afar {
                Some(far) => self.turn_far(&**far, &mut before),
                None => self.turn(&mut before),
            };
            match end {
                Ok(end) => {
                    self.back();
                    return self.stands(end);
                }
                Err(_) => {
                    self.stands(Standing::Away);
                    // Through its account once it is clear that it is not
                    // here: one that was may only be on a weak Wi-Fi.
                    let misses = self.misses.fetch_add(1, Ordering::Relaxed) + 1;
                    let gone = afar.is_none() && (!self.met.load(Ordering::Relaxed) || misses >= 3);
                    afar = self.far.as_ref().filter(|_| gone);
                    if afar.is_some() {
                        continue;
                    }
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
            let mut through = self.far.as_ref().filter(|f| f.elsewhere());
            loop {
                let back = match through {
                    Some(far) => self.put_back_far(&**far, n, was),
                    None => self.open().and_then(|mut l| self.put_back(&mut l, n, was)),
                };
                if back.is_ok() {
                    self.back();
                    break;
                }
                if self.hurry.load(Ordering::Relaxed) {
                    soon.get_or_insert(Instant::now() + HURRIED);
                }
                let until = soon.unwrap_or(end).min(end);
                if Instant::now() >= until {
                    break;
                }
                // The one way and the other in turn; its account is not
                // pressed more than in the show.
                let rest = through.map_or(Duration::from_millis(500), |f| f.pace());
                through = if through.is_some() { None } else { self.far.as_ref() };
                sleep(rest.min(until.saturating_duration_since(Instant::now())));
            }
        }
        self.stands(Standing::Left);
    }

    /// How it is before the show, which is kept; None if it has no colours.
    fn taken(&self, p: Points) -> Option<(Numbers, Points)> {
        let n = Numbers::of(&p)?;
        n.colour(p.get(n.colour)?.as_str()?)?;
        Some((n, match &self.looks {
            Some(l) => l.take(&self.id, &n, p),
            None => p,
        }))
    }

    /// Told through its account, until that fails or the light is here.
    fn turn_far(&self, far: &dyn Far, before: &mut Option<(Numbers, Points)>) -> Result<Standing, Trouble> {
        let p = far.read()?;
        if before.is_none() {
            *before = self.taken(p);
        }
        let Some((n, was)) = before.as_ref() else { return Ok(Standing::Plain) };
        let mut told: Option<(Shade, Instant)> = None;
        let mut own = Own::new(ECHO_FAR);
        let (mut looked, mut sought) = (Instant::now(), Instant::now());
        loop {
            // All lights of the account at the same moments.
            let round = far.pace().max(Duration::from_millis(1));
            let due = self.clock + round * (self.clock.elapsed().as_millis() / round.as_millis() + 1) as u32;
            while !self.left() && Instant::now() < due {
                sleep(due.saturating_duration_since(Instant::now()).min(Duration::from_millis(50)));
            }
            if self.left() {
                break;
            }
            if told.is_some() && looked.elapsed() > LOOK {
                looked = Instant::now();
                if far.read()?.get(n.on) == Some(&json!(false)) {
                    return Ok(Standing::Left);
                }
                if let Some(theirs) = own.others(n, &far.news(own.since.elapsed().saturating_sub(SETTLED))) {
                    // What it was told after that is taken back.
                    far.tell(&theirs)?;
                    return Ok(Standing::Left);
                }
            }
            let Some(want) = self.shade(due) else { continue };
            // One that hardly differs is not worth a message.
            let near = |t: Shade| {
                let turn = t.hue.abs_diff(want.hue);
                turn.min(360u16.saturating_sub(turn)) < 6 && t.strength.abs_diff(want.strength) < 60 && t.bright.abs_diff(want.bright) < 50
            };
            if !told.is_some_and(|(t, at)| near(t) && at.elapsed() < Duration::from_secs(15)) {
                let mut p = Points::new();
                if told.is_none() {
                    p.insert(n.on.into(), json!(true));
                }
                if was.contains_key(n.mode) {
                    p.insert(n.mode.into(), json!("colour"));
                }
                p.insert(n.colour.into(), json!(n.colour_text(want.hue, want.strength as u32, want.bright as u32)));
                let asked = Instant::now();
                far.tell(&p)?;
                told = Some((want, asked));
                own.told(want);
                self.stands(Standing::Playing);
                *held(&self.far_lag) = Some(asked.elapsed());
            }
            // Back on its network it is told here again, which is quicker.
            if sought.elapsed() > SEEK {
                sought = Instant::now();
                // At another place its address can be another device's.
                if self.at.is_some_and(|at| std::net::TcpStream::connect_timeout(&at, Duration::from_millis(250)).is_ok()) && self.open().is_ok() {
                    return Err(Trouble::Away);
                }
            }
        }
        self.stands(Standing::Leaving);
        self.put_back_far(far, n, was)?;
        Ok(Standing::Left)
    }

    fn put_back_far(&self, far: &dyn Far, n: &Numbers, was: &Points) -> Result<(), Trouble> {
        *held(&self.after) = back_far(far, n, was, self.hurry.load(Ordering::Relaxed))?;
        Ok(())
    }

    /// One connection's worth.
    fn turn(&self, before: &mut Option<(Numbers, Points)>) -> Result<Standing, Trouble> {
        let mut link = self.open()?;
        self.met.store(true, Ordering::Relaxed);
        if before.is_none() {
            *before = self.taken(link.read()?);
        }
        let Some((n, was)) = before.as_ref() else { return Ok(Standing::Plain) };
        let mut told: Option<(Shade, Instant)> = None;
        let mut own = Own::new(ECHO);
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
                // So is another colour. What it was told after that, before
                // this was heard, is taken back.
                if let Some(theirs) = own.others(n, &says) {
                    link.tell(&theirs)?;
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
            own.told(want);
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

/// What a light in this mode shows, beside whether it is on.
fn keys_of<'a>(n: &'a Numbers, was: &Points) -> Vec<&'a str> {
    match was.get(n.mode).and_then(Value::as_str) {
        Some("colour") => vec![n.mode, n.colour],
        Some("white") | None => vec![n.mode, n.bright, n.cool],
        // A scene of its own app, with what the scene is.
        Some(_) => vec![n.mode, "25"],
    }
}

/// As [`put_back`], through its account. Nobody says whether the light heard
/// it, so what counts is said twice.
pub(super) fn back_far(far: &dyn Far, n: &Numbers, was: &Points, hurry: bool) -> Result<Option<State>, Trouble> {
    let on = was.get(n.on) == Some(&json!(true));
    let told = |keys: &[&str]| -> Points {
        let look = keys.iter().filter_map(|k| Some((k.to_string(), was.get(*k)?.clone())));
        look.chain([(n.on.to_string(), json!(on))]).collect()
    };
    let colour = was.get(n.mode).and_then(Value::as_str) == Some("colour");
    if !colour && !hurry && was.contains_key(n.colour) {
        far.tell(&told(&[n.colour]))?;
        sleep(Duration::from_millis(500));
    }
    let look = told(&keys_of(n, was));
    far.tell(&look)?;
    if !hurry {
        sleep(Duration::from_millis(700));
        far.tell(&look)?;
    }
    Ok(state(was))
}

/// As it was before, and seen to be. The colour it remembers goes first,
/// on its own: a light told its colour shows it, so its mode has to come
/// after. All of it is written once whatever the light says of itself, which
/// may be old; after that only what still differs.
pub(super) fn put_back(link: &mut Link, n: &Numbers, was: &Points) -> Result<Option<State>, Trouble> {
    let mode = was.get(n.mode).and_then(Value::as_str);
    let keys = keys_of(n, was);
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
        if ![n.on, n.colour].iter().chain(&keys).any(|k| differs(&now, k)) {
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
            let (near, far) = (*held(&s.lag), *held(&s.far_lag));
            let ms = far.or(near).map(|l| l.as_millis().min(u16::MAX as u128) as u16);
            (ms.is_some() || s.silent.load(Ordering::Relaxed)).then(|| Answer { id: s.id.clone(), ms, late: near.is_some() && held(&s.hold).is_none(), far: far.is_some() })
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
        let place = Place { id: "a".into(), address: String::new(), version: String::new(), key: [0; 16], far: None };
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
        let parts = bulbs.iter().enumerate().map(|(i, (room, b))| (Place { id: i.to_string(), address: b.at.to_string(), version: "3.5".into(), key, far: None }, room.to_string()));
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
        let parts = bulbs.iter().enumerate().map(|(i, b)| (Place { id: i.to_string(), address: b.at.to_string(), version: "3.5".into(), key, far: None }, "Hall".to_string()));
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

    /// An account's server, with a light that takes what it is told.
    struct Server {
        points: Mutex<Points>,
        told: Mutex<Vec<(Instant, Points)>>,
        refuses: AtomicBool,
        tries: AtomicUsize,
        elsewhere: bool,
        pace: Duration,
        /// What someone else did, as the server heard it.
        news: Mutex<Points>,
    }
    impl Server {
        fn new(points: &Value, elsewhere: bool, pace: u64) -> Arc<Server> {
            let points = Mutex::new(points.as_object().unwrap().clone());
            Arc::new(Server { points, told: Mutex::default(), refuses: AtomicBool::new(false), tries: AtomicUsize::new(0), elsewhere, pace: Duration::from_millis(pace), news: Mutex::default() })
        }
        fn now(&self) -> Value {
            Value::Object(held(&self.points).clone())
        }
        fn told(&self) -> usize {
            held(&self.told).len()
        }
    }
    impl Far for Server {
        fn elsewhere(&self) -> bool {
            self.elsewhere
        }
        fn read(&self) -> Result<Points, Trouble> {
            Ok(held(&self.points).clone())
        }
        fn news(&self, _: Duration) -> Points {
            held(&self.news).clone()
        }
        fn tell(&self, p: &Points) -> Result<(), Trouble> {
            self.tries.fetch_add(1, Ordering::Relaxed);
            if self.refuses.load(Ordering::Relaxed) {
                return Err(Trouble::Other("too often".into()));
            }
            held(&self.told).push((Instant::now(), p.clone()));
            held(&self.points).extend(p.clone());
            Ok(())
        }
        fn pace(&self) -> Duration {
            self.pace
        }
    }

    const KEY: Key = *b"0123456789abcdef";
    fn white(on: bool) -> Value {
        json!({ "20": on, "21": "white", "22": 505, "23": 400, "24": "000003e803e8" })
    }
    /// Nobody listens there.
    const NOWHERE: &str = "127.0.0.1:1";
    fn stage(lights: &[(&str, &Arc<Server>)]) -> Stage<String> {
        let stage: Stage<String> = Stage::new(None);
        let part = |(i, (at, far)): (usize, &(&str, &Arc<Server>))| (Place { id: i.to_string(), address: at.to_string(), version: "3.5".into(), key: KEY, far: Some((*far).clone()) }, "Hall".to_string());
        assert!(stage.set(lights.iter().enumerate().map(part).collect(), |_, _| ()).unwrap());
        stage
    }
    /// The show goes on until `till`, or too long.
    fn show(stage: &Stage<String>, what: &str, till: impl Fn() -> bool) {
        let start = Instant::now();
        while !till() {
            assert!(start.elapsed() < Duration::from_secs(12), "{what}: {:?}", stage.lights());
            let Some(seats) = stage.playing() else { return };
            let hue = (stage.clock.elapsed().as_millis() / 20 * 3 % 360) as u16;
            seats.iter().for_each(|s| s.tell(Instant::now(), Shade { hue, strength: 1000, bright: 500 }));
            sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn lights_elsewhere_follow_through_their_account_together_and_go_back() {
        let (a, b) = (Server::new(&white(true), true, 250), Server::new(&white(false), true, 250));
        let stage = stage(&[(NOWHERE, &a), (NOWHERE, &b)]);
        show(&stage, "both follow", || a.told() >= 8 && b.told() >= 8);
        assert!(stage.answers().iter().all(|a| a.far && !a.late) && stage.answers().len() == 2);
        {
            let (a, b) = (held(&a.told), held(&b.told));
            assert!(a[0].1["20"] == true && b[0].1["20"] == true && a[1].1["21"] == "colour" && !a[1].1.contains_key("20"));
            for (x, y) in a.iter().zip(b.iter()) {
                assert_eq!(x.1["24"], y.1["24"]);
                assert!(x.0.max(y.0) - x.0.min(y.0) < Duration::from_millis(60));
            }
            // Never more often than the account bears.
            assert!(a.windows(2).all(|w| w[1].0 - w[0].0 > Duration::from_millis(180)));
        }
        let after = stage.stop(Duration::from_secs(5));
        assert_eq!((a.now(), b.now()), (white(true), white(false)));
        assert_eq!(after.iter().map(|(_, s)| s.on).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn what_hardly_changes_is_not_sent_and_one_switched_off_leaves() {
        let s = Server::new(&white(true), true, 50);
        let stage = stage(&[(NOWHERE, &s)]);
        let same = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                stage.seats()[0].tell(Instant::now(), Shade { hue: 358 + (ms % 3) as u16 % 2, strength: 1000, bright: 500 });
                sleep(Duration::from_millis(10));
            }
        };
        same(700);
        same(100);
        assert_eq!(s.told(), 1);
        held(&s.points).insert("20".into(), json!(false));
        same(900);
        assert!(stage.seats()[0].done());
        // It stays as that person left it.
        assert_eq!((s.told(), s.now()["20"].clone()), (1, json!(false)));
    }

    #[test]
    fn a_light_someone_gives_another_look_is_theirs() {
        let (here, far) = (stand_in::bulb(Version::V35, KEY, white(true)), Server::new(&white(true), true, 100));
        let other = Server::new(&white(true), true, 100);
        let stage = stage(&[(&here.at.to_string(), &Server::new(&white(true), false, 100)), (NOWHERE, &far), (NOWHERE, &other)]);
        let start = Instant::now();
        show(&stage, "they follow", || start.elapsed() > Duration::from_millis(1500));
        assert!(stage.lights().iter().all(|l| l.1 == Standing::Playing), "its own echo takes none out: {:?}", stage.lights());
        // White by voice at home, and blue from its own app elsewhere.
        here.points.lock().unwrap().extend(json!({ "21": "white", "22": 300, "23": 1000 }).as_object().unwrap().clone());
        held(&far.news).extend(json!({ "24": "00f0006403e8" }).as_object().unwrap().clone());
        show(&stage, "they left", || stage.seats()[0].done() && stage.seats()[1].done());
        let now = here.points.lock().unwrap().clone();
        assert_eq!((&now["21"], &now["22"], &now["23"], &now["20"]), (&json!("white"), &json!(300), &json!(1000), &json!(true)));
        assert_eq!((far.now()["21"].clone(), far.now()["24"].clone()), (json!("colour"), json!("00f0006403e8")));
        // The third goes on, and they stay as they were given.
        let n = other.told();
        show(&stage, "the other goes on", || other.told() > n + 2);
        stage.stop(Duration::from_secs(5));
        assert_eq!((other.now(), here.points.lock().unwrap()["22"].clone()), (white(true), json!(300)));
    }

    #[test]
    fn only_what_it_was_not_told_is_someone_elses() {
        let shade = |hue| Shade { hue, strength: 1000, bright: 500 };
        let says = |v: Value| v.as_object().unwrap().clone();
        let mut own = Own::new(ECHO);
        own.told(shade(355));
        // Too early: it may still say how it was.
        assert_eq!(own.others(&super::super::NOW, &says(json!({ "21": "white" }))), None);
        own.since = Instant::now().checked_sub(SETTLED * 2).unwrap();
        own.told(shade(90));
        let of = |v: Value| own.others(&super::super::NOW, &says(v));
        for echo in [json!({}), json!({ "20": true }), json!({ "21": "colour" }), json!({ "24": "005a03e801f4" }), json!({ "24": "000303de01ea" }), json!({ "22": 10 })] {
            assert_eq!(of(echo.clone()), None, "{echo}");
        }
        assert_eq!(of(json!({ "24": "00c803e801f4" })), Some(says(json!({ "24": "00c803e801f4", "21": "colour" }))));
        assert!(of(json!({ "24": "005a03e80064" })).is_some());
        assert_eq!(of(json!({ "21": "scene", "25": "00", "22": 5 })), Some(says(json!({ "21": "scene", "25": "00" }))));
    }

    #[test]
    fn a_light_not_found_here_goes_through_its_account_and_comes_back_here() {
        // Kagaz does not know yet that it is elsewhere.
        let s = Server::new(&white(true), false, 100);
        let one = stage(&[(NOWHERE, &s)]);
        show(&one, "through its account", || s.told() >= 3);
        one.stop(Duration::from_secs(8));
        assert_eq!(s.now(), white(true));

        // Thought to be elsewhere, it answers here: told here from then on.
        let (bulb, s) = (stand_in::bulb(Version::V35, KEY, white(true)), Server::new(&white(true), true, 100));
        let one = stage(&[(&bulb.at.to_string(), &s)]);
        show(&one, "told here", || bulb.told.lock().unwrap().len() > 8);
        let far = s.told();
        assert!(far >= 3);
        show(&one, "more here", || bulb.told.lock().unwrap().len() > 16);
        assert_eq!(s.told(), far);
        assert!(one.answers().iter().all(|a| !a.far));
        one.stop(Duration::from_secs(8));
        assert_eq!(Value::Object(bulb.points.lock().unwrap().clone()), white(true));

        // Another device at its address, with another key, is not it.
        let (other, s) = (stand_in::bulb(Version::V35, *b"fedcba9876543210", white(true)), Server::new(&white(true), true, 100));
        let one = stage(&[(&other.at.to_string(), &s)]);
        let start = Instant::now();
        show(&one, "goes on through its account", || start.elapsed() > Duration::from_secs(5));
        assert!(one.lights()[0].1 == Standing::Playing && other.told.lock().unwrap().is_empty());
        one.stop(Duration::from_secs(8));
        assert_eq!(s.now(), white(true));
    }

    #[test]
    fn a_refusing_account_is_not_pressed_and_the_light_still_goes_back() {
        let s = Server::new(&white(true), true, 400);
        let stage = stage(&[(NOWHERE, &s)]);
        show(&stage, "it follows", || s.told() >= 2);
        s.refuses.store(true, Ordering::Relaxed);
        s.tries.store(0, Ordering::Relaxed);
        stage.stop(Duration::from_millis(2500));
        let tries = s.tries.load(Ordering::Relaxed);
        assert!((1..=7).contains(&tries), "{tries}");
        s.refuses.store(false, Ordering::Relaxed);
        let end = Instant::now() + Duration::from_secs(8);
        while !stage.over() {
            assert!(Instant::now() < end);
            sleep(Duration::from_millis(20));
        }
        assert_eq!(s.now(), white(true));
    }
}

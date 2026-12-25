//! The sound of chosen apps in an online meeting, with the person's voice:
//! a microphone of Kagaz's own, "Kagaz microphone", which they choose in the
//! meeting app (Linux, PipeWire). Apart from the TV's (`sound.rs`), whose
//! choices and view of the sound system it shares.
//!
//! Nothing is moved: an app plays on here, where the person hears it, and
//! its sound is copied. Kagaz joins the ways itself, each by hand:
//!
//! ```text
//! chosen apps ------------------------> apps  --gate--+
//! real microphone -> echo remover ----> voice --mute--+--> Kagaz microphone
//! computer's output ---^ (taken out of the voice)
//! ```
//!
//! - Nothing else can come in: neither input is joined to by itself, and the
//!   gate passes sound only while all that is joined is a chosen app's.
//! - The meeting's own sound never goes back into it: an app that listens to
//!   this microphone is left out, chosen or not, or the others would hear
//!   themselves.
//! - The real microphone is open only while this one is there. Kagaz's own is
//!   never taken for it, also where the system's choice is Kagaz's.
//! - When Kagaz ends, however it does, all of it is gone, and the meeting app
//!   goes on with the system's microphone.

use super::launchers::{self, Launcher, Who};
use super::sound::{follower, number, pass_on, text, Fate, Graph, News, Rules, Stream};
use super::App;
use crate::tv::pw::{self, EchoRemover, VideoStream};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Its name in a meeting app's list. The one below is what such an app
/// remembers its choice by, so it stays the same.
pub const TITLE: &str = "Kagaz microphone";
const NODE: &str = "kagaz-microphone";

/// Samples of stereo sound in a millisecond.
const MS: usize = 48 * 2;

pub fn available() -> bool {
    let has = |tool: &str| Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success());
    pw::loads_source() && has("pw-dump") && has("pw-link")
}

/// How it is now, for the page.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The apps that listen to it.
    pub used_by: Vec<App>,
    /// How many programs of no known app do.
    pub used_by_others: usize,
    /// The real microphone the voice comes from.
    pub voice: Option<String>,
    pub muted: bool,
    /// What the computer plays is taken out of the voice.
    pub echo_removed: bool,
    pub failed: Option<String>,
}

/// Sound on its way from one part of PipeWire's round to the next. It waits
/// for a little to gather, as the two do not run at the same moment.
#[derive(Default)]
struct Pipe {
    samples: VecDeque<i16>,
    flowing: bool,
}

impl Pipe {
    const SPARE: usize = 10 * MS;
    const MOST: usize = 120 * MS;

    fn push(&mut self, x: &[i16]) {
        self.samples.extend(x);
        let extra = self.samples.len().saturating_sub(Self::MOST);
        if extra > 0 {
            // Nobody took it for a while; what comes next is what counts.
            self.samples.drain(..(extra + Self::MOST / 2) & !1);
        }
    }

    fn clear(&mut self) {
        self.samples.clear();
        self.flowing = false;
    }

    /// Adds what is due to `out`.
    fn add_to(&mut self, out: &mut [i32]) {
        if !self.flowing && self.samples.len() < out.len() + Self::SPARE {
            return;
        }
        self.flowing = self.samples.len() >= out.len();
        let n = out.len().min(self.samples.len());
        for (o, s) in out.iter_mut().zip(self.samples.drain(..n)) {
            *o += i32::from(s);
        }
    }
}

/// Two loud sounds together: bent over near the top, not cut off there.
fn within_range(x: i32) -> i16 {
    const KNEE: f32 = 26_000.0;
    const REST: f32 = 32_767.0 - KNEE;
    let v = x as f32;
    let over = v.abs() - KNEE;
    if over <= 0.0 {
        return x as i16;
    }
    ((KNEE + REST * (over / (over + REST))) * v.signum()) as i16
}

struct Shared {
    stop: AtomicBool,
    /// The apps' sound passes.
    open: AtomicBool,
    /// The voice does.
    speaking: AtomicBool,
    rules: Mutex<Rules>,
    apps: Mutex<Pipe>,
    voice: Mutex<Pipe>,
    status: Mutex<Status>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The microphone, there until this is dropped.
pub struct Microphone {
    shared: Arc<Shared>,
    tell: Sender<News>,
    follower: Option<Child>,
    threads: Vec<JoinHandle<()>>,
}

impl Microphone {
    /// `changed` is called when [`Microphone::status`] is another.
    pub fn start(rules: Rules, muted: bool, changed: impl Fn() + Send + 'static) -> Result<Microphone, String> {
        let id = format!("kagaz-meeting-{:016x}", u64::from_be_bytes(crate::tv::miracast::random_bytes()));
        let names = Names { apps: format!("{id}-apps"), voice: format!("{id}-voice"), heard: format!("{id}-heard"), clean: format!("{id}-clean"), played: format!("{id}-played") };
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            open: AtomicBool::new(false),
            speaking: AtomicBool::new(!muted),
            rules: Mutex::new(rules),
            apps: Mutex::default(),
            voice: Mutex::default(),
            status: Mutex::new(Status { muted, ..Default::default() }),
        });
        let s = shared.clone();
        let apps = VideoStream::sound_input_in(&id, &names.apps, move |x| {
            if s.open.load(Ordering::SeqCst) {
                lock(&s.apps).push(x);
            }
        })?;
        let s = shared.clone();
        let voice = VideoStream::sound_input_in(&id, &names.voice, move |x| {
            if s.speaking.load(Ordering::SeqCst) {
                lock(&s.voice).push(x);
            }
        })?;
        // Without it the voice goes as it is, and the page says so.
        let echo = EchoRemover::new(&id, &names.heard, &names.clean, &names.played, true).map_err(|e| eprintln!("kagaz: {e}")).ok();
        let s = shared.clone();
        let mut mix: Vec<i32> = Vec::new();
        let out = VideoStream::sound_source(&id, NODE, TITLE, move |out| {
            mix.clear();
            mix.resize(out.len(), 0);
            if s.open.load(Ordering::SeqCst) {
                lock(&s.apps).add_to(&mut mix);
            }
            if s.speaking.load(Ordering::SeqCst) {
                lock(&s.voice).add_to(&mut mix);
            }
            for (o, m) in out.iter_mut().zip(&mix) {
                *o = within_range(*m);
            }
        })?;
        let (tell, news) = mpsc::channel();
        let (follower, heard) = follower()?;
        // From here on a failure drops this, which ends it all.
        let mut mic = Microphone { shared: shared.clone(), tell: tell.clone(), follower: Some(follower), threads: Vec::new() };
        let mut thread = |name: &str, run: Box<dyn FnOnce() + Send>| -> Result<(), String> {
            mic.threads.push(std::thread::Builder::new().name(name.into()).spawn(run).map_err(|e| e.to_string())?);
            Ok(())
        };
        thread("kagaz-meeting-news", Box::new(move || pass_on(heard, tell)))?;
        thread(
            "kagaz-meeting-ways",
            Box::new(move || {
                let mut ways = Ways { shared, names, graph: Graph::default(), known: HashMap::new(), asked: Asked::default() };
                ways.follow(news, echo.is_some(), changed);
                // The microphone first: nobody hears the rest go.
                drop(out);
                drop((apps, voice, echo));
            }),
        )?;
        Ok(mic)
    }

    /// Another choice, at once: no app passes until it is in effect.
    pub fn set(&self, rules: Rules) {
        {
            let mut now = lock(&self.shared.rules);
            if *now == rules {
                return;
            }
            *now = rules;
            self.shared.open.store(false, Ordering::SeqCst);
        }
        lock(&self.shared.apps).clear();
        let _ = self.tell.send(News::Rules);
    }

    /// The voice off or on; the apps go on.
    pub fn mute(&self, on: bool) {
        self.shared.speaking.store(!on, Ordering::SeqCst);
        lock(&self.shared.voice).clear();
        lock(&self.shared.status).muted = on;
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.shared.open.store(false, Ordering::SeqCst);
        self.shared.speaking.store(false, Ordering::SeqCst);
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.tell.send(News::Rules);
        if let Some(mut c) = self.follower.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

struct Names {
    apps: String,
    voice: String,
    heard: String,
    clean: String,
    played: String,
}

/// Joins what is to be joined, and parts what is not.
struct Ways {
    shared: Arc<Shared>,
    names: Names,
    graph: Graph,
    known: HashMap<Stream, Who>,
    asked: Asked,
}

/// Two ports, and whether they are to be joined or parted.
type Change = (u64, u64, bool);

/// What PipeWire was asked for and has not told yet. A change it does not
/// make (a program that went just then) is asked for again, a few times;
/// after that the rest goes on without it.
#[derive(Default)]
struct Asked(HashMap<Change, (u32, Instant)>);

impl Asked {
    const EACH: Duration = Duration::from_secs(1);
    const TIMES: u32 = 3;

    /// Forgets those that are done or no longer wanted.
    fn keep(&mut self, wanted: &[Change]) {
        self.0.retain(|c, _| wanted.contains(c));
    }

    /// Whether to ask for `c` now.
    fn ask(&mut self, c: Change, now: Instant) -> bool {
        let (times, last) = self.0.entry(c).or_insert((0, now));
        let due = *times == 0 || *times < Self::TIMES && now.duration_since(*last) >= Self::EACH;
        if due {
            (*times, *last) = (*times + 1, now);
        }
        due
    }

    /// Whether `c` can still come at any moment.
    fn on_its_way(&self, c: &Change, now: Instant) -> bool {
        self.0.get(c).is_some_and(|(_, last)| now.duration_since(*last) < Self::EACH)
    }

    fn waits(&self) -> bool {
        self.0.values().any(|(times, last)| *times < Self::TIMES || last.elapsed() < Self::EACH * 2)
    }
}

impl Ways {
    fn follow(&mut self, news: mpsc::Receiver<News>, echo: bool, changed: impl Fn()) {
        let mut launchers = launchers::all();
        let mut read = Instant::now();
        while !self.shared.stop.load(Ordering::SeqCst) {
            match news.recv_timeout(Duration::from_millis(500)) {
                Ok(News::Graph(v)) => self.graph.take(v),
                Ok(News::Rules) => {}
                Err(RecvTimeoutError::Timeout) if self.asked.waits() => {}
                Err(RecvTimeoutError::Timeout) => continue,
                Ok(News::Gone) | Err(RecvTimeoutError::Disconnected) => {
                    if !self.shared.stop.load(Ordering::SeqCst) {
                        self.shared.open.store(false, Ordering::SeqCst);
                        self.shared.speaking.store(false, Ordering::SeqCst);
                        lock(&self.shared.status).failed = Some("the computer's sound system stopped answering".into());
                        changed();
                    }
                    return;
                }
            }
            for n in news.try_iter() {
                if let News::Graph(v) = n {
                    self.graph.take(v);
                }
            }
            let streams: Vec<Stream> = self.graph.streams().map(|(s, _)| s).collect();
            if streams.iter().any(|s| !self.known.contains_key(s)) && read.elapsed() > Duration::from_secs(10) {
                (launchers, read) = (launchers::all(), Instant::now());
            }
            if self.settle(&streams, &launchers, echo) {
                changed();
            }
        }
    }

    /// Whether the status is another now.
    fn settle(&mut self, streams: &[Stream], launchers: &[Launcher], echo: bool) -> bool {
        let rules = lock(&self.shared.rules).clone();
        let Some(mic) = self.graph.named(NODE) else { return false };
        // ---- who listens
        let listeners = listeners(&self.graph, mic);
        self.known.retain(|s, _| streams.contains(s) || listeners.contains(s));
        for s in streams.iter().chain(&listeners) {
            if !self.known.contains_key(s) {
                if let Some(who) = self.graph.who(*s) {
                    self.known.insert(*s, who);
                }
            }
        }
        let who = |s: &Stream| self.known.get(s);
        let mut status = Status { echo_removed: echo, ..Default::default() };
        for l in &listeners {
            match who(l).and_then(|w| launchers::app_of(w, launchers)) {
                Some(a) if status.used_by.iter().any(|b| b.id == a.id) => {}
                Some(a) => status.used_by.push(a),
                None => status.used_by_others += 1,
            }
        }
        status.used_by.sort_by(|a, b| a.id.cmp(&b.id));
        let listening: Vec<&Who> = listeners.iter().filter_map(who).collect();
        // ---- the apps
        let goes = |s: &&Stream| who(s).is_some_and(|w| rules.fate(w, launchers) == Fate::Tv && !in_meeting(w, &listening, launchers));
        let allowed: Vec<u64> = streams.iter().filter(goes).map(|s| s.id).collect();
        let mut wanted: Vec<(u64, u64)> = Vec::new();
        let mine = |name: &str| self.graph.named(name);
        let apps = mine(&self.names.apps);
        if let Some(to) = apps {
            for s in &allowed {
                wanted.extend(self.pairs(*s, to));
            }
        }
        // ---- the voice
        let (voice, real) = (mine(&self.names.voice), real_microphone(&self.graph));
        if let (Some(voice), Some((real, name))) = (voice, &real) {
            let (heard, clean) = (mine(&self.names.heard), mine(&self.names.clean));
            match (echo, heard, clean) {
                (true, Some(heard), Some(clean)) => {
                    wanted.extend(self.pairs(*real, heard));
                    wanted.extend(self.pairs(clean, voice));
                }
                (true, ..) => {}
                (false, ..) => wanted.extend(self.pairs(*real, voice)),
            }
            status.voice = Some(name.clone());
        }
        // ---- joined and parted, each asked for once
        let inputs: Vec<u64> = [apps, voice, mine(&self.names.heard)].into_iter().flatten().collect();
        let now: HashSet<(u64, u64)> = inputs.iter().flat_map(|i| links_into(&self.graph, *i)).collect();
        let part = now.iter().filter(|l| !wanted.contains(l)).map(|l| (l.0, l.1, false));
        let join = wanted.iter().filter(|l| !now.contains(l)).map(|l| (l.0, l.1, true));
        let changes: Vec<Change> = part.chain(join).collect();
        self.asked.keep(&changes);
        let due: Vec<Change> = changes.iter().copied().filter(|c| self.asked.ask(*c, Instant::now())).collect();
        // Shut while an app's way changes: a number can be another's by the
        // time PipeWire is told it, and what it then says shows whose.
        let an_apps = |c: &&Change| apps.is_some() && owner(&self.graph, c.1) == apps;
        let still = !changes.iter().filter(an_apps).any(|c| self.asked.on_its_way(c, Instant::now()));
        if !still {
            self.shared.open.store(false, Ordering::SeqCst);
        }
        for (a, b, on) in due {
            link(a, b, on);
        }
        let only = apps.is_some_and(|to| self.graph.joined(to).all(|from| allowed.contains(&from)));
        {
            // Under the lock, so that a choice made meanwhile keeps it shut.
            let now = lock(&self.shared.rules);
            self.shared.open.store(still && only && *now == rules && !self.shared.stop.load(Ordering::SeqCst), Ordering::SeqCst);
        }
        let mut was = lock(&self.shared.status);
        status.muted = was.muted;
        let other = *was != status;
        *was = status;
        other
    }

    /// The ports to join for all of node `from` to reach node `to`.
    fn pairs(&self, from: u64, to: u64) -> Vec<(u64, u64)> {
        let (from, to) = (ports(&self.graph, from, "output"), ports(&self.graph, to, "input"));
        pair(&from, &to)
    }
}

/// An app that listens to Kagaz's microphone is in the meeting: its own sound
/// is the others'.
fn in_meeting(w: &Who, listening: &[&Who], launchers: &[Launcher]) -> bool {
    listening.iter().any(|l| {
        w.runs.as_ref().zip(l.runs.as_ref()).is_some_and(|(a, b)| a.is(b))
            || launchers::app_of(l, launchers).is_some_and(|a| {
                let names: Vec<String> = a.names.iter().cloned().chain([a.id]).collect();
                launchers::can_be(w, &names, launchers)
            })
    })
}

/// The streams that take sound from node `mic`.
fn listeners(g: &Graph, mic: u64) -> Vec<Stream> {
    let mut to: Vec<u64> = g.0.values().filter(|o| o["info"]["output-node-id"].as_u64() == Some(mic)).filter_map(|o| o["info"]["input-node-id"].as_u64()).collect();
    to.sort();
    to.dedup();
    to.into_iter().filter_map(|id| Some(Stream { id, serial: number(g.props(id), "object.serial")? })).collect()
}

/// The microphone the system uses, by number and as people know it; the best
/// of the others where that is Kagaz's own.
fn real_microphone(g: &Graph) -> Option<(u64, String)> {
    let all = || {
        g.0.iter().filter(|(_, o)| {
            let p = &o["info"]["props"];
            text(p, "media.class") == Some("Audio/Source") && !text(p, "node.name").unwrap_or("").starts_with("kagaz-")
        })
    };
    let default = g
        .0
        .values()
        .find(|o| text(&o["props"], "metadata.name") == Some("default"))
        .and_then(|o| o["metadata"].as_array()?.iter().find(|e| e["key"] == "default.audio.source")?["value"]["name"].as_str());
    let chosen = all().find(|(_, o)| default.is_some() && text(&o["info"]["props"], "node.name") == default);
    let (id, o) = chosen.or_else(|| all().max_by_key(|(id, o)| (number(&o["info"]["props"], "priority.session"), **id)))?;
    let p = &o["info"]["props"];
    let name = ["node.description", "node.nick", "node.name"].iter().find_map(|k| text(p, k)).unwrap_or("Microphone");
    Some((*id, name.to_string()))
}

/// The ports of a node, with what each carries ("FL", "MONO", ...).
fn ports(g: &Graph, node: u64, direction: &str) -> Vec<(u64, String)> {
    let mut found: Vec<(u64, String)> =
        g.0.iter()
            .filter(|(_, o)| o["type"].as_str().is_some_and(|t| t.ends_with(":Port")) && o["info"]["direction"] == direction)
            .filter(|(_, o)| number(&o["info"]["props"], "node.id") == Some(node))
            .filter(|(_, o)| text(&o["info"]["props"], "port.monitor") != Some("true") && o["info"]["props"]["port.monitor"] != true)
            .map(|(id, o)| (*id, text(&o["info"]["props"], "audio.channel").unwrap_or("").to_string()))
            .collect();
    found.sort();
    found
}

/// Each channel to its side, one in the middle to both. The deep one of a
/// surround sound is left out, as elsewhere when it becomes stereo.
fn pair(from: &[(u64, String)], to: &[(u64, String)]) -> Vec<(u64, u64)> {
    let side = |s: &str| to.iter().find(|(_, c)| c == s).map(|(id, _)| *id);
    let (Some(l), Some(r)) = (side("FL"), side("FR")) else { return Vec::new() };
    let mut out = Vec::new();
    let known = from.iter().any(|(_, c)| ["FL", "FR", "MONO"].contains(&c.as_str()));
    for (i, (id, c)) in from.iter().enumerate() {
        match c.as_str() {
            "FL" | "SL" | "RL" | "FLC" => out.push((*id, l)),
            "FR" | "SR" | "RR" | "FRC" => out.push((*id, r)),
            "MONO" | "FC" | "RC" => out.extend([(*id, l), (*id, r)]),
            // Channels without a side (a studio's sound card): the first.
            _ if !known && i == 0 => out.extend([(*id, l), (*id, r)]),
            _ => {}
        }
    }
    out
}

fn links_into(g: &Graph, node: u64) -> Vec<(u64, u64)> {
    let mine = |o: &&serde_json::Value| o["info"]["input-node-id"].as_u64() == Some(node);
    g.0.values().filter(mine).filter_map(|o| Some((o["info"]["output-port-id"].as_u64()?, o["info"]["input-port-id"].as_u64()?))).collect()
}

/// The node a port is of.
fn owner(g: &Graph, port: u64) -> Option<u64> {
    number(g.props(port), "node.id")
}

fn link(from: u64, to: u64, on: bool) {
    let mut c = Command::new("pw-link");
    if !on {
        c.arg("-d");
    }
    match c.args([from.to_string(), to.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        // One that went meanwhile is told by PipeWire next.
        Ok(_) => {}
        Err(e) => eprintln!("kagaz: a sound could not be joined to the meeting: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launchers::Program;
    use serde_json::json;

    #[test]
    fn a_pipe_waits_a_little_then_flows() {
        let mut p = Pipe::default();
        let mut out = vec![0i32; 20 * MS];
        p.push(&vec![5; 20 * MS]);
        p.add_to(&mut out);
        assert!(out.iter().all(|v| *v == 0), "not yet: nothing is spare");
        p.push(&vec![5; 20 * MS]);
        p.add_to(&mut out);
        assert!(out.iter().all(|v| *v == 5));
        p.add_to(&mut out);
        assert!(out.iter().all(|v| *v == 10), "added to what is there");
        // Dry: it gathers again before it goes on.
        p.push(&[5; 2 * MS]);
        out.fill(0);
        p.add_to(&mut out);
        assert_eq!(out.iter().filter(|v| **v == 5).count(), 2 * MS);
        p.push(&vec![5; 20 * MS]);
        out.fill(0);
        p.add_to(&mut out);
        assert!(out.iter().all(|v| *v == 0));
        // Never far behind.
        for _ in 0..50 {
            p.push(&[1; 20 * MS]);
        }
        assert!(p.samples.len() <= Pipe::MOST && p.samples.len() % 2 == 0);
    }

    #[test]
    fn a_way_refused_is_asked_again_and_then_left() {
        let (mut a, c, t) = (Asked::default(), (1, 2, true), Instant::now());
        let after = |ms: u64| t + Duration::from_millis(ms);
        assert!(a.ask(c, t) && !a.ask(c, after(500)));
        assert!(a.on_its_way(&c, after(500)) && !a.on_its_way(&c, after(1500)));
        assert!(a.ask(c, after(1500)) && a.ask(c, after(3000)));
        assert!(!a.ask(c, after(9000)) && !a.on_its_way(&c, after(9000)), "left");
        // Once it is no longer to be done, all is as before.
        a.keep(&[]);
        assert!(a.ask(c, after(9000)));
    }

    #[test]
    fn loud_sounds_together_stay_in_range() {
        assert_eq!(within_range(20_000), 20_000);
        assert_eq!(within_range(-26_000), -26_000);
        let all: Vec<i16> = (0..70_000).step_by(100).map(within_range).collect();
        assert!(all.windows(2).all(|w| w[0] <= w[1]) && *all.last().unwrap() > 31_000);
        assert!(within_range(-65_536) < -31_000);
    }

    #[test]
    fn channels_go_to_their_side() {
        let p = |list: &[(u64, &str)]| list.iter().map(|(i, c)| (*i, c.to_string())).collect::<Vec<_>>();
        let to = p(&[(8, "FL"), (9, "FR")]);
        assert_eq!(pair(&p(&[(1, "FL"), (2, "FR")]), &to), [(1, 8), (2, 9)]);
        assert_eq!(pair(&p(&[(1, "MONO")]), &to), [(1, 8), (1, 9)]);
        assert_eq!(pair(&p(&[(1, "FL"), (2, "FR"), (3, "FC"), (4, "LFE")]), &to), [(1, 8), (2, 9), (3, 8), (3, 9)]);
        assert_eq!(pair(&p(&[(1, "AUX0"), (2, "AUX1")]), &to), [(1, 8), (1, 9)]);
        assert!(pair(&p(&[(1, "FL")]), &[]).is_empty());
    }

    #[test]
    fn the_voice_is_never_kagazs_own() {
        let node = |id: u64, name: &str, rank: u64| json!({ "id": id, "type": "PipeWire:Interface:Node", "info": { "props": { "media.class": "Audio/Source", "node.name": name, "node.description": name, "priority.session": rank } } });
        let default = |name: &str| json!({ "id": 3, "type": "PipeWire:Interface:Metadata", "props": { "metadata.name": "default" }, "metadata": [{ "subject": 0, "key": "default.audio.source", "value": { "name": name } }] });
        let mut g = Graph::default();
        g.take(json!([node(5, NODE, 1), default(NODE)]));
        assert_eq!(real_microphone(&g), None);
        g.take(json!([node(6, "built-in", 2000), node(7, "headset", 2010)]));
        assert_eq!(real_microphone(&g), Some((7, "headset".into())));
        g.take(json!([default("built-in")]));
        assert_eq!(real_microphone(&g), Some((6, "built-in".into())));
        g.take(json!([default("gone")]));
        assert_eq!(real_microphone(&g), Some((7, "headset".into())));
    }

    #[test]
    fn the_meetings_own_sound_stays_out() {
        let file = |f: &str| Who { runs: Some(Program::File(f.into())), ..Default::default() };
        let l = |id: &str, f: &str| Launcher { id: id.into(), name: id.into(), icon: String::new(), shown: true, runs: Some(Program::File(f.into())) };
        let ls = [l("meet.desktop", "/opt/meet/meet"), l("music.desktop", "/opt/music/music")];
        let meet = file("/opt/meet/meet");
        assert!(in_meeting(&file("/opt/meet/sound-helper"), &[&meet], &ls));
        assert!(!in_meeting(&file("/opt/music/music"), &[&meet], &ls));
        assert!(!in_meeting(&file("/opt/music/music"), &[], &ls));
        // One the system does not list is still itself.
        let odd = file("/home/user/tool/tool");
        assert!(in_meeting(&odd, &[&odd], &ls));
    }
}

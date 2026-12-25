//! The sound of chosen apps to a TV, the rest left on the computer (Linux,
//! PipeWire). Apart from ordinary mirroring's sound (`tv/sound.rs`), which
//! takes the whole computer's.
//!
//! Kagaz has an input of its own, which is no output in the system's list
//! and which nothing plays into by itself. Each stream of an allowed app is
//! pointed at it, one by one, so the app goes quiet here and is heard there;
//! everything else plays on as before. So an app hidden, unknown or new is
//! never sent by default: it would have to be pointed there by name.
//!
//! The input's name is new each time and is given to PipeWire as a name, as
//! WirePlumber remembers only a number's target: it keeps an app's last
//! output by the name the app gives itself, which several apps can share,
//! and would send the next one there too.
//!
//! A gate stands behind the input as well: sound passes only while every
//! stream joined to it is an allowed one, and not at all from the moment
//! the choice changes until that is seen again.
//!
//! PipeWire is followed and told through its own tools, `pw-dump` and
//! `pw-metadata`. Should Kagaz end unexpectedly, its input goes and the
//! apps' sound comes back to the computer.

use super::launchers::{self, Launcher, Who};
use super::App;
use crate::tv::miracast::external;
use crate::tv::pw::VideoStream;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::BufReader;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
/// 20 ms of stereo sound, in samples (both channels).
const PACKET: usize = RATE / 50 * 2;

/// How long a sound plays here before it is pointed at the TV. One moved
/// while its app is still setting it up can stay silent for good (seen with
/// PulseAudio apps, one start in six).
const SETTLED: Duration = Duration::from_millis(250);

/// Whether this computer has what it takes.
pub fn available() -> bool {
    let has = |tool: &str| Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success());
    crate::tv::pw::loads() && has("pw-metadata") && has("pw-dump")
}

/// Whose sound goes to the TV.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rules {
    /// Every name of the apps that do.
    pub on: Vec<Vec<String>>,
    /// Every name of the apps that do not. One of these that shares its
    /// program with an app that does keeps that one back too.
    pub off: Vec<Vec<String>>,
    /// Whether the apps in neither do, once known for certain.
    pub others: bool,
}

/// What becomes of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fate {
    Tv,
    /// On the computer, by the person's choice.
    Here,
    /// On the computer although its app is chosen: it cannot be told from
    /// one that is to stay.
    Held,
    /// On the computer: no app of the system's list is known to play it.
    Unknown,
}

impl Rules {
    pub fn fate(&self, who: &Who, launchers: &[Launcher]) -> Fate {
        let any = |list: &[Vec<String>]| list.iter().any(|names| launchers::can_be(who, names, launchers));
        // Chosen: certain of its app, not merely like it.
        let app = launchers::app_of(who, launchers);
        let named = |names: &Vec<String>| {
            app.as_ref().is_some_and(|a| names.contains(&a.id))
                || app.is_some() && names.iter().any(|n| launchers.iter().any(|l| l.id == *n && l.runs.as_ref().zip(who.runs.as_ref()).is_some_and(|(a, b)| a.is(b))))
        };
        let on = self.on.iter().any(named);
        match (any(&self.off), on) {
            (true, true) => Fate::Held,
            (true, false) => Fate::Here,
            (false, true) => Fate::Tv,
            (false, false) if app.is_none() => Fate::Unknown,
            (false, false) if self.others => Fate::Tv,
            _ => Fate::Here,
        }
    }
}

// ---------- PipeWire, as pw-dump tells it ----------

/// An app's sound. PipeWire gives a number again once it is free, and the
/// next to have it can be a hidden app's; the serial it never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Stream {
    pub(super) id: u64,
    pub(super) serial: u64,
}

/// The objects that matter, by number.
#[derive(Default)]
pub(super) struct Graph(pub(super) HashMap<u64, Value>);

pub(super) fn text<'a>(props: &'a Value, key: &str) -> Option<&'a str> {
    props[key].as_str()
}

/// A property that is a number, or a number written out.
pub(super) fn number(props: &Value, key: &str) -> Option<u64> {
    props[key].as_u64().or_else(|| props[key].as_str()?.parse().ok())
}

impl Graph {
    pub(super) fn take(&mut self, news: Value) {
        for o in news.as_array().into_iter().flatten() {
            let Some(id) = o["id"].as_u64() else { continue };
            let kind = o["type"].as_str().unwrap_or("");
            let kept = ["Node", "Port", "Link", "Client", "Metadata"].iter().any(|k| kind.ends_with(&format!(":{k}")));
            if o["info"].is_null() && !kind.ends_with(":Metadata") {
                self.0.remove(&id);
            } else if kept {
                self.0.insert(id, o.clone());
            }
        }
    }

    pub(super) fn props(&self, id: u64) -> &Value {
        self.0.get(&id).map_or(&Value::Null, |o| &o["info"]["props"])
    }

    /// The apps' sounds: each a number, and whether it plays now.
    pub(super) fn streams(&self) -> impl Iterator<Item = (Stream, bool)> + '_ {
        self.0
            .iter()
            .filter(|(_, o)| text(&o["info"]["props"], "media.class") == Some("Stream/Output/Audio"))
            .filter_map(|(id, o)| Some((Stream { id: *id, serial: number(&o["info"]["props"], "object.serial")? }, o["info"]["state"] == "running")))
    }

    pub(super) fn named(&self, node: &str) -> Option<u64> {
        self.0.iter().find(|(_, o)| text(&o["info"]["props"], "node.name") == Some(node)).map(|(id, _)| *id)
    }

    /// The numbers of the streams joined to node `to`.
    pub(super) fn joined(&self, to: u64) -> impl Iterator<Item = u64> + '_ {
        self.0.values().filter(move |o| o["info"]["input-node-id"].as_u64() == Some(to)).filter_map(|o| o["info"]["output-node-id"].as_u64())
    }

    /// Whose a sound is; `None` while that is not told yet.
    pub(super) fn who(&self, stream: Stream) -> Option<Who> {
        let node = self.props(stream.id);
        let client = self.props(number(node, "client.id")?);
        if client.is_null() {
            return None;
        }
        let either = |key: &str| text(client, key).or_else(|| text(node, key));
        // An app that speaks PulseAudio comes through a server, whose own
        // number `sec.pid` then is; the app's is the one it told that.
        let pulse = either("client.api") == Some("pipewire-pulse");
        let pid = if pulse { None } else { number(client, "pipewire.sec.pid") };
        let pid = pid.or_else(|| number(client, "application.process.id")).or_else(|| number(node, "application.process.id"));
        let words = ["application.name", "application.process.binary", "application.id"].iter().filter_map(|k| either(k)).map(String::from).collect();
        Some(Who::of(pid.map(|p| p as u32), either("pipewire.snap.id"), either("pipewire.access.portal.app_id"), words))
    }

    /// Where the person (or an earlier choice) had pointed a stream.
    fn target(&self, stream: u64) -> Option<(String, String)> {
        let default = self.0.values().find(|o| text(&o["props"], "metadata.name") == Some("default"))?;
        let e = default["metadata"].as_array()?.iter().find(|e| e["subject"].as_u64() == Some(stream) && e["key"] == "target.object")?;
        let value = e["value"].as_str().map(String::from).unwrap_or_else(|| e["value"].to_string());
        Some((e["type"].as_str().unwrap_or("Spa:Id").to_string(), value))
    }
}

fn metadata(args: &[&str]) {
    match Command::new("pw-metadata").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) if s.success() => {}
        other => eprintln!("kagaz: an app's sound could not be pointed elsewhere ({other:?})"),
    }
}

/// An app that has a sound open now.
#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub app: App,
    /// Heard now, rather than paused.
    pub playing: bool,
    #[serde(skip)]
    who: Who,
}

/// The apps' sounds as they are now.
#[derive(Default)]
pub struct Sources {
    pub apps: Vec<Source>,
    /// How many sounds playing are of no known app.
    pub unknown: u32,
    launchers: Vec<Launcher>,
}

pub fn sources() -> Result<Sources, String> {
    let out = Command::new("pw-dump").arg("-N").output().map_err(|e| format!("PipeWire's pw-dump is not here: {e}"))?;
    let mut g = Graph::default();
    g.take(serde_json::from_slice(&out.stdout).map_err(|e| format!("PipeWire's answer could not be read: {e}"))?);
    let mut found = Sources { launchers: launchers::all(), ..Default::default() };
    for (id, playing) in g.streams() {
        let who = g.who(id).unwrap_or_default();
        match launchers::app_of(&who, &found.launchers) {
            Some(app) => match found.apps.iter_mut().find(|s| s.app.id == app.id) {
                Some(s) => s.playing |= playing,
                None => found.apps.push(Source { app, playing, who }),
            },
            None => found.unknown += u32::from(playing),
        }
    }
    found.apps.sort_by_key(|s| s.app.name.to_lowercase());
    Ok(found)
}

impl Sources {
    /// What would become of the sound of the app `id`, if it has one open.
    pub fn fate(&self, id: &str, rules: &Rules) -> Option<Fate> {
        self.apps.iter().find(|s| s.app.id == id).map(|s| rules.fate(&s.who, &self.launchers))
    }

    /// Whether the sound of the app `id` can be that of the app with these
    /// names.
    pub fn can_be(&self, id: &str, names: &[String]) -> bool {
        self.apps.iter().any(|s| s.app.id == id && launchers::can_be(&s.who, names, &self.launchers))
    }
}

// ---------- to the TV ----------

struct Shared {
    stop: AtomicBool,
    /// Sound passes.
    open: AtomicBool,
    rules: Mutex<Rules>,
    samples: Mutex<VecDeque<i16>>,
    failed: Mutex<Option<String>>,
}

impl Shared {
    fn rules(&self) -> MutexGuard<'_, Rules> {
        self.rules.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn samples(&self) -> MutexGuard<'_, VecDeque<i16>> {
        self.samples.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(super) enum News {
    Graph(Value),
    Rules,
    /// pw-dump ended.
    Gone,
}

/// PipeWire's `pw-dump`, telling what changes as it does.
pub(super) fn follower() -> Result<(Child, ChildStdout), String> {
    let mut c = Command::new("pw-dump")
        .args(["-N", "-m"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("PipeWire's pw-dump did not start: {e}"))?;
    let heard = c.stdout.take().ok_or("PipeWire's pw-dump says nothing")?;
    Ok((c, heard))
}

/// What it tells, until it ends.
pub(super) fn pass_on(heard: ChildStdout, tell: Sender<News>) {
    for v in serde_json::Deserializer::from_reader(BufReader::new(heard)).into_iter::<Value>() {
        let Ok(v) = v else { break };
        if tell.send(News::Graph(v)).is_err() {
            return;
        }
    }
    let _ = tell.send(News::Gone);
}

/// The chosen apps' sound, on its way to the TV of the session now on.
/// Dropping it brings every sound back to the computer.
pub struct ToTv {
    shared: Arc<Shared>,
    tell: Sender<News>,
    follower: Option<Child>,
    threads: Vec<JoinHandle<()>>,
}

impl ToTv {
    pub fn start(rules: Rules) -> Result<ToTv, String> {
        let name = format!("kagaz-private-{:016x}", u64::from_be_bytes(crate::tv::miracast::random_bytes()));
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            open: AtomicBool::new(false),
            rules: Mutex::new(rules),
            samples: Mutex::default(),
            failed: Mutex::default(),
        });
        let s = shared.clone();
        let input = VideoStream::sound_input(&name, move |x| {
            if !s.open.load(Ordering::SeqCst) {
                return;
            }
            let mut q = s.samples();
            q.extend(x.iter().copied());
            // More than half a second waiting: nobody is taking it.
            let extra = q.len().saturating_sub(RATE);
            q.drain(..extra);
        })?;
        let (tell, news) = mpsc::channel();
        let (follower, heard) = follower()?;
        // From here on a failure drops this, which puts everything back.
        let mut to = ToTv { shared: shared.clone(), tell: tell.clone(), follower: Some(follower), threads: Vec::new() };
        let mut thread = |name: &str, run: Box<dyn FnOnce() + Send>| -> Result<(), String> {
            to.threads.push(std::thread::Builder::new().name(name.into()).spawn(run).map_err(|e| e.to_string())?);
            Ok(())
        };
        thread(
            "kagaz-sound-news",
            Box::new(move || pass_on(heard, tell)),
        )?;
        let s = shared.clone();
        thread("kagaz-sound-way", Box::new(move || Way { shared: s, name, graph: Graph::default(), moved: HashMap::new(), known: HashMap::new(), playing: HashMap::new(), freed: HashSet::new() }.follow(news, input)))?;
        thread("kagaz-sound-send", Box::new(move || send(&shared)))?;
        external::offer_sound(true);
        Ok(to)
    }

    /// Another choice, at once: nothing passes until it is in effect.
    pub fn set(&self, rules: Rules) {
        {
            let mut now = self.shared.rules();
            if *now == rules {
                return;
            }
            *now = rules;
            self.shared.open.store(false, Ordering::SeqCst);
        }
        self.shared.samples().clear();
        let _ = self.tell.send(News::Rules);
    }

    /// Why the sound stopped going, if it did.
    pub fn failed(&self) -> Option<String> {
        self.shared.failed.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for ToTv {
    fn drop(&mut self) {
        external::offer_sound(false);
        self.shared.open.store(false, Ordering::SeqCst);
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

/// Points streams at Kagaz's input, and back.
struct Way {
    shared: Arc<Shared>,
    /// The input's name.
    name: String,
    graph: Graph,
    /// Streams pointed at it, with what they were pointed at before.
    moved: HashMap<Stream, Option<(String, String)>>,
    known: HashMap<Stream, Who>,
    /// Since when each has played, until it is moved.
    playing: HashMap<Stream, Instant>,
    /// Streams just sent back, still joined for a moment.
    freed: HashSet<Stream>,
}

impl Way {
    fn follow(mut self, news: mpsc::Receiver<News>, input: VideoStream) {
        let mut launchers = launchers::all();
        let mut read = Instant::now();
        while !self.shared.stop.load(Ordering::SeqCst) {
            // Soon again, when a sound waits to be moved.
            let waits = self.playing.keys().any(|s| !self.moved.contains_key(s));
            match news.recv_timeout(Duration::from_millis(if waits { 50 } else { 500 })) {
                Ok(News::Graph(v)) => self.graph.take(v),
                Ok(News::Rules) => {}
                Ok(News::Gone) | Err(RecvTimeoutError::Disconnected) => {
                    if !self.shared.stop.load(Ordering::SeqCst) {
                        self.shared.open.store(false, Ordering::SeqCst);
                        *self.shared.failed.lock().unwrap_or_else(|e| e.into_inner()) = Some("the computer's sound system stopped answering".into());
                    }
                    break;
                }
                Err(RecvTimeoutError::Timeout) if waits => {}
                Err(RecvTimeoutError::Timeout) => continue,
            }
            // What else came meanwhile, at once.
            for n in news.try_iter() {
                if let News::Graph(v) = n {
                    self.graph.take(v);
                }
            }
            let now: HashMap<Stream, bool> = self.graph.streams().collect();
            let streams: Vec<Stream> = now.keys().copied().collect();
            // Only those to be moved wait; the others need no watch.
            self.playing.retain(|s, _| now.get(s) == Some(&true));
            self.known.retain(|id, _| streams.contains(id));
            self.moved.retain(|id, _| streams.contains(id));
            if streams.iter().any(|id| !self.known.contains_key(id)) && read.elapsed() > Duration::from_secs(10) {
                (launchers, read) = (launchers::all(), Instant::now());
            }
            self.settle(&streams, &launchers);
        }
        for (id, before) in std::mem::take(&mut self.moved) {
            back(id.id, before);
        }
        // The input last: a player whose output goes from under it pauses.
        drop(input);
    }

    fn settle(&mut self, streams: &[Stream], launchers: &[Launcher]) {
        let rules = self.shared.rules().clone();
        let mut allowed = Vec::new();
        for s in streams {
            if !self.known.contains_key(s) {
                // Not told yet whose it is: it stays here, and is asked again.
                let Some(who) = self.graph.who(*s) else { continue };
                self.known.insert(*s, who);
            }
            if rules.fate(&self.known[s], launchers) == Fate::Tv {
                allowed.push(s.id);
                let plays = self.graph.0.get(&s.id).is_some_and(|o| o["info"]["state"] == "running");
                if plays && !self.moved.contains_key(s) && self.playing.entry(*s).or_insert_with(Instant::now).elapsed() >= SETTLED {
                    self.moved.insert(*s, self.graph.target(s.id).filter(|(_, v)| !v.starts_with("kagaz-private-")));
                    metadata(&["-n", "default", &s.id.to_string(), "target.object", &self.name, "Spa:String"]);
                }
                continue;
            }
            self.playing.remove(s);
            if let Some(before) = self.moved.remove(s) {
                back(s.id, before);
                self.freed.insert(*s);
            }
        }
        let me = self.graph.named(&self.name);
        let strays: Vec<u64> = me.into_iter().flat_map(|me| self.graph.joined(me)).filter(|from| !allowed.contains(from)).collect();
        let right = me.is_some() && strays.is_empty();
        // One that is here by no choice of Kagaz's is sent back, once.
        self.freed.retain(|s| streams.contains(s) && !allowed.contains(&s.id));
        for s in streams.iter().filter(|s| strays.contains(&s.id)) {
            if self.freed.insert(*s) {
                back(s.id, None);
            }
        }
        // Under the lock, so that a choice made meanwhile keeps it shut.
        let now = self.shared.rules();
        self.shared.open.store(right && *now == rules && !self.shared.stop.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

fn back(id: u64, before: Option<(String, String)>) {
    let id = id.to_string();
    match before {
        Some((kind, value)) => metadata(&["-n", "default", &id, "target.object", &value, &kind]),
        None => metadata(&["-n", "default", "-d", &id, "target.object"]),
    }
}

/// The sound taken in, as 20 ms Opus packets for the time gone by: silence
/// where nothing came, so that the TV hears time pass evenly.
fn send(shared: &Shared) {
    let mut encoder = match opus2::Encoder::new(RATE as u32, opus2::Channels::Stereo, opus2::Application::Audio) {
        Ok(e) => e,
        Err(e) => {
            *shared.failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("no Opus encoder: {e}"));
            return;
        }
    };
    let _ = encoder.set_bitrate(opus2::Bitrate::Bits(160_000));
    let start = Instant::now();
    let mut made: u64 = 0;
    let mut packet = vec![0u8; 4000];
    let mut frame = vec![0i16; PACKET];
    while !shared.stop.load(Ordering::SeqCst) {
        let due = (start.elapsed().as_micros() as u64 * RATE as u64 / 1_000_000) * 2;
        loop {
            {
                let mut q = shared.samples();
                if q.len() >= PACKET {
                    for (f, s) in frame.iter_mut().zip(q.drain(..PACKET)) {
                        *f = s;
                    }
                    // Late: its time is filled already. Dropped, so that it
                    // does not run behind from then on.
                    if made >= due + PACKET as u64 * 2 {
                        continue;
                    }
                } else if due.saturating_sub(made) >= PACKET as u64 * 3 {
                    frame.fill(0);
                } else {
                    break;
                }
            }
            match encoder.encode(&frame, &mut packet) {
                Ok(n) => external::push_sound(packet[..n].to_vec()),
                Err(e) => eprintln!("kagaz: a sound packet could not be made: {e}"),
            }
            made += PACKET as u64;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launchers::Program;

    fn launcher(id: &str, file: &str) -> Launcher {
        Launcher { id: id.into(), name: id.into(), icon: String::new(), shown: true, runs: Some(Program::File(file.into())) }
    }

    fn who(file: &str) -> Who {
        Who { runs: Some(Program::File(file.into())), ..Default::default() }
    }

    fn one(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn whose_sound_goes() {
        let ls = [
            launcher("slides.desktop", "/opt/slides/slides"),
            launcher("chat.desktop", "/opt/chat/chat"),
            launcher("browser.desktop", "/opt/browser/browser"),
            launcher("site.desktop", "/opt/browser/browser"),
            Launcher { shown: false, ..launcher("part.desktop", "/usr/libexec/part") },
        ];
        // The screen, with a hidden app: everything known but that.
        let r = Rules { on: vec![], off: vec![one(&["chat.desktop", "class:chat"])], others: true };
        assert_eq!(r.fate(&who("/opt/slides/slides"), &ls), Fate::Tv);
        assert_eq!(r.fate(&who("/opt/chat/helper"), &ls), Fate::Here);
        assert_eq!(r.fate(&who("/usr/bin/something"), &ls), Fate::Unknown);
        assert_eq!(r.fate(&who("/usr/libexec/part"), &ls), Fate::Unknown, "a part of the system's own");
        assert_eq!(r.fate(&Who::default(), &ls), Fate::Unknown);
        // Sound only: just the one chosen.
        let r = Rules { on: vec![one(&["browser.desktop"])], off: vec![], others: false };
        assert_eq!(r.fate(&who("/opt/browser/browser"), &ls), Fate::Tv);
        assert_eq!(r.fate(&who("/opt/slides/slides"), &ls), Fate::Here);
        // A hidden site of the same browser's keeps the browser back.
        let r = Rules { off: vec![one(&["site.desktop"])], ..r };
        assert_eq!(r.fate(&who("/opt/browser/browser"), &ls), Fate::Held);
        let r = Rules { on: vec![], others: true, ..r };
        assert_eq!(r.fate(&who("/opt/browser/browser"), &ls), Fate::Here);
    }

    #[test]
    fn the_graph_follows_what_changes() {
        let mut g = Graph::default();
        g.take(serde_json::json!([
            { "id": 5, "type": "PipeWire:Interface:Client", "info": { "props": { "pipewire.access.portal.app_id": "org.example.Chat" } } },
            { "id": 7, "type": "PipeWire:Interface:Node", "info": { "state": "running", "props": { "media.class": "Stream/Output/Audio", "client.id": 5, "object.serial": 70 } } },
            { "id": 8, "type": "PipeWire:Interface:Node", "info": { "props": { "node.name": "kagaz-private-x" } } },
            { "id": 9, "type": "PipeWire:Interface:Link", "info": { "output-node-id": 7, "input-node-id": 8 } },
            { "id": 3, "type": "PipeWire:Interface:Metadata", "props": { "metadata.name": "default" },
              "metadata": [{ "subject": 7, "key": "target.object", "type": "Spa:Id", "value": 61 }] },
        ]));
        assert_eq!(g.streams().collect::<Vec<_>>(), [(Stream { id: 7, serial: 70 }, true)]);
        assert_eq!(g.who(Stream { id: 7, serial: 70 }).unwrap().runs, Some(Program::Flatpak("org.example.Chat".into())));
        assert_eq!(g.joined(g.named("kagaz-private-x").unwrap()).collect::<Vec<_>>(), [7]);
        assert_eq!(g.target(7), Some(("Spa:Id".into(), "61".into())));
        g.take(serde_json::json!([{ "id": 9, "info": null }]));
        assert_eq!(g.joined(8).count(), 0);
    }
}

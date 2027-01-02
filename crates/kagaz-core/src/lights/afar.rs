//! A light that is not on this network, reached through the account it is
//! in: the maker's server says how it is and passes changes on, as the
//! light's own app does it away from home. Only for an account that is
//! signed in, and only when the light does not answer here: at home nothing
//! goes this way.
//!
//! One look at the account tells how all its lights are, so a page full of
//! them asks once. The sign-in is kept in memory and used again; when the
//! server refuses it, Kagaz waits longer each time before it tries anew, as
//! an account that is asked too often may be locked.
//!
//! A light does what it is told and does not always tell the server of it
//! (seen on real bulbs, 2027-01-02: off for minutes, and on in the server's
//! list). So Kagaz remembers what it had each light told and when, and the
//! server's word counts only where it is newer.

use super::wipro::{AppIdentity, Login, Seen, Send, Session, Signer, UNREACHABLE};
use super::wire::{Points, Trouble};
use super::{orders, state, Command, State};
use super::store::{read, write};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long one look is good for: to show how a light is, and to work out a
/// change from.
const SHOWN: Duration = Duration::from_secs(15);
const WORKED_FROM: Duration = Duration::from_secs(60);
/// After a change the server is asked sooner whether the light took it.
const TAKEN: Duration = Duration::from_secs(4);
/// What a light reports so soon after it was told something else, in the
/// server's milliseconds, is still from before.
const LATE: i64 = 2000;
/// How often a direct reading that stays the same is kept in the file.
const FILED: Duration = Duration::from_secs(5 * 60);
/// After no internet, after a first refusal, and at the most.
const OFFLINE_WAIT: Duration = Duration::from_secs(10);
const FIRST_WAIT: Duration = Duration::from_secs(60);
const MOST_WAIT: Duration = Duration::from_secs(30 * 60);

/// A show tells an account's lights all at once, this often at the most, or
/// so much for each of them: about what someone sends who drags a bar in the
/// maker's own app. Nobody says what it would bear.
const ROUND: Duration = Duration::from_millis(1000);
const EACH: Duration = Duration::from_millis(250);
/// Each refusal doubles it, up to so many times, and a while without one
/// halves it again.
const SLOWEST: u32 = 4;
const EASED: Duration = Duration::from_secs(60);
/// In a show, no more than one new sign-in in this time.
const ANEW: Duration = Duration::from_secs(10 * 60);

/// The way to the server, and into the account.
pub struct Door<'a> {
    pub signer: &'a dyn Signer,
    pub send: Send<'a>,
    pub identity: AppIdentity,
    /// Signs a new session in, with the password the system keeps.
    pub sign_in: &'a dyn Fn(&mut Session<'_>) -> Result<(), String>,
}

/// One account's lights, from afar.
#[derive(Default)]
pub struct Afar {
    held: Mutex<Held>,
    /// Where what the lights were told is kept, so that it holds after Kagaz
    /// was closed.
    file: Option<PathBuf>,
}

/// What a light was last told of one thing, or said of it on its own network,
/// and when by the server's clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Told {
    value: Value,
    at: i64,
}
/// By the light's id, and the thing's number.
type Notes = BTreeMap<String, BTreeMap<String, Told>>;
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    told: Notes,
}

#[derive(Default)]
struct Held {
    login: Option<Login>,
    /// As the lights are, by the server or what they were told since.
    seen: Vec<Seen>,
    /// As the server has it, and its clock when it said so.
    raw: Vec<Seen>,
    clock: i64,
    told: Notes,
    /// When each light's were last written to the file.
    filed: HashMap<String, Instant>,
    looked: Option<Instant>,
    /// When to look again before showing how a light is.
    look_at: Option<Instant>,
    refused: Option<Refused>,
    /// The lights a show tells through here, and when it last did.
    shown: HashMap<String, Instant>,
    /// How many times the pace was halved, and since when that holds.
    slower: u32,
    since: Option<Instant>,
    /// When a show last needed a new sign-in.
    anew: Option<Instant>,
}

struct Refused {
    until: Instant,
    wait: Duration,
    text: String,
}

impl Afar {
    pub fn kept_in(file: PathBuf) -> Afar {
        let told = read::<Kept>(&file).unwrap_or_default().told;
        Afar { held: Mutex::new(Held { told, ..Held::default() }), file: Some(file) }
    }
    /// Keeps what this light was told; the others in the file may be of
    /// another account. It is no loss when this fails: the server is believed
    /// then.
    fn keep(&self, id: &str) {
        static ONE: Mutex<()> = Mutex::new(());
        let Some(file) = &self.file else { return };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = read::<Kept>(file).unwrap_or_default();
        match self.held().told.get(id).cloned() {
            Some(told) => kept.told.insert(id.into(), told),
            None => kept.told.remove(id),
        };
        let _ = write(file, &kept);
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The account was just heard to be fine: no waiting any more.
    pub fn welcome(&self) {
        self.held().refused = None;
    }

    /// Carries out `command` on the light; how it then is, as far as the
    /// server knows. [`Trouble::Away`]: the server cannot reach it either.
    pub fn send(&self, door: &Door<'_>, id: &str, command: &Command) -> Result<State, Trouble> {
        let other = Trouble::Other;
        let odd = || Trouble::Other("this is not a light Kagaz knows how to control".into());
        let (now, login) = {
            let mut h = self.held();
            if !h.will_do(id, command) {
                h.look(door).map_err(other)?;
            }
            let seen = h.seen.iter().find(|s| s.id == id).ok_or_else(|| other("this light is no longer in the account".into()))?;
            if !seen.online {
                return Err(Trouble::Away);
            }
            (seen.points.clone(), h.login.clone())
        };
        let order = if *command == Command::Read { Default::default() } else { orders(&now, command)? };
        if order.is_empty() {
            return state(&now).ok_or_else(odd);
        }
        // Not under the lock: many lights are told at the same time.
        let login = login.ok_or_else(|| other("not signed in".into()))?;
        let clock = match door.publish(&login, id, &order) {
            Ok(clock) => clock,
            Err(why) => {
                let login = self.held().renew(door, &login, why).map_err(other)?;
                door.publish(&login, id, &order).map_err(other)?
            }
        };
        if let Some(again) = super::then(command, order.clone()) {
            door.publish(&login, id, &again).map_err(other)?;
        }
        let mut h = self.held();
        h.note(id, &order, clock);
        h.look_at = Some(Instant::now() + TAKEN);
        let mut now = now;
        if let Some(seen) = h.seen.iter_mut().find(|s| s.id == id) {
            seen.points.extend(order.clone());
        }
        now.extend(order);
        drop(h);
        self.keep(id);
        state(&now).ok_or_else(odd)
    }
}

fn says(why: &str, any: &[&str]) -> bool {
    let why = why.to_lowercase();
    why != UNREACHABLE.to_lowercase() && any.iter().any(|w| why.contains(w))
}

/// For a show ([`super::seat::Far`]).
impl Afar {
    /// What the server last heard of the light.
    pub fn points(&self, door: &Door<'_>, id: &str) -> Result<Points, Trouble> {
        let mut h = self.held();
        if !h.will_do(id, &Command::Read) {
            h.look(door).map_err(Trouble::Other)?;
        }
        let seen = h.seen.iter().find(|s| s.id == id).ok_or_else(|| Trouble::Other("this light is no longer in the account".into()))?;
        if !seen.online {
            return Err(Trouble::Away);
        }
        Ok(seen.points.clone())
    }

    /// What the server heard the light say of itself since so long ago, by
    /// the last look.
    pub fn news(&self, id: &str, since: Duration) -> Points {
        let h = self.held();
        let (Some(looked), Some(seen)) = (h.looked, h.raw.iter().find(|s| s.id == id)) else { return Points::new() };
        let from = h.clock + looked.elapsed().as_millis() as i64 - since.as_millis() as i64;
        seen.points.iter().filter(|(k, _)| seen.times.get(*k).is_some_and(|t| *t > from)).map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// The light itself said on its own network that it is so. The server may
    /// go on listing what it was long before: lights seldom report there.
    pub fn met(&self, id: &str, points: &Points) {
        let Some(n) = super::Numbers::of(points) else { return };
        let what = [n.on, n.mode, n.bright, n.cool, n.colour, "25"];
        let now: Points = what.iter().filter_map(|k| Some((k.to_string(), points.get(*k)?.clone()))).collect();
        let keep = {
            let mut h = self.held();
            let at = h.now();
            let before = h.told.remove(id).unwrap_or_default();
            h.note(id, &now, at);
            // For a light looked at every few seconds the file can be a little
            // behind, not wrong.
            let filed = h.filed.get(id).is_some_and(|t| t.elapsed() < FILED);
            let same = before.len() == now.len() && now.iter().all(|(k, v)| before.get(k).is_some_and(|t| t.value == *v));
            let keep = !(same && filed);
            if keep {
                h.filed.insert(id.into(), Instant::now());
            }
            keep
        };
        if keep {
            self.keep(id);
        }
    }

    /// Passes an order on as it is. Unlike [`Afar::send`] a refusal is not
    /// taken for a sign-in that ran out unless the server says so: it may
    /// only have been asked too often, and signing in again and again is
    /// what locks accounts.
    pub fn show(&self, door: &Door<'_>, id: &str, order: &Points) -> Result<(), Trouble> {
        let other = Trouble::Other;
        let login = {
            let mut h = self.held();
            h.shown.insert(id.into(), Instant::now());
            h.login.clone().ok_or_else(|| other("not signed in".into()))?
        };
        let told = match door.publish(&login, id, order) {
            Err(why) if says(&why, &["session", "log in", "login"]) => {
                let mut h = self.held();
                let soon = h.login.as_ref() == Some(&login) && h.anew.is_some_and(|t| t.elapsed() < ANEW);
                if soon {
                    Err(why)
                } else {
                    h.anew = Some(Instant::now());
                    let login = h.renew(door, &login, why).map_err(other)?;
                    drop(h);
                    door.publish(&login, id, order)
                }
            }
            done => done,
        };
        let mut h = self.held();
        // One refusal slows all lights once, not once for each.
        let settled = |h: &Held, for_: Duration| h.since.is_none_or(|t| t.elapsed() > for_);
        match told {
            Ok(clock) => {
                h.note(id, order, clock);
                if h.slower > 0 && settled(&h, EASED) {
                    (h.slower, h.since) = (h.slower - 1, Some(Instant::now()));
                }
                if let Some(seen) = h.seen.iter_mut().find(|s| s.id == id) {
                    // Switched by this, the server is not asked at once.
                    let switched = order.iter().any(|(k, v)| v.is_boolean() && seen.points.get(k) != Some(v));
                    seen.points.extend(order.clone());
                    if switched {
                        h.look_at = Some(Instant::now() + 2 * TAKEN);
                    }
                }
                // Not each colour of a show; its beginning and its end.
                if order.values().any(Value::is_boolean) {
                    drop(h);
                    self.keep(id);
                }
                Ok(())
            }
            // Only this one has no power: the others go on as they were.
            Err(why) if says(&why, &["offline"]) => {
                if let Some(seen) = h.seen.iter_mut().find(|s| s.id == id) {
                    seen.online = false;
                }
                Err(Trouble::Away)
            }
            Err(why) => {
                if why != UNREACHABLE && settled(&h, 2 * ROUND) {
                    (h.slower, h.since) = ((h.slower + 1).min(SLOWEST), Some(Instant::now()));
                }
                Err(other(why))
            }
        }
    }

    /// How often a show may tell each light something now.
    pub fn pace(&self) -> Duration {
        let mut h = self.held();
        h.shown.retain(|_, t| t.elapsed() < Duration::from_secs(20));
        ROUND.max(EACH * h.shown.len() as u32) * 2u32.pow(h.slower)
    }
}

impl Door<'_> {
    fn resume(&self, login: &Login) -> Result<Session<'_>, String> {
        Session::resume(self.signer, self.send, self.identity.clone(), login)
    }
    /// Passes an order on; the server's clock then.
    fn publish(&self, login: &Login, id: &str, order: &Points) -> Result<i64, String> {
        let s = self.resume(login)?;
        s.publish(id, order)?;
        Ok(s.clock())
    }
    fn look(&self, login: &Login) -> Result<(Vec<Seen>, i64), String> {
        let s = self.resume(login)?;
        let seen = s.seen()?;
        Ok((seen, s.clock()))
    }
}

impl Held {
    /// The server's clock now; this computer's before it was ever asked.
    fn now(&self) -> i64 {
        match self.looked {
            Some(t) => self.clock + t.elapsed().as_millis() as i64,
            None => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
        }
    }

    fn note(&mut self, id: &str, order: &Points, clock: i64) {
        self.told.entry(id.into()).or_default().extend(order.iter().map(|(k, v)| (k.clone(), Told { value: v.clone(), at: clock })));
    }

    /// Whether what was last seen will do for this.
    fn will_do(&self, id: &str, command: &Command) -> bool {
        if self.look_at.is_some_and(|t| Instant::now() < t) {
            return true;
        }
        *command != Command::Read && self.looked.is_some_and(|t| t.elapsed() < WORKED_FROM) && self.seen.iter().any(|s| s.id == id && s.online)
    }

    fn look(&mut self, door: &Door<'_>) -> Result<(), String> {
        if let Some(r) = self.refused.as_ref().filter(|r| Instant::now() < r.until) {
            return Err(r.text.clone());
        }
        let (login, new) = match self.login.clone() {
            Some(l) => (l, false),
            None => (self.sign_in(door)?, true),
        };
        let seen = match door.look(&login) {
            Err(why) if !new => {
                let login = self.renew(door, &login, why)?;
                door.look(&login)
            }
            done => done,
        };
        (self.raw, self.clock) = seen.map_err(|e| self.refuse(e))?;
        self.seen = self.raw.clone();
        for s in &mut self.seen {
            let Some(told) = self.told.get_mut(&s.id) else { continue };
            // Noted with a clock that was ahead: it was now at the latest.
            told.values_mut().for_each(|t| t.at = t.at.min(self.clock));
            told.retain(|k, t| s.times.get(k).is_some_and(|at| *at <= t.at + LATE));
            s.points.extend(told.iter().map(|(k, t)| (k.clone(), t.value.clone())));
        }
        self.refused = None;
        self.looked = Some(Instant::now());
        self.look_at = Some(Instant::now() + SHOWN);
        Ok(())
    }

    /// The server did not take `old`, most likely as it ran out: a new
    /// sign-in, unless another light's command has already made one.
    fn renew(&mut self, door: &Door<'_>, old: &Login, why: String) -> Result<Login, String> {
        if why == UNREACHABLE {
            return Err(self.refuse(why));
        }
        match &self.login {
            Some(l) if l != old => Ok(l.clone()),
            _ => self.sign_in(door),
        }
    }

    fn sign_in(&mut self, door: &Door<'_>) -> Result<Login, String> {
        if let Some(r) = self.refused.as_ref().filter(|r| Instant::now() < r.until) {
            return Err(r.text.clone());
        }
        // The old one stays until there is a new one. To the server Kagaz is
        // the same device, not one more each time.
        let session = match &self.login {
            Some(l) => door.resume(l),
            None => Session::start(door.signer, door.send, door.identity.clone()),
        };
        let login = session.and_then(|mut s| {
            (door.sign_in)(&mut s)?;
            s.login().ok_or_else(|| "not signed in".to_string())
        });
        let login = login.map_err(|e| self.refuse(e))?;
        self.login = Some(login.clone());
        Ok(login)
    }

    /// Notes why it did not go, and for how long not to try again.
    fn refuse(&mut self, text: String) -> String {
        let wait = match &self.refused {
            _ if text == UNREACHABLE => OFFLINE_WAIT,
            Some(r) if r.text != UNREACHABLE => (r.wait * 2).min(MOST_WAIT),
            _ => FIRST_WAIT,
        };
        self.refused = Some(Refused { until: Instant::now() + wait, wait, text: text.clone() });
        text
    }
}

#[cfg(test)]
mod tests {
    use super::super::wipro::{open_body, Call};
    use super::super::Mode;
    use super::*;
    use serde_json::{json, Value};
    use std::cell::{Cell, RefCell};

    const KEY: [u8; 16] = *b"0123456789abcdef";
    struct Pretend;
    impl Signer for Pretend {
        fn ch_key(&self) -> Result<String, String> {
            Ok("aaaa1111".into())
        }
        fn enc_key(&self, _: &str, _: Option<&str>) -> Result<[u8; 16], String> {
            Ok(KEY)
        }
        fn sign(&self, _: &str) -> Result<String, String> {
            Ok("s".into())
        }
    }

    /// An account with a light that is reached and one that is not. It
    /// keeps what was published, and knows only the latest sign-in.
    struct Server {
        dps: RefCell<Value>,
        /// When each was heard, if it says so; and its clock.
        times: RefCell<Value>,
        clock: Cell<i64>,
        /// The light does what it is told, and the server does not hear of it.
        deaf: Cell<bool>,
        calls: RefCell<Vec<String>>,
        sid: Cell<u32>,
        online: Cell<bool>,
        takes_password: Cell<bool>,
        /// Why it does not pass anything on.
        says: RefCell<Option<&'static str>>,
    }
    impl Server {
        fn new() -> Server {
            Server {
                dps: RefCell::new(json!({ "20": true, "21": "white", "22": 1000, "23": 0, "24": "000003e803e8" })),
                times: RefCell::new(Value::Null),
                clock: Cell::new(START),
                deaf: Cell::new(false),
                calls: RefCell::default(),
                sid: Cell::new(0),
                online: Cell::new(true),
                takes_password: Cell::new(true),
                says: RefCell::default(),
            }
        }
        fn answer(&self, c: &Call) -> Result<Value, String> {
            let param = |k: &str| c.params.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v.as_str());
            let api = param("a").rsplit("m.").next().unwrap().to_string();
            self.calls.borrow_mut().push(api.clone());
            if !self.online.get() {
                return Err(UNREACHABLE.into());
            }
            let body: Value = open_body(&KEY, param("postData")).map_or(Value::Null, |b| serde_json::from_slice(&b).unwrap());
            let ok = |v: Value| Ok(json!({ "success": true, "t": self.clock.get() / 1000, "result": { "success": true, "result": v } }));
            let no = |why: &str| Ok(json!({ "success": false, "errorMsg": why }));
            if api == "user.username.token.get" {
                return ok(json!({ "token": "tok", "exponent": "65537", "publicKey": format!("1{}7", "0".repeat(308)) }));
            }
            if api == "user.email.password.login" {
                if !self.takes_password.get() {
                    return no("password is wrong");
                }
                self.sid.set(self.sid.get() + 1);
                return ok(json!({ "sid": format!("sid-{}", self.sid.get()) }));
            }
            if param("sid") != format!("sid-{}", self.sid.get()) {
                return no("session is over");
            }
            match api.as_str() {
                "life.home.space.list" => ok(json!([{ "gid": 7 }])),
                "life.my.group.device.list" => ok(json!([
                    { "devId": "lamp", "cloudOnline": true, "dataPointInfo": { "dps": *self.dps.borrow(), "dpsTime": *self.times.borrow() } },
                    { "devId": "unplugged", "cloudOnline": false, "dataPointInfo": { "dps": { "20": true, "22": 500 } } },
                ])),
                "device.dp.publish" if self.says.borrow().is_some() => no(self.says.borrow().unwrap()),
                "device.dp.publish" => {
                    assert_eq!((param("v"), &body["gwId"], &body["devId"]), ("1.0", &json!("lamp"), &json!("lamp")));
                    let order: Value = serde_json::from_str(body["dps"].as_str().expect("as text")).unwrap();
                    if !self.deaf.get() {
                        self.dps.borrow_mut().as_object_mut().unwrap().extend(order.as_object().unwrap().clone());
                    }
                    ok(json!(true))
                }
                other => panic!("unexpected call {other}"),
            }
        }
        fn count(&self, api: &str) -> usize {
            self.calls.borrow().iter().filter(|c| *c == api).count()
        }
    }

    const START: i64 = 1_800_000_000_000;
    const LIST: &str = "life.my.group.device.list";
    const SIGN_IN: &str = "user.email.password.login";
    const PUBLISH: &str = "device.dp.publish";

    fn tell(server: &Server, afar: &Afar, id: &str, command: Command) -> Result<State, Trouble> {
        let identity = AppIdentity { client_id: "testclient".into(), ttid: "sdk_test@testclient".into(), app_version: "3.42.5".into(), endpoint: "https://example.test/api.json".into() };
        let send = |c: &Call| server.answer(c);
        afar.send(&Door { signer: &Pretend, send: &send, identity, sign_in: &|s| s.login_email("91", "home@example.test", "synthetic") }, id, &command)
    }

    #[test]
    fn a_page_of_lights_looks_once_and_a_change_is_passed_on() {
        let (server, afar) = (Server::new(), Afar::default());
        let s = tell(&server, &afar, "lamp", Command::Read).unwrap();
        assert_eq!((s.on, s.mode, s.brightness), (true, Mode::White, Some(100)));
        assert_eq!(tell(&server, &afar, "unplugged", Command::Read), Err(Trouble::Away));
        assert!(matches!(tell(&server, &afar, "stranger", Command::Read), Err(Trouble::Other(_))));
        assert_eq!((server.count(LIST), server.count(SIGN_IN)), (1, 1));

        assert!(!tell(&server, &afar, "lamp", Command::Power(false)).unwrap().on);
        assert_eq!(server.dps.borrow()["20"], false);
        // What it was told shows at once, and the next change is worked out
        // from it: it also switches the light on again.
        assert!(!tell(&server, &afar, "lamp", Command::Read).unwrap().on);
        let s = tell(&server, &afar, "lamp", Command::Brightness(50)).unwrap();
        assert_eq!((s.on, s.brightness), (true, Some(50)));
        assert_eq!((server.dps.borrow()["20"].clone(), server.count(PUBLISH), server.count(LIST)), (json!(true), 2, 1));
        // Soon after a change the server is asked how the light took it.
        assert!(afar.held().look_at.unwrap() <= Instant::now() + TAKEN);
        // A light that cannot be reached is not told anything.
        assert_eq!(tell(&server, &afar, "unplugged", Command::Power(true)), Err(Trouble::Away));
        assert_eq!(server.count(PUBLISH), 2);
        // Given its own scene to keep, it is told once more what it shows.
        server.dps.borrow_mut()["25"] = json!("080f0f02");
        afar.held().look_at = None;
        tell(&server, &afar, "lamp", Command::Read).unwrap();
        let s = tell(&server, &afar, "lamp", Command::Keep("000e0d".into())).unwrap();
        assert_eq!((s.mode, s.brightness, s.scene.as_deref()), (Mode::White, Some(50), Some("000e0d")));
        assert_eq!((server.count(PUBLISH), server.dps.borrow()["25"].clone()), (4, json!("000e0d")));
    }

    #[test]
    fn what_the_server_has_not_heard_of_does_not_undo_what_was_told() {
        let dir = std::env::temp_dir().join(format!("kagaz-afar-{}", super::super::wire::random::<8>().iter().map(|b| format!("{b:02x}")).collect::<String>()));
        let (server, afar) = (Server::new(), Afar::kept_in(dir.join("told.toml")));
        let heard = |at: i64| server.times.replace(json!({ "20": at, "21": at, "22": at, "23": at, "24": at }));
        let look = |afar: &Afar| {
            afar.held().look_at = None;
            tell(&server, afar, "lamp", Command::Read).unwrap()
        };
        heard(START - 3_000_000);
        server.deaf.set(true);
        assert!(look(&afar).on);
        tell(&server, &afar, "lamp", Command::Power(false)).unwrap();
        // Minutes later it still lists it as on, and as white as it was.
        server.clock.set(START + 600_000);
        assert_eq!((look(&afar).on, look(&afar).brightness), (false, Some(100)));
        // Also after Kagaz was closed.
        let afar = Afar::kept_in(dir.join("told.toml"));
        assert!(!look(&afar).on);
        // By its clock, whatever this computer's says.
        assert_eq!(afar.held().clock, START + 600_999);
        assert!(afar.held().told["lamp"].values().all(|t| t.at == START + 999));
        // What was under way when it was told is not news.
        heard(START + 900);
        assert!(!look(&afar).on);
        // Someone switched it on since, and the server heard: that counts,
        // and from then on so does all it hears.
        heard(START + 300_000);
        assert!(look(&afar).on);
        assert!(afar.held().told["lamp"].is_empty());
        // What it says itself on its own network outlasts the old list too.
        tell(&server, &afar, "lamp", Command::Power(false)).unwrap();
        let itself = json!({ "20": true, "21": "colour", "22": 1000, "23": 0, "24": "00f0032001f4", "25": "00", "34": true });
        afar.met("lamp", itself.as_object().unwrap());
        assert_eq!((look(&afar).on, look(&afar).mode, look(&afar).brightness), (true, Mode::Colour, Some(50)));
        assert!(!afar.held().told["lamp"].contains_key("34"));
        // Also when Kagaz begins there, with the clock an hour ahead, and is
        // opened again at another place.
        let fresh = Afar::kept_in(dir.join("told.toml"));
        fresh.met("lamp", itself.as_object().unwrap());
        fresh.held().told.get_mut("lamp").unwrap().values_mut().for_each(|t| t.at = START + 4_200_000);
        fresh.keep("lamp");
        let afar = Afar::kept_in(dir.join("told.toml"));
        assert_eq!(look(&afar).mode, Mode::Colour);
        // Until the server hears something newer.
        server.clock.set(START + 900_000);
        heard(START + 800_000);
        assert_eq!(look(&afar).mode, Mode::White);
        heard(START + 300_000);
        server.clock.set(START + 600_000);
        look(&afar);
        // News is what it heard lately.
        assert!(afar.news("lamp", Duration::from_secs(60)).is_empty());
        assert_eq!(afar.news("lamp", Duration::from_secs(600)).len(), 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sign_in_that_ran_out_is_made_anew_once() {
        let (server, afar) = (Server::new(), Afar::default());
        tell(&server, &afar, "lamp", Command::Read).unwrap();
        server.sid.set(8);
        assert!(!tell(&server, &afar, "lamp", Command::Power(false)).unwrap().on);
        assert_eq!((server.count(SIGN_IN), server.dps.borrow()["20"].clone()), (2, json!(false)));
        server.sid.set(20);
        afar.held().look_at = None;
        tell(&server, &afar, "lamp", Command::Read).unwrap();
        assert_eq!(server.count(SIGN_IN), 3);
    }

    #[test]
    fn a_refused_password_is_not_sent_again_and_again() {
        let (server, afar) = (Server::new(), Afar::default());
        server.takes_password.set(false);
        for _ in 0..5 {
            let e = tell(&server, &afar, "lamp", Command::Read).unwrap_err();
            assert!(e.to_string().contains("password is wrong"), "{e}");
        }
        assert_eq!(server.count(SIGN_IN), 1);
        // Later it is tried again, and then the wait is longer.
        let first = afar.held().refused.as_ref().unwrap().wait;
        afar.held().refused.as_mut().unwrap().until = Instant::now();
        tell(&server, &afar, "lamp", Command::Read).unwrap_err();
        assert_eq!((server.count(SIGN_IN), afar.held().refused.as_ref().unwrap().wait), (2, first * 2));
        // The person signs in again: no more waiting.
        server.takes_password.set(true);
        afar.welcome();
        tell(&server, &afar, "lamp", Command::Read).unwrap();
    }

    #[test]
    fn being_offline_keeps_the_sign_in_and_waits_only_a_moment() {
        let (server, afar) = (Server::new(), Afar::default());
        tell(&server, &afar, "lamp", Command::Read).unwrap();
        server.online.set(false);
        afar.held().look_at = None;
        assert_eq!(tell(&server, &afar, "lamp", Command::Read), Err(Trouble::Other(UNREACHABLE.into())));
        assert_eq!(tell(&server, &afar, "lamp", Command::Power(false)), Err(Trouble::Other(UNREACHABLE.into())));
        assert_eq!(afar.held().refused.as_ref().unwrap().wait, OFFLINE_WAIT);
        server.online.set(true);
        afar.held().refused.as_mut().unwrap().until = Instant::now();
        tell(&server, &afar, "lamp", Command::Read).unwrap();
        assert_eq!(server.count(SIGN_IN), 1);
    }

    fn show(server: &Server, afar: &Afar, order: Value) -> Result<(), Trouble> {
        let identity = AppIdentity { client_id: "testclient".into(), ttid: "sdk_test@testclient".into(), app_version: "3.42.5".into(), endpoint: "https://example.test/api.json".into() };
        let send = |c: &Call| server.answer(c);
        let door = Door { signer: &Pretend, send: &send, identity, sign_in: &|s| s.login_email("91", "home@example.test", "synthetic") };
        match order {
            Value::Null => afar.points(&door, "lamp").map(|_| ()),
            order => afar.show(&door, "lamp", order.as_object().unwrap()),
        }
    }

    #[test]
    fn a_show_slows_when_refused_and_does_not_sign_in_for_it() {
        let (server, afar) = (Server::new(), Afar::default());
        show(&server, &afar, Value::Null).unwrap();
        show(&server, &afar, json!({ "24": "007803e803e8", "21": "colour" })).unwrap();
        assert_eq!((afar.pace(), afar.held().seen[0].points["21"].clone()), (ROUND, json!("colour")));
        // More lights, more seldom each.
        (0..7).for_each(|i| { afar.held().shown.insert(format!("more-{i}"), Instant::now()); });
        assert_eq!(afar.pace(), EACH * 8);
        afar.held().shown.clear();

        server.says.replace(Some("too many requests"));
        for _ in 0..4 {
            show(&server, &afar, json!({ "24": "007803e803e8" })).unwrap_err();
        }
        // All at once count as one.
        assert_eq!((afar.pace(), server.count(SIGN_IN)), (ROUND * 2, 1));
        for _ in 0..9 {
            afar.held().since = Instant::now().checked_sub(2 * ROUND + EACH);
            show(&server, &afar, json!({ "24": "007803e803e8" })).unwrap_err();
        }
        assert_eq!((afar.pace(), server.count(SIGN_IN)), (ROUND * 16, 1));
        server.says.replace(None);
        show(&server, &afar, json!({ "24": "007803e803e8" })).unwrap();
        assert_eq!(afar.pace(), ROUND * 16);
        afar.held().since = Instant::now().checked_sub(EASED + EACH);
        show(&server, &afar, json!({ "24": "007803e803e8" })).unwrap();
        assert_eq!(afar.pace(), ROUND * 8);
    }

    #[test]
    fn a_show_signs_in_anew_once_when_the_session_is_over() {
        let (server, afar) = (Server::new(), Afar::default());
        show(&server, &afar, Value::Null).unwrap();
        server.sid.set(8);
        show(&server, &afar, json!({ "20": true })).unwrap();
        assert_eq!(server.count(SIGN_IN), 2);
        // Ended again at once, as by another device: not again and again.
        for sid in [20, 30, 40] {
            server.sid.set(sid);
            show(&server, &afar, json!({ "20": true })).unwrap_err();
        }
        assert_eq!(server.count(SIGN_IN), 2);
    }

    #[test]
    fn a_light_without_power_does_not_slow_the_others() {
        let (server, afar) = (Server::new(), Afar::default());
        show(&server, &afar, Value::Null).unwrap();
        server.says.replace(Some("Device is offline"));
        assert_eq!(show(&server, &afar, json!({ "20": true })), Err(Trouble::Away));
        assert_eq!((afar.pace(), show(&server, &afar, Value::Null)), (ROUND, Err(Trouble::Away)));
    }
}

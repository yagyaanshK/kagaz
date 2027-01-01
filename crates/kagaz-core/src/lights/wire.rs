//! How Tuya's Wi-Fi lights talk on the home network (TCP 6668), versions
//! 3.3, 3.4 and 3.5: a frame, encrypted with the light's own key; from 3.4
//! on each connection first agrees on a key of its own. What is inside is
//! JSON with numbered values ("data points"), which `super` gives meaning.

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::Aes128Gcm;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::Sha256;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub type Key = [u8; 16];
/// The numbered values a light reports or is told.
pub type Points = Map<String, Value>;

pub const PORT: u16 = 6668;
/// A frame longer than this is not one.
const LONGEST: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(3);

pub(super) mod word {
    pub const START: u32 = 3;
    pub const START_REPLY: u32 = 4;
    pub const FINISH: u32 = 5;
    pub const CONTROL: u32 = 7;
    #[cfg(test)]
    pub const STATUS: u32 = 8;
    pub const QUERY: u32 = 10;
    pub const CONTROL_NEW: u32 = 13;
    pub const QUERY_NEW: u32 = 16;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Version {
    #[serde(rename = "3.3")]
    V33,
    #[serde(rename = "3.4")]
    V34,
    #[serde(rename = "3.5")]
    V35,
}

impl Version {
    pub fn read(s: &str) -> Option<Version> {
        match s {
            "3.3" => Some(Version::V33),
            "3.4" => Some(Version::V34),
            "3.5" => Some(Version::V35),
            _ => None,
        }
    }
    fn label(self) -> &'static [u8; 3] {
        match self {
            Version::V33 => b"3.3",
            Version::V34 => b"3.4",
            Version::V35 => b"3.5",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Trouble {
    #[error("the light does not answer. Is it switched on at the wall, and on this network?")]
    Away,
    /// Set up again somewhere since (it has a new key then), or never ours.
    #[error("the light no longer takes the key Kagaz has. It was probably set up again: connect your lights again")]
    WrongKey,
    #[error("{0}")]
    Other(String),
}

pub(super) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system gives random numbers");
    b
}

pub(super) fn mac(key: &Key, data: &[u8]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).expect("any length will do");
    m.update(data);
    m.finalize().into_bytes().into()
}

fn block_seal(key: &Key, data: &[u8], pad: bool) -> Vec<u8> {
    let cipher = aes::Aes128::new(key.into());
    let mut out = data.to_vec();
    if pad {
        let n = 16 - out.len() % 16;
        out.extend(std::iter::repeat_n(n as u8, n));
    }
    for b in out.chunks_exact_mut(16) {
        cipher.encrypt_block(b.into());
    }
    out
}

fn block_open(key: &Key, data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let cipher = aes::Aes128::new(key.into());
    let mut out = data.to_vec();
    for b in out.chunks_exact_mut(16) {
        cipher.decrypt_block(b.into());
    }
    let n = *out.last()? as usize;
    if n == 0 || n > 16 || !out[out.len() - n..].iter().all(|b| *b as usize == n) {
        return None;
    }
    out.truncate(out.len() - n);
    Some(out)
}

fn seal_new(key: &Key, iv: &[u8; 12], data: &[u8], also: &[u8]) -> Vec<u8> {
    let cipher = <Aes128Gcm as aes_gcm::KeyInit>::new(key.into());
    cipher.encrypt(iv.into(), Payload { msg: data, aad: also }).expect("short enough")
}

fn open_new(key: &Key, iv: &[u8; 12], data: &[u8], also: &[u8]) -> Option<Vec<u8>> {
    let cipher = <Aes128Gcm as aes_gcm::KeyInit>::new(key.into());
    cipher.decrypt(iv.into(), Payload { msg: data, aad: also }).ok()
}

const OLD_START: [u8; 4] = [0, 0, 0x55, 0xaa];
const OLD_END: [u8; 4] = [0, 0, 0xaa, 0x55];
const NEW_START: [u8; 4] = [0, 0, 0x66, 0x99];
const NEW_END: [u8; 4] = [0, 0, 0x99, 0x66];

/// The version label some messages carry before their JSON.
fn labelled(version: Version, json: &[u8]) -> Vec<u8> {
    let mut out = version.label().to_vec();
    out.extend([0u8; 12]);
    out.extend(json);
    out
}

/// A whole frame. `said` is what is to be read; `label` puts the version
/// before it.
pub(super) fn frame(version: Version, key: &Key, number: u32, word: u32, said: &[u8], label: bool) -> Vec<u8> {
    let mut out;
    if version == Version::V35 {
        let said = if label { labelled(version, said) } else { said.to_vec() };
        out = NEW_START.to_vec();
        out.extend([0, 0]);
        out.extend(number.to_be_bytes());
        out.extend(word.to_be_bytes());
        out.extend((said.len() as u32 + 28).to_be_bytes());
        let iv: [u8; 12] = random();
        let sealed = seal_new(key, &iv, &said, &out[4..]);
        out.extend(iv);
        out.extend(sealed);
        out.extend(NEW_END);
        return out;
    }
    // 3.3 has its label outside what is encrypted, 3.4 inside.
    let body = match (version, label) {
        (Version::V33, true) => labelled(version, &block_seal(key, said, true)),
        (Version::V33, false) => block_seal(key, said, true),
        (_, true) => block_seal(key, &labelled(version, said), true),
        (_, false) => block_seal(key, said, true),
    };
    let check = if version == Version::V33 { 4 } else { 32 };
    out = OLD_START.to_vec();
    out.extend(number.to_be_bytes());
    out.extend(word.to_be_bytes());
    out.extend((body.len() as u32 + check + 4).to_be_bytes());
    out.extend(body);
    if version == Version::V33 {
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        out.extend(crc.sum().to_be_bytes());
    } else {
        let m = mac(key, &out);
        out.extend(m);
    }
    out.extend(OLD_END);
    out
}

/// One message as it was meant.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Said {
    pub word: u32,
    pub body: Vec<u8>,
}

/// Takes the first whole frame off `inbox`. None: not all there yet. An
/// error: it is not a frame, or not made with this key.
pub(super) fn take(version: Version, key: &Key, inbox: &mut Vec<u8>) -> Result<Option<Said>, Trouble> {
    let odd = || Trouble::Other("the light sent something Kagaz does not know".into());
    if inbox.len() < 18 {
        return Ok(None);
    }
    let number = |at: usize| u32::from_be_bytes(inbox[at..at + 4].try_into().unwrap());
    let (word, head, rest) = match <[u8; 4]>::try_from(&inbox[..4]).unwrap() {
        OLD_START => (number(8), 16, number(12) as usize),
        NEW_START => (number(10), 18, number(14) as usize + 4),
        _ => return Err(odd()),
    };
    if rest > LONGEST {
        return Err(odd());
    }
    if inbox.len() < head + rest {
        return Ok(None);
    }
    let whole: Vec<u8> = inbox.drain(..head + rest).collect();
    let body = if whole[..4] == NEW_START {
        if rest < 32 {
            return Err(odd());
        }
        let iv: [u8; 12] = whole[18..30].try_into().unwrap();
        open_new(key, &iv, &whole[30..whole.len() - 4], &whole[4..18]).ok_or(Trouble::WrongKey)?
    } else {
        let check = if version == Version::V33 { 4 } else { 32 };
        if rest < check + 4 {
            return Err(odd());
        }
        let end = whole.len() - 4 - check;
        if version != Version::V33 && mac(key, &whole[..end])[..] != whole[end..end + 32] {
            return Err(Trouble::WrongKey);
        }
        let mut body = &whole[16..end];
        // What a light answers starts with a number: nought for well.
        if body.len() % 16 == 4 || body.get(4..7) == Some(Version::V33.label()) {
            body = &body[4..];
        }
        if version == Version::V33 && body.starts_with(version.label()) && body.len() >= 15 {
            body = &body[15..];
        }
        if body.is_empty() {
            Vec::new()
        } else if body.len() % 16 != 0 {
            body.to_vec() // said in the clear: "data unvalid" and the like
        } else {
            block_open(key, body).ok_or(Trouble::WrongKey)?
        }
    };
    Ok(Some(Said { word, body }))
}

/// The JSON in a message, past the answer's number and the version label.
fn json_in(body: &[u8]) -> Option<Value> {
    let at = body.iter().take(24).position(|b| *b == b'{')?;
    serde_json::from_slice(&body[at..]).ok()
}

/// The data points in a message, wherever this version puts them.
pub(super) fn points_in(body: &[u8]) -> Option<Points> {
    let v = json_in(body)?;
    let p = if v["dps"].is_object() { &v["dps"] } else { &v["data"]["dps"] };
    p.as_object().cloned()
}

/// The key of one connection, from both sides' random words.
pub(super) fn session_key(version: Version, key: &Key, mine: &[u8; 16], theirs: &[u8; 16]) -> Key {
    let mut mix = [0u8; 16];
    for i in 0..16 {
        mix[i] = mine[i] ^ theirs[i];
    }
    let sealed = if version == Version::V35 {
        seal_new(key, mine[..12].try_into().unwrap(), &mix, &[])
    } else {
        block_seal(key, &mix, false)
    };
    sealed[..16].try_into().unwrap()
}

fn since_epoch() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// An open connection to one light.
pub struct Link {
    tcp: TcpStream,
    id: String,
    version: Version,
    key: Key,
    number: u32,
    inbox: Vec<u8>,
    used: Instant,
    /// Orders pushed and not answered yet.
    waiting: usize,
}

impl Link {
    pub fn open(at: SocketAddr, id: &str, version: Version, key: &Key) -> Result<Link, Trouble> {
        // Lights that agree a key (3.4, 3.5) routinely drop the first
        // connection before replying; a second try moments later gets through.
        let tries = if version == Version::V33 { 1 } else { 2 };
        let mut last = Trouble::Away;
        for attempt in 0..tries {
            match Link::open_once(at, id, version, key) {
                Ok(l) => return Ok(l),
                Err(e) => {
                    last = e;
                    if attempt + 1 < tries {
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            }
        }
        Err(last)
    }

    fn open_once(at: SocketAddr, id: &str, version: Version, key: &Key) -> Result<Link, Trouble> {
        let tcp = TcpStream::connect_timeout(&at, WAIT).map_err(|_| Trouble::Away)?;
        tcp.set_nodelay(true).ok();
        tcp.set_write_timeout(Some(WAIT)).ok();
        let mut l = Link { tcp, id: id.to_string(), version, key: *key, number: 0, inbox: Vec::new(), used: Instant::now(), waiting: 0 };
        if version != Version::V33 {
            l.agree()?;
        }
        Ok(l)
    }

    /// Both sides show they hold the light's key and make this connection's.
    fn agree(&mut self) -> Result<(), Trouble> {
        let mine: [u8; 16] = random();
        self.send(word::START, &mine, false)?;
        // A light given a frame in another key hangs up or says nothing.
        let end = Instant::now() + WAIT;
        let reply = loop {
            match self.next(end) {
                Ok(Some(s)) if s.word == word::START_REPLY => break s.body,
                Ok(Some(_)) => {}
                Ok(None) | Err(Trouble::Away) => return Err(Trouble::WrongKey),
                Err(e) => return Err(e),
            }
        };
        // Its random word, then the proof; 3.5 may put a number before.
        let Some(at) = reply.len().checked_sub(48) else { return Err(Trouble::WrongKey) };
        let theirs: [u8; 16] = reply[at..at + 16].try_into().unwrap();
        if mac(&self.key, &mine)[..] != reply[at + 16..] {
            return Err(Trouble::WrongKey);
        }
        let proof = mac(&self.key, &theirs);
        self.send(word::FINISH, &proof, false)?;
        self.key = session_key(self.version, &self.key, &mine, &theirs);
        Ok(())
    }

    fn send(&mut self, word: u32, said: &[u8], label: bool) -> Result<(), Trouble> {
        self.number += 1;
        self.used = Instant::now();
        let f = frame(self.version, &self.key, self.number, word, said, label);
        self.tcp.write_all(&f).map_err(|_| Trouble::Away)
    }

    /// The next message, or None once `end` has come.
    fn next(&mut self, end: Instant) -> Result<Option<Said>, Trouble> {
        let mut buf = [0u8; 4096];
        loop {
            if let Some(s) = take(self.version, &self.key, &mut self.inbox)? {
                return Ok(Some(s));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.tcp.set_read_timeout(Some(left.max(Duration::from_millis(1)))).ok();
            match self.tcp.read(&mut buf) {
                Ok(0) => return Err(Trouble::Away),
                Ok(n) => self.inbox.extend(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(Trouble::Away),
            }
        }
    }

    /// How long since it was last used.
    pub fn idle(&self) -> Duration {
        self.used.elapsed()
    }

    /// Everything the light reports of itself.
    pub fn read(&mut self) -> Result<Points, Trouble> {
        let ask = json!({ "gwId": self.id, "devId": self.id, "uid": self.id, "t": since_epoch().to_string() });
        let word = if self.version == Version::V33 { word::QUERY } else { word::QUERY_NEW };
        self.send(word, ask.to_string().as_bytes(), false)?;
        let end = Instant::now() + WAIT;
        while let Some(s) = self.next(end)? {
            // A change it announces meanwhile holds only what changed.
            if s.word == word {
                if let Some(p) = points_in(&s.body) {
                    return Ok(p);
                }
                let words = String::from_utf8_lossy(&s.body).into_owned();
                return Err(if words.contains("unvalid") { Trouble::Other("this light does not answer Kagaz's question; it may be another kind of device".into()) } else { Trouble::WrongKey });
            }
        }
        Err(Trouble::Away)
    }

    /// Tells the light `points` and brings back how it then stands.
    pub fn tell(&mut self, points: &Points) -> Result<Points, Trouble> {
        let word = self.order(points)?;
        let end = Instant::now() + WAIT;
        while let Some(s) = self.next(end)? {
            if s.word == word {
                return self.read();
            }
        }
        Err(Trouble::Away)
    }

    /// Tells it without waiting for its answer, for changes that follow one
    /// another fast. Brings what it said of itself since the last time.
    pub fn push(&mut self, points: &Points) -> Result<Points, Trouble> {
        let word = self.order(points)?;
        self.waiting += 1;
        let mut heard = Points::new();
        let end = Instant::now() + Duration::from_millis(1);
        while let Some(s) = self.next(end)? {
            if s.word == word {
                self.waiting = self.waiting.saturating_sub(1);
            }
            heard.extend(points_in(&s.body).unwrap_or_default());
        }
        Ok(heard)
    }

    /// How many pushed orders the light had not answered at the last look.
    pub fn unanswered(&self) -> usize {
        self.waiting
    }

    /// Sends the order; the word its answer will have.
    fn order(&mut self, points: &Points) -> Result<u32, Trouble> {
        let (word, said) = match self.version {
            Version::V33 => (word::CONTROL, json!({ "devId": self.id, "uid": self.id, "t": since_epoch().to_string(), "dps": points })),
            _ => (word::CONTROL_NEW, json!({ "protocol": 5, "t": since_epoch(), "data": { "dps": points } })),
        };
        self.send(word, said.to_string().as_bytes(), true)?;
        Ok(word)
    }
}

// ---------- finding them ----------

/// The key every light uses for its announcements (public: any app must
/// read them to find it).
fn announcement_key() -> Key {
    use md5::Digest;
    md5::Md5::digest(b"yGAdlopoPVldABfn").into()
}

/// Asks the lights of version 3.5 to announce themselves.
pub(super) fn call(me: std::net::Ipv4Addr) -> Vec<u8> {
    let said = json!({ "from": "app", "ip": me.to_string() }).to_string();
    frame(Version::V35, &announcement_key(), 1, 0x25, said.as_bytes(), false)
}

/// A light's announcement: its id, address, version and product.
pub(super) fn announced(datagram: &[u8]) -> Option<super::Found> {
    let mut b = datagram.to_vec();
    let v = match take(Version::V33, &announcement_key(), &mut b) {
        Ok(Some(s)) => json_in(&s.body)?,
        _ => return None,
    };
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let ip: std::net::Ipv4Addr = text("ip").parse().ok()?;
    let id = text("gwId");
    (!id.is_empty()).then(|| super::Found { id, address: ip.to_string(), version: text("version"), product: text("productKey") })
}

#[cfg(test)]
pub(crate) mod stand_in {
    //! A pretend light, written from the light's side: it checks what it is
    //! sent as a real one must, so a mistake on Kagaz's side shows.
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    pub struct Bulb {
        pub at: SocketAddr,
        pub points: Arc<Mutex<Points>>,
        /// How many more messages it gets lost, its connection with each.
        pub weak: Arc<AtomicUsize>,
        /// Every order it was given.
        pub told: Arc<Mutex<Vec<Points>>>,
    }

    pub fn bulb(version: Version, key: Key, points: Value) -> Bulb {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let at = l.local_addr().unwrap();
        let points = Arc::new(Mutex::new(points.as_object().unwrap().clone()));
        let weak = Arc::new(AtomicUsize::new(0));
        let told = Arc::new(Mutex::new(Vec::new()));
        let (p, w, t) = (points.clone(), weak.clone(), told.clone());
        std::thread::spawn(move || {
            for tcp in l.incoming().flatten() {
                serve(tcp, version, key, &p, &w, &t);
            }
        });
        Bulb { at, points, weak, told }
    }

    fn answer(version: Version, key: &Key, number: u32, word: u32, said: &[u8], label: bool) -> Vec<u8> {
        // Answers carry nought before what they say.
        if version == Version::V35 {
            let mut b = vec![0u8; 4];
            b.extend(if label { labelled(version, said) } else { said.to_vec() });
            return frame(version, key, number, word, &b, false);
        }
        let f = frame(version, key, number, word, said, label);
        let check = if version == Version::V33 { 4 } else { 32 };
        let body = &f[16..f.len() - check - 4];
        let mut out = f[..12].to_vec();
        out.extend((body.len() as u32 + 4 + check as u32 + 4).to_be_bytes());
        out.extend([0u8; 4]);
        out.extend(body);
        if version == Version::V33 {
            let mut crc = flate2::Crc::new();
            crc.update(&out);
            out.extend(crc.sum().to_be_bytes());
        } else {
            let m = mac(key, &out);
            out.extend(m);
        }
        out.extend(OLD_END);
        out
    }

    fn serve(mut tcp: TcpStream, version: Version, own: Key, points: &Mutex<Points>, weak: &AtomicUsize, told: &Mutex<Vec<Points>>) {
        let (mut key, mut inbox, mut buf) = (own, Vec::new(), [0u8; 4096]);
        let mut words: Option<([u8; 16], [u8; 16])> = None;
        let mut agreed = version == Version::V33;
        let mut number = 0;
        // What this side has been told of the light.
        let mut known = points.lock().unwrap().clone();
        loop {
            let said = match take(version, &key, &mut inbox) {
                Ok(Some(s)) => s,
                Ok(None) => match tcp.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        inbox.extend(&buf[..n]);
                        continue;
                    }
                    _ => return,
                },
                Err(_) => return, // it hangs up on a wrong key
            };
            // Every third message only, so an order gets through now and then.
            if weak.load(Ordering::Relaxed) > 0 && agreed && number % 3 == 2 {
                weak.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            number += 1;
            let mut say = |key: &Key, word: u32, said: &[u8], label: bool| tcp.write_all(&answer(version, key, number, word, said, label)).unwrap();
            match said.word {
                word::START => {
                    let theirs: [u8; 16] = said.body[..].try_into().unwrap();
                    let mine: [u8; 16] = random();
                    let mut reply = mine.to_vec();
                    reply.extend(mac(&own, &theirs));
                    say(&key, word::START_REPLY, &reply, false);
                    words = Some((theirs, mine));
                }
                word::FINISH => {
                    let (theirs, mine) = words.unwrap();
                    assert_eq!(said.body, mac(&own, &mine));
                    key = session_key(version, &own, &theirs, &mine);
                    agreed = true;
                }
                word::QUERY | word::QUERY_NEW => {
                    assert!(agreed);
                    let all = json!({ "dps": *points.lock().unwrap() }).to_string();
                    say(&key, said.word, all.as_bytes(), false);
                }
                word::CONTROL | word::CONTROL_NEW => {
                    assert!(agreed);
                    if version != Version::V33 {
                        assert!(said.body.starts_with(version.label()));
                    }
                    let new = points_in(&said.body).unwrap();
                    told.lock().unwrap().push(new.clone());
                    let now = {
                        let mut p = points.lock().unwrap();
                        p.extend(new.clone());
                        p.clone()
                    };
                    // With it, what changed elsewhere meanwhile.
                    let mut new = new;
                    new.extend(now.iter().filter(|(k, v)| known.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())));
                    known = now;
                    // The change is announced to all first, then answered.
                    let change = json!({ "protocol": 4, "t": 1, "data": { "dps": new }, "dps": new }).to_string();
                    say(&key, word::STATUS, change.as_bytes(), true);
                    say(&key, said.word, b"", false);
                }
                w => panic!("word {w}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = *b"0123456789abcdef";

    #[test]
    fn a_light_is_read_and_told_in_every_version() {
        for v in [Version::V33, Version::V34, Version::V35] {
            let b = stand_in::bulb(v, KEY, json!({ "20": false, "22": 500 }));
            let mut l = Link::open(b.at, "light1", v, &KEY).unwrap();
            assert_eq!(l.read().unwrap()["22"], 500, "{v:?}");
            let now = l.tell(json!({ "20": true }).as_object().unwrap()).unwrap();
            assert_eq!((&now["20"], &now["22"]), (&json!(true), &json!(500)), "{v:?}");
            // The connection stays good for more.
            l.tell(json!({ "22": 10 }).as_object().unwrap()).unwrap();
            assert_eq!(b.points.lock().unwrap()["22"], 10);
        }
    }

    #[test]
    fn another_key_is_said_plainly() {
        for v in [Version::V34, Version::V35] {
            let b = stand_in::bulb(v, KEY, json!({}));
            let e = Link::open(b.at, "light1", v, b"another key 0000").err();
            assert_eq!(e, Some(Trouble::WrongKey), "{v:?}");
        }
        let gone = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap();
        assert_eq!(Link::open(gone, "x", Version::V35, &KEY).err(), Some(Trouble::Away));
    }

    #[test]
    fn a_frame_in_pieces_waits_and_two_at_once_are_both_read() {
        for v in [Version::V33, Version::V34, Version::V35] {
            let one = frame(v, &KEY, 1, word::STATUS, br#"{"dps":{"20":true}}"#, true);
            let two = frame(v, &KEY, 2, word::STATUS, br#"{"dps":{"20":false}}"#, true);
            let mut inbox = one[..one.len() - 3].to_vec();
            assert_eq!(take(v, &KEY, &mut inbox), Ok(None));
            inbox.extend(&one[one.len() - 3..]);
            inbox.extend(&two);
            for on in [true, false] {
                let s = take(v, &KEY, &mut inbox).unwrap().unwrap();
                assert_eq!(points_in(&s.body).unwrap()["20"], on);
            }
            assert!(inbox.is_empty());
        }
        let mut junk = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        assert!(take(Version::V35, &KEY, &mut junk).is_err());
    }

    #[test]
    fn announcements_are_read_whichever_form_they_have() {
        let said = br#"{"ip":"192.0.2.20","gwId":"light1","active":2,"productKey":"prod1","version":"3.5"}"#;
        for v in [Version::V33, Version::V35] {
            let mut body = if v == Version::V35 { vec![0u8; 4] } else { vec![] };
            body.extend(said);
            let f = announced(&frame(v, &announcement_key(), 0, 0x13, &body, false)).unwrap();
            assert_eq!((f.id.as_str(), f.address.as_str(), f.version.as_str()), ("light1", "192.0.2.20", "3.5"));
        }
        assert!(announced(&call("192.0.2.9".parse().unwrap())).is_none(), "another app's call is not a light");
        assert!(announced(b"hello").is_none());
    }
}

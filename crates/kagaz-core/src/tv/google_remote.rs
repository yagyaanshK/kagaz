//! The remote control of Google TV and Android TV (version 2 of its
//! protocol, documented by the community): any maker's TV with Google's
//! system. Two TLS ports, on both of which each side shows a certificate of
//! its own: 6467 to pair, once, with a code the TV shows, and 6466 for the
//! keys. Messages are protocol buffers, each after its length.
//!
//! The code proves that both sides saw the same two certificates, so the
//! TV's is remembered then and is the only one taken afterwards: another
//! device at that address gets no key press, and no text typed.
//!
//! Connected only while a remote is open; nothing runs otherwise.

use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 6466;
const PAIRING_PORT: u16 = 6467;
const WAIT: Duration = Duration::from_secs(5);
/// The TV asks "are you there" every five seconds.
const SILENT: Duration = Duration::from_secs(16);
const LONGEST: usize = 1 << 20;

// ---------- the messages ----------

fn varint(mut n: u64, out: &mut Vec<u8>) {
    while n > 0x7f {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// A number from the front of `b`; `None` while it is not whole.
fn take_varint(b: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for (i, byte) in b.iter().enumerate().take(10) {
        n |= ((byte & 0x7f) as u64) << (7 * i).min(63);
        if byte & 0x80 == 0 {
            *b = &b[i + 1..];
            return Some(n);
        }
    }
    None
}

/// A message being written, field by field.
#[derive(Default)]
struct Msg(Vec<u8>);

impl Msg {
    fn num(mut self, field: u32, n: u64) -> Msg {
        varint((field as u64) << 3, &mut self.0);
        varint(n, &mut self.0);
        self
    }
    fn bytes(mut self, field: u32, b: &[u8]) -> Msg {
        varint((field as u64) << 3 | 2, &mut self.0);
        varint(b.len() as u64, &mut self.0);
        self.0.extend(b);
        self
    }
    fn msg(self, field: u32, m: Msg) -> Msg {
        self.bytes(field, &m.0)
    }
    fn framed(&self) -> Vec<u8> {
        let mut out = Vec::new();
        varint(self.0.len() as u64, &mut out);
        out.extend(&self.0);
        out
    }
}

/// A message as read: its fields in order.
#[derive(Debug, Default, Clone)]
struct Fields(Vec<(u32, Value)>);

#[derive(Debug, Clone)]
enum Value {
    Num(u64),
    Bytes(Vec<u8>),
}

impl Fields {
    fn read(mut b: &[u8]) -> Option<Fields> {
        let mut out = Vec::new();
        while !b.is_empty() {
            let key = take_varint(&mut b)?;
            let v = match key & 7 {
                0 => Value::Num(take_varint(&mut b)?),
                2 => {
                    let n = take_varint(&mut b)? as usize;
                    let v = b.get(..n)?.to_vec();
                    b = &b[n..];
                    Value::Bytes(v)
                }
                1 | 5 => {
                    let n = if key & 7 == 1 { 8 } else { 4 };
                    b = b.get(n..)?;
                    continue;
                }
                _ => return None,
            };
            out.push(((key >> 3) as u32, v));
        }
        Some(Fields(out))
    }
    fn num(&self, field: u32) -> Option<u64> {
        self.0.iter().rev().find_map(|(f, v)| match v {
            Value::Num(n) if *f == field => Some(*n),
            _ => None,
        })
    }
    fn bytes(&self, field: u32) -> Option<&[u8]> {
        self.0.iter().rev().find_map(|(f, v)| match v {
            Value::Bytes(b) if *f == field => Some(b.as_slice()),
            _ => None,
        })
    }
    fn msg(&self, field: u32) -> Option<Fields> {
        Fields::read(self.bytes(field)?)
    }
    fn text(&self, field: u32) -> Option<String> {
        self.bytes(field).map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

// ---------- who is who ----------

/// This device's certificate for TVs, and the TVs that know it. Kept in a
/// file only this person can read: with it one can work the TV.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Paired {
    /// Certificate and key, DER in base64.
    #[serde(default)]
    cert: String,
    #[serde(default)]
    key: String,
    /// Each TV's name, and the SHA-256 of the certificate it paired with.
    #[serde(default)]
    tvs: BTreeMap<String, String>,
}

static FILE: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    crate::paths::config_dir().join("tv-remote.json")
}

fn load_at(path: &std::path::Path) -> Result<Paired, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let saved: Paired = serde_json::from_str(&text).map_err(|_| {
                "Saved TV pairing data is damaged. Restore its backup before pairing again.".to_string()
            })?;
            if saved.cert.is_empty() && saved.key.is_empty() && saved.tvs.is_empty() {
                return Err("Saved TV pairing data has no identity. Restore its backup before pairing again.".into());
            }
            Ok(saved)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Paired::default()),
        Err(_) => Err("Saved TV pairing data could not be read. Check its permissions before pairing again.".into()),
    }
}

fn load() -> Result<Paired, String> {
    load_at(&path())
}

fn save(p: &Paired) -> Result<(), String> {
    let to = path();
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    let new = to.with_extension("new");
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let failed = |e: std::io::Error| format!("could not keep the pairing: {e}");
    o.open(&new).and_then(|mut f| f.write_all(text.as_bytes())).map_err(failed)?;
    std::fs::rename(&new, &to).map_err(failed)
}

/// Whether the TV called `name` was paired with.
pub fn is_paired(name: &str) -> bool {
    let _f = FILE.lock();
    load().is_ok_and(|p| p.tvs.contains_key(name))
}

/// Forgets the pairing with a TV (the TV keeps its side until it is
/// removed there).
pub fn forget(name: &str) {
    let _f = FILE.lock();
    let Ok(mut p) = load() else { return };
    if p.tvs.remove(name).is_some() {
        let _ = save(&p);
    }
}

#[derive(Clone)]
struct Identity {
    cert: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    fn saved(p: &Paired) -> Result<Option<Identity>, String> {
        use base64::Engine as _;
        if p.cert.is_empty() && p.key.is_empty() && p.tvs.is_empty() {
            return Ok(None);
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        if let (Ok(cert), Ok(key)) = (b64.decode(&p.cert), b64.decode(&p.key)) {
            if !cert.is_empty() && !key.is_empty() {
                return Ok(Some(Identity { cert, key }));
            }
        }
        Err("Saved TV identity is incomplete or damaged. Restore its backup before pairing again.".into())
    }

    /// A new one. TVs take only RSA here.
    fn make() -> Result<Identity, String> {
        let no = |e: &dyn std::fmt::Display| format!("could not make this device's certificate: {e}");
        let der = picky::key::PrivateKey::generate_rsa(2048).and_then(|key| key.to_pkcs8()).map_err(|e| no(&e))?;
        let pair = rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&der.clone().into(), &rcgen::PKCS_RSA_SHA256).map_err(|e| no(&e))?;
        let mut p = rcgen::CertificateParams::default();
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.distinguished_name.push(rcgen::DnType::CommonName, "Kagaz");
        let cert = p.self_signed(&pair).map_err(|e| no(&e))?;
        Ok(Identity { cert: cert.der().to_vec(), key: der })
    }

    /// The one kept, or a new one, kept from now on.
    fn kept() -> Result<Identity, String> {
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD;
        let _f = FILE.lock();
        let mut p = load()?;
        if let Some(identity) = Identity::saved(&p)? { return Ok(identity); }
        let made = Identity::make()?;
        // TVs knew the old one, if there was one.
        p = Paired { cert: b64.encode(&made.cert), key: b64.encode(&made.key), tvs: BTreeMap::new() };
        save(&p)?;
        Ok(made)
    }
}

fn mark(cert: &[u8]) -> String {
    Sha256::digest(cert).iter().map(|b| format!("{b:02x}")).collect()
}

/// A certificate's RSA numbers: the modulus and the exponent, with no
/// noughts in front.
fn rsa_numbers(cert: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    use x509_cert::der::Decode;
    let c = x509_cert::Certificate::from_der(cert).ok()?;
    // SEQUENCE { INTEGER n, INTEGER e }
    let der = c.tbs_certificate.subject_public_key_info.subject_public_key.raw_bytes().to_vec();
    fn part<'a>(b: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
        let (&t, rest) = b.split_first()?;
        let (&l, mut rest) = rest.split_first()?;
        let mut n = l as usize;
        if l & 0x80 != 0 {
            let k = (l & 0x7f) as usize;
            if k > 4 {
                return None;
            }
            n = rest.get(..k)?.iter().fold(0, |n, b| n << 8 | *b as usize);
            rest = &rest[k..];
        }
        let v = rest.get(..n)?;
        *b = &rest[n..];
        (t == tag).then_some(v)
    }
    let bare = |b: &[u8]| b.iter().copied().skip_while(|b| *b == 0).collect::<Vec<u8>>();
    let mut all = der.as_slice();
    let mut seq = part(&mut all, 0x30)?;
    let n = bare(part(&mut seq, 0x02)?);
    let e = bare(part(&mut seq, 0x02)?);
    (!n.is_empty() && !e.is_empty()).then_some((n, e))
}

/// What answers the TV's code: both certificates' numbers and the code's
/// last two bytes, hashed; the code's first byte is the hash's own, which
/// tells a mistyped one.
fn secret(mine: &[u8], tv: &[u8], code: &str) -> Result<Vec<u8>, String> {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The code is six characters: 0 to 9 and A to F.".into());
    }
    let byte = |i: usize| u8::from_str_radix(&code[i..i + 2], 16).unwrap_or(0);
    let mut h = Sha256::new();
    for cert in [mine, tv] {
        let (n, e) = rsa_numbers(cert).ok_or("the TV's certificate could not be read")?;
        h.update(n);
        h.update(e);
    }
    h.update([byte(2), byte(4)]);
    let hash = h.finalize().to_vec();
    if hash[0] != byte(0) {
        return Err("That is not the code on the TV. Check it and try again.".into());
    }
    Ok(hash)
}

// ---------- the secure connection ----------

#[derive(Debug)]
struct Checks {
    provider: Arc<rustls::crypto::CryptoProvider>,
    /// The only certificate to take; any, while pairing.
    only: Option<String>,
}

impl rustls::client::danger::ServerCertVerifier for Checks {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if self.only.as_ref().is_some_and(|o| *o != mark(end_entity)) {
            return Err(rustls::CertificateError::ApplicationVerificationFailure.into());
        }
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Why a remote could not be had.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// The TV does not know this device (any more): pair first.
    NotPaired,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::NotPaired => f.write_str("this TV is not paired with this device"),
            Trouble::Other(s) => f.write_str(s),
        }
    }
}

impl From<String> for Trouble {
    fn from(s: String) -> Self {
        Trouble::Other(s)
    }
}

struct Link {
    tcp: TcpStream,
    tls: rustls::ClientConnection,
    inbox: Vec<u8>,
}

impl Link {
    fn open(at: SocketAddr, me: &Identity, only: Option<String>) -> Result<Link, Trouble> {
        let pinned = only.is_some();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Checks { provider, only }))
            .with_client_auth_cert(vec![me.cert.clone().into()], PrivateKeyDer::Pkcs8(me.key.clone().into()))
            .map_err(|e| e.to_string())?;
        let mut tcp = TcpStream::connect_timeout(&at, WAIT).map_err(|_| "the TV's remote control does not answer. Is the TV on, and on this network?".to_string())?;
        tcp.set_nodelay(true).ok();
        tcp.set_read_timeout(Some(WAIT)).ok();
        tcp.set_write_timeout(Some(WAIT)).ok();
        let mut tls = rustls::ClientConnection::new(Arc::new(config), rustls::pki_types::ServerName::IpAddress(at.ip().into())).map_err(|e| e.to_string())?;
        while tls.is_handshaking() {
            tls.complete_io(&mut tcp).map_err(|e| {
                let refused = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>());
                match refused {
                    // Another certificate than the one paired with (a TV set
                    // up anew makes a new one), or ours not known there.
                    Some(rustls::Error::InvalidCertificate(_) | rustls::Error::AlertReceived(_)) if pinned => Trouble::NotPaired,
                    _ => Trouble::Other(format!("the TV refused the remote's secure connection: {e}")),
                }
            })?;
        }
        tcp.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Link { tcp, tls, inbox: Vec::new() })
    }

    fn tv_cert(&self) -> Result<Vec<u8>, String> {
        Ok(self.tls.peer_certificates().and_then(|c| c.first()).ok_or("the TV showed no certificate")?.to_vec())
    }

    fn send(&mut self, m: &Msg) -> Result<(), String> {
        let gone = |e: std::io::Error| format!("the connection to the TV broke: {e}");
        self.tls.writer().write_all(&m.framed()).map_err(gone)?;
        let end = Instant::now() + WAIT;
        while self.tls.wants_write() {
            match self.tls.write_tls(&mut self.tcp) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(1)),
                Err(e) => return Err(gone(e)),
            }
        }
        Ok(())
    }

    /// The messages that have come; that the TV hung up only after the
    /// last of them.
    fn heard(&mut self) -> Result<Vec<Fields>, String> {
        let end = self.read_all().err();
        let out = self.whole()?;
        match end {
            Some(why) if out.is_empty() => Err(why),
            _ => Ok(out),
        }
    }

    fn read_all(&mut self) -> Result<(), String> {
        const CLOSED: &str = "the TV closed the connection";
        let mut state = Ok(());
        loop {
            // Before the network: words that came along with the end of the
            // handshake have been read from it already.
            let mut buf = [0u8; 8192];
            loop {
                match self.tls.reader().read(&mut buf) {
                    Ok(0) => return Err(CLOSED.into()),
                    Ok(n) => self.inbox.extend(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) => return Err(format!("{CLOSED}: {e}")),
                }
            }
            state?;
            match self.tls.read_tls(&mut self.tcp) {
                Ok(0) => return Err(CLOSED.into()),
                Ok(_) => state = self.tls.process_new_packets().map(|_| ()).map_err(|e| format!("{CLOSED}: {e}")),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(format!("{CLOSED}: {e}")),
            }
        }
    }

    /// The whole messages among what has been read.
    fn whole(&mut self) -> Result<Vec<Fields>, String> {
        let mut out = Vec::new();
        loop {
            let mut rest = self.inbox.as_slice();
            let Some(n) = take_varint(&mut rest) else { break };
            if n as usize > LONGEST {
                return Err("the TV sent something that is not a remote's".into());
            }
            let Some(m) = rest.get(..n as usize) else { break };
            let read = Fields::read(m);
            let used = self.inbox.len() - rest.len() + n as usize;
            self.inbox.drain(..used);
            out.extend(read);
        }
        Ok(out)
    }
}

// ---------- pairing ----------

/// The TV shows a code now; [`Pairing::finish`] answers it. Dropping it
/// takes the code off the TV.
pub struct Pairing {
    link: Link,
    me: Identity,
    tv: Vec<u8>,
}

const HEXADECIMAL: u64 = 3;
const INPUT: u64 = 1;
const OK: u64 = 200;
const BAD_SECRET: u64 = 402;

impl Pairing {
    /// Has the TV show its code.
    pub fn begin(tv: IpAddr) -> Result<Pairing, String> {
        Pairing::begin_at(SocketAddr::new(tv, PAIRING_PORT), Identity::kept()?)
    }

    fn begin_at(at: SocketAddr, me: Identity) -> Result<Pairing, String> {
        let link = Link::open(at, &me, None).map_err(|e| e.to_string())?;
        let tv = link.tv_cert()?;
        let mut p = Pairing { link, me, tv };
        let name = super::cast::channel::device_name();
        let encoding = || Msg::default().num(1, HEXADECIMAL).num(2, 6);
        p.ask(10, Msg::default().bytes(1, b"atvremote").bytes(2, name.as_bytes()), 11)?;
        p.ask(20, Msg::default().msg(1, encoding()).num(3, INPUT), 20)?;
        p.ask(30, Msg::default().msg(1, encoding()).num(2, INPUT), 31)?;
        Ok(p)
    }

    /// Sends one step, and waits for the TV's answer to it.
    fn ask(&mut self, field: u32, what: Msg, answer: u32) -> Result<(), String> {
        self.link.send(&Msg::default().num(1, 2).num(2, OK).msg(field, what))?;
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            for m in self.link.heard()? {
                match m.num(2) {
                    Some(OK) | None => {}
                    Some(BAD_SECRET) => return Err("The TV did not take that code. Ask for a new one.".into()),
                    Some(n) => return Err(format!("the TV refused to pair ({n})")),
                }
                if m.bytes(answer).is_some() {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err("the TV did not answer while pairing".into())
    }

    /// Answers with the code; a mistyped one can be tried again. Once taken,
    /// the TV called `name` is remembered.
    pub fn finish(&mut self, name: &str, code: &str) -> Result<(), String> {
        let tv = self.answer(code)?;
        let _f = FILE.lock();
        let mut p = load()?;
        p.tvs.insert(name.to_string(), tv);
        save(&p)
    }

    fn answer(&mut self, code: &str) -> Result<String, String> {
        let s = secret(&self.me.cert, &self.tv, code)?;
        self.ask(40, Msg::default().bytes(1, &s), 41)?;
        Ok(mark(&self.tv))
    }
}

// ---------- the remote ----------

/// A button. The numbers are Android's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Key {
    Power,
    Home,
    Back,
    Up,
    Down,
    Left,
    Right,
    Ok,
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    Rewind,
    Forward,
    Input,
    Settings,
    Enter,
}

impl Key {
    pub const ALL: [Key; 17] = [
        Key::Power, Key::Home, Key::Back, Key::Up, Key::Down, Key::Left, Key::Right, Key::Ok, Key::VolumeUp, Key::VolumeDown,
        Key::Mute, Key::PlayPause, Key::Rewind, Key::Forward, Key::Input, Key::Settings, Key::Enter,
    ];

    fn code(self) -> u64 {
        match self {
            Key::Home => 3,
            Key::Back => 4,
            Key::Up => 19,
            Key::Down => 20,
            Key::Left => 21,
            Key::Right => 22,
            Key::Ok => 23,
            Key::VolumeUp => 24,
            Key::VolumeDown => 25,
            Key::Power => 26,
            Key::Enter => 66,
            Key::PlayPause => 85,
            Key::Rewind => 89,
            Key::Forward => 90,
            Key::Mute => 164,
            Key::Settings => 176,
            Key::Input => 178,
        }
    }

    /// By its name ("volume-up").
    pub fn named(name: &str) -> Option<Key> {
        serde_json::from_value(serde_json::Value::String(name.into())).ok()
    }

    pub fn name(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
    }
}

/// What the TV tells while the remote is open.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum News {
    /// It is on, or asleep.
    On { on: bool },
    /// How loud, on the TV's own scale.
    Volume { level: u32, most: u32, muted: bool },
    /// The app in front, by its package.
    App { app: String },
    /// The connection ended: why, and whether pairing again is needed.
    Closed { why: String, unpaired: bool },
}

enum Order {
    Press(Key),
    Text(String),
    App(String),
}

/// A remote, open. Dropping it closes the connection.
pub struct Remote {
    orders: Sender<Order>,
}

// Keep-alive, keys, typing, power, volume, starting apps.
const FEATURES: u64 = 1 | 2 | 4 | 32 | 64 | 512;

impl Remote {
    /// Connects to the TV called `name`; its news come through `on`.
    pub fn open(name: &str, tv: IpAddr, on: impl FnMut(News) + Send + 'static) -> Result<Remote, Trouble> {
        let known = {
            let _f = FILE.lock();
            load()?.tvs.get(name).cloned()
        };
        let known = known.ok_or(Trouble::NotPaired)?;
        Remote::open_at(SocketAddr::new(tv, PORT), &Identity::kept()?, known, on)
    }

    fn open_at(at: SocketAddr, me: &Identity, known: String, mut on: impl FnMut(News) + Send + 'static) -> Result<Remote, Trouble> {
        let mut link = Link::open(at, me, Some(known))?;
        // Ready once the TV has said what it can do. It tells a device it
        // does not know only now, by hanging up.
        let end = Instant::now() + WAIT;
        let first = loop {
            match link.heard() {
                Ok(m) if m.iter().any(|m| m.bytes(1).is_some()) => break m,
                Ok(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
                Ok(_) => return Err("the TV's remote control did not answer".to_string().into()),
                Err(_) => return Err(Trouble::NotPaired),
            }
        };
        let (orders, inbox) = channel();
        std::thread::Builder::new()
            .name("kagaz-tv-remote".into())
            .spawn(move || {
                if let Err(why) = run(link, first, inbox, &mut on) {
                    on(News::Closed { why, unpaired: false });
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Remote { orders })
    }

    fn give(&self, o: Order) -> Result<(), String> {
        self.orders.send(o).map_err(|_| "the TV closed the connection".into())
    }

    pub fn press(&self, key: Key) -> Result<(), String> {
        self.give(Order::Press(key))
    }

    /// Puts this text in the field the TV is typing in.
    pub fn text(&self, text: &str) -> Result<(), String> {
        self.give(Order::Text(text.into()))
    }

    /// Starts an app by its package, or opens a link in the app it is of.
    pub fn app(&self, app: &str) -> Result<(), String> {
        self.give(Order::App(if app.contains("://") { app.into() } else { format!("market://launch?id={app}") }))
    }
}

/// Which text field the TV is in, by its own counts.
#[derive(Default)]
struct Field {
    app: u64,
    field: u64,
}

fn typed(text: &str, at: &Field) -> Msg {
    // The field's whole text, the cursor after it (counted as Android does).
    let end = text.encode_utf16().count() as u64;
    let what = Msg::default().num(1, end).num(2, end).bytes(3, text.as_bytes());
    let edit = Msg::default().num(1, 1).msg(2, what);
    Msg::default().msg(21, Msg::default().num(1, at.app).num(2, at.field).msg(3, edit))
}

/// Answers the TV and sends the orders, until the remote is put away
/// (`Ok`) or the connection breaks.
fn run(mut link: Link, first: Vec<Fields>, orders: Receiver<Order>, on: &mut dyn FnMut(News)) -> Result<(), String> {
    let mut heard = Instant::now();
    let mut field = Field::default();
    let mut features = FEATURES;
    let mut came = first;
    loop {
        for m in came.drain(..) {
            heard = Instant::now();
            if let Some(c) = m.msg(1) {
                features = FEATURES & c.num(1).unwrap_or(FEATURES);
                let me = Msg::default().num(3, 1).bytes(4, b"1").bytes(5, b"atvremote").bytes(6, b"1.0.0");
                link.send(&Msg::default().msg(1, Msg::default().num(1, features).msg(2, me)))?;
            }
            if m.bytes(2).is_some() {
                link.send(&Msg::default().msg(2, Msg::default().num(1, features)))?;
            }
            if let Some(p) = m.msg(8) {
                link.send(&Msg::default().msg(9, Msg::default().num(1, p.num(1).unwrap_or(0))))?;
            }
            if let Some(k) = m.msg(20) {
                if let Some(a) = k.msg(1) {
                    field.app = a.num(1).unwrap_or(field.app);
                    if let Some(app) = a.text(12).filter(|a| !a.is_empty()) {
                        on(News::App { app });
                    }
                }
                if let Some(f) = k.msg(2) {
                    field.field = f.num(1).unwrap_or(field.field);
                }
            }
            if let Some(b) = m.msg(21) {
                field.app = b.num(1).unwrap_or(field.app);
                field.field = b.num(2).unwrap_or(field.field);
            }
            if let Some(f) = m.msg(22).and_then(|s| s.msg(2)) {
                field.field = f.num(1).unwrap_or(field.field);
            }
            if let Some(s) = m.msg(40) {
                on(News::On { on: s.num(1).unwrap_or(0) != 0 });
            }
            if let Some(v) = m.msg(50) {
                on(News::Volume { level: v.num(7).unwrap_or(0) as u32, most: v.num(6).unwrap_or(0) as u32, muted: v.num(8).unwrap_or(0) != 0 });
            }
        }
        loop {
            let m = match orders.try_recv() {
                Ok(Order::Press(k)) => Msg::default().msg(10, Msg::default().num(1, k.code()).num(2, 3)),
                Ok(Order::Text(t)) => typed(&t, &field),
                Ok(Order::App(a)) => Msg::default().msg(90, Msg::default().bytes(1, a.as_bytes())),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            };
            link.send(&m)?;
        }
        if heard.elapsed() > SILENT {
            return Err("the TV stopped answering".into());
        }
        std::thread::sleep(Duration::from_millis(5));
        came = link.heard()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Any certificate is taken, as a TV does while pairing.
    #[derive(Debug)]
    struct Anyone(Arc<rustls::crypto::CryptoProvider>);
    impl rustls::server::danger::ClientCertVerifier for Anyone {
        fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
            &[]
        }
        fn verify_client_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: rustls::pki_types::UnixTime) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
            Ok(rustls::server::danger::ClientCertVerified::assertion())
        }
        fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
        }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    /// A pretend TV's side of one connection.
    struct Tv(rustls::StreamOwned<rustls::ServerConnection, TcpStream>);
    impl Tv {
        fn wait(l: &TcpListener, me: &Identity) -> Tv {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ServerConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_client_cert_verifier(Arc::new(Anyone(provider)))
                .with_single_cert(vec![me.cert.clone().into()], PrivateKeyDer::Pkcs8(me.key.clone().into()))
                .unwrap();
            let (tcp, _) = l.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            Tv(rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), tcp))
        }
        fn hear(&mut self) -> Fields {
            let mut b = [0u8; 1];
            let mut len = Vec::new();
            loop {
                self.0.read_exact(&mut b).unwrap();
                len.push(b[0]);
                if b[0] & 0x80 == 0 {
                    break;
                }
            }
            let mut m = vec![0; take_varint(&mut len.as_slice()).unwrap() as usize];
            self.0.read_exact(&mut m).unwrap();
            Fields::read(&m).unwrap()
        }
        fn say(&mut self, m: Msg) {
            self.0.write_all(&m.framed()).unwrap();
            self.0.flush().unwrap();
        }
    }

    fn two() -> &'static (Identity, Identity) {
        static TWO: std::sync::OnceLock<(Identity, Identity)> = std::sync::OnceLock::new();
        TWO.get_or_init(|| (Identity::make().unwrap(), Identity::make().unwrap()))
    }

    fn local() -> (TcpListener, SocketAddr) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let a = l.local_addr().unwrap();
        (l, a)
    }

    /// The code a TV would show for these two certificates.
    fn code(me: &Identity, tv: &Identity) -> String {
        let mut h = Sha256::new();
        for c in [me, tv] {
            let (n, e) = rsa_numbers(&c.cert).unwrap();
            h.update(n);
            h.update(e);
        }
        h.update([0x5a, 0xc3]);
        format!("{:02X}5AC3", h.finalize()[0])
    }

    #[test]
    fn messages_are_as_documented() {
        // The published example of the pairing's options.
        let e = Msg::default().num(1, HEXADECIMAL).num(2, 6);
        let m = Msg::default().num(1, 2).num(2, OK).msg(20, Msg::default().msg(1, e).num(3, INPUT));
        assert_eq!(m.framed(), [16, 8, 2, 16, 200, 1, 162, 1, 8, 10, 4, 8, 3, 16, 6, 24, 1]);
        let read = Fields::read(&m.0).unwrap();
        assert_eq!((read.num(1), read.num(2)), (Some(2), Some(OK)));
        assert_eq!(read.msg(20).unwrap().msg(1).unwrap().num(2), Some(6));
        // Cut short, or nonsense: not a message.
        assert!(Fields::read(&m.0[..m.0.len() - 3]).is_none());
        assert!(Fields::read(&[0xff; 12]).is_none());
        // A mute, whose number takes two bytes.
        assert_eq!(Msg::default().num(1, Key::Mute.code()).num(2, 3).0, [8, 164, 1, 16, 3]);
    }

    #[test]
    fn an_unreadable_or_damaged_pairing_store_is_not_an_empty_identity() {
        let folder = std::env::temp_dir().join(format!("kagaz-tv-pairing-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("pairing.json");
        assert!(Identity::saved(&load_at(&file).unwrap()).unwrap().is_none());
        assert!(
            load_at(&folder).is_err(),
            "a read failure must not be a new pairing store"
        );
        let broken = b"{ incomplete synthetic JSON";
        std::fs::write(&file, broken).unwrap();
        assert!(load_at(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        std::fs::write(&file, b"{}").unwrap();
        assert!(
            load_at(&file).is_err(),
            "an existing empty or unknown schema must not rotate the identity"
        );
        let partial = Paired {
            cert: String::new(),
            key: String::new(),
            tvs: BTreeMap::from([("Test display".into(), "synthetic-pin".into())]),
        };
        let text = serde_json::to_vec(&partial).unwrap();
        std::fs::write(&file, &text).unwrap();
        assert!(
            Identity::saved(&load_at(&file).unwrap()).is_err(),
            "existing pairings must not be silently discarded"
        );
        assert_eq!(std::fs::read(&file).unwrap(), text);
        assert!(Identity::saved(&Paired {
            cert: "not base64".into(),
            key: "not base64".into(),
            ..Default::default()
        })
        .is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_key_has_a_name_and_comes_back_by_it() {
        for k in Key::ALL {
            assert_eq!(Key::named(&k.name()), Some(k));
        }
        assert_eq!(Key::VolumeUp.name(), "volume-up");
        assert_eq!(Key::named("self-destruct"), None);
    }

    #[test]
    fn a_wrong_code_is_told_before_the_tv_hears_it() {
        let (me, tv) = two();
        let right = code(me, tv);
        assert!(secret(&me.cert, &tv.cert, &right).is_ok());
        assert!(secret(&me.cert, &tv.cert, &format!(" {} ", right.to_lowercase())).is_ok());
        let wrong = format!("{:02X}5AC3", u8::from_str_radix(&right[..2], 16).unwrap() ^ 1);
        assert!(secret(&me.cert, &tv.cert, &wrong).unwrap_err().contains("not the code"));
        for odd in ["", "12345", "12345G", "1234567", "é1234"] {
            assert!(secret(&me.cert, &tv.cert, odd).unwrap_err().contains("six characters"), "{odd}");
        }
    }

    #[test]
    fn pairs_with_a_pretend_tv() {
        let (me, tv) = two();
        let (l, at) = local();
        let t = std::thread::spawn(move || {
            let mut c = Tv::wait(&l, &two().1);
            let ok = || Msg::default().num(1, 2).num(2, OK);
            let ask = c.hear().msg(10).unwrap();
            assert!(!ask.text(2).unwrap().is_empty());
            c.say(ok().bytes(11, b""));
            assert_eq!(c.hear().msg(20).unwrap().num(3), Some(INPUT));
            c.say(ok().msg(20, Msg::default().num(3, 2)));
            assert_eq!(c.hear().msg(30).unwrap().num(2), Some(INPUT));
            c.say(ok().bytes(31, b""));
            let s = c.hear().msg(40).unwrap().bytes(1).unwrap().to_vec();
            assert_eq!(s.len(), 32);
            c.say(ok().msg(41, Msg::default().bytes(1, &s)));
        });
        let mut p = Pairing::begin_at(at, me.clone()).unwrap();
        // A slip of the finger does not end it.
        assert!(p.answer("000000").is_err() || code(me, tv).starts_with("00"));
        assert_eq!(p.answer(&code(me, tv)).unwrap(), mark(&tv.cert));
        t.join().unwrap();
    }

    #[test]
    fn a_remote_answers_presses_types_and_tells() {
        let (me, tv) = two();
        let (l, at) = local();
        let t = std::thread::spawn(move || {
            let mut c = Tv::wait(&l, &two().1);
            c.say(Msg::default().msg(1, Msg::default().num(1, 639)));
            assert_eq!(c.hear().msg(1).unwrap().num(1), Some(FEATURES));
            c.say(Msg::default().msg(2, Msg::default().num(1, 1)));
            assert_eq!(c.hear().msg(2).unwrap().num(1), Some(FEATURES));
            c.say(Msg::default().msg(40, Msg::default().num(1, 1)));
            c.say(Msg::default().msg(50, Msg::default().num(6, 100).num(7, 15).num(8, 0)));
            c.say(Msg::default().msg(20, Msg::default().msg(1, Msg::default().num(1, 7).bytes(12, b"com.example.video")).msg(2, Msg::default().num(1, 9))));
            c.say(Msg::default().msg(8, Msg::default().num(1, 4242)));
            assert_eq!(c.hear().msg(9).unwrap().num(1), Some(4242));
            let k = c.hear().msg(10).unwrap();
            assert_eq!((k.num(1), k.num(2)), (Some(3), Some(3)));
            let b = c.hear().msg(21).unwrap();
            assert_eq!((b.num(1), b.num(2)), (Some(7), Some(9)));
            let what = b.msg(3).unwrap().msg(2).unwrap();
            assert_eq!((what.num(2), what.text(3).unwrap().as_str()), (Some(4), "café"));
            assert_eq!(c.hear().msg(90).unwrap().text(1).unwrap(), "market://launch?id=com.example.video");
        });
        let (say, news) = channel();
        let r = Remote::open_at(at, me, mark(&tv.cert), move |n| {
            let _ = say.send(n);
        })
        .unwrap();
        let next = || news.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(next(), News::On { on: true });
        assert_eq!(next(), News::Volume { level: 15, most: 100, muted: false });
        assert_eq!(next(), News::App { app: "com.example.video".into() });
        std::thread::sleep(Duration::from_millis(100));
        r.press(Key::Home).unwrap();
        r.text("café").unwrap();
        r.app("com.example.video").unwrap();
        // The pretend TV hangs up: said, once.
        assert!(matches!(next(), News::Closed { unpaired: false, .. }));
        t.join().unwrap();
    }

    #[test]
    fn another_device_at_the_tvs_address_gets_nothing() {
        let (me, tv) = two();
        let (l, at) = local();
        let t = std::thread::spawn(move || {
            // It shows this device's own certificate, not the TV's.
            let mut c = Tv::wait(&l, &two().0);
            let mut b = [0u8; 1];
            assert!(c.0.read_exact(&mut b).is_err());
        });
        assert_eq!(Remote::open_at(at, me, mark(&tv.cert), |_| {}).err(), Some(Trouble::NotPaired));
        t.join().unwrap();
    }

    /// With a real TV (KAGAZ_TV=its address), up to where it would show a
    /// code: its certificate is read, and a device it does not know is told
    /// to pair.
    #[test]
    #[ignore = "needs a Google TV"]
    fn a_real_tv_before_pairing() {
        let ip: IpAddr = std::env::var("KAGAZ_TV").unwrap().parse().unwrap();
        let me = Identity::make().unwrap();
        let tv = Link::open(SocketAddr::new(ip, PAIRING_PORT), &me, None).unwrap().tv_cert().unwrap();
        assert_eq!(rsa_numbers(&tv).unwrap().0.len(), 256);
        let r = Remote::open_at(SocketAddr::new(ip, PORT), &me, mark(&tv), |_| {});
        assert_eq!(r.err(), Some(Trouble::NotPaired));
    }
}

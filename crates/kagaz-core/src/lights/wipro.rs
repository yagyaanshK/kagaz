//! Signing in to a Wipro (Smart Life) account to take a copy of its
//! lights' keys — a third way beside `connect`'s `QrSignIn` and `project`.
//! Where those borrow Home Assistant's or the person's own Tuya project,
//! this one is the app's own classic sign-in: email and password to
//! `a1-in.iotbing.com`, the same call the Wipro app makes. Kagaz takes the
//! lights and their keys; from then on the lights are controlled on the
//! home network, like any other. Away from it, an account that stays signed
//! in can also say how its lights are and pass a change on (`afar`).
//!
//! One part of the classic call cannot be worked out in the open: Tuya's
//! request signature is made by a whitebox in the app's native library,
//! tied to the app's signing certificate. So this module does the rest —
//! the body's encryption, the request's shape, the login flow — and asks a
//! [`Signer`] for the three things only that native code knows: the
//! `chKey`, each request's `encKey`, and the `sign`. The desktop signer
//! runs that native code under an emulator (`wipro_sidecar`); the Android
//! one loads the real library through JNI.

use super::connect::{Haul, Known};
use super::pair::{Arrived, Code};
use super::wire::Points;
use aes_gcm::aead::{Aead, Nonce};
use aes_gcm::{Aes128Gcm, KeyInit as _};
use base64::Engine as _;
use num_bigint::BigUint;
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::time::Duration;

const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// India's gateway (where Wipro's accounts live), and the app version — not
/// secret, so they are the defaults when the bundle does not override them.
const DEFAULT_ENDPOINT: &str = "https://a1-in.iotbing.com/api.json";
const DEFAULT_APP_VERSION: &str = "3.42.5";

/// Who the client says it is. The two app-specific parts (`client_id` and
/// the `ttid`, which carries it) are deliberately **not** in this source:
/// they belong to the Wipro app and travel with the bundled signer blob,
/// not the public repository. [`AppIdentity::load`] reads them at runtime.
#[derive(Clone)]
pub struct AppIdentity {
    pub client_id: String,
    pub ttid: String,
    pub app_version: String,
    pub endpoint: String,
}

impl AppIdentity {
    /// The identity from the bundled blob: environment first
    /// (`KAGAZ_WIPRO_CLIENT_ID`, `KAGAZ_WIPRO_TTID`), else the blob's
    /// `app-identity.toml` (`client_id`, `ttid`, and
    /// optional `app_version`, `endpoint`). On a phone that file is inside
    /// the app. The endpoint and app version fall back to their known
    /// defaults.
    pub fn load() -> Result<AppIdentity, String> {
        #[cfg(not(target_os = "android"))]
        let file = super::wipro_sidecar::blob().ok().and_then(|d| std::fs::read_to_string(d.join("app-identity.toml")).ok());
        #[cfg(target_os = "android")]
        let file = Some(super::wipro_android::identity()?);
        AppIdentity::from_text(file.as_deref())
    }

    fn from_text(file: Option<&str>) -> Result<AppIdentity, String> {
        let from_file: toml::value::Table = file.and_then(|t| toml::from_str(t).ok()).unwrap_or_default();
        let get = |env: &str, key: &str| std::env::var(env).ok().or_else(|| from_file.get(key).and_then(|v| v.as_str().map(str::to_string)));
        let client_id = get("KAGAZ_WIPRO_CLIENT_ID", "client_id").filter(|s| !s.is_empty()).ok_or("the Wipro app identity is missing (no bundled client id)")?;
        let ttid = get("KAGAZ_WIPRO_TTID", "ttid").filter(|s| !s.is_empty()).ok_or("the Wipro app identity is missing (no bundled ttid)")?;
        Ok(AppIdentity {
            client_id,
            ttid,
            app_version: get("KAGAZ_WIPRO_APP_VERSION", "app_version").unwrap_or_else(|| DEFAULT_APP_VERSION.into()),
            endpoint: get("KAGAZ_WIPRO_ENDPOINT", "endpoint").unwrap_or_else(|| DEFAULT_ENDPOINT.into()),
        })
    }
}

/// The three secrets of a classic request that only Tuya's native code can
/// make. A [`Session`] asks for them as it builds each call. All are cheap
/// but for `sign`, which crosses to the signer every time.
pub trait Signer {
    /// A short per-session tag (`getChKey`), the same for every call.
    fn ch_key(&self) -> Result<String, String>;
    /// The 16-byte key that a request's body is sealed with, and its
    /// answer opened with (`getEncryptoKey`). `ecode` is the account's,
    /// known only once signed in; `None` before that.
    fn enc_key(&self, request_id: &str, ecode: Option<&str>) -> Result<[u8; 16], String>;
    /// The 64-hex signature of a prepared sign string (`doCommandNative`).
    fn sign(&self, sign_string: &str) -> Result<String, String>;
}

/// One request to `/api.json`: the public parameters, ready to send.
pub struct Call {
    pub url: String,
    pub params: Vec<(String, String)>,
}

/// Carries out a [`Call`] and gives back the parsed JSON. Tests put a
/// pretend server here in place of [`send`].
pub type Send<'a> = &'a dyn Fn(&Call) -> Result<Value, String>;

/// What [`send`] says when there is no way to the server at all, told apart
/// from the server refusing something.
pub const UNREACHABLE: &str = "Wipro's server cannot be reached. Is this device on the internet?";

/// Over the internet. The parameters go as a form body; should a gateway
/// want them in the query instead, this is the one place to change.
pub fn send(call: &Call) -> Result<Value, String> {
    post(&ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build(), call)
}

fn post(agent: &ureq::Agent, call: &Call) -> Result<Value, String> {
    let form: Vec<(&str, &str)> = call.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let sent = agent.post(&call.url).send_form(&form);
    let answer = match sent {
        Ok(a) | Err(ureq::Error::Status(_, a)) => a,
        Err(_) => return Err(UNREACHABLE.into()),
    };
    let text = answer.into_string().map_err(|_| "Wipro's server broke off its answer".to_string())?;
    serde_json::from_str(&text).map_err(|_| "Wipro's server answered something Kagaz does not know".into())
}

/// The same over a connection that is kept, for a show: one order follows
/// another, and a new connection each time takes longer than the order. It
/// does not wait long either, as what it says is soon old.
pub fn send_on(call: &Call) -> Result<Value, String> {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::AgentBuilder::new().timeout(Duration::from_secs(6)).max_idle_connections_per_host(8).build());
    let asked = std::time::Instant::now();
    match post(agent, call) {
        // The server closes one that was idle: then on a new one.
        Err(e) if e == UNREACHABLE && asked.elapsed() < Duration::from_secs(2) => send(call),
        done => done,
    }
}

// ---------- the pure parts: the crypto the native code does not do ----------

fn md5_hex(bytes: &[u8]) -> String {
    hex(&<md5::Md5 as md5::Digest>::digest(bytes))
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Tuya shuffles the body's digest before it goes into the sign:
/// `s1 s2 s3 s4` (each 8 hex) become `s2 s1 s4 s3`. On anything but a
/// 32-hex string it is left alone (it never is one in practice).
fn swap_sign_string(h: &str) -> String {
    if h.len() != 32 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return h.to_string();
    }
    format!("{}{}{}{}", &h[8..16], &h[0..8], &h[24..32], &h[16..24])
}

/// The parameters that go into the signature, in the order and form Tuya
/// expects: a chosen few, non-empty, sorted by name, each `name=value`
/// joined with `||`, with the body parameter replaced by its shuffled
/// digest. `params` is sorted, so iterating it is already in order.
fn sign_string(params: &BTreeMap<&str, String>) -> String {
    const SIGNED: &[&str] = &[
        "a", "v", "lat", "lon", "lang", "deviceId", "appVersion", "ttid", "h5", "h5Token", "os", "clientId", "postData", "time", "requestId", "et", "n4h5", "sid", "chKey", "sp",
    ];
    params
        .iter()
        .filter(|(k, v)| SIGNED.contains(k) && !v.is_empty())
        .map(|(k, v)| {
            let v = if *k == "postData" { swap_sign_string(&md5_hex(v.as_bytes())) } else { v.clone() };
            format!("{k}={v}")
        })
        .collect::<Vec<_>>()
        .join("||")
}

/// Seals a body: a fresh 12-byte nonce, AES-128-GCM with the native key,
/// then `base64(nonce ‖ ciphertext ‖ tag)` — Tuya's `encryptBytes2Bytes-
/// AppendNonce`.
fn seal_body(key: &[u8; 16], plain: &[u8]) -> String {
    let nonce: [u8; 12] = super::wire::random();
    let cipher = Aes128Gcm::new_from_slice(key).expect("sixteen bytes");
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(Nonce::<Aes128Gcm>::from_slice(&nonce), plain).expect("short enough"));
    BASE64.encode(out)
}

/// Opens what `seal_body` sealed, then un-gzips it if it is gzipped (big
/// answers come compressed). The same key opens a request's own answer.
pub(super) fn open_body(key: &[u8; 16], sealed: &str) -> Option<Vec<u8>> {
    let b = BASE64.decode(sealed).ok()?;
    let nonce: [u8; 12] = b.get(..12)?.try_into().ok()?;
    let cipher = Aes128Gcm::new_from_slice(key).ok()?;
    let plain = cipher.decrypt(Nonce::<Aes128Gcm>::from_slice(&nonce), &b[12..]).ok()?;
    Some(maybe_gunzip(plain))
}

fn maybe_gunzip(data: Vec<u8>) -> Vec<u8> {
    if data.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(&data[..]).read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    data
}

/// RSA encryption of `msg` with the account's public key (decimal modulus
/// and exponent, as the server hands them over), PKCS#1 v1.5 padding, the
/// result as hex — how the password is protected before it is sent.
fn rsa_encrypt(modulus: &str, exponent: &str, msg: &[u8]) -> Result<String, String> {
    let bad = || "Wipro's server sent a key Kagaz could not use".to_string();
    let n = BigUint::parse_bytes(modulus.trim().as_bytes(), 10).ok_or_else(bad)?;
    let e = BigUint::parse_bytes(exponent.trim().as_bytes(), 10).ok_or_else(bad)?;
    let k = ((n.bits() + 7) / 8) as usize;
    let em = pkcs1_pad(k, msg, &mut nonzero)?;
    let c = BigUint::from_bytes_be(&em).modpow(&e, &n);
    let mut bytes = c.to_bytes_be();
    // Left-pad to the modulus length, as the server expects.
    while bytes.len() < k {
        bytes.insert(0, 0);
    }
    Ok(hex(&bytes))
}

/// `00 02 || padding (k-3-len nonzero bytes) || 00 || msg`, the PKCS#1
/// v1.5 type-2 block. `rand` fills the padding with nonzero bytes.
fn pkcs1_pad(k: usize, msg: &[u8], rand: &mut dyn FnMut(usize) -> Vec<u8>) -> Result<Vec<u8>, String> {
    if k < msg.len() + 11 {
        return Err("Wipro's server sent too small a key".into());
    }
    let pad = rand(k - msg.len() - 3);
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x02);
    em.extend_from_slice(&pad);
    em.push(0x00);
    em.extend_from_slice(msg);
    Ok(em)
}

/// `n` random nonzero bytes (PKCS#1 padding allows no zero byte).
fn nonzero(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        for b in super::wire::random::<64>() {
            if b != 0 {
                out.push(b);
                if out.len() == n {
                    break;
                }
            }
        }
    }
    out
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A fresh 44-hex per-install id, as the app mints one the first time.
fn new_device_id() -> String {
    hex(&super::wire::random::<22>())
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Turns a failed envelope into a readable reason.
fn complaint(envelope: &Value) -> String {
    let why = text(&envelope["errorMsg"]);
    let why = if why.is_empty() { text(&envelope["errorCode"]) } else { why };
    format!("Wipro did not accept the request: {}", if why.is_empty() { "no reason given".into() } else { why })
}

/// A view of a JSON value that shows its shape and field names but not long
/// values — for debugging the server's answers without printing secrets.
fn shape(v: &Value) -> String {
    match v {
        Value::Object(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}:{}", shape(v))).collect::<Vec<_>>().join(", ")),
        Value::Array(a) => format!("[{} items{}]", a.len(), a.first().map(|f| format!(": {}", shape(f))).unwrap_or_default()),
        Value::String(s) if s.len() <= 8 => format!("\"{s}\""),
        Value::String(s) => format!("str({})", s.len()),
        other => other.to_string(),
    }
}

// ---------- the flow ----------

/// What a sign-in gave, to go on with later without the password. It stays
/// in memory: it opens the account as the password does.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    device_id: String,
    sid: String,
    ecode: Option<String>,
    region: String,
}

/// A home of the account; its devices are each in one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Home {
    /// As text: the page's numbers would round it.
    pub id: String,
    pub name: String,
}

/// A device of the account as Wipro's server last heard from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub id: String,
    /// Whether the server has a connection to it now.
    pub online: bool,
    /// What it reports, numbered as on the home network.
    pub points: Points,
    /// When the server last heard each of them, in milliseconds of its own
    /// clock. Lights do not always tell it of a change, so they can be old.
    pub times: HashMap<String, i64>,
}

/// A sign-in under way, or gone on with ([`Session::resume`]).
pub struct Session<'a> {
    signer: &'a dyn Signer,
    send: Send<'a>,
    identity: AppIdentity,
    device_id: String,
    ch_key: String,
    /// Set once signed in; the logged-in calls carry it.
    sid: Option<String>,
    /// The account's own code, from the login answer; it goes into the
    /// key every logged-in request is sealed with.
    ecode: Option<String>,
    /// Where the account lives, two letters: part of a setup code.
    region: String,
    /// The server's clock at its last answer, in milliseconds.
    clock: Cell<Option<i64>>,
}

impl<'a> Session<'a> {
    pub fn start(signer: &'a dyn Signer, send: Send<'a>, identity: AppIdentity) -> Result<Session<'a>, String> {
        let ch_key = signer.ch_key()?;
        Ok(Session { signer, send, identity, device_id: new_device_id(), ch_key, sid: None, ecode: None, region: String::new(), clock: Cell::new(None) })
    }

    /// Goes on with an earlier sign-in.
    pub fn resume(signer: &'a dyn Signer, send: Send<'a>, identity: AppIdentity, login: &Login) -> Result<Session<'a>, String> {
        let mut s = Session::start(signer, send, identity)?;
        s.device_id = login.device_id.clone();
        s.sid = Some(login.sid.clone());
        s.ecode = login.ecode.clone();
        s.region = login.region.clone();
        Ok(s)
    }

    /// What to go on with later; None before it is signed in.
    pub fn login(&self) -> Option<Login> {
        Some(Login { device_id: self.device_id.clone(), sid: self.sid.clone()?, ecode: self.ecode.clone(), region: self.region.clone() })
    }

    /// The server's clock at its last answer, in milliseconds.
    pub fn clock(&self) -> i64 {
        self.clock.get().unwrap_or_else(|| now_secs() as i64 * 1000)
    }

    /// One classic call: build the parameters, seal the body, sign, send,
    /// and open the answer. `post` is the body before sealing.
    fn call(&self, api: &str, version: &str, post: Option<Value>) -> Result<Value, String> {
        self.call_in(None, api, version, post)
    }

    /// The same, about one home where the call takes that beside its body.
    fn call_in(&self, home: Option<&str>, api: &str, version: &str, post: Option<Value>) -> Result<Value, String> {
        let request_id = uuid::Uuid::new_v4().to_string();
        let enc_key = self.signer.enc_key(&request_id, self.ecode.as_deref())?;
        let body = post.map(|p| seal_body(&enc_key, p.to_string().as_bytes()));

        let mut params: BTreeMap<&str, String> = BTreeMap::new();
        params.insert("a", api.into());
        params.insert("v", version.into());
        params.insert("time", now_secs().to_string());
        params.insert("requestId", request_id);
        params.insert("clientId", self.identity.client_id.clone());
        params.insert("appVersion", self.identity.app_version.clone());
        params.insert("ttid", self.identity.ttid.clone());
        params.insert("lang", "en_US".into());
        params.insert("os", "Android".into());
        params.insert("et", "3".into());
        params.insert("deviceId", self.device_id.clone());
        params.insert("chKey", self.ch_key.clone());
        if let Some(sid) = &self.sid {
            params.insert("sid", sid.clone());
        }
        if let Some(body) = &body {
            params.insert("postData", body.clone());
        }
        // Not among the signed ones.
        if let Some(home) = home {
            params.insert("gid", home.into());
        }

        let sign = self.signer.sign(&sign_string(&params))?;
        params.insert("sign", sign);

        let answer = (self.send)(&Call { url: self.identity.endpoint.clone(), params: params.into_iter().map(|(k, v)| (k.to_string(), v)).collect() })?;
        self.result(&answer, &enc_key)
    }

    /// Reads a classic answer: the result, opened if it is sealed; or the
    /// server's complaint. The answer is an envelope whose `result` is
    /// sealed; sealed open, it is itself a classic envelope `{success,
    /// status, result, t}`, and the payload is that inner `result`.
    fn result(&self, answer: &Value, enc_key: &[u8; 16]) -> Result<Value, String> {
        // An error may already be in the clear on the outer envelope.
        if answer["success"] == false {
            return Err(complaint(answer));
        }
        // In whole seconds, where the values' times are in milliseconds: the
        // end of that second.
        self.clock.set(answer["t"].as_i64().map(|t| if t < 100_000_000_000 { t * 1000 + 999 } else { t }));
        let inner = match &answer["result"] {
            Value::String(s) => {
                let plain = open_body(enc_key, s).ok_or("Wipro's answer could not be read")?;
                let plain = String::from_utf8(plain).map_err(|_| "Wipro's answer was not text")?;
                serde_json::from_str(&plain).unwrap_or(Value::String(plain))
            }
            // Some answers are already in the clear.
            v => v.clone(),
        };
        if std::env::var_os("KAGAZ_WIPRO_DEBUG").is_some() {
            eprintln!("[wipro-debug] decrypted shape: {}", shape(&inner));
        }
        // The opened payload is itself an envelope: unwrap it to the result.
        if inner.get("success").is_some() {
            if inner["success"] == false {
                return Err(complaint(&inner));
            }
            return Ok(inner.get("result").filter(|r| !r.is_null()).cloned().unwrap_or(inner));
        }
        Ok(inner)
    }

    /// Signs in with an email and password. `country` is the dialing code
    /// (India's is `91`). On success the session is logged in.
    pub fn login_email(&mut self, country: &str, email: &str, password: &str) -> Result<(), String> {
        let country = country.trim().trim_start_matches('+');
        let email = email.trim();
        if email.is_empty() || password.is_empty() {
            return Err("an email and a password are needed".into());
        }
        // An earlier sign-in has no part in a new one.
        (self.sid, self.ecode) = (None, None);
        // First the server hands back a login token and its public key.
        let got = self.call("smartlife.m.user.username.token.get", "2.0", Some(json!({ "countryCode": country, "username": email, "isUid": false })))?;
        let token = text(&got["token"]);
        let (modulus, exponent) = (text(&got["publicKey"]), text(&got["exponent"]));
        if token.is_empty() || modulus.is_empty() {
            return Err("Wipro did not start the sign-in (is the email registered?)".into());
        }
        // The password travels as RSA(hex(md5(password))).
        let hashed = md5_hex(password.as_bytes());
        let passwd = rsa_encrypt(&modulus, &exponent, hashed.as_bytes())?;
        let session = self.call(
            "smartlife.m.user.email.password.login",
            "3.0",
            Some(json!({ "countryCode": country, "email": email, "passwd": passwd, "token": token, "ifencrypt": 1, "options": "{\"group\": 1}" })),
        )?;
        let sid = text(&session["sid"]);
        if sid.is_empty() {
            return Err("Wipro refused the sign-in — check the email and password".into());
        }
        self.sid = Some(sid);
        let ecode = text(&session["ecode"]);
        self.ecode = (!ecode.is_empty()).then_some(ecode);
        self.region = text(&session["domain"]["regionCode"]);
        Ok(())
    }

    /// The homes of the signed-in account.
    pub fn homes(&self) -> Result<Vec<Home>, String> {
        if self.sid.is_none() {
            return Err("not signed in".into());
        }
        let homes = self.call("m.life.home.space.list", "1.0", None)?;
        let homes = homes.as_array().cloned().unwrap_or_else(|| vec![homes]);
        // Homes name their id in one of a few ways across versions.
        let id = |h: &Value| ["gid", "homeId", "ownerId", "id"].iter().map(|k| text(&h[*k])).find(|s| !s.is_empty());
        Ok(homes.iter().filter_map(|h| Some(Home { id: id(h)?, name: text(&h["name"]) })).collect())
    }

    /// Every device in every home of the signed-in account, as the server
    /// lists it.
    fn devices(&self) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        for home in self.homes()? {
            let devices = self.call("m.life.my.group.device.list", "2.2", Some(json!({ "gid": home.id.parse::<i64>().unwrap_or(0) })))?;
            if let Value::Array(list) = devices {
                out.extend(list);
            }
        }
        Ok(out)
    }

    /// A code with which new lights join this home for the next minutes.
    /// `ahead` is how far local time is ahead of UTC, in seconds.
    pub fn setup_code(&self, home: &str, ahead: i64) -> Result<Code, String> {
        if self.region.is_empty() {
            return Err("Wipro did not say where this account lives, so a light cannot be told.".into());
        }
        let minutes = ahead.abs() / 60;
        let zone = format!("{}{:02}:{:02}", if ahead < 0 { '-' } else { '+' }, minutes / 60, minutes % 60);
        let got = self.call_in(Some(home), "s.m.gw.token.create", "1.0", Some(json!({ "timeZone": zone })))?;
        let code = Code { region: self.region.clone(), token: text(&got["token"]), secret: text(&got["secret"]) };
        if code.token.is_empty() || code.secret.is_empty() {
            return Err("Wipro gave no code to set up a light with.".into());
        }
        Ok(code)
    }

    /// Which lights have come with a setup code so far.
    pub fn arrived(&self, code: &Code) -> Result<Arrived, String> {
        let got = self.call("thing.m.device.list.token", "5.0", Some(json!({ "token": code.token })))?;
        let each = |k: &str| got[k].as_array().cloned().unwrap_or_default();
        let why = |d: &Value| {
            let said = text(&d["errorMsg"]);
            if said.is_empty() { format!("Wipro turned the light away ({}).", text(&d["errorCode"])) } else { said }
        };
        Ok(Arrived { joined: each("successDevices").iter().map(|d| text(&d["id"])).filter(|id| !id.is_empty()).collect(), refused: each("errorDevices").iter().map(why).collect() })
    }

    /// Every light in every home of the signed-in account, with its key.
    pub fn lights(&self) -> Result<Haul, String> {
        let mut out = Haul::default();
        for d in &self.devices()? {
            let id = text(&d["devId"]);
            let key = text(&d["localKey"]);
            let is_sub = d["isShare"] == true;
            if id.is_empty() || key.is_empty() || is_sub {
                out.others += 1;
                continue;
            }
            if !out.lights.iter().any(|l| l.id == id) {
                out.lights.push(Known { id, name: text(&d["name"]), room: String::new(), key, uuid: text(&d["uuid"]) });
            }
        }
        Ok(out)
    }

    /// How every device of the account is, as the server last heard.
    pub fn seen(&self) -> Result<Vec<Seen>, String> {
        let of = |d: &Value| Seen {
            id: text(&d["devId"]),
            online: d["cloudOnline"] == true,
            points: d["dataPointInfo"]["dps"].as_object().cloned().unwrap_or_default(),
            times: d["dataPointInfo"]["dpsTime"].as_object().map(|t| t.iter().filter_map(|(k, v)| Some((k.clone(), v.as_i64()?))).collect()).unwrap_or_default(),
        };
        Ok(self.devices()?.iter().map(of).filter(|s| !s.id.is_empty()).collect())
    }

    /// Has the server pass a change on to a device. That it did is all it
    /// says: the device's own word comes with the next [`Session::seen`].
    pub fn publish(&self, id: &str, points: &Points) -> Result<(), String> {
        let dps = Value::Object(points.clone()).to_string();
        match self.call("thing.m.device.dp.publish", "1.0", Some(json!({ "gwId": id, "devId": id, "dps": dps })))? {
            Value::Bool(false) => Err("Wipro did not pass the change on".into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_identity_is_read_from_its_file_with_defaults_for_the_rest() {
        let i = AppIdentity::from_text(Some("client_id = \"example\"\nttid = \"sdk_example\"\n")).unwrap();
        assert_eq!((i.client_id.as_str(), i.ttid.as_str(), i.app_version.as_str(), i.endpoint.as_str()), ("example", "sdk_example", DEFAULT_APP_VERSION, DEFAULT_ENDPOINT));
        for bad in [None, Some(""), Some("not a table"), Some("client_id = \"example\"")] {
            assert!(AppIdentity::from_text(bad).is_err_and(|e| e.contains("identity is missing")));
        }
    }

    // A placeholder identity: the real one is app-specific and lives with
    // the bundled blob, never in this source (see `AppIdentity`).
    fn test_identity() -> AppIdentity {
        AppIdentity { client_id: "testclient".into(), ttid: "sdk_test@testclient".into(), app_version: "3.42.5".into(), endpoint: "https://example.test/api.json".into() }
    }

    /// The sign string is assembled in Tuya's order and form: the chosen
    /// keys only, non-empty, sorted, `name=value` joined by `||`, with
    /// anything outside the whitelist (here `sign`) left out. (The match to
    /// a real device's bytes is proven by the sidecar's integration test.)
    #[test]
    fn the_sign_string_is_built_as_the_app_builds_it() {
        let mut p: BTreeMap<&str, String> = BTreeMap::new();
        for (k, v) in [
            ("a", "smartlife.m.token.get"),
            ("appVersion", "3.42.5"),
            ("chKey", "aaaa1111"),
            ("clientId", "testclient"),
            ("deviceId", "dddd"),
            ("et", "3"),
            ("lang", "en_US"),
            ("os", "Android"),
            ("requestId", "req-1"),
            ("sid", "sess-1"),
            ("time", "1700000000"),
            ("ttid", "sdk_test@testclient"),
            ("v", "1.0"),
            // Not in the whitelist, so it must not appear in the signature.
            ("sign", "ignore-me"),
        ] {
            p.insert(k, v.into());
        }
        assert_eq!(
            sign_string(&p),
            "a=smartlife.m.token.get||appVersion=3.42.5||chKey=aaaa1111||clientId=testclient||deviceId=dddd||et=3||lang=en_US||os=Android||requestId=req-1||sid=sess-1||time=1700000000||ttid=sdk_test@testclient||v=1.0"
        );
    }

    #[test]
    fn the_body_digest_is_shuffled_and_hashed() {
        // md5("hello") = 5d41402abc4b2a76b9719d911017c592; shuffle it.
        assert_eq!(swap_sign_string(&md5_hex(b"hello")), "bc4b2a765d41402a1017c592b9719d91");
        // A copy of the whole scheme for the body parameter.
        let mut p = BTreeMap::new();
        p.insert("postData", "hello".to_string());
        assert_eq!(sign_string(&p), "postData=bc4b2a765d41402a1017c592b9719d91");
        // Not 32 hex: left as it is.
        assert_eq!(swap_sign_string("short"), "short");
    }

    #[test]
    fn a_sealed_body_opens_again_with_its_key() {
        let key = b"0123456789abcdef";
        let sealed = seal_body(key, b"{\"countryCode\":\"91\"}");
        assert_eq!(open_body(key, &sealed).unwrap(), b"{\"countryCode\":\"91\"}");
        // A different key cannot open it.
        assert!(open_body(b"0000000000000000", &sealed).is_none());
    }

    #[test]
    fn a_gzipped_answer_is_unpacked() {
        use std::io::Write as _;
        let key = b"0123456789abcdef";
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(b"[{\"devId\":\"x\"}]").unwrap();
        let packed = gz.finish().unwrap();
        let sealed = {
            let nonce: [u8; 12] = [7; 12];
            let cipher = Aes128Gcm::new_from_slice(key).unwrap();
            let mut out = nonce.to_vec();
            out.extend(cipher.encrypt(Nonce::<Aes128Gcm>::from_slice(&nonce), &packed[..]).unwrap());
            BASE64.encode(out)
        };
        assert_eq!(open_body(key, &sealed).unwrap(), b"[{\"devId\":\"x\"}]");
    }

    #[test]
    fn the_password_block_is_padded_and_encrypted() {
        // Padding: 00 02 || nonzero || 00 || msg, filled to the key size.
        let em = pkcs1_pad(16, b"abc", &mut |n| vec![0xAA; n]).unwrap();
        assert_eq!(em, [0x00, 0x02, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0x00, b'a', b'b', b'c']);
        assert!(pkcs1_pad(10, b"0123456789", &mut |n| vec![1; n]).is_err());
        // The modular exponentiation itself: 2^10 mod 1000 = 24.
        let c = BigUint::from(2u32).modpow(&BigUint::from(10u32), &BigUint::from(1000u32));
        assert_eq!(c, BigUint::from(24u32));
        // A real sign-in key is 1024-bit. Encrypting a 32-hex md5 digest
        // (what the password becomes) yields hex of exactly the modulus
        // length (128 bytes → 256 hex), proof of the left-padding, and two
        // encryptions differ because the padding is random.
        let n = "124525029836168209545240934890503031018999311547262745383120181060116330628035374101897350040785513009613783387364469027113259796916527607838116505173883225308762986448151571014405439200076681830230336502583312270859421197602430655565186103789471265034236040739169715030651909693923692932490883358659206353419";
        let k = ((BigUint::parse_bytes(n.as_bytes(), 10).unwrap().bits() as usize) + 7) / 8;
        assert!(k >= 32 + 11, "a real key leaves room for the digest and padding");
        let digest = md5_hex(b"secret");
        let a = rsa_encrypt(n, "65537", digest.as_bytes()).unwrap();
        let b = rsa_encrypt(n, "65537", digest.as_bytes()).unwrap();
        assert_eq!(a.len(), 2 * k, "ciphertext is the modulus length, left-padded");
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()) && a != b, "random padding differs each time");
    }

    // A pretend Wipro: it opens each sealed body, checks the flow, and
    // answers sealed. The signer is a stand-in (the real one needs the
    // native library); here sign and keys are fixed so the two sides agree.
    struct FakeSigner;
    impl Signer for FakeSigner {
        fn ch_key(&self) -> Result<String, String> {
            Ok("aaaa1111".into())
        }
        fn enc_key(&self, _request_id: &str, _ecode: Option<&str>) -> Result<[u8; 16], String> {
            Ok(*b"0123456789abcdef")
        }
        fn sign(&self, s: &str) -> Result<String, String> {
            Ok(md5_hex(s.as_bytes()))
        }
    }

    fn param<'a>(c: &'a Call, k: &str) -> &'a str {
        c.params.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v.as_str())
    }
    // The real server double-wraps: the outer `result` is sealed, and opens
    // to an inner classic envelope whose `result` is the payload.
    fn sealed(payload: Value) -> Value {
        let inner = json!({ "success": true, "status": "ok", "result": payload, "t": 1 });
        json!({ "t": 1, "result": seal_body(b"0123456789abcdef", &inner.to_string().into_bytes()) })
    }

    #[test]
    fn a_sign_in_brings_the_lights() {
        let signer = FakeSigner;
        let server = |c: &Call| -> Result<Value, String> {
            // Every call must carry a signature over its own parameters.
            let mut p: BTreeMap<&str, String> = BTreeMap::new();
            for (k, v) in &c.params {
                p.insert(Box::leak(k.clone().into_boxed_str()), v.clone());
            }
            assert_eq!(param(c, "sign"), signer.sign(&sign_string(&p)).unwrap());
            assert_eq!(param(c, "clientId"), "testclient");
            let open = |s: &str| -> Value {
                let b = open_body(b"0123456789abcdef", s).unwrap();
                serde_json::from_slice(&b).unwrap()
            };
            match param(c, "a") {
                "smartlife.m.user.username.token.get" => {
                    let body = open(param(c, "postData"));
                    assert_eq!(body["username"], "a@b.com");
                    assert!(param(c, "sid").is_empty(), "not signed in yet");
                    Ok(sealed(json!({ "token": "tok", "publicKey": "124525029836168209545240934890503031018999311547262745383120181060116330628035374101897350040785513009613783387364469027113259796916527607838116505173883225308762986448151571014405439200076681830230336502583312270859421197602430655565186103789471265034236040739169715030651909693923692932490883358659206353419", "exponent": "65537" })))
                }
                "smartlife.m.user.email.password.login" => {
                    let body = open(param(c, "postData"));
                    assert_eq!((body["email"].as_str(), body["token"].as_str(), body["ifencrypt"].as_i64()), (Some("a@b.com"), Some("tok"), Some(1)));
                    assert!(!body["passwd"].as_str().unwrap().is_empty());
                    Ok(sealed(json!({ "sid": "sid-1", "ecode": "63n6377333663n7n", "domain": { "regionCode": "EU" } })))
                }
                "m.life.home.space.list" => {
                    assert_eq!(param(c, "sid"), "sid-1", "signed in now");
                    Ok(sealed(json!([{ "gid": 42i64, "name": "Home" }])))
                }
                "m.life.my.group.device.list" => {
                    let body = open(param(c, "postData"));
                    assert_eq!(body["gid"], 42i64);
                    Ok(sealed(json!([
                        { "devId": "bulb1", "name": "Bulb 1", "localKey": "key-one-16-chars", "uuid": "uuid1", "isShare": false },
                        { "devId": "shared", "name": "Shared", "localKey": "key-two-16-chars", "uuid": "uuid2", "isShare": true },
                        { "devId": "nolocal", "name": "No key", "localKey": "", "uuid": "uuid3" },
                    ])))
                }
                "s.m.gw.token.create" => {
                    assert_eq!(param(c, "gid"), "42", "the home goes beside the body");
                    assert_eq!(open(param(c, "postData")), json!({ "timeZone": "-03:30" }));
                    Ok(sealed(json!({ "token": "AbCd1234", "secret": "wXyZ", "key": "" })))
                }
                "thing.m.device.list.token" => {
                    assert_eq!(open(param(c, "postData")), json!({ "token": "AbCd1234" }));
                    Ok(sealed(json!({ "successDevices": [{ "id": "bulb2" }], "errorDevices": [{ "id": "x", "errorCode": "SOME_CODE", "errorMsg": "" }] })))
                }
                other => panic!("unexpected call {other}"),
            }
        };
        let mut s = Session::start(&signer, &server, test_identity()).unwrap();
        s.login_email("+91", " a@b.com ", "secret").unwrap();
        assert_eq!(s.sid.as_deref(), Some("sid-1"));
        let haul = s.lights().unwrap();
        assert_eq!((haul.lights.len(), haul.others), (1, 2));
        let l = &haul.lights[0];
        assert_eq!((l.id.as_str(), l.name.as_str(), l.key.as_str(), l.uuid.as_str()), ("bulb1", "Bulb 1", "key-one-16-chars", "uuid1"));

        // Setting up another, later, with the sign-in that was kept.
        let s = Session::resume(&signer, &server, test_identity(), &s.login().unwrap()).unwrap();
        assert_eq!(s.homes().unwrap(), [Home { id: "42".into(), name: "Home".into() }]);
        let code = s.setup_code("42", -(3 * 3600 + 1800)).unwrap();
        assert_eq!((code.region.as_str(), code.token.as_str(), code.secret.as_str()), ("EU", "AbCd1234", "wXyZ"));
        let came = s.arrived(&code).unwrap();
        assert_eq!((came.joined, came.refused), (vec!["bulb2".to_string()], vec!["Wipro turned the light away (SOME_CODE).".to_string()]));
    }

    #[test]
    fn a_wrong_password_is_told_apart() {
        let signer = FakeSigner;
        let server = |c: &Call| -> Result<Value, String> {
            match param(c, "a") {
                "smartlife.m.user.username.token.get" => Ok(sealed(json!({ "token": "tok", "publicKey": "124525029836168209545240934890503031018999311547262745383120181060116330628035374101897350040785513009613783387364469027113259796916527607838116505173883225308762986448151571014405439200076681830230336502583312270859421197602430655565186103789471265034236040739169715030651909693923692932490883358659206353419", "exponent": "65537" }))),
                "smartlife.m.user.email.password.login" => Ok(json!({ "success": false, "errorCode": "USER_PASSWD_WRONG", "errorMsg": "password is wrong" })),
                other => panic!("unexpected call {other}"),
            }
        };
        let mut s = Session::start(&signer, &server, test_identity()).unwrap();
        let e = s.login_email("91", "a@b.com", "nope").unwrap_err();
        assert!(e.contains("password is wrong"), "{e}");
        assert!(s.sid.is_none());
    }
}

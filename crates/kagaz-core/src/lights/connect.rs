//! Getting the lights' keys, once, from the account of the app they were
//! set up with. Two ways: `QrSignIn`, where that app scans a code Kagaz
//! shows and nothing else is needed; and `project`, for someone with a
//! Tuya developer project of their own. Kagaz takes the names, rooms and
//! keys, signs out again and keeps nothing of the account: from then on
//! lights are controlled on the home network.

use aes_gcm::aead::{Aead, Nonce};
use aes_gcm::{Aes128Gcm, KeyInit as _};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use std::time::Duration;

const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// A light the account knows, with its key.
#[derive(Clone, PartialEq, Eq)]
pub struct Known {
    pub id: String,
    pub name: String,
    pub room: String,
    pub key: String,
    /// What it advertises itself as over Bluetooth; empty if the account did
    /// not give one. Not a secret: a combo light broadcasts it to all.
    pub uuid: String,
}

/// What an account had.
#[derive(Default)]
pub struct Haul {
    pub lights: Vec<Known>,
    /// Devices of other kinds (plugs, sensors), which Kagaz does not
    /// control yet, and lights that hang on a hub instead of the Wi-Fi.
    pub others: usize,
}

/// One request to a server, answered with JSON. Tests put a pretend
/// server here.
pub struct Ask<'a> {
    pub method: &'a str,
    pub url: String,
    pub headers: Vec<(&'a str, String)>,
    pub body: Option<Value>,
}
pub type Fetch<'a> = &'a dyn Fn(&Ask) -> Result<Value, String>;

/// Over the internet.
pub fn fetch(ask: &Ask) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let mut r = agent.request(ask.method, &ask.url);
    for (k, v) in &ask.headers {
        r = r.set(k, v);
    }
    let sent = match &ask.body {
        Some(b) => r.set("Content-Type", "application/json").send_string(&b.to_string()),
        None => r.call(),
    };
    let answer = match sent {
        Ok(a) | Err(ureq::Error::Status(_, a)) => a,
        Err(_) => return Err("Tuya's server cannot be reached. Is this device on the internet?".into()),
    };
    let text = answer.into_string().map_err(|_| "Tuya's server broke off its answer".to_string())?;
    serde_json::from_str(&text).map_err(|_| "Tuya's server answered something Kagaz does not know".into())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn proof(key: &str, text: &str) -> String {
    let mut m = <Hmac<Sha256>>::new_from_slice(key.as_bytes()).expect("any length will do");
    m.update(text.as_bytes());
    hex(&m.finalize().into_bytes())
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Tuya's kinds of device that are lights.
fn is_light(category: &str) -> bool {
    matches!(category, "dj" | "dd" | "xdd" | "fwd" | "dc" | "gyd" | "tyndj" | "sxd" | "tyd")
}

// ---------- by a code the app scans ----------

// The sign-in Tuya made for Home Assistant; it knows an app by this id.
// Tuya gives no way to ask for another (2026-12), and other projects use
// this one. Were it closed, lights already connected go on working.
const APP: &str = "HA_3y9q4ak7g4ephrvke";
const SCHEMA: &str = "haauthorize";
const DOOR: &str = "https://apigw.iotbing.com/v1.0/m/life/home-assistant/qrcode/tokens";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Refused {
    /// The user code is not one of an account.
    Code,
    Other(String),
}
impl From<String> for Refused {
    fn from(s: String) -> Self {
        Refused::Other(s)
    }
}

/// A sign-in under way: its code waits to be scanned.
#[derive(Clone)]
pub struct QrSignIn {
    user_code: String,
    token: String,
}

impl QrSignIn {
    /// `user_code`: what the app shows under Account and Security.
    pub fn begin(user_code: &str, fetch: Fetch) -> Result<QrSignIn, Refused> {
        let user_code: String = user_code.trim().into();
        if user_code.is_empty() || !user_code.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Refused::Code);
        }
        let r = fetch(&Ask { method: "POST", url: format!("{DOOR}?clientid={APP}&usercode={user_code}&schema={SCHEMA}"), headers: vec![], body: None })?;
        match r["result"]["qrcode"].as_str() {
            Some(t) if r["success"] == true && t.bytes().all(|b| b.is_ascii_graphic() && !b"/?#&%".contains(&b)) => Ok(QrSignIn { user_code, token: t.into() }),
            _ => {
                let said = text(&r["msg"]);
                Err(if said.to_lowercase().contains("code") { Refused::Code } else { Refused::Other(format!("Tuya did not start the sign-in: {said}")) })
            }
        }
    }

    /// What the code to scan says.
    pub fn says(&self) -> String {
        format!("tuyaSmart--qrLogin?token={}", self.token)
    }

    /// The account, once the code has been scanned and agreed to.
    pub fn done(&self, fetch: Fetch) -> Result<Option<Account>, String> {
        let r = fetch(&Ask { method: "GET", url: format!("{DOOR}/{}?clientid={APP}&usercode={}", self.token, self.user_code), headers: vec![], body: None })?;
        if r["success"] != true {
            return Ok(None);
        }
        let a = &r["result"];
        let endpoint = text(&a["endpoint"]);
        let host = endpoint.strip_prefix("https://").unwrap_or("");
        // Where the account's token is sent: one of Tuya's own servers.
        let theirs = ["iotbing.com", "tuyacn.com", "tuyaus.com", "tuyaeu.com", "tuyain.com", "tuya.com"];
        if !theirs.iter().any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.') && !h.contains(['/', '@', ':', '?', '#']))) {
            return Err("the sign-in named a server that is not Tuya's".into());
        }
        Ok(Some(Account { endpoint, access: text(&a["access_token"]), refresh: text(&a["refresh_token"]), terminal: text(&a["terminal_id"]) }))
    }
}

/// A signed-in account. Not kept: `lights` and then `leave`.
pub struct Account {
    endpoint: String,
    access: String,
    refresh: String,
    terminal: String,
}

fn seal(secret: &str, said: &str) -> String {
    let nonce: [u8; 12] = super::wire::random();
    let cipher = Aes128Gcm::new_from_slice(secret.as_bytes()).expect("sixteen characters");
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(&Nonce::<Aes128Gcm>::from(nonce), said.as_bytes()).expect("short enough"));
    BASE64.encode(out)
}
fn open(secret: &str, sealed: &str) -> Option<String> {
    let b = BASE64.decode(sealed).ok()?;
    let nonce: [u8; 12] = b.get(..12)?.try_into().ok()?;
    let cipher = Aes128Gcm::new_from_slice(secret.as_bytes()).ok()?;
    String::from_utf8(cipher.decrypt(&Nonce::<Aes128Gcm>::from(nonce), &b[12..]).ok()?).ok()
}

/// The two secrets of one request, from its number and the account's word.
fn secrets(request: &str, refresh: &str) -> (String, String) {
    let sign = hex(&<md5::Md5 as md5::Digest>::digest(format!("{request}{refresh}")));
    let mut crypt = proof(request, &sign);
    crypt.truncate(16);
    (sign, crypt)
}

fn encoded(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

impl Account {
    fn ask(&self, fetch: Fetch, method: &str, path: &str, params: Option<Value>, body: Option<Value>) -> Result<Value, String> {
        let request = uuid::Uuid::new_v4().to_string();
        let (sign, crypt) = secrets(&request, &self.refresh);
        let params = params.map(|p| seal(&crypt, &p.to_string())).unwrap_or_default();
        let body = body.map(|b| seal(&crypt, &b.to_string())).unwrap_or_default();
        let t = now_ms().to_string();
        let head = format!("X-appKey={APP}||X-requestId={request}||X-time={t}||X-token={}", self.access);
        let said = proof(&sign, &format!("{head}{params}{body}"));
        let mut url = format!("{}{path}", self.endpoint);
        if !params.is_empty() {
            url = format!("{url}?encdata={}", encoded(&params));
        }
        let mut r = fetch(&Ask {
            method,
            url,
            headers: vec![("X-appKey", APP.into()), ("X-requestId", request), ("X-sid", String::new()), ("X-time", t), ("X-token", self.access.clone()), ("X-sign", said)],
            body: (!body.is_empty()).then(|| json!({ "encdata": body })),
        })?;
        if r["success"] != true {
            return Err(format!("Tuya did not hand over the lights: {}", text(&r["msg"])));
        }
        if let Some(s) = r["result"].as_str() {
            let plain = open(&crypt, s).ok_or("Tuya's answer could not be read")?;
            return Ok(serde_json::from_str(&plain).unwrap_or(Value::String(plain)));
        }
        Ok(r["result"].take())
    }

    /// Every light in every home of the account.
    pub fn lights(&self, fetch: Fetch) -> Result<Haul, String> {
        let homes = self.ask(fetch, "GET", "/v1.0/m/life/users/homes", None, None)?;
        let mut out = Haul::default();
        for home in homes.as_array().into_iter().flatten() {
            let id = text(&home["ownerId"]);
            let devices = self.ask(fetch, "GET", "/v1.0/m/life/ha/home/devices", Some(json!({ "homeId": id })), None)?;
            for d in devices.as_array().into_iter().flatten() {
                let id = text(&d["id"]);
                let plain = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric());
                if !plain || !is_light(&text(&d["category"])) || d["sub"] == true {
                    out.others += 1;
                    continue;
                }
                // A light without a room is fine; so is not being told.
                let room = self.ask(fetch, "GET", &format!("/v1.0/m/thing/ha/{id}/room"), None, None).map(|r| text(&r["name"])).unwrap_or_default();
                if !out.lights.iter().any(|l| l.id == id) {
                    out.lights.push(Known { id, name: text(&d["name"]), room, key: text(&d["local_key"]), uuid: text(&d["uuid"]) });
                }
            }
        }
        Ok(out)
    }

    /// Signs out, so the account no longer lists Kagaz as signed in.
    pub fn leave(self, fetch: Fetch) {
        let _ = self.ask(fetch, "POST", "/v1.0/m/token/terminal/expire", None, Some(json!({ "accessToken": self.access, "terminalId": self.terminal })));
    }
}

// ---------- through a developer project of the person's own ----------

/// Tuya's data centres, India's first; the project is in one of them.
const CENTRES: [&str; 7] = [
    "https://openapi.tuyain.com",
    "https://openapi.tuyaeu.com",
    "https://openapi.tuyaus.com",
    "https://openapi-ueaz.tuyaus.com",
    "https://openapi-weaz.tuyaeu.com",
    "https://openapi-sg.iotbing.com",
    "https://openapi.tuyacn.com",
];

/// The lights of the accounts linked to a developer project. Neither the
/// id nor the secret is kept.
pub fn project(id: &str, secret: &str, fetch: Fetch) -> Result<Haul, String> {
    let (id, secret) = (id.trim(), secret.trim());
    if id.is_empty() || secret.is_empty() {
        return Err("both the Access ID and the Access Secret are needed".into());
    }
    let ask = |centre: &str, path: &str, token: &str| {
        let t = now_ms().to_string();
        let what = format!("GET\n{}\n\n{path}", hex(&Sha256::digest(b"")));
        let sign = proof(secret, &format!("{id}{token}{t}{what}")).to_uppercase();
        let mut headers = vec![("client_id", id.to_string()), ("sign", sign), ("t", t), ("sign_method", "HMAC-SHA256".to_string())];
        if !token.is_empty() {
            headers.push(("access_token", token.to_string()));
        }
        fetch(&Ask { method: "GET", url: format!("{centre}{path}"), headers, body: None })
    };
    let mut why = String::new();
    let mut signed_in = false;
    for centre in CENTRES {
        let r = ask(centre, "/v1.0/token?grant_type=1", "")?;
        let Some(token) = r["result"]["access_token"].as_str().filter(|_| r["success"] == true) else {
            why = text(&r["msg"]);
            continue;
        };
        signed_in = true;
        let mut out = Haul::default();
        let mut last = String::new();
        loop {
            // The parameters in the order of their names, as they are signed.
            let from = if last.is_empty() { String::new() } else { format!("last_row_key={}&", encoded(&last)) };
            let r = ask(centre, &format!("/v1.0/iot-01/associated-users/devices?{from}size=50"), token)?;
            if r["success"] != true {
                why = text(&r["msg"]);
                break;
            }
            let r = &r["result"];
            for d in r["devices"].as_array().into_iter().flatten() {
                if is_light(&text(&d["category"])) && d["sub"] != true {
                    out.lights.push(Known { id: text(&d["id"]), name: text(&d["name"]), room: String::new(), key: text(&d["local_key"]), uuid: text(&d["uuid"]) });
                } else {
                    out.others += 1;
                }
            }
            let next = text(&r["last_row_key"]);
            if r["has_more"] != true || next.is_empty() || next == last {
                break;
            }
            last = next;
        }
        if !out.lights.is_empty() || out.others > 0 {
            return Ok(out);
        }
    }
    Err(match (signed_in, why.is_empty()) {
        (true, true) => "the project is fine, but no app account is linked to it".into(),
        (_, false) => format!("Tuya says: {why}"),
        _ => "Tuya did not take the project's Access ID and Secret".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn header<'a>(a: &'a Ask, k: &str) -> &'a str {
        a.headers.iter().find(|(n, _)| *n == k).map_or("", |(_, v)| v)
    }
    fn query(url: &str, k: &str) -> Option<String> {
        url::Url::parse(url).unwrap().query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned())
    }

    /// Against values made with Tuya's own published library, so a mistake
    /// made alike on both sides of the pretend Tuya below would show.
    #[test]
    fn requests_are_signed_as_tuya_expects() {
        let request = "11111111-2222-3333-4444-555555555555";
        let (sign, crypt) = secrets(request, "refresh1");
        assert_eq!((sign.as_str(), crypt.as_str()), ("7e84c1e57810b8043b0e99bf8d5def75", "eadd2172b5ad795c"));
        let sealed = "QUJDREVGR0hKS01O1XDTza4tFRopewbwuzTDY7kJ7ax0nRKzUcrjLccF4A==";
        assert_eq!(open(&crypt, sealed).unwrap(), r#"{"homeId":"42"}"#);
        let head = format!("X-appKey=app1||X-requestId={request}||X-time=1700000000000||X-token=acc");
        assert_eq!(proof(&sign, &format!("{head}{sealed}")), "a178b51caf626b9cfa0ce3ce447d5c48550233f7dc21c76b5e3e564024929a1a");
    }

    /// A pretend Tuya: it checks each signature and opens what is sealed.
    fn tuya(a: &Ask, scanned: &Cell<bool>, left: &Cell<bool>) -> Result<Value, String> {
        if a.url.starts_with(DOOR) {
            assert_eq!(query(&a.url, "clientid").unwrap(), APP);
            if a.method == "POST" {
                return Ok(if query(&a.url, "usercode").unwrap() == "AbCd12" { json!({ "success": true, "result": { "qrcode": "tok1" } }) } else { json!({ "success": false, "code": 1, "msg": "user code is invalid" }) });
            }
            assert!(a.url.contains("/tok1?"));
            return Ok(if scanned.get() {
                json!({ "success": true, "t": 5, "result": { "access_token": "acc", "refresh_token": "ref", "expire_time": 7200, "endpoint": "https://apigw-in.iotbing.com", "terminal_id": "term" } })
            } else {
                json!({ "success": false, "msg": "not yet" })
            });
        }
        let (sign, crypt) = secrets(header(a, "X-requestId"), "ref");
        let sealed = query(&a.url, "encdata").unwrap_or_default();
        let body = a.body.as_ref().map(|b| text(&b["encdata"])).unwrap_or_default();
        let head = format!("X-appKey={}||X-requestId={}||X-time={}||X-token={}", header(a, "X-appKey"), header(a, "X-requestId"), header(a, "X-time"), header(a, "X-token"));
        assert_eq!(header(a, "X-sign"), proof(&sign, &format!("{head}{sealed}{body}")));
        let path = url::Url::parse(&a.url).unwrap().path().to_string();
        let answer = match path.as_str() {
            "/v1.0/m/life/users/homes" => json!([{ "ownerId": 42, "name": "Home" }]),
            "/v1.0/m/life/ha/home/devices" => {
                assert_eq!(open(&crypt, &sealed).unwrap(), r#"{"homeId":"42"}"#);
                json!([
                    { "id": "light1", "name": "Desk", "local_key": "0123456789abcdef", "uuid": "abcdef0123456789", "category": "dj", "sub": false },
                    { "id": "plug1", "name": "Plug", "local_key": "0123456789abcdef", "category": "cz", "sub": false },
                    { "id": "light2", "name": "Hub light", "local_key": "", "category": "dj", "sub": true },
                ])
            }
            "/v1.0/m/thing/ha/light1/room" => json!({ "id": 1, "name": "Study" }),
            "/v1.0/m/token/terminal/expire" => {
                assert!(open(&crypt, &body).unwrap().contains(r#""terminalId":"term""#));
                left.set(true);
                json!(true)
            }
            p => panic!("{p}"),
        };
        Ok(json!({ "success": true, "result": seal(&crypt, &answer.to_string()) }))
    }

    #[test]
    fn a_scanned_code_brings_the_lights_and_signs_out() {
        let (scanned, left) = (Cell::new(false), Cell::new(false));
        let f = |a: &Ask| tuya(a, &scanned, &left);
        assert_eq!(QrSignIn::begin("zzz", &f).err(), Some(Refused::Code));
        assert_eq!(QrSignIn::begin("a/../b", &|_| panic!("not asked")).err(), Some(Refused::Code));
        let q = QrSignIn::begin(" AbCd12 ", &f).unwrap();
        assert_eq!(q.says(), "tuyaSmart--qrLogin?token=tok1");
        assert!(q.done(&f).unwrap().is_none());
        scanned.set(true);
        let a = q.done(&f).unwrap().unwrap();
        let h = a.lights(&f).unwrap();
        assert_eq!((h.lights.len(), h.others), (1, 2));
        let l = &h.lights[0];
        assert_eq!((l.id.as_str(), l.name.as_str(), l.room.as_str(), l.key.as_str(), l.uuid.as_str()), ("light1", "Desk", "Study", "0123456789abcdef", "abcdef0123456789"));
        a.leave(&f);
        assert!(left.get());
    }

    #[test]
    fn an_account_is_only_taken_to_tuyas_servers() {
        for (at, good) in [("https://apigw.tuyain.com", true), ("https://iotbing.com.example.com", false), ("https://evil.example/x.tuya.com", false), ("http://apigw.tuyain.com", false), ("https://eviltuya.com", false)] {
            let f = |_: &Ask| Ok(json!({ "success": true, "result": { "access_token": "a", "refresh_token": "r", "endpoint": at } }));
            let q = QrSignIn { user_code: "A".into(), token: "t".into() };
            assert_eq!(q.done(&f).is_ok(), good, "{at}");
        }
    }

    #[test]
    fn a_project_is_found_in_its_data_centre_page_by_page() {
        let asked = RefCell::new(Vec::new());
        let f = |a: &Ask| {
            let u = url::Url::parse(&a.url).unwrap();
            asked.borrow_mut().push(u.host_str().unwrap().to_string());
            let path = &a.url[a.url.find("com/").unwrap() + 3..];
            let what = format!("GET\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n\n{path}");
            assert_eq!(header(a, "sign"), proof("sec", &format!("id{}{}{what}", header(a, "access_token"), header(a, "t"))).to_uppercase());
            Ok(if u.host_str() != Some("openapi.tuyaeu.com") {
                json!({ "success": false, "msg": "wrong data center" })
            } else if u.path() == "/v1.0/token" {
                json!({ "success": true, "result": { "access_token": "tk" } })
            } else if query(&a.url, "last_row_key").is_none() {
                json!({ "success": true, "result": { "devices": [{ "id": "a", "name": "A", "local_key": "0123456789abcdef", "category": "dj" }], "has_more": true, "last_row_key": "k=1" } })
            } else {
                json!({ "success": true, "result": { "devices": [{ "id": "b", "name": "B", "local_key": "0123456789abcdef", "category": "dd" }, { "id": "c", "category": "cz" }], "has_more": false } })
            })
        };
        let h = project(" id ", "sec", &f).unwrap();
        assert_eq!((h.lights.len(), h.others), (2, 1));
        assert_eq!(asked.borrow().len(), 4);
        assert!(project("id", "", &f).is_err());
        let none = |_: &Ask| Ok(json!({ "success": false, "msg": "sign invalid" }));
        assert_eq!(project("id", "sec", &none).err().unwrap(), "Tuya says: sign invalid");
    }
}

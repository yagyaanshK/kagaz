//! Tuya lights over Bluetooth LE, from this computer's own adapter: the same
//! lights `wire` drives on the home network, reached instead through the
//! Bluetooth a combo light also offers (GATT service 0x1910, write 0x2b11,
//! status by notification on 0x2b10). Not on Android: the phone's Bluetooth
//! is Kotlin's side.
//!
//! Unlike Atomberg fans, Tuya's Bluetooth is sealed: each order is AES-CBC
//! under a key the light and Kagaz agree on at the start, from the light's
//! own key (`local_key`, the first six characters of it). The exchange is:
//!   1. ask the light about itself (sealed with a key made from `local_key`);
//!      its answer carries a random `srand`, from which the session key is made;
//!   2. pair (sealed with the session key); from then every order and report
//!      is sealed with the session key.
//! What is inside is the same numbered data points `super` gives meaning to,
//! so [`state`](super::state) and [`orders`](super::orders) are reused whole.
//!
//! The light's `local_key` (and its `uuid` and `id`) come from the account it
//! was set up with, the same three ways `connect` already gets a light's key.

use super::wire::Points;
use super::Trouble;
use btleplug::api::{
    Central, CentralState, Characteristic, Manager as _, Peripheral as _, ScanFilter,
    ValueNotification, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use std::pin::Pin;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// GATT control service and its two characteristics, and the advertised
/// company id, all as a combo light offers them.
pub const SERVICE: Uuid = Uuid::from_u128(0x00001910_0000_1000_8000_00805f9b34fb);
pub const WRITE: Uuid = Uuid::from_u128(0x00002b11_0000_1000_8000_00805f9b34fb);
pub const NOTIFY: Uuid = Uuid::from_u128(0x00002b10_0000_1000_8000_00805f9b34fb);

/// A GATT fragment is this long at most, header and all (a conservative ATT
/// MTU of 23 less the 3 bytes ATT spends).
const MTU: usize = 20;

/// The function codes in a packet's header.
mod code {
    pub const DEVICE_INFO: u16 = 0x0000;
    pub const PAIR: u16 = 0x0001;
    pub const DPS: u16 = 0x0002;
    pub const DEVICE_STATUS: u16 = 0x0003;
    pub const RECEIVE_DP: u16 = 0x8001;
    pub const RECEIVE_TIME_DP: u16 = 0x8003;
    pub const RECEIVE_SIGN_DP: u16 = 0x8004;
    pub const RECEIVE_SIGN_TIME_DP: u16 = 0x8005;
    pub const TIME1_REQ: u16 = 0x8011;
    pub const TIME2_REQ: u16 = 0x8012;
}

/// Which key seals a packet, by its leading flag byte.
mod flag {
    pub const AUTH: u8 = 0x01;
    pub const LOGIN: u8 = 0x04;
    pub const SESSION: u8 = 0x05;
}

/// The data-point types Tuya packs a value as.
mod dt {
    pub const RAW: u8 = 0;
    pub const BOOL: u8 = 1;
    pub const VALUE: u8 = 2;
    pub const STRING: u8 = 3;
    pub const ENUM: u8 = 4;
    pub const BITMAP: u8 = 5;
}

/// A light's "work mode" enum, in the order Tuya numbers it. Over the network
/// a light names its mode; over Bluetooth it is this index. Device-specific in
/// principle, but these four in this order are Tuya's lighting standard.
const WORK_MODE: [&str; 4] = ["white", "colour", "scene", "music"];

fn mode_index(name: &str) -> Option<u8> {
    WORK_MODE.iter().position(|m| *m == name).map(|i| i as u8)
}
fn mode_name(index: i64) -> Option<&'static str> {
    usize::try_from(index).ok().and_then(|i| WORK_MODE.get(i)).copied()
}

// ------------------------------------------------------------------ crypto

fn md5(parts: &[&[u8]]) -> [u8; 16] {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// The first six characters of the light's key, the root of every other key.
fn local6(local_key: &str) -> [u8; 6] {
    let mut out = [0u8; 6];
    let b = local_key.as_bytes();
    out[..b.len().min(6)].copy_from_slice(&b[..b.len().min(6)]);
    out
}

/// Seals the device-info request and its answer.
fn login_key(local_key: &str) -> [u8; 16] {
    md5(&[&local6(local_key)])
}

/// Seals everything after the device info: `md5(local6 || srand)`.
fn session_key(local_key: &str, srand: &[u8]) -> [u8; 16] {
    md5(&[&local6(local_key), srand])
}

fn crc16(data: &[u8]) -> u16 {
    // CRC-16/MODBUS: init 0xFFFF, reflected poly 0xA001, no final xor.
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn aes_cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], blocks: &[u8]) -> Vec<u8> {
    use cbc::cipher::block_padding::NoPadding;
    use cbc::cipher::{BlockEncryptMut, KeyIvInit};
    cbc::Encryptor::<aes::Aes128>::new(key.into(), iv.into())
        .encrypt_padded_vec_mut::<NoPadding>(blocks)
}

fn aes_cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], blocks: &[u8]) -> Option<Vec<u8>> {
    use cbc::cipher::block_padding::NoPadding;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<NoPadding>(blocks)
        .ok()
}

// --------------------------------------------------------------- the packet

/// A packet read back from the light.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Packet {
    seq: u32,
    response_to: u32,
    code: u16,
    data: Vec<u8>,
}

/// Builds the 12-byte header, the data and the CRC — the bytes that are then
/// zero-padded and sealed.
fn build_frame(seq: u32, response_to: u32, code: u16, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(12 + data.len() + 2);
    f.extend_from_slice(&seq.to_be_bytes());
    f.extend_from_slice(&response_to.to_be_bytes());
    f.extend_from_slice(&code.to_be_bytes());
    f.extend_from_slice(&(data.len() as u16).to_be_bytes());
    f.extend_from_slice(data);
    let crc = crc16(&f);
    f.extend_from_slice(&crc.to_be_bytes());
    f
}

/// Reads a frame back out, checking the CRC; trailing zero padding is ignored.
fn parse_frame(pt: &[u8]) -> Option<Packet> {
    if pt.len() < 14 {
        return None;
    }
    let seq = u32::from_be_bytes(pt[0..4].try_into().ok()?);
    let response_to = u32::from_be_bytes(pt[4..8].try_into().ok()?);
    let code = u16::from_be_bytes(pt[8..10].try_into().ok()?);
    let len = u16::from_be_bytes(pt[10..12].try_into().ok()?) as usize;
    let end = 12 + len;
    if pt.len() < end + 2 {
        return None;
    }
    let crc = u16::from_be_bytes(pt[end..end + 2].try_into().ok()?);
    if crc16(&pt[..end]) != crc {
        return None;
    }
    Some(Packet { seq, response_to, code, data: pt[12..end].to_vec() })
}

/// Seals a frame: `flag || iv || AES-CBC(key, iv, zero-padded frame)`.
fn seal(flag: u8, key: &[u8; 16], frame: &[u8]) -> Vec<u8> {
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv).expect("the system gives random numbers");
    let mut padded = frame.to_vec();
    let rem = padded.len() % 16;
    if rem != 0 {
        padded.resize(padded.len() + (16 - rem), 0);
    }
    let ct = aes_cbc_encrypt(key, &iv, &padded);
    let mut out = Vec::with_capacity(1 + 16 + ct.len());
    out.push(flag);
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ct);
    out
}

/// Opens a sealed blob, choosing the key by its flag byte.
fn open(blob: &[u8], key_for: impl Fn(u8) -> Option<[u8; 16]>) -> Option<(u8, Vec<u8>)> {
    if blob.len() < 33 {
        return None;
    }
    let flag = blob[0];
    let iv: [u8; 16] = blob[1..17].try_into().ok()?;
    let ct = &blob[17..];
    if ct.is_empty() || ct.len() % 16 != 0 {
        return None;
    }
    let key = key_for(flag)?;
    Some((flag, aes_cbc_decrypt(&key, &iv, ct)?))
}

// ----------------------------------------------------------- fragmentation

/// A little-endian base-128 varint, as the fragment headers count in.
fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn get_varint(data: &[u8], pos: &mut usize) -> Option<u32> {
    let mut v: u32 = 0;
    let mut shift = 0u32;
    loop {
        let b = *data.get(*pos)?;
        *pos += 1;
        v |= ((b & 0x7f) as u32).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift >= 32 {
            return None;
        }
    }
}

/// Splits a sealed blob into GATT fragments. The first carries the whole
/// length and the protocol version; each is at most [`MTU`] bytes.
fn fragments(blob: &[u8], protocol_version: u8) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut num: u32 = 0;
    while pos < blob.len() {
        let mut frag = Vec::with_capacity(MTU);
        put_varint(&mut frag, num);
        if num == 0 {
            put_varint(&mut frag, blob.len() as u32);
            frag.push(protocol_version << 4);
        }
        let room = MTU.saturating_sub(frag.len()).max(1);
        let take = room.min(blob.len() - pos);
        frag.extend_from_slice(&blob[pos..pos + take]);
        pos += take;
        num += 1;
        out.push(frag);
    }
    out
}

/// Puts the fragments of one blob back together.
#[derive(Default)]
struct Reassembler {
    buf: Vec<u8>,
    total: usize,
    next: u32,
    active: bool,
}

impl Reassembler {
    /// Feeds one fragment; the whole blob once the last fragment lands.
    fn feed(&mut self, frag: &[u8]) -> Option<Vec<u8>> {
        let mut pos = 0usize;
        let num = get_varint(frag, &mut pos)?;
        if num == 0 {
            self.buf.clear();
            self.active = true;
            self.next = 0;
            self.total = get_varint(frag, &mut pos)? as usize;
            pos += 1; // the protocol-version byte
        } else if !self.active || num != self.next {
            self.active = false;
            return None;
        }
        self.buf.extend_from_slice(frag.get(pos..)?);
        self.next += 1;
        if self.active && self.buf.len() >= self.total {
            self.active = false;
            self.buf.truncate(self.total);
            return Some(std::mem::take(&mut self.buf));
        }
        None
    }
}

// ----------------------------------------------------------- data points

/// Packs the data points to send into a command's payload.
fn dps_encode(points: &Points) -> Vec<u8> {
    let mut out = Vec::new();
    for (key, value) in points {
        let Ok(dpid) = key.parse::<u8>() else { continue };
        match value {
            Value::Bool(b) => out.extend_from_slice(&[dpid, dt::BOOL, 1, *b as u8]),
            Value::Number(n) => {
                let v = n.as_i64().unwrap_or(0) as i32;
                out.extend_from_slice(&[dpid, dt::VALUE, 4]);
                out.extend_from_slice(&v.to_be_bytes());
            }
            Value::String(s) => {
                if let Some(idx) = mode_index(s) {
                    out.extend_from_slice(&[dpid, dt::ENUM, 1, idx]);
                } else if let Ok(len) = u8::try_from(s.len()) {
                    out.extend_from_slice(&[dpid, dt::STRING, len]);
                    out.extend_from_slice(s.as_bytes());
                }
            }
            _ => {}
        }
    }
    out
}

/// Reads data points a light reports into `points`, from `start`.
fn dps_decode(data: &[u8], start: usize, points: &mut Points) {
    let mut pos = start;
    while data.len().saturating_sub(pos) >= 4 {
        let dpid = data[pos];
        let ty = data[pos + 1];
        let len = data[pos + 2] as usize;
        pos += 3;
        let Some(raw) = data.get(pos..pos + len) else { break };
        pos += len;
        let big = |raw: &[u8]| raw.iter().fold(0i64, |a, &b| (a << 8) | b as i64);
        let signed = |raw: &[u8]| match raw.len() {
            4 => i32::from_be_bytes(raw.try_into().unwrap()) as i64,
            2 => i16::from_be_bytes(raw.try_into().unwrap()) as i64,
            1 => raw[0] as i8 as i64,
            _ => big(raw),
        };
        let value = match ty {
            dt::BOOL => Value::Bool(raw.iter().any(|&b| b != 0)),
            dt::VALUE => Value::from(signed(raw)),
            dt::ENUM => match mode_name(signed(raw)) {
                Some(name) if dpid == 21 || dpid == 2 => Value::from(name),
                _ => Value::from(signed(raw)),
            },
            dt::STRING => Value::from(String::from_utf8_lossy(raw).into_owned()),
            dt::RAW | dt::BITMAP | _ => Value::from(hex(raw)),
        };
        points.insert(dpid.to_string(), value);
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ------------------------------------------------------------- the session

type Stream10 = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

/// Keys as the handshake fills them in.
struct Keys {
    login: [u8; 16],
    session: Option<[u8; 16]>,
    auth: Option<[u8; 16]>,
}

impl Keys {
    fn of(&self, flag: u8) -> Option<[u8; 16]> {
        match flag {
            flag::LOGIN => Some(self.login),
            flag::SESSION => self.session,
            flag::AUTH => self.auth,
            _ => None,
        }
    }
}

fn bt(e: btleplug::Error) -> Trouble {
    match e {
        btleplug::Error::PermissionDenied => Trouble::Other("Bluetooth permission denied".into()),
        btleplug::Error::DeviceNotFound | btleplug::Error::NotConnected => Trouble::Away,
        other => Trouble::Other(other.to_string()),
    }
}

async fn adapter() -> Result<Adapter, Trouble> {
    let manager = Manager::new().await.map_err(bt)?;
    let adapters = manager.adapters().await.map_err(bt)?;
    let adapter = adapters
        .into_iter()
        .next()
        .ok_or_else(|| Trouble::Other("no Bluetooth adapter".into()))?;
    if let Ok(CentralState::PoweredOff) = adapter.adapter_state().await {
        return Err(Trouble::Other("Bluetooth is switched off".into()));
    }
    Ok(adapter)
}

/// The light at `address` from the adapter's list, else from a short scan.
async fn find(adapter: &Adapter, address: &str, wait: Duration) -> Result<Peripheral, Trouble> {
    let want = address.to_ascii_uppercase();
    let matches = |p: &Peripheral| p.address().to_string().to_ascii_uppercase() == want;
    if let Some(p) = adapter.peripherals().await.map_err(bt)?.into_iter().find(matches) {
        return Ok(p);
    }
    adapter.start_scan(ScanFilter::default()).await.map_err(bt)?;
    let start = Instant::now();
    let found = loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        if let Some(p) = adapter.peripherals().await.map_err(bt)?.into_iter().find(matches) {
            break Some(p);
        }
        if start.elapsed() > wait {
            break None;
        }
    };
    let _ = adapter.stop_scan().await;
    found.ok_or(Trouble::Away)
}

/// One Bluetooth conversation with a light, sealed once it is set up.
pub struct Session {
    rt: tokio::runtime::Runtime,
    peripheral: Peripheral,
    write: Characteristic,
    notify: Stream10,
    reasm: Reassembler,
    keys: Keys,
    seq: u32,
    protocol_version: u8,
    /// The light's data points as last heard.
    dps: Points,
}

impl Session {
    /// Connects to the light at `address`, does the handshake with its
    /// `local_key`, `uuid` and `id`, and reads how it is. The light must be
    /// in reach and willing to connect.
    pub fn open(address: &str, uuid: &str, id: &str, local_key: &str) -> Result<Session, Trouble> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| Trouble::Other(e.to_string()))?;
        let (peripheral, write, notify) = rt.block_on(async {
            let adapter = adapter().await?;
            let p = find(&adapter, address, Duration::from_secs(6)).await?;
            match tokio::time::timeout(Duration::from_secs(12), p.connect()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(bt(e)),
                Err(_) => return Err(Trouble::Other("the light would not connect".into())),
            }
            if let Err(e) = p.discover_services().await {
                let _ = p.disconnect().await;
                return Err(bt(e));
            }
            let chars = p.characteristics();
            let pick = |u: Uuid| chars.iter().find(|c| c.uuid == u).cloned();
            let (Some(write), Some(notify)) = (pick(WRITE), pick(NOTIFY)) else {
                let _ = p.disconnect().await;
                return Err(Trouble::Other("this is not a Bluetooth-controllable Tuya light".into()));
            };
            if let Err(e) = p.subscribe(&notify).await {
                let _ = p.disconnect().await;
                return Err(bt(e));
            }
            let stream = match p.notifications().await {
                Ok(s) => s,
                Err(e) => {
                    let _ = p.disconnect().await;
                    return Err(bt(e));
                }
            };
            Ok((p, write, stream))
        })?;

        let mut session = Session {
            rt,
            peripheral,
            write,
            notify,
            reasm: Reassembler::default(),
            keys: Keys { login: login_key(local_key), session: None, auth: None },
            seq: 1,
            protocol_version: 3,
            dps: Points::new(),
        };
        let local = local_key.to_string();

        // 1. Ask the light about itself; its answer fills in the session key.
        session.transact(code::DEVICE_INFO, &[], flag::LOGIN, Duration::from_secs(4), Some(&local))?;
        if session.keys.session.is_none() {
            let _ = session.close();
            return Err(Trouble::WrongKey);
        }
        // 2. Pair, sealed with the session key.
        let pair = pair_payload(uuid, local_key, id);
        session.transact(code::PAIR, &pair, flag::SESSION, Duration::from_secs(4), None)?;
        // 3. Read how it is now.
        session.transact(code::DEVICE_STATUS, &[], flag::SESSION, Duration::from_secs(2), None)?;
        Ok(session)
    }

    /// How the light is, by its data points, read afresh.
    pub fn query(&mut self) -> Result<Points, Trouble> {
        self.transact(code::DEVICE_STATUS, &[], flag::SESSION, Duration::from_secs(2), None)?;
        Ok(self.dps.clone())
    }

    /// The data points last heard, without asking again.
    pub fn now(&self) -> &Points {
        &self.dps
    }

    /// Sends the data points in `orders` and reads how the light then is.
    pub fn tell(&mut self, orders: &Points) -> Result<Points, Trouble> {
        let data = dps_encode(orders);
        self.transact(code::DPS, &data, flag::SESSION, Duration::from_secs(2), None)?;
        Ok(self.dps.clone())
    }

    fn close(&mut self) -> Result<(), Trouble> {
        let _ = self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(4), self.peripheral.disconnect()).await
        });
        Ok(())
    }

    /// Sends one packet, then listens for `dur`, taking in device info,
    /// data-point reports and the light's own small requests, until the
    /// answer to this packet lands (then a short grace to catch its reports).
    fn transact(
        &mut self,
        send_code: u16,
        send_data: &[u8],
        send_flag: u8,
        dur: Duration,
        local_key: Option<&str>,
    ) -> Result<(), Trouble> {
        // Disjoint borrows of the session's fields, so the one async block
        // may both read notifications and send acknowledgements.
        let peripheral = &self.peripheral;
        let write = &self.write;
        let notify = &mut self.notify;
        let reasm = &mut self.reasm;
        let keys = &mut self.keys;
        let seq = &mut self.seq;
        let proto = &mut self.protocol_version;
        let dps = &mut self.dps;

        self.rt.block_on(async move {
            // Send the packet (its answer is addressed to this number).
            let want = *seq;
            let key = keys.of(send_flag).ok_or(Trouble::WrongKey)?;
            send_packet(peripheral, write, seq, *proto, send_flag, &key, send_code, send_data, 0)
                .await?;

            let deadline = Instant::now() + dur;
            let mut grace: Option<Instant> = None;
            loop {
                let now = Instant::now();
                let until = grace.unwrap_or(deadline);
                if now >= until {
                    break;
                }
                let step = (until - now).min(Duration::from_millis(600));
                let notif = match tokio::time::timeout(step, notify.next()).await {
                    Ok(Some(n)) => n,
                    Ok(None) => break, // the stream ended: the light went away
                    Err(_) => continue, // nothing this slice; loop checks the clock
                };
                if notif.uuid != NOTIFY {
                    continue;
                }
                let Some(blob) = reasm.feed(&notif.value) else { continue };
                let Some((_, pt)) = open(&blob, |f| keys.of(f)) else { continue };
                let Some(packet) = parse_frame(&pt) else { continue };

                match packet.code {
                    code::DEVICE_INFO if packet.data.len() >= 46 => {
                        *proto = packet.data[2];
                        let srand = &packet.data[6..12];
                        if let Some(lk) = local_key {
                            keys.session = Some(session_key(lk, srand));
                        }
                        keys.auth = Some(packet.data[14..46].try_into().unwrap());
                    }
                    code::RECEIVE_DP => {
                        dps_decode(&packet.data, 0, dps);
                        ack(peripheral, write, seq, *proto, keys, packet.code, &[], packet.seq).await;
                    }
                    code::RECEIVE_SIGN_DP => {
                        dps_decode(&packet.data, 2, dps);
                        let echo = sign_echo(&packet.data);
                        ack(peripheral, write, seq, *proto, keys, packet.code, &echo, packet.seq).await;
                    }
                    code::RECEIVE_TIME_DP | code::RECEIVE_SIGN_TIME_DP => {
                        // Timestamped reports: step past the stamp, read the rest.
                        let start: usize = if packet.code == code::RECEIVE_SIGN_TIME_DP { 3 } else { 0 };
                        dps_decode(&packet.data, start.saturating_add(7), dps);
                        ack(peripheral, write, seq, *proto, keys, packet.code, &[], packet.seq).await;
                    }
                    code::TIME1_REQ | code::TIME2_REQ => {
                        let reply = time_reply(packet.code);
                        ack(peripheral, write, seq, *proto, keys, packet.code, &reply, packet.seq)
                            .await;
                    }
                    _ => {}
                }

                // The answer to what we sent: wait a touch longer for reports.
                if packet.response_to == want && grace.is_none() {
                    grace = Some(Instant::now() + Duration::from_millis(500));
                }
            }
            Ok(())
        })
    }
}

/// Builds the pairing payload: `uuid || local6 || id`, padded to 44 bytes.
fn pair_payload(uuid: &str, local_key: &str, id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(uuid.as_bytes());
    out.extend_from_slice(&local6(local_key));
    out.extend_from_slice(id.as_bytes());
    out.resize(44, 0);
    out
}

/// The two-byte sequence and flag a signed report wants echoed back.
fn sign_echo(data: &[u8]) -> Vec<u8> {
    let seq = data.get(0..2).unwrap_or(&[0, 0]);
    let flags = data.get(2).copied().unwrap_or(0);
    vec![seq[0], seq[1], flags, 0]
}

/// The light's clock, as it asks for it.
fn time_reply(code: u16) -> Vec<u8> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    if code == code::TIME1_REQ {
        let ms = now.as_millis().to_string();
        let mut out = ms.into_bytes();
        out.extend_from_slice(&0i16.to_be_bytes()); // timezone, in hundredths of an hour
        out
    } else {
        // Broken-down UTC is enough for a light that only wants the time set.
        let secs = now.as_secs();
        let days = secs / 86_400;
        let (y, mo, d) = civil(days);
        let (hh, mm, ss) = ((secs / 3600 % 24) as u8, (secs / 60 % 60) as u8, (secs % 60) as u8);
        let wday = ((days + 4) % 7) as u8; // 1970-01-01 was a Thursday
        let mut out = vec![(y % 100) as u8, mo, d, hh, mm, ss, wday];
        out.extend_from_slice(&0i16.to_be_bytes());
        out
    }
}

/// Days since the epoch to a civil (year, month, day), by Howard Hinnant's
/// algorithm.
fn civil(days: u64) -> (u64, u8, u8) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    ((y + (m <= 2) as i64) as u64, m, d)
}

/// Sends one sealed packet in GATT fragments.
#[allow(clippy::too_many_arguments)]
async fn send_packet(
    peripheral: &Peripheral,
    write: &Characteristic,
    seq: &mut u32,
    proto: u8,
    flag: u8,
    key: &[u8; 16],
    code: u16,
    data: &[u8],
    response_to: u32,
) -> Result<(), Trouble> {
    let s = *seq;
    *seq = seq.wrapping_add(1).max(1);
    let blob = seal(flag, key, &build_frame(s, response_to, code, data));
    for frag in fragments(&blob, proto) {
        peripheral.write(write, &frag, WriteType::WithoutResponse).await.map_err(bt)?;
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    Ok(())
}

/// Acknowledges a report or answers a request, sealed with the session key;
/// a failure here is not worth ending the exchange over.
#[allow(clippy::too_many_arguments)]
async fn ack(
    peripheral: &Peripheral,
    write: &Characteristic,
    seq: &mut u32,
    proto: u8,
    keys: &Keys,
    code: u16,
    data: &[u8],
    response_to: u32,
) {
    if let Some(key) = keys.session {
        let _ = send_packet(peripheral, write, seq, proto, flag::SESSION, &key, code, data, response_to)
            .await;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// The service a combo light advertises its id under: one `0x01` byte then
/// the 16-character id, the same id the account gives.
pub const ADVERT_SERVICE: Uuid = Uuid::from_u128(0x0000a201_0000_1000_8000_00805f9b34fb);

/// The Bluetooth address of the light advertising `uuid`, by listening for up
/// to `seconds`. [`Away`](Trouble::Away) if none is heard: it may be off, out
/// of reach, or only reachable on the network.
pub fn address_of(uuid: &str, seconds: f32) -> Result<String, Trouble> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Trouble::Other(e.to_string()))?;
    let want = uuid.as_bytes().to_vec();
    rt.block_on(async move {
        let adapter = adapter().await?;
        adapter.start_scan(ScanFilter::default()).await.map_err(bt)?;
        let end = Instant::now() + Duration::from_secs_f32(seconds.clamp(1.0, 30.0));
        let mut hit = None;
        while Instant::now() < end && hit.is_none() {
            tokio::time::sleep(Duration::from_millis(400)).await;
            for p in adapter.peripherals().await.map_err(bt)? {
                let Ok(Some(props)) = p.properties().await else { continue };
                if let Some(sd) = props.service_data.get(&ADVERT_SERVICE) {
                    if sd.first() == Some(&0x01) && sd.get(1..).is_some_and(|r| r.starts_with(&want)) {
                        hit = Some(p.address().to_string());
                        break;
                    }
                }
            }
        }
        let _ = adapter.stop_scan().await;
        hit.ok_or(Trouble::Away)
    })
}

/// A light talked to over Bluetooth, with its data points kept to work out
/// the next change — the Bluetooth twin of [`Talk`](super::Talk).
pub struct BleTalk {
    session: Session,
    now: Option<Points>,
}

impl BleTalk {
    /// Finds the light advertising `uuid`, sets up the sealed session with its
    /// `id` and `local_key`, and reads how it is.
    pub fn open(uuid: &str, id: &str, local_key: &str, seconds: f32) -> Result<BleTalk, Trouble> {
        if uuid.is_empty() {
            return Err(Trouble::Other(
                "Kagaz does not know this light over Bluetooth yet (connect the account)".into(),
            ));
        }
        let address = address_of(uuid, seconds)?;
        let session = Session::open(&address, uuid, id, local_key)?;
        let now = session.now().clone();
        Ok(BleTalk { session, now: Some(now) })
    }

    /// Carries out `command`; how the light then says it is.
    pub fn send(&mut self, command: &super::Command) -> Result<super::State, Trouble> {
        use super::Command;
        let now = match (command, self.now.take()) {
            (Command::Read, _) | (_, None) => self.session.query()?,
            (_, Some(n)) => n,
        };
        let now = if *command == Command::Read {
            now
        } else {
            let order = super::orders(&now, command)?;
            let told = self.session.tell(&order)?;
            match super::then(command, order) {
                Some(again) => self.session.tell(&again)?,
                None => told,
            }
        };
        let s = super::state(&now)
            .ok_or_else(|| Trouble::Other("this is not a light Kagaz knows how to control".into()))?;
        self.now = Some(now);
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn points(v: Value) -> Points {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn crc_matches_the_known_check_value() {
        // CRC-16/MODBUS of "123456789" is 0x4B37.
        assert_eq!(crc16(b"123456789"), 0x4B37);
    }

    #[test]
    fn md5_matches_a_known_digest() {
        // The MD5 of the empty input.
        assert_eq!(hex(&md5(&[b""])), "d41d8cd98f00b204e9800998ecf8427e");
    }

    #[test]
    fn keys_come_from_the_first_six_characters() {
        // local6 of a long key is just its first six bytes.
        assert_eq!(&local6("abcdefghmore"), b"abcdef");
        // and shorter keys are zero-filled, never panicking.
        assert_eq!(&local6("ab"), b"ab\0\0\0\0");
        // the login key is the md5 of those six, the session key md5 of six+srand.
        assert_eq!(login_key("abcdefgh"), md5(&[b"abcdef"]));
        assert_eq!(session_key("abcdefgh", &[1, 2, 3, 4, 5, 6]), md5(&[b"abcdef", &[1, 2, 3, 4, 5, 6]]));
    }

    #[test]
    fn varints_round_trip() {
        for v in [0u32, 1, 127, 128, 300, 16_384, 1_000_000, u32::MAX] {
            let mut b = Vec::new();
            put_varint(&mut b, v);
            let mut pos = 0;
            assert_eq!(get_varint(&b, &mut pos), Some(v));
            assert_eq!(pos, b.len());
        }
    }

    #[test]
    fn a_frame_builds_and_parses_back() {
        let data = b"\x14\x01\x01\x01"; // one data point
        let f = build_frame(7, 0, code::DPS, data);
        let p = parse_frame(&f).expect("parses");
        assert_eq!(p, Packet { seq: 7, response_to: 0, code: code::DPS, data: data.to_vec() });
        // a flipped byte fails the CRC.
        let mut bad = f.clone();
        bad[13] ^= 0xff;
        assert!(parse_frame(&bad).is_none());
    }

    #[test]
    fn sealing_round_trips_and_ignores_zero_padding() {
        let key = [9u8; 16];
        let frame = build_frame(1, 0, code::DEVICE_STATUS, b"hello");
        let blob = seal(flag::SESSION, &key, &frame);
        assert_eq!(blob[0], flag::SESSION);
        assert_eq!((blob.len() - 17) % 16, 0);
        let (f, pt) = open(&blob, |fl| (fl == flag::SESSION).then_some(key)).expect("opens");
        assert_eq!(f, flag::SESSION);
        assert_eq!(parse_frame(&pt).unwrap().data, b"hello");
        // the wrong key cannot open it.
        assert!(open(&blob, |_| Some([0u8; 16])).map(|(_, pt)| parse_frame(&pt)).flatten().is_none());
    }

    #[test]
    fn fragments_and_reassembly_round_trip() {
        // A blob long enough to need several fragments.
        let blob: Vec<u8> = (0..130u16).map(|i| i as u8).collect();
        let frags = fragments(&blob, 3);
        assert!(frags.len() > 1);
        assert!(frags.iter().all(|f| f.len() <= MTU));
        assert_eq!(frags[0][0], 0); // first packet number
        let mut r = Reassembler::default();
        let mut whole = None;
        for f in &frags {
            if let Some(w) = r.feed(f) {
                whole = Some(w);
            }
        }
        assert_eq!(whole, Some(blob));
    }

    #[test]
    fn reassembly_rejects_a_gap() {
        let blob: Vec<u8> = (0..130u16).map(|i| i as u8).collect();
        let frags = fragments(&blob, 3);
        let mut r = Reassembler::default();
        r.feed(&frags[0]);
        // skipping a middle fragment yields nothing, not a wrong blob.
        assert_eq!(r.feed(&frags[2]), None);
    }

    #[test]
    fn a_bulb_turns_on_as_the_right_bytes() {
        // on at data point 20, brightness 500 at 22.
        let out = dps_encode(&points(json!({ "20": true, "22": 500 })));
        assert_eq!(out, vec![20, dt::BOOL, 1, 1, 22, dt::VALUE, 4, 0, 0, 0x01, 0xF4]);
    }

    #[test]
    fn the_mode_travels_as_an_enum_index() {
        assert_eq!(dps_encode(&points(json!({ "21": "colour" }))), vec![21, dt::ENUM, 1, 1]);
        // a colour's hex is a plain string, not an enum.
        let c = dps_encode(&points(json!({ "24": "00f003e803e8" })));
        assert_eq!(c[0..3], [24, dt::STRING, 12]);
        assert_eq!(&c[3..], b"00f003e803e8");
    }

    #[test]
    fn reports_decode_to_the_points_state_understands() {
        // bool, value, enum mode and a colour string, back to back.
        let mut data = vec![20, dt::BOOL, 1, 1];
        data.extend_from_slice(&[22, dt::VALUE, 4, 0, 0, 0x01, 0xF4]);
        data.extend_from_slice(&[21, dt::ENUM, 1, 1]);
        data.extend_from_slice(&[24, dt::STRING, 4]);
        data.extend_from_slice(b"abcd");
        let mut p = Points::new();
        dps_decode(&data, 0, &mut p);
        assert_eq!(p["20"], json!(true));
        assert_eq!(p["22"], json!(500));
        assert_eq!(p["21"], json!("colour"));
        assert_eq!(p["24"], json!("abcd"));
        // and super::state makes sense of it.
        let s = super::super::state(&p).expect("a light");
        assert!(s.on && s.mode == super::super::Mode::Colour);
    }

    #[test]
    fn encode_and_decode_are_inverse_for_a_bulb() {
        let orig = points(json!({ "20": true, "21": "white", "22": 1000, "23": 0 }));
        let mut back = Points::new();
        dps_decode(&dps_encode(&orig), 0, &mut back);
        assert_eq!(back, orig);
    }
}

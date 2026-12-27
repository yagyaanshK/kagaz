//! A TV's own volume, over Google Cast: read, set, muted. A few short
//! messages on a connection of its own, with nothing started on the TV, so
//! what plays there goes on. No pairing: Cast lets any device on the
//! network do this, as the volume keys of a phone that casts do.

use super::channel::{Channel, PORT, RECEIVER, TV};
use serde::Serialize;
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Volume {
    /// 0 to 100, as the TV shows it.
    pub level: u8,
    pub muted: bool,
    /// It cannot be changed over Cast (a sound system of its own sets it).
    pub fixed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    To(u8),
    /// Up, or down when below nought.
    By(i16),
    Mute(bool),
}

fn volume(said: &Value) -> Option<Volume> {
    let v = &said["status"]["volume"];
    let level = v["level"].as_f64().filter(|l| l.is_finite())?;
    Some(Volume {
        level: (level.clamp(0.0, 1.0) * 100.0).round() as u8,
        muted: v["muted"].as_bool().unwrap_or(false),
        fixed: v["controlType"] == "fixed",
    })
}

/// What to tell a TV that stands at `now`. A sound made louder is to be
/// heard, so that also takes the mute off, as a TV's own keys do.
fn orders(now: Volume, change: Change) -> Vec<Value> {
    let to = match change {
        Change::Mute(m) => return vec![json!({ "muted": m })],
        Change::To(l) => l.min(100),
        Change::By(d) => (now.level as i16).saturating_add(d).clamp(0, 100) as u8,
    };
    let mut out = vec![json!({ "level": to as f64 / 100.0 })];
    if now.muted && to > now.level {
        out.push(json!({ "muted": false }));
    }
    out
}

fn ask(tv: &mut Channel, number: u64, mut what: Value) -> Result<Volume, String> {
    what["requestId"] = json!(number);
    tv.send(TV, RECEIVER, &what)?;
    tv.until(WAIT, &AtomicBool::new(false), |s| {
        if s.namespace != RECEIVER || s.json["requestId"] != number {
            return None;
        }
        Some(match s.kind() {
            "RECEIVER_STATUS" => volume(&s.json).ok_or_else(|| "the TV did not say how loud it is".to_string()),
            _ => Err("the TV refused to change its volume".into()),
        })
    })?
    .ok_or_else(|| "the TV did not answer about its volume".into())
}

/// How loud the TV is.
pub fn read(tv: IpAddr) -> Result<Volume, String> {
    at(SocketAddr::new(tv, PORT), None)
}

/// Changes it; how it stands after.
pub fn change(tv: IpAddr, change: Change) -> Result<Volume, String> {
    at(SocketAddr::new(tv, PORT), Some(change))
}

fn at(tv: SocketAddr, change: Option<Change>) -> Result<Volume, String> {
    let mut c = Channel::open_at(tv, WAIT)?;
    let mut now = ask(&mut c, 1, json!({ "type": "GET_STATUS" }))?;
    let Some(change) = change else { return Ok(now) };
    if now.fixed {
        return Err("this TV's volume is set on the TV or its sound system, not over the network".into());
    }
    let mut number = 1;
    for order in orders(now, change) {
        number += 1;
        let said = ask(&mut c, number, json!({ "type": "SET_VOLUME", "volume": order }))?;
        now = settled(now, &order, said, || {
            std::thread::sleep(Duration::from_millis(60));
            number += 1;
            ask(&mut c, number, json!({ "type": "GET_STATUS" }))
        })?;
    }
    Ok(now)
}

/// How it stands once an order has taken effect. A TV may answer at once
/// with how it stood before (seen on a Google TV), so it is asked again
/// until something has changed, about a second at most.
fn settled(before: Volume, order: &Value, mut said: Volume, mut again: impl FnMut() -> Result<Volume, String>) -> Result<Volume, String> {
    let done = |v: Volume| match order["level"].as_f64() {
        Some(l) => v.level == (l * 100.0).round() as u8 || v.level != before.level,
        None => order["muted"] == v.muted,
    };
    for _ in 0..12 {
        if done(said) {
            break;
        }
        said = again()?;
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_25: Volume = Volume { level: 25, muted: false, fixed: false };

    #[test]
    fn a_tvs_answer_is_read() {
        let said = json!({ "status": { "volume": { "controlType": "master", "level": 0.15000000596046448, "muted": false } } });
        assert_eq!(volume(&said), Some(Volume { level: 15, muted: false, fixed: false }));
        assert_eq!(volume(&json!({ "status": { "volume": { "controlType": "fixed", "level": 1.0 } } })), Some(Volume { level: 100, muted: false, fixed: true }));
        assert_eq!(volume(&json!({ "status": {} })), None);
    }

    #[test]
    fn a_change_stays_within_the_scale() {
        assert_eq!(orders(AT_25, Change::By(-10)), [json!({ "level": 0.15 })]);
        assert_eq!(orders(AT_25, Change::By(-40)), [json!({ "level": 0.0 })]);
        assert_eq!(orders(AT_25, Change::By(i16::MAX)), [json!({ "level": 1.0 })]);
        assert_eq!(orders(AT_25, Change::To(200)), [json!({ "level": 1.0 })]);
        assert_eq!(orders(AT_25, Change::Mute(true)), [json!({ "muted": true })]);
    }

    #[test]
    fn louder_takes_the_mute_off_and_quieter_does_not() {
        let muted = Volume { muted: true, ..AT_25 };
        assert_eq!(orders(muted, Change::To(30)), [json!({ "level": 0.3 }), json!({ "muted": false })]);
        assert_eq!(orders(muted, Change::By(-5)), [json!({ "level": 0.2 })]);
    }

    #[test]
    fn an_answer_from_before_the_change_is_asked_again() {
        let at = |level, muted| Volume { level, muted, fixed: false };
        let after = |order: Value, answers: &[Volume]| {
            let mut a = answers.iter().copied();
            let first = a.next().unwrap();
            let last = *answers.last().unwrap();
            let mut asked = 0;
            let v = settled(AT_25, &order, first, || {
                asked += 1;
                Ok(a.next().unwrap_or(last))
            });
            (v.unwrap(), asked)
        };
        assert_eq!(after(json!({ "level": 0.24 }), &[AT_25, AT_25, at(24, false)]), (at(24, false), 2));
        assert_eq!(after(json!({ "level": 0.24 }), &[at(24, false)]), (at(24, false), 0));
        // A TV with coarse steps settles near it.
        assert_eq!(after(json!({ "level": 0.22 }), &[AT_25, at(20, false)]), (at(20, false), 1));
        // One that does nothing is not waited for long.
        assert_eq!(after(json!({ "level": 0.24 }), &[AT_25]), (AT_25, 12));
        assert_eq!(after(json!({ "muted": true }), &[AT_25, at(25, true)]), (at(25, true), 1));
    }

    /// Kagaz's own screen has no volume to set, and says so.
    #[test]
    fn a_fixed_volume_is_read_and_left_alone() {
        use std::sync::{atomic::Ordering, Arc};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let tv = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let t = std::thread::spawn(move || {
            let _ = crate::tv::cast::stand_in::serve(listener, &s, &mut |_| {}, None);
        });
        assert!(at(tv, None).unwrap().fixed);
        assert!(at(tv, Some(Change::To(5))).unwrap_err().contains("sound system"));
        stop.store(true, Ordering::SeqCst);
        t.join().unwrap();
    }
}

//! Asking for services by mDNS and taking the answer directly, not from the
//! network's multicast group.
//!
//! The usual way (mdns-sd) hears answers sent to everyone. Some home
//! networks never pass those on to a computer on Wi-Fi: it asks, the TV
//! answers, and nothing arrives (found 2026-12-23: twenty seconds without
//! one packet from another device, while a TV answered each direct
//! question). So the same question goes out from a port of its own, which
//! makes a device answer straight to it (RFC 6762, 5.4 and 6.7), and, for
//! networks that drop the question too, once to each address (5.5).

use super::mdns_txt::{encode_name, read_name, TYPE_TXT};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const TYPE_PTR: u16 = 12;
/// More answers than a home has; past this, no more are kept.
const MOST: usize = 512;

/// One service a device answered with.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    /// The type asked for ("_googlecast._tcp.local.").
    pub ty: String,
    /// The instance's own name, without the type.
    pub instance: String,
    pub txt: BTreeMap<String, String>,
    /// Who answered.
    pub from: Ipv4Addr,
}

/// Asks this device's networks for `types`, for `wait`.
pub fn ask(types: &[&str], wait: Duration) -> Vec<Told> {
    let nets = crate::nearby::local_networks();
    let mut out: Vec<Told> = Vec::new();
    std::thread::scope(|s| {
        let asked: Vec<_> = nets
            .iter()
            .map(|(own, prefix)| s.spawn(move || ask_network(*own, crate::nearby::hosts(*own, *prefix), types, wait)))
            .collect();
        for h in asked {
            for t in h.join().unwrap_or_default() {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
    });
    out
}

/// Asks the one device at `at`.
pub fn ask_one(at: Ipv4Addr, types: &[&str], wait: Duration) -> Vec<Told> {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return Vec::new() };
    let to = SocketAddr::from((at, PORT));
    gather(&socket, types, wait, &[(Duration::ZERO, vec![to]), (wait / 2, vec![to])], |from| from == at)
}

fn ask_network(own: Ipv4Addr, hosts: Vec<Ipv4Addr>, types: &[&str], wait: Duration) -> Vec<Told> {
    let Ok(socket) = UdpSocket::bind((own, 0)) else { return Vec::new() };
    let _ = socket2::SockRef::from(&socket).set_multicast_if_v4(&own);
    let group = SocketAddr::from((GROUP, PORT));
    let each = hosts.into_iter().map(|h| SocketAddr::from((h, PORT))).collect();
    // The group first and again (Wi-Fi loses some), each address between.
    let rounds = [(Duration::ZERO, vec![group]), (wait / 6, each), (wait / 3, vec![group])];
    gather(&socket, types, wait, &rounds, |_| true)
}

/// Sends the question to each round's addresses when its time comes, and
/// keeps what is answered until `wait` is over.
fn gather(
    socket: &UdpSocket,
    types: &[&str],
    wait: Duration,
    rounds: &[(Duration, Vec<SocketAddr>)],
    from_whom: impl Fn(Ipv4Addr) -> bool,
) -> Vec<Told> {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(5)));
    let question = question(types);
    // What is still to be sent, soonest first; a few at a time, so that a
    // whole network's worth does not leave as one burst.
    let mut due: std::collections::VecDeque<(Duration, SocketAddr)> =
        rounds.iter().flat_map(|(at, to)| to.iter().map(|t| (*at, *t))).collect();
    let start = Instant::now();
    let mut out: Vec<Told> = Vec::new();
    let mut buf = vec![0u8; 9000];
    while start.elapsed() < wait {
        for _ in 0..8 {
            if !due.front().is_some_and(|(at, _)| start.elapsed() >= *at) {
                break;
            }
            if let Some((_, to)) = due.pop_front() {
                let _ = socket.send_to(&question, to);
            }
        }
        // An error here is a wait that ended, or Windows passing on that
        // some address has nothing on the port: neither ends the search.
        let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) else { continue };
        if !from_whom(*from.ip()) {
            continue;
        }
        for t in answers(&buf[..n], types, *from.ip()) {
            if out.len() < MOST && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

fn question(types: &[&str]) -> Vec<u8> {
    let mut q = vec![0x4b, 0x47, 0, 0, 0, types.len() as u8, 0, 0, 0, 0, 0, 0];
    for ty in types {
        encode_name(ty, &mut q);
        q.extend_from_slice(&TYPE_PTR.to_be_bytes());
        q.extend_from_slice(&(0x8000u16 | 1).to_be_bytes()); // class IN, answer to me
    }
    q
}

/// The services of `types` in an answer, each with its details when they
/// came along. A packet that breaks off gives what came before the break.
fn answers(pkt: &[u8], types: &[&str], from: Ipv4Addr) -> Vec<Told> {
    let mut named: Vec<(String, String)> = Vec::new();
    let mut details: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut read = || -> Option<()> {
        if pkt.len() < 12 || pkt[2] & 0x80 == 0 {
            return None;
        }
        let count = |i: usize| u16::from_be_bytes([pkt[i], pkt[i + 1]]) as usize;
        let mut pos = 12;
        for _ in 0..count(4) {
            pos = read_name(pkt, pos)?.1 + 4;
        }
        for _ in 0..count(6) + count(8) + count(10) {
            let (name, at) = read_name(pkt, pos)?;
            let kind = u16::from_be_bytes([*pkt.get(at)?, *pkt.get(at + 1)?]);
            let len = u16::from_be_bytes([*pkt.get(at + 8)?, *pkt.get(at + 9)?]) as usize;
            let data = pkt.get(at + 10..at + 10 + len)?;
            pos = at + 10 + len;
            match kind {
                TYPE_PTR => {
                    if let Some(ty) = types.iter().find(|t| t.trim_end_matches('.').eq_ignore_ascii_case(&name)) {
                        named.push((ty.to_string(), read_name(pkt, at + 10)?.0));
                    }
                }
                TYPE_TXT => {
                    let mut txt = BTreeMap::new();
                    let mut i = 0;
                    while i < data.len() {
                        let n = data[i] as usize;
                        let entry = String::from_utf8_lossy(data.get(i + 1..i + 1 + n)?);
                        if let Some((k, v)) = entry.split_once('=') {
                            txt.entry(k.to_string()).or_insert_with(|| v.to_string());
                        }
                        i += 1 + n;
                    }
                    details.push((name, txt));
                }
                _ => {}
            }
        }
        Some(())
    };
    let _ = read();
    named
        .into_iter()
        .filter_map(|(ty, full)| {
            let end = full.len().checked_sub(ty.trim_end_matches('.').len())?;
            let instance = full.get(..end)?.trim_end_matches('.').to_string();
            if instance.is_empty() {
                return None;
            }
            let txt = details.iter().find(|(n, _)| n.eq_ignore_ascii_case(&full)).map(|(_, t)| t.clone()).unwrap_or_default();
            Some(Told { ty, instance, txt, from })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAST: &str = "_googlecast._tcp.local.";
    const AIRPLAY: &str = "_airplay._tcp.local.";
    const TV: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 20);

    fn record(pkt: &mut Vec<u8>, name: &str, kind: u16, data: &[u8]) {
        encode_name(name, pkt);
        pkt.extend_from_slice(&kind.to_be_bytes());
        pkt.extend_from_slice(&[0, 1, 0, 0, 0, 10]);
        pkt.extend_from_slice(&(data.len() as u16).to_be_bytes());
        pkt.extend_from_slice(data);
    }

    /// An answer as a TV gives it: the instance, then its details.
    fn answer() -> Vec<u8> {
        let mut pkt = vec![0x4b, 0x47, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 1];
        let full = format!("Lounge-TV-0123.{CAST}");
        let mut to = Vec::new();
        encode_name(&full, &mut to);
        record(&mut pkt, CAST, TYPE_PTR, &to);
        record(&mut pkt, &full, TYPE_TXT, b"\x0cfn=Lounge TV\x08md=TV 55\x05ve=05");
        pkt
    }

    #[test]
    fn a_tv_is_read_from_its_answer() {
        let got = answers(&answer(), &[AIRPLAY, CAST], TV);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].ty.as_str(), got[0].instance.as_str(), got[0].from), (CAST, "Lounge-TV-0123", TV));
        assert_eq!(got[0].txt["fn"], "Lounge TV");
        assert!(answers(&answer(), &[AIRPLAY], TV).is_empty(), "a type not asked for");
        assert!(answers(&question(&[CAST]), &[CAST], TV).is_empty(), "a question is not an answer");
    }

    #[test]
    fn broken_answers_do_no_harm() {
        let whole = answer();
        for cut in 0..whole.len() {
            let _ = answers(&whole[..cut], &[CAST], TV);
        }
        for i in 0..whole.len() {
            for v in [0x00, 0x3f, 0xc0, 0xff] {
                let mut bad = whole.clone();
                bad[i] = v;
                let _ = answers(&bad, &[CAST], TV);
            }
        }
    }

    /// A device that answers only what is asked of it directly is heard,
    /// and another's answer is not taken for it.
    #[test]
    fn a_direct_question_is_answered() {
        let tv = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        tv.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let at = tv.local_addr().unwrap();
        let device = std::thread::spawn(move || {
            let mut buf = [0u8; 1500];
            let (n, who) = tv.recv_from(&mut buf).unwrap();
            tv.send_to(&answer(), who).unwrap();
            buf[..n].to_vec()
        });
        let me = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let wait = Duration::from_millis(600);
        let got = gather(&me, &[CAST], wait, &[(Duration::ZERO, vec![at])], |ip| ip == Ipv4Addr::LOCALHOST);
        assert_eq!(device.join().unwrap(), question(&[CAST]));
        assert_eq!(got.len(), 1);

        me.send_to(&answer(), me.local_addr().unwrap()).unwrap();
        assert!(gather(&me, &[CAST], Duration::from_millis(100), &[], |ip| ip == TV).is_empty());
    }
}

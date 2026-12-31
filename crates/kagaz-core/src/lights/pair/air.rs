//! Telling a blinking light the Wi-Fi over the air. The light is on no
//! network yet, so it cannot read what is sent on one; but it hears that
//! packets go by, how long each is and which multicast group it is for. The
//! message is written in just those, two ways at once, and the light takes
//! whichever it gets whole first:
//!
//! - **lengths:** one broadcast packet per byte, its length being the byte
//!   with marks that say what kind of byte it is;
//! - **groups:** multicast packets whose address `226.n.b.a` carries a
//!   place in the message and two of its bytes. Here the Wi-Fi's password is
//!   sealed, but with a key every such light knows.
//!
//! So anyone near enough to hear can read the Wi-Fi's password while this
//! goes on, as with the lights' own app. It goes on for seconds.

use aes::cipher::{BlockEncrypt, KeyInit};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::Duration;

/// One packet; its contents are of no matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packet {
    /// Broadcast, this long.
    Length(u16),
    /// One byte for this group.
    Group(Ipv4Addr),
}

/// All there is to send: `hello` until lights have settled on the channel,
/// then `body`, over and over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub hello: Vec<Packet>,
    pub body: Vec<Packet>,
}

const KEY: &[u8; 16] = b"a3c6794oiu876t54";
const LENGTH_PORT: u16 = 30011;
const GROUP_PORT: u16 = 30012;
const GAP: Duration = Duration::from_millis(5);
const HELLOS: usize = 40;
const BODIES: usize = 10;

fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, b| (0..8).fold(crc ^ b, |c, _| if c & 1 == 1 { c >> 1 ^ 0x8c } else { c >> 1 }))
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))
}

/// The message as packet lengths: how long it is with its check, then in
/// fours, each with its own check and number.
fn lengths(wifi: &str, password: &str, code: &str) -> Vec<Packet> {
    let mut plain = vec![password.len() as u8];
    plain.extend(password.bytes());
    plain.push(code.len() as u8);
    plain.extend(code.bytes());
    plain.extend(wifi.bytes());

    let n = plain.len() as u8;
    let check = crc8(&[n]);
    let mut out: Vec<u16> = [16 | n >> 4, 32 | n & 15, 48 | check >> 4, 64 | check & 15].map(u16::from).to_vec();
    for (i, four) in plain.chunks(4).enumerate() {
        let mut group = [i as u8, 0, 0, 0, 0];
        group[1..=four.len()].copy_from_slice(four);
        out.push(u16::from(crc8(&group) | 128));
        out.push(u16::from(group[0] | 128));
        out.extend(group[1..].iter().map(|b| 256 | u16::from(*b)));
    }
    out.into_iter().map(Packet::Length).collect()
}

/// Bytes two by two into groups, numbered from `from`.
fn groups(mut bytes: Vec<u8>, from: u8) -> Vec<Packet> {
    if bytes.len() % 2 == 1 {
        bytes.push(0);
    }
    bytes.chunks(2).zip(from..).map(|(two, n)| Packet::Group(Ipv4Addr::new(226, n, two[1], two[0]))).collect()
}

/// A field for the groups: its length twice, its check, and itself (or, for
/// the password, itself sealed).
fn part(plain: &[u8], sealed: Option<Vec<u8>>) -> Vec<u8> {
    let mut out = vec![plain.len() as u8; 2];
    out.extend(crc32(plain).to_le_bytes());
    out.extend(sealed.unwrap_or_else(|| plain.to_vec()));
    out
}

fn seal(password: &str) -> Vec<u8> {
    let cipher = aes::Aes128::new(KEY.into());
    let mut out = password.as_bytes().to_vec();
    out.resize(out.len().next_multiple_of(16), 0);
    for block in out.chunks_exact_mut(16) {
        cipher.encrypt_block(block.into());
    }
    out
}

/// What to send for this Wi-Fi and this setup code. Both must have been
/// checked to fit (`Wifi::check`).
pub fn message(wifi: &str, password: &str, code: &str) -> Message {
    let start = groups(b"TYST01".to_vec(), 120);
    let mut hello = start.clone();
    hello.extend([1, 3, 6, 10].map(Packet::Length));
    let mut body = Vec::new();
    // A longer password's places would run into the code's: lengths only.
    if password.len() <= 48 {
        body.extend(start);
        body.extend(groups(part(wifi.as_bytes(), None), 64));
        body.extend(groups(part(password.as_bytes(), Some(seal(password))), 0));
        body.extend(groups(part(code.as_bytes(), None), 32));
    }
    body.extend(lengths(wifi, password, code));
    Message { hello, body }
}

/// This device's address on the home network and that network's broadcast
/// address: the way out to the internet if that is a real network, else (a
/// VPN takes everything) the first one that is.
fn home_network() -> Option<(Ipv4Addr, Ipv4Addr)> {
    let out = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr())).map(|a| a.ip()).ok();
    let real: Vec<_> = if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .filter(|i| !i.is_loopback() && !["docker", "br-", "virbr", "veth", "vmnet"].iter().any(|n| i.name.starts_with(n)))
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) => a.broadcast.filter(|b| *b != a.ip && a.ip.is_private()).map(|b| (a.ip, b)),
            _ => None,
        })
        .collect();
    real.iter().find(|(ip, _)| Some(IpAddr::V4(*ip)) == out).or(real.first()).copied()
}

/// Sends the message again and again until `done` says so.
pub fn send(message: &Message, done: &dyn Fn() -> bool) -> Result<(), String> {
    let (own, all) = home_network().ok_or("This device is not on a Wi-Fi or home network.")?;
    let text = |e: std::io::Error| format!("The light could not be called: {e}");
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None).map_err(text)?;
    socket.set_broadcast(true).map_err(text)?;
    socket.set_multicast_ttl_v4(1).map_err(text)?;
    socket.set_multicast_if_v4(&own).map_err(text)?;
    socket.bind(&SocketAddrV4::new(own, 0).into()).map_err(text)?;
    let socket: UdpSocket = socket.into();
    let blank = [0u8; 512];
    let (mut sent, mut missed) = (false, 0);
    loop {
        let round = std::iter::repeat_n(&message.hello, HELLOS).chain(std::iter::repeat_n(&message.body, BODIES));
        for packet in round.flatten() {
            if done() {
                return Ok(());
            }
            let went = match packet {
                Packet::Length(n) => socket.send_to(&blank[..usize::from(*n)], (all, LENGTH_PORT)),
                Packet::Group(to) => socket.send_to(&blank[..1], (*to, GROUP_PORT)),
            };
            // One lost now and then is no matter, the message comes round
            // again. If none go at all, say so.
            match went {
                Ok(_) => sent = true,
                Err(e) if !sent => {
                    missed += 1;
                    if missed > 200 {
                        return Err(text(e));
                    }
                }
                Err(_) => {}
            }
            std::thread::sleep(GAP);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn the_checks_are_the_common_ones() {
        // The published check values of CRC-8/MAXIM and CRC-32.
        assert_eq!(crc8(b"123456789"), 0xa1);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    /// What a light makes of the lengths it hears: Wi-Fi, password, code.
    pub fn heard_lengths(packets: &[Packet]) -> Option<(String, String, String)> {
        let l: Vec<u16> = packets.iter().filter_map(|p| if let Packet::Length(n) = p { Some(*n) } else { None }).collect();
        let head: Vec<u8> = l.get(..4)?.iter().zip([16, 32, 48, 64]).map(|(n, mark)| n.checked_sub(mark).filter(|v| *v < 16).map(|v| v as u8)).collect::<Option<_>>()?;
        let n = head[0] << 4 | head[1];
        if crc8(&[n]) != head[2] << 4 | head[3] {
            return None;
        }
        let mut plain: Vec<u8> = Vec::new();
        for (i, six) in l[4..].chunks(6).enumerate() {
            let group: Vec<u8> = std::iter::once(i as u8).chain(six[2..].iter().map(|b| (b & 255) as u8)).collect();
            if six.len() != 6 || six[1] != i as u16 | 128 || six[0] != u16::from(crc8(&group)) & 127 | 128 || six[2..].iter().any(|b| b >> 8 != 1) {
                return None;
            }
            plain.extend(&group[1..]);
        }
        plain.truncate(n.into());
        let (p, rest) = plain[1..].split_at(plain[0].into());
        let (c, w) = rest[1..].split_at(rest[0].into());
        let s = |b: &[u8]| String::from_utf8(b.to_vec()).unwrap();
        Some((s(w), s(p), s(c)))
    }

    /// The same from the groups.
    fn heard_groups(packets: &[Packet]) -> Option<(String, String, String)> {
        use aes::cipher::BlockDecrypt;
        let field = |from: u8, to: u8, sealed: bool| {
            let mut b: Vec<u8> = Vec::new();
            for p in packets {
                if let Packet::Group(a) = p {
                    let [226, n, hi, lo] = a.octets() else { return None };
                    if (from..to).contains(&n) {
                        assert_eq!(usize::from(n - from), b.len() / 2, "in order, none missing");
                        b.extend([lo, hi]);
                    }
                }
            }
            let n = usize::from(b[0]);
            assert_eq!(b[0], b[1]);
            let mut text = b[6..].to_vec();
            if sealed {
                let cipher = aes::Aes128::new(KEY.into());
                text.chunks_exact_mut(16).for_each(|c| cipher.decrypt_block(c.into()));
            }
            text.truncate(n);
            (crc32(&text).to_le_bytes() == b[2..6]).then(|| String::from_utf8(text).unwrap())
        };
        Some((field(64, 120, false)?, field(0, 32, true)?, field(32, 64, false)?))
    }

    #[test]
    fn a_light_reads_the_wifi_either_way() {
        let longest = ("n".repeat(32), "p".repeat(32));
        for (wifi, password) in [("Example Net", "correct horse"), ("Café ☕", "pässwörter"), ("Open", ""), (longest.0.as_str(), longest.1.as_str())] {
            let m = message(wifi, password, "EUAbCd1234wXyZ");
            let want = Some((wifi.to_string(), password.to_string(), "EUAbCd1234wXyZ".to_string()));
            assert_eq!(heard_lengths(&m.body), want);
            assert_eq!(heard_groups(&m.body), want);
        }
        let long = "p".repeat(64);
        let m = message("Example Net", &long, "EUAbCd1234wXyZ");
        assert_eq!(heard_lengths(&m.body).unwrap().1, long);
        assert!(m.body.iter().all(|p| matches!(p, Packet::Length(_))));
    }

    #[test]
    fn every_message_opens_the_same_way() {
        let m = message("Example Net", "correct horse", "EUAbCd1234wXyZ");
        // T Y, S T, 0 1: the later byte of each two comes first.
        let start = [(120, b'Y', b'T'), (121, b'T', b'S'), (122, b'1', b'0')].map(|(n, b, a)| Packet::Group(Ipv4Addr::new(226, n, b, a)));
        assert_eq!(m.hello[..3], start);
        assert_eq!(m.hello[3..], [1, 3, 6, 10].map(Packet::Length));
        assert_eq!(m.body[..3], start);
        // No length is one a network would split or refuse.
        assert!(m.body.iter().all(|p| !matches!(p, Packet::Length(n) if *n == 0 || *n > 511)));
    }

    /// The real sockets, heard by others on the same machine. It calls out
    /// on the network, so give it one of its own:
    /// `unshare -rn sh -c 'ip link add home0 type dummy; ip addr add
    /// 10.9.8.7/24 brd + dev home0; ip link set home0 up; ip route add
    /// default dev home0; <test binary> --ignored the_packets_go_out'`
    #[test]
    #[ignore]
    fn the_packets_go_out() {
        let (own, all) = home_network().expect("a network");
        let ears = UdpSocket::bind(("0.0.0.0", LENGTH_PORT)).unwrap();
        let groups = UdpSocket::bind(("0.0.0.0", GROUP_PORT)).unwrap();
        let m = message("Example Net", "correct horse", "EUAbCd1234wXyZ");
        for p in &m.body[..16] {
            if let Packet::Group(g) = p {
                groups.join_multicast_v4(g, &own).unwrap();
            }
        }
        for s in [&ears, &groups] {
            s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        }
        let start = std::time::Instant::now();
        let (heard, grouped) = std::thread::scope(|s| {
            let sending = s.spawn(|| send(&m, &|| start.elapsed() > Duration::from_secs(6)));
            let grouped = s.spawn(|| {
                let mut n = 0;
                while start.elapsed() < Duration::from_secs(6) {
                    n += usize::from(groups.recv(&mut [0; 600]).is_ok());
                }
                n
            });
            let mut heard = Vec::new();
            while start.elapsed() < Duration::from_secs(6) {
                if let Ok(n) = ears.recv(&mut [0; 600]) {
                    heard.push(Packet::Length(n as u16));
                }
            }
            sending.join().unwrap().unwrap();
            (heard, grouped.join().unwrap())
        });
        println!("{} lengths and {grouped} groups heard at {all}", heard.len());
        let body: Vec<Packet> = m.body.iter().copied().filter(|p| matches!(p, Packet::Length(_))).collect();
        assert!(heard.windows(body.len()).any(|w| w == body), "the whole message in one piece");
        assert!(grouped > 0);
    }
}

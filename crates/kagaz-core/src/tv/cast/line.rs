//! The session's line to the TV, on a thread of its own: it hears the
//! TV's reports, takes the sound as it comes, and sends packets at a
//! steady pace. Making a picture can take long (a slow computer, a screen
//! read the slow way); nothing here waits for it, so the sound goes out
//! on time and lost packets go again meanwhile.
//!
//! Pictures and sound stay in step as they do on one thread: each is
//! stamped with its own moment on the one clock both streams' reports
//! tell the TV of, and the TV plays them by that, whenever they arrive.

use super::super::miracast::external;
use super::stream::{Sender, PACKET};
use super::SOUND_CLOCK;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Sound further than this from its count is a gap or a clump: the count
/// of moments starts again.
const SOUND_OFF: Duration = Duration::from_millis(150);

/// The sound's stream.
pub struct Sound {
    pub stream: Sender,
    /// How much has come, in samples, and the moment the first stands for.
    samples: u64,
    first: Option<Instant>,
    delay: Duration,
    /// For the record: packets sent on, skipped with the TV behind, and
    /// times the count of moments started again.
    pub sent: u64,
    pub skipped: u64,
    pub restarts: u64,
}

impl Sound {
    pub fn new(stream: Sender) -> Sound {
        let delay = stream.delay();
        Sound { stream, samples: 0, first: None, delay, sent: 0, skipped: 0, restarts: 0 }
    }

    /// One packet of the sound that came now: stamped by how much sound
    /// went before it, its moment counted from the first's (packets come
    /// in clumps; the samples are even).
    fn take(&mut self, packet: &[u8], now: Instant) {
        let n = external::sound_samples(packet) as u64;
        if n == 0 {
            return;
        }
        let played = Duration::from_micros(self.samples * 1_000_000 / SOUND_CLOCK as u64);
        // A packet comes once its last sample is in: its first was heard
        // the packet's length before.
        let began = now.checked_sub(Duration::from_micros(n * 1_000_000 / SOUND_CLOCK as u64)).unwrap_or(now);
        let mut when = self.first.get_or_insert(began).checked_add(played).unwrap_or(began);
        let off = if when > began { when - began } else { began - when };
        if off > SOUND_OFF {
            self.first = Some(began.checked_sub(played).unwrap_or(began));
            self.restarts += 1;
            when = began;
        }
        let rtp = self.samples as u32;
        if self.stream.room_within(rtp, Some(self.delay)) {
            self.stream.queue(packet, true, rtp, when);
            self.sent += 1;
        } else {
            self.skipped += 1;
        }
        self.samples += n;
    }
}

/// Both streams, shared by the thread that makes pictures and the line.
pub struct Streams {
    pub pictures: Sender,
    pub sound: Option<Sound>,
}

impl Streams {
    /// Bytes sent so far, pictures and sound.
    pub fn bytes(&self) -> u64 {
        self.pictures.tally.bytes + self.sound.as_ref().map(|s| s.stream.tally.bytes).unwrap_or(0)
    }
}

pub struct Line {
    streams: Mutex<Streams>,
    done: AtomicBool,
    broke: Mutex<Option<String>>,
}

/// Ends the line when the session's side is left, however it is left.
pub struct Hold<'a>(&'a Line);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.done.store(true, Ordering::SeqCst);
    }
}

impl Line {
    pub fn new(pictures: Sender, sound: Option<Sound>) -> Line {
        Line { streams: Mutex::new(Streams { pictures, sound }), done: AtomicBool::new(false), broke: Mutex::new(None) }
    }

    pub fn hold(&self) -> Hold<'_> {
        Hold(self)
    }

    /// The streams, for a moment: the line waits meanwhile.
    pub fn streams(&self) -> MutexGuard<'_, Streams> {
        self.streams.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What broke the line, if anything did.
    pub fn broken(&self) -> Option<String> {
        self.broke.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn into_streams(self) -> Streams {
        self.streams.into_inner().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs until the session lets go. `pace`: packets a second at most.
    pub fn carry(&self, udp: &UdpSocket, target: SocketAddr, pace: f64) {
        // Packets leave at a steady pace, not a picture at a time in a
        // burst (a burst overflows a Wi-Fi link), 10 ms saved up at most.
        let mut allowance = 0f64;
        let mut paced_at = Instant::now();
        let mut buf = [0u8; 2048];
        while !self.done.load(Ordering::SeqCst) {
            // The wait for the TV's reports is the tick.
            let heard = match udp.recv_from(&mut buf) {
                Ok((n, from)) if from.ip() == target.ip() => Some(n),
                Ok(_) => None,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => None,
                // A port the TV has closed answers with a refusal on Linux.
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => None,
                Err(e) => {
                    *self.broke.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("the stream to the TV broke: {e}"));
                    return;
                }
            };
            let mut streams = self.streams();
            let Streams { pictures, sound } = &mut *streams;
            let now = Instant::now();
            if let Some(n) = heard {
                pictures.heard(&buf[..n], now);
                if let Some(s) = sound {
                    s.stream.heard(&buf[..n], now);
                }
            }
            if let Some(s) = sound {
                while let Some(packet) = external::take_sound() {
                    s.take(&packet, now);
                }
                if let Some(r) = s.stream.report(now) {
                    let _ = udp.send_to(&r, target);
                }
            }
            if let Some(r) = pictures.report(now) {
                let _ = udp.send_to(&r, target);
            }
            allowance = (allowance + now.duration_since(paced_at).as_secs_f64() * pace).min(pace / 100.0);
            paced_at = now;
            while allowance >= 1.0 {
                // Sound first: it is small, and a late sound is heard.
                let p = sound.as_mut().and_then(|s| s.stream.packet(now)).or_else(|| pictures.packet(now));
                let Some(p) = p else { break };
                let _ = udp.send_to(&p, target);
                allowance -= 1.0;
            }
        }
    }
}

/// Packets a second for a stream of `bits`: at most twice its rate, and
/// no less than 24 Mbit/s.
pub fn pace(bits: u32) -> f64 {
    (bits as f64 * 2.0).max(24_000_000.0) / 8.0 / PACKET as f64
}

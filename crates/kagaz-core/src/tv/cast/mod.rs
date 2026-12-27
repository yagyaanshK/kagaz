//! Screen mirroring through Google Cast, as Chrome's "Cast screen" does
//! it: the TV starts its mirroring receiver, both sides agree a stream
//! (H.264 here, so the same encoders serve as for Miracast), and the
//! pictures go over UDP, encrypted, each kept until the TV has it.
//!
//! This reaches any TV with Cast built in that is on the same network,
//! from a computer and from a phone alike, with nothing to switch on at
//! the TV. The sound goes too, as a second stream (Opus, from the
//! phone's own encoder or [`super::sound`]; AAC from Windows). Packets
//! leave on a thread of their own ([`line`]), so the sound never waits
//! for a picture that takes long to make.

pub mod channel;
pub mod stream;
mod fit;
mod line;
pub mod stand_in;
pub mod volume;

use super::miracast::rtsp::Mode;
use super::miracast::{external, video, Event, Options, Pictures, Report};
use channel::{Channel, RECEIVER, STREAMING, TV};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use line::{Line, Sound};
use stream::{Agreed, Sender};

/// Chrome's mirroring receiver, which TVs with Cast built in carry.
const APP: &str = "0F5096E8";
/// Cast's numbers for H.264 pictures and Opus sound.
const H264: u8 = 101;
const OPUS: u8 = 127;
/// Opus's clock: samples a second.
const SOUND_CLOCK: u32 = 48_000;
/// How long after its moment the TV shows a picture: room for a missed
/// packet to come again, short enough that a pointer follows the hand.
const DELAY: Duration = Duration::from_millis(200);
/// With sound (a phone, itself on Wi-Fi): more room, since a missed
/// sound packet is heard. Pictures and sound keep in step either way.
const DELAY_WITH_SOUND: Duration = Duration::from_millis(300);

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// "60" or "60000/1001" as pictures a second.
fn rate(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    let s = v.as_str()?;
    match s.split_once('/') {
        Some((a, b)) => Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?),
        None => s.trim().parse().ok(),
    }
}

/// The offer: an H.264 stream at this size and rate (index 0) and, with
/// sound, an Opus stream (index 1).
fn offer(mode: Mode, bits_per_second: u32, agreed: &Agreed, sound: Option<&Agreed>) -> Value {
    let mut streams = vec![json!({
        "index": 0,
        "type": "video_source",
        "codecName": "h264",
        "rtpProfile": "cast",
        "rtpPayloadType": agreed.payload_type,
        "ssrc": agreed.ssrc,
        "targetDelay": agreed.delay.as_millis() as u64,
        "aesKey": hex(&agreed.key),
        "aesIvMask": hex(&agreed.iv_mask),
        "timeBase": "1/90000",
        "receiverRtcpEventLog": false,
        "renderMode": "video",
        "maxFrameRate": mode.fps.to_string(),
        "maxBitRate": bits_per_second,
        "resolutions": [{ "width": mode.width, "height": mode.height }],
        "errorRecoveryMode": "castv2",
    })];
    if let Some(s) = sound {
        streams.push(json!({
            "index": 1,
            "type": "audio_source",
            "codecName": external::sound_codec(),
            "rtpProfile": "cast",
            "rtpPayloadType": s.payload_type,
            "ssrc": s.ssrc,
            "targetDelay": s.delay.as_millis() as u64,
            "aesKey": hex(&s.key),
            "aesIvMask": hex(&s.iv_mask),
            "timeBase": format!("1/{}", s.clock),
            "receiverRtcpEventLog": false,
            "sampleRate": s.clock,
            "bitRate": 128_000,
            "channels": 2,
        }));
    }
    json!({
        "type": "OFFER",
        "seqNum": 1,
        "offer": { "castMode": "mirroring", "receiverGetStatus": true, "supportedStreams": streams },
    })
}

/// What the TV answered.
#[derive(Debug, PartialEq)]
struct Answer {
    /// The UDP port it listens on.
    port: u16,
    /// Its numbers for its reports on the pictures and, if it took the
    /// sound, on the sound.
    pictures: u32,
    sound: Option<u32>,
    /// The most pictures a second its screen shows.
    most: Option<f64>,
}

fn answer(said: &Value) -> Result<Answer, String> {
    if said["result"] != "ok" {
        let why = said["error"]["description"].as_str().unwrap_or("no reason given");
        return Err(format!("the TV refused the stream Kagaz offered ({why})"));
    }
    let a = &said["answer"];
    let port = a["udpPort"].as_u64().filter(|p| (1..=65535).contains(p)).ok_or("the TV's answer names no port")?;
    // The streams it took, and beside each its own number.
    let took = |index: u64| {
        let at = a["sendIndexes"].as_array()?.iter().position(|n| n.as_u64() == Some(index))?;
        a["ssrcs"].as_array()?.get(at)?.as_u64().map(|s| s as u32)
    };
    let pictures = took(0).ok_or("the TV did not take H.264 pictures over Cast")?;
    let most = rate(&a["constraints"]["video"]["maxDimensions"]["frameRate"]).or_else(|| rate(&a["display"]["dimensions"]["frameRate"]));
    Ok(Answer { port: port as u16, pictures, sound: took(1), most })
}

/// Mirrors to the TV at this address through Google Cast until `stop` is
/// set, the TV ends it, or the length runs out.
pub fn mirror(
    tv: IpAddr,
    opts: &Options,
    pictures: &mut dyn Pictures,
    stop: &AtomicBool,
    event: impl FnMut(Event),
) -> Result<Report, String> {
    mirror_at(SocketAddr::new(tv, channel::PORT), opts, pictures, stop, event)
}

/// The same with the TV at another port (a stand-in TV in a test).
pub fn mirror_at(
    at: SocketAddr,
    opts: &Options,
    pictures: &mut dyn Pictures,
    stop: &AtomicBool,
    mut event: impl FnMut(Event),
) -> Result<Report, String> {
    let tv = at.ip();
    let mut ch = Channel::open_at(at, Duration::from_secs(8))?;
    event(Event::Waiting);
    ch.send(TV, RECEIVER, &json!({ "type": "LAUNCH", "appId": APP, "requestId": 1 }))?;
    // The TV's status names the app once it is up, with the address to
    // talk to it on.
    let up = ch.until(opts.wait.max(Duration::from_secs(20)), stop, |s| match s.kind() {
        "LAUNCH_ERROR" => Some(Err(format!(
            "the TV would not start Cast's screen mirroring ({})",
            s.json["reason"].as_str().unwrap_or("no reason given")
        ))),
        "RECEIVER_STATUS" => s.json["status"]["applications"].as_array().and_then(|apps| {
            let app = apps.iter().find(|a| a["appId"] == APP)?;
            Some(Ok((app["transportId"].as_str()?.to_string(), app["sessionId"].as_str()?.to_string())))
        }),
        _ => None,
    })?;
    let Some((app, session)) = up else {
        return Err("the TV did not start Cast's screen mirroring. Is Cast (Chromecast built-in) on in its settings?".into());
    };
    event(Event::Connected(tv));

    let result = (|| -> Result<Report, String> {
        ch.greet(&app)?;
        let fps = if opts.priority == video::Priority::Battery { 30 } else { 60 };
        let mut mode = if opts.max_height >= 1080 {
            Mode { width: 1920, height: 1080, fps, cea_bit: 0 }
        } else {
            Mode { width: 1280, height: 720, fps, cea_bit: 0 }
        };
        let bits = bit_rate(mode);
        // The TV's number is this one plus one, by Cast's habit; its answer
        // says so itself.
        let ssrc = 50_001 + u32::from_be_bytes(super::miracast::random_bytes()) % 50_000;
        let mut agreed = Agreed {
            ssrc,
            tv_ssrc: ssrc + 1,
            key: super::miracast::random_bytes(),
            iv_mask: super::miracast::random_bytes(),
            payload_type: H264,
            clock: stream::CLOCK,
            delay: DELAY,
        };
        // Sound, where this device's encoder sends it (a phone's).
        if external::has_sound() {
            agreed.delay = DELAY_WITH_SOUND;
        }
        let sound_ssrc = 1 + u32::from_be_bytes(super::miracast::random_bytes()) % 49_000;
        let mut sound = external::has_sound().then(|| Agreed {
            ssrc: sound_ssrc,
            tv_ssrc: sound_ssrc + 1,
            key: super::miracast::random_bytes(),
            iv_mask: super::miracast::random_bytes(),
            payload_type: OPUS,
            clock: SOUND_CLOCK,
            delay: DELAY_WITH_SOUND,
        });
        ch.send(&app, STREAMING, &offer(mode, bits, &agreed, sound.as_ref()))?;
        let answered = ch.until(Duration::from_secs(10), stop, |s| (s.kind() == "ANSWER").then(|| answer(&s.json)))?;
        let a = answered.ok_or("the TV did not answer the stream Kagaz offered")?;
        let (port, most) = (a.port, a.most);
        agreed.tv_ssrc = a.pictures;
        sound = match (sound, a.sound) {
            (Some(s), Some(tv_ssrc)) => Some(Agreed { tv_ssrc, ..s }),
            _ => None,
        };
        super::switches::sound_agreed(sound.is_some());
        external::sound_was_taken(sound.is_some());
        if most.is_some_and(|m| m < 50.0) {
            mode.fps = 30;
        }
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| format!("no UDP port: {e}"))?;
        let _ = socket2::SockRef::from(&udp).set_send_buffer_size(4 << 20);
        // The TV's status without the app, or the app closing the
        // conversation, means the TV ended it (its remote's Back).
        let ended = |ch: &mut Channel| -> Result<bool, String> {
            Ok(ch.heard()?.iter().any(|s| match s.kind() {
                "CLOSE" => s.from == app,
                "RECEIVER_STATUS" => {
                    !s.json["status"]["applications"].as_array().is_some_and(|apps| apps.iter().any(|a| a["appId"] == APP))
                }
                _ => false,
            }))
        };
        // A phone held upright sends its own shape; the TV fits it.
        let _shape = external::MayReshape::hold();
        run(&udp, SocketAddr::new(tv, port), agreed, sound, mode, opts, pictures, stop, &mut event, &mut || ended(&mut ch))
    })();
    // Closing the app puts the TV back where it was.
    let _ = ch.send(TV, RECEIVER, &json!({ "type": "STOP", "sessionId": session, "requestId": 2 }));
    result
}

/// Room for whole-screen changes; a still desktop uses far less.
fn bit_rate(mode: Mode) -> u32 {
    match (mode.height > 720, mode.fps > 30) {
        (true, true) => 16_000_000,
        (true, false) => 10_000_000,
        (false, true) => 8_000_000,
        (false, false) => 6_000_000,
    }
}

/// Sends the pictures over the agreed stream. `tv_ended` is asked now and
/// then whether the TV ended the session.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    udp: &UdpSocket,
    target: SocketAddr,
    agreed: Agreed,
    sound: Option<Agreed>,
    mode: Mode,
    opts: &Options,
    pictures: &mut dyn Pictures,
    stop: &AtomicBool,
    event: &mut dyn FnMut(Event),
    tv_ended: &mut dyn FnMut() -> Result<bool, String>,
) -> Result<Report, String> {
    let mut report = Report { mode: Some(mode), ..Default::default() };
    let bits = bit_rate(mode);
    let (w, h) = (mode.width as usize, mode.height as usize);
    let (mut encoder, which) = video::AnyVideo::open(w, h, mode.fps, bits, opts.engine, opts.priority)?;
    event(Event::Encoder(which));
    event(Event::Playing(mode));
    // The rate, fitted to the link as the TV's reports tell of it; and
    // pictures held back because the TV was behind (the link's trouble,
    // not the computer's).
    let mut fit = fit::Fit::new(bits, Instant::now());
    let mut fitting = true;
    let mut held_back = 0u64;
    if sound.is_some() {
        event(Event::Note(format!("The sound goes too ({}).", if external::sound_codec() == "aac" { "AAC" } else { "Opus" })));
    }
    // A phone's encoder runs by itself and hands pictures over as it makes
    // them; a computer's is handed a picture each slot.
    let self_running = encoder.made().is_some();
    let mut last_rtp = 0u32;
    let mut stalled: Option<Instant> = None;
    // The line's tick.
    udp.set_read_timeout(Some(Duration::from_millis(1))).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let frame_time = Duration::from_secs_f64(1.0 / mode.fps as f64);
    let mut next_frame = start;
    let mut last_progress = start;
    let mut last_asked = start;
    let mut bytes_at_progress = 0u64;
    let (mut busy, mut worst, mut made) = (Duration::ZERO, Duration::ZERO, 0u32);
    let mut delivered_at_progress = pictures.delivered();
    #[cfg(target_os = "linux")]
    let mut gpu_ok = true;
    let mut on_processor = false;
    let mut sound_noted = start;
    let mut sound_restarts = 0;
    let pictures_line = Sender::new(agreed);
    let sound = sound.map(|a| Sound::new(Sender::new(a).same_clock_as(&pictures_line)));
    let line = Line::new(pictures_line, sound);
    // Sound that gathered while the TV was connecting, or was left by the
    // session before, is of no moment of this one.
    external::forget_sound();
    std::thread::scope(|threads| -> Result<(), String> {
        let _held = line.hold();
        std::thread::Builder::new()
            .name("kagaz-tv-line".into())
            .spawn_scoped(threads, || line.carry(udp, target, line::pace(bits)))
            .map_err(|e| format!("no thread for the stream: {e}"))?;
        loop {
            if stop.load(Ordering::Relaxed) {
                report.ended_by = "you".into();
                break;
            }
            if opts.length.is_some_and(|l| start.elapsed() >= l) {
                report.ended_by = "time".into();
                break;
            }
            if let Some(e) = line.broken() {
                return Err(e);
            }
            let now = Instant::now();
            if sound_noted.elapsed() >= Duration::from_secs(10) {
                sound_noted = now;
                let said = line.streams().sound.as_ref().map(|s| {
                    let note = format!(
                        "Sound: {} packets sent on, {} skipped, {} waiting for the TV's word, {} sent again; the TV is {:.0} ms away.",
                        s.sent,
                        s.skipped,
                        s.stream.unanswered(),
                        s.stream.tally.again,
                        s.stream.round_trip().as_secs_f32() * 1000.0
                    );
                    (note, s.restarts)
                });
                if let Some((note, restarts)) = said {
                    event(Event::Note(note));
                    if restarts > sound_restarts {
                        event(Event::Note(format!("The sound came unevenly: its count of moments started again {} times in 10 s.", restarts - sound_restarts)));
                        sound_restarts = restarts;
                    }
                }
            }
            if now.duration_since(last_asked) >= Duration::from_millis(50) {
                last_asked = now;
                if tv_ended()? {
                    report.ended_by = "the TV".into();
                    break;
                }
            }
            if last_progress.elapsed() >= Duration::from_secs(1) {
                let secs = last_progress.elapsed().as_secs_f64();
                let bytes = line.streams().bytes();
                event(Event::Progress {
                    seconds: start.elapsed().as_secs(),
                    frames: report.frames,
                    kilobits_per_second: ((bytes - bytes_at_progress) as f64 * 8.0 / 1000.0 / secs) as u64,
                    busy_ms: busy.as_secs_f32() * 1000.0 / made.max(1) as f32,
                    worst_ms: worst.as_secs_f32() * 1000.0,
                    budget_ms: frame_time.as_secs_f32() * 1000.0,
                    dropped: report.dropped,
                    delivered_per_second: ((pictures.delivered() - delivered_at_progress) as f64 / secs) as u64,
                });
                delivered_at_progress = pictures.delivered();
                (busy, worst, made) = (Duration::ZERO, Duration::ZERO, 0);
                bytes_at_progress = bytes;
                last_progress = Instant::now();
            }
            if fitting {
                let counts = {
                    let s = line.streams();
                    fit::Counts {
                        packets: s.pictures.tally.packets,
                        again: s.pictures.tally.again,
                        whole_asked: s.pictures.tally.lost_pictures,
                        held_back,
                        bytes: s.bytes(),
                        round_trip: s.pictures.round_trip(),
                    }
                };
                if let Some(rate) = fit.check(now, counts) {
                    if encoder.set_bit_rate(rate) {
                        event(Event::Note(format!("The rate is now {:.1} Mbit/s, fitted to the link.", rate as f64 / 1e6)));
                    } else {
                        // An encoder that keeps its rate: no more fitting.
                        fitting = false;
                        event(Event::Note("This encoder keeps the rate it started with.".into()));
                    }
                }
            }
            if self_running {
                // Each picture the phone made goes as it is, stamped with now.
                loop {
                    let rtp = ((now.duration_since(start).as_micros() as u64 * stream::CLOCK as u64 / 1_000_000) as u32).max(last_rtp.wrapping_add(1));
                    if !line.streams().pictures.room(rtp) {
                        // The TV is behind. After 300 ms of that, what waits is
                        // dropped and the stream starts again from a whole
                        // picture, rather than show old pictures late.
                        if stalled.is_none() {
                            held_back += 1;
                        }
                        if now.duration_since(*stalled.get_or_insert(now)) > Duration::from_millis(300) {
                            encoder.start_over();
                            report.dropped += 1;
                            stalled = None;
                        }
                        break;
                    }
                    stalled = None;
                    if line.streams().pictures.take_key_request(now) {
                        encoder.key_next();
                        event(Event::KeyFrameAsked);
                    }
                    let Some(Some(picture)) = encoder.made() else { break };
                    if picture.data.is_empty() {
                        continue;
                    }
                    line.streams().pictures.queue(&picture.data, picture.key, rtp, now);
                    last_rtp = rtp;
                    report.frames += 1;
                    made += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            if now < next_frame {
                std::thread::sleep((next_frame - now).min(Duration::from_millis(5)));
                continue;
            }
            // Each picture is stamped with the time it was due (even steps),
            // or, on a computer that is behind, the time it is taken: it
            // shows the screen as it is now, and the sound is of now.
            let due = if now > next_frame + frame_time { now - start } else { next_frame - start };
            next_frame += frame_time;
            if now > next_frame + frame_time * 4 {
                let behind = (now - next_frame).as_secs_f64() / frame_time.as_secs_f64();
                report.dropped += behind as u64 + 1;
                next_frame = now + frame_time;
            }
            let rtp = (due.as_micros() as u64 * stream::CLOCK as u64 / 1_000_000) as u32;
            // The TV is behind (a weak link): this picture is not made, so
            // that every picture made is one the next can build on.
            if !line.streams().pictures.room(rtp) {
                report.dropped += 1;
                held_back += 1;
                continue;
            }
            if line.streams().pictures.take_key_request(now) {
                encoder.key_next();
                event(Event::KeyFrameAsked);
            }
            let began = Instant::now();
            #[cfg(target_os = "linux")]
            let from_gpu = if gpu_ok && encoder.takes_gpu() {
                match pictures.gpu_picture() {
                    Some(g) => match encoder.encode_gpu(g.as_deref()) {
                        Ok(p) => Some(p),
                        Err(e) => {
                            gpu_ok = false;
                            event(Event::Encoder(format!("the screen goes through the processor now: {e}")));
                            None
                        }
                    },
                    None => None,
                }
            } else {
                None
            };
            #[cfg(not(target_os = "linux"))]
            let from_gpu = None;
            let picture = match from_gpu {
                Some(p) => p,
                None => match encoder.encode(pictures.picture(due, w, h)) {
                    Ok(p) => p,
                    // The graphics chip's encoder gave up: the processor's goes
                    // on from a whole picture, and the session stays.
                    Err(e) if !on_processor && !cfg!(any(target_os = "android", target_os = "ios")) && opts.engine == video::Engine::Auto => {
                        on_processor = true;
                        let (next, which) = video::AnyVideo::open(w, h, mode.fps, bits, video::Engine::Software, opts.priority)?;
                        encoder = next;
                        fitting = true;
                        event(Event::Encoder(format!("{which}, as the graphics chip stopped ({e})")));
                        continue;
                    }
                    Err(e) => return Err(e),
                },
            };
            if picture.data.is_empty() {
                continue;
            }
            line.streams().pictures.queue(&picture.data, picture.key, rtp, start + due);
            report.frames += 1;
            let took = began.elapsed();
            busy += took;
            worst = worst.max(took);
            made += 1;
        }
        Ok(())
    })?;
    let streams = line.into_streams();
    report.bytes = streams.bytes();
    let sender = streams.pictures;
    report.sent_again = sender.tally.again;
    report.whole_asked = sender.tally.lost_pictures;
    report.round_trip_ms = Some(sender.round_trip().as_secs_f32() * 1000.0).filter(|ms| *ms > 0.0);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// The whole of it, from the secure connection on, against the
    /// stand-in TV on this computer: the app starts, the offer is
    /// answered, pictures arrive whole and in order, and Stop ends it.
    #[test]
    fn a_whole_session_with_the_stand_in_cast_tv() {
        // Another test's sound switches would give this session its sound.
        let _one = SOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::AtomicBool;
        use std::sync::mpsc;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let tv_stop = Arc::new(AtomicBool::new(false));
        let (said, heard) = mpsc::channel::<String>();
        let s = tv_stop.clone();
        let tv = std::thread::spawn(move || {
            let _ = stand_in::serve(listener, &s, &mut |l| {
                let _ = said.send(l);
            }, None);
        });
        let opts = Options {
            name: "test".into(),
            max_height: 720,
            engine: video::Engine::Software,
            priority: video::Priority::Battery,
            length: Some(Duration::from_secs(3)),
            wait: Duration::from_secs(5),
        };
        let mut pattern = video::Pattern::new(1280, 720);
        let stop = AtomicBool::new(false);
        let report = mirror_at(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port), &opts, &mut pattern, &stop, |_| {}).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        tv_stop.store(true, Ordering::SeqCst);
        tv.join().unwrap();
        let lines: Vec<String> = heard.try_iter().collect();
        let all = lines.join("\n");
        eprintln!("{all}\nsent again {}, whole asked {}, dropped {}", report.sent_again, report.whole_asked, report.dropped);
        assert!(report.frames > 60, "only {} pictures went: {all}", report.frames);
        assert!(all.contains("started screen mirroring"), "{all}");
        assert!(all.contains("The pictures are 1280 x 720 now."), "{all}");
        assert!(lines.iter().any(|l| l.contains("pictures a second") && !l.starts_with("0 ")), "{all}");
        assert!(all.contains("stopped screen mirroring"), "{all}");
    }

    /// With sound, over a link losing one packet in 12: the sound arrives,
    /// lost packets go again, and the rate comes down from the top.
    /// The tests that send sound share the one sound queue: one at a time.
    static SOUND_QUEUE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn sound_and_a_weak_link_with_the_stand_in_cast_tv() {
        let _one = SOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::AtomicBool;
        use std::sync::mpsc;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let tv_stop = Arc::new(AtomicBool::new(false));
        let (said, heard) = mpsc::channel::<String>();
        let s = tv_stop.clone();
        let tv = std::thread::spawn(move || {
            let _ = stand_in::serve_losing(listener, Some(12), &s, &mut |l| {
                let _ = said.send(l);
            }, None);
        });
        // The computer's sound: 20 ms Opus packets of silence, as sound.rs
        // makes them, while the session runs.
        super::super::switches::begin(true);
        let pushing = Arc::new(AtomicBool::new(true));
        let p = pushing.clone();
        let pusher = std::thread::spawn(move || {
            let mut e = opus2::Encoder::new(48_000, opus2::Channels::Stereo, opus2::Application::Audio).unwrap();
            let mut out = [0u8; 4000];
            while p.load(Ordering::SeqCst) {
                let n = e.encode(&[0i16; 1920], &mut out).unwrap();
                external::push_sound(out[..n].to_vec());
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let opts = Options {
            name: "test".into(),
            max_height: 720,
            engine: video::Engine::Software,
            priority: video::Priority::Battery,
            length: Some(Duration::from_secs(5)),
            wait: Duration::from_secs(5),
        };
        let mut pattern = video::Pattern::new(1280, 720);
        let stop = AtomicBool::new(false);
        let mut notes = Vec::new();
        let report = mirror_at(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port), &opts, &mut pattern, &stop, |e| {
            if let Event::Note(n) = e {
                notes.push(n);
            }
        })
        .unwrap();
        pushing.store(false, Ordering::SeqCst);
        pusher.join().unwrap();
        super::super::switches::end();
        std::thread::sleep(Duration::from_millis(300));
        tv_stop.store(true, Ordering::SeqCst);
        tv.join().unwrap();
        let all = heard.try_iter().collect::<Vec<_>>().join("\n");
        eprintln!("{all}\n{}\nsent again {}", notes.join("\n"), report.sent_again);
        assert!(all.contains("took the pictures and the sound"), "{all}");
        assert!(report.sent_again > 0, "nothing went again over a lossy link");
        assert!(report.frames > 100, "{} pictures", report.frames);
        // The stream uses far less than the rate: random losses leave it.
        assert!(!notes.iter().any(|n| n.starts_with("The rate is now")), "the rate moved: {notes:?}");
        // Sound arrived each second the stream ran.
        let seconds_with_sound = all.lines().filter(|l| l.contains("sound:") && !l.contains("sound: 0 packets")).count();
        assert!(seconds_with_sound >= 3, "{all}");
    }

    #[test]
    fn the_offer_and_the_answer() {
        let agreed = Agreed { ssrc: 60_002, tv_ssrc: 60_003, key: [1; 16], iv_mask: [0xab; 16], payload_type: H264, clock: stream::CLOCK, delay: DELAY };
        let sound = Agreed { ssrc: 11, tv_ssrc: 12, key: [2; 16], iv_mask: [3; 16], payload_type: OPUS, clock: SOUND_CLOCK, delay: DELAY };
        let o = offer(Mode { width: 1920, height: 1080, fps: 60, cea_bit: 0 }, 16_000_000, &agreed, Some(&sound));
        let a = &o["offer"]["supportedStreams"][1];
        assert_eq!((a["index"].as_u64(), a["codecName"].as_str(), a["rtpPayloadType"].as_u64()), (Some(1), Some("opus"), Some(127)));
        assert_eq!((a["timeBase"].as_str(), a["channels"].as_u64(), a["ssrc"].as_u64()), (Some("1/48000"), Some(2), Some(11)));
        assert_eq!(offer(Mode { width: 1920, height: 1080, fps: 60, cea_bit: 0 }, 1, &agreed, None)["offer"]["supportedStreams"].as_array().unwrap().len(), 1);
        let s = &o["offer"]["supportedStreams"][0];
        assert_eq!((s["codecName"].as_str(), s["rtpPayloadType"].as_u64(), s["ssrc"].as_u64()), (Some("h264"), Some(101), Some(60_002)));
        assert_eq!(s["aesKey"], "01010101010101010101010101010101");
        assert_eq!(s["aesIvMask"].as_str().unwrap().len(), 32);
        assert_eq!(s["resolutions"][0]["height"], 1080);

        // An LG's answer (2024 webOS), its port changed.
        let lg = json!({"answer": {"display": {"dimensions": {"frameRate": "60", "height": 2160, "width": 3840}, "scaling": "sender"},
            "sendIndexes": [0], "ssrcs": [60003], "udpPort": 50000}, "result": "ok", "seqNum": 1, "type": "ANSWER"});
        assert_eq!(answer(&lg).unwrap(), Answer { port: 50000, pictures: 60003, sound: None, most: Some(60.0) });
        // With sound: its answer lists the sound's stream first.
        let both = json!({"answer": {"sendIndexes": [1, 0], "ssrcs": [12, 60003], "udpPort": 50000}, "result": "ok", "type": "ANSWER"});
        assert_eq!(answer(&both).unwrap(), Answer { port: 50000, pictures: 60003, sound: Some(12), most: None });
        let no = json!({"result": "error", "error": {"code": 1, "description": "no codec in common"}, "type": "ANSWER"});
        assert!(answer(&no).unwrap_err().contains("no codec in common"));
        assert_eq!(rate(&json!("60000/1001")).map(|r| r.round()), Some(60.0));
        // An Opus packet's length from its first byte: 20 ms of the
        // full-band mode; two 10 ms frames; three 20 ms frames of speech.
        assert_eq!(external::opus_samples(&[0xfc, 0]), 960);
        assert_eq!(external::opus_samples(&[0xf1, 0]), 960);
        assert_eq!(external::opus_samples(&[0x0b, 3]), 2880);
        assert_eq!(external::opus_samples(&[]), 0);
    }

    /// A whole stream to a stand-in receiver over this computer's own
    /// loopback, a packet in every 20 lost on the way: what arrives
    /// decodes, picture after picture, and the sound beside it arrives in
    /// order.
    #[test]
    fn pictures_and_sound_reach_a_stand_in_receiver() {
        let _one = SOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let agreed = Agreed { ssrc: 60_002, tv_ssrc: 60_003, key: [7; 16], iv_mask: [9; 16], payload_type: H264, clock: stream::CLOCK, delay: DELAY };
        let tv = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let target = tv.local_addr().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let sound = Agreed { ssrc: 11, tv_ssrc: 12, key: [4; 16], iv_mask: [5; 16], payload_type: OPUS, clock: SOUND_CLOCK, delay: DELAY };
        // The phone's side: an Opus packet (20 ms each, by its first byte)
        // every 20 ms, numbered.
        let (done_phone, sound_tv) = (done.clone(), sound.clone());
        let phone = std::thread::spawn(move || {
            let mut n = 0u8;
            while !done_phone.load(Ordering::Relaxed) && n < 80 {
                external::push_sound(vec![0xfc, n, 1, 2, 3]);
                n += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            n
        });
        let (done_tv, agreed_tv) = (done.clone(), agreed.clone());
        let receiver = std::thread::spawn(move || {
            let mut r = stream::Receiver::new(agreed_tv);
            let mut rs = stream::Receiver::new(sound_tv);
            let mut heard = Vec::new();
            let mut decoder = openh264::decoder::Decoder::new().unwrap();
            tv.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
            let (mut whole, mut decoded, mut packets, mut sender) = (0u32, 0u32, 0u64, None);
            let mut buf = [0u8; 2048];
            let mut last_report = Instant::now();
            while !done_tv.load(Ordering::Relaxed) {
                if let Ok((n, from)) = tv.recv_from(&mut buf) {
                    sender = Some(from);
                    packets += 1;
                    if packets % 20 != 0 {
                        r.take(&buf[..n], Instant::now());
                        rs.take(&buf[..n], Instant::now());
                    }
                }
                while let Some(p) = rs.picture() {
                    heard.push(p[1]);
                }
                while let Some(p) = r.picture() {
                    whole += 1;
                    for nal in openh264::nal_units(&p) {
                        if let Ok(Some(yuv)) = decoder.decode(nal) {
                            use openh264::formats::YUVSource;
                            assert_eq!(yuv.dimensions(), (1280, 720));
                            decoded += 1;
                        }
                    }
                }
                if let (Some(to), true) = (sender, last_report.elapsed() >= Duration::from_millis(10)) {
                    last_report = Instant::now();
                    let _ = tv.send_to(&r.report(Instant::now()), to);
                    let _ = tv.send_to(&rs.report(Instant::now()), to);
                }
            }
            (whole, decoded, heard)
        });
        let opts = Options {
            name: "Kagaz test".into(),
            max_height: 720,
            engine: video::Engine::Software,
            priority: video::Priority::Performance,
            length: Some(Duration::from_millis(2000)),
            wait: Duration::from_secs(5),
        };
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stop = AtomicBool::new(false);
        let mut pattern = video::Pattern::new(16, 16);
        let mut events = Vec::new();
        let mode = Mode { width: 1280, height: 720, fps: 30, cea_bit: 0 };
        let report = run(&udp, target, agreed, Some(sound), mode, &opts, &mut pattern, &stop, &mut |e| events.push(e), &mut || Ok(false)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        done.store(true, Ordering::Relaxed);
        let (whole, decoded, heard) = receiver.join().unwrap();
        let pushed = phone.join().unwrap();
        // The sound: in order, none twice, nearly all of it (the last few
        // packets were still on their way).
        assert!(heard.windows(2).all(|w| w[1] > w[0]), "sound out of order: {heard:?}");
        assert!(heard.len() + 12 >= pushed as usize && heard.len() >= 60, "{} of {pushed} sound packets arrived", heard.len());
        assert_eq!(report.ended_by, "time");
        assert!(report.frames >= 40, "{} pictures made", report.frames);
        // All but the last few (still on their way when the time ran out).
        assert!(whole as u64 + 6 >= report.frames, "{whole} of {} pictures arrived whole", report.frames);
        assert!(decoded + 2 >= whole, "{decoded} of {whole} pictures decoded");
        assert!(events.iter().any(|e| matches!(e, Event::Playing(_))));
    }

    /// What a TV would play: the picture's flashes and the sound's beeps,
    /// each with its moment, and how early each sound packet came.
    #[derive(Default)]
    struct Played {
        flashes: Vec<f64>,
        beeps: Vec<f64>,
        /// Seconds between a sound packet's arrival and its moment.
        early: Vec<f64>,
        sounds: usize,
        pictures: usize,
    }

    /// White for half a second, black for half: the screen and the sound
    /// (a tone while white) by one clock.
    fn lit(since: Instant) -> bool {
        since.elapsed().as_millis() / 500 % 2 == 1
    }

    struct Flashing {
        since: Instant,
        /// How long each picture takes to make.
        slow: Duration,
        out: Vec<u8>,
    }

    impl Pictures for Flashing {
        fn picture(&mut self, _due: Duration, width: usize, height: usize) -> &[u8] {
            let shade = if lit(self.since) { 255 } else { 0 };
            self.out.clear();
            self.out.resize(width * height * 4, shade);
            std::thread::sleep(self.slow);
            &self.out
        }
    }

    /// A session with sound to a receiver on this computer, each picture
    /// taking `slow` to make, the screen shown or behind the glass.
    fn flash_and_beep(slow: Duration, hidden: bool, length: Duration) -> Played {
        let agreed = Agreed { ssrc: 60_002, tv_ssrc: 60_003, key: [7; 16], iv_mask: [9; 16], payload_type: H264, clock: stream::CLOCK, delay: DELAY_WITH_SOUND };
        let sound = Agreed { ssrc: 11, tv_ssrc: 12, key: [4; 16], iv_mask: [5; 16], payload_type: OPUS, clock: SOUND_CLOCK, delay: DELAY_WITH_SOUND };
        let tv = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let target = tv.local_addr().unwrap();
        crate::tv::switches::begin(true);
        crate::tv::switches::turn("screen", !hidden).unwrap();
        let since = Instant::now();
        let done = AtomicBool::new(false);
        std::thread::scope(|threads| {
            // The sound as the computer's own comes: 20 ms a packet, handed
            // over when those 20 ms have gone by.
            threads.spawn(|| {
                let mut e = opus2::Encoder::new(48_000, opus2::Channels::Stereo, opus2::Application::Audio).unwrap();
                let mut out = [0u8; 4000];
                let mut n = 0u32;
                while !done.load(Ordering::Relaxed) {
                    let on = lit(since);
                    n += 1;
                    std::thread::sleep((since + Duration::from_millis(20) * n).saturating_duration_since(Instant::now()));
                    let tone: Vec<i16> = (0..1920).map(|i| if on { ((i / 2) as f32 * 0.13).sin() * 9000.0 } else { 0.0 } as i16).collect();
                    let len = e.encode(&tone, &mut out).unwrap();
                    external::push_sound(out[..len].to_vec());
                }
            });
            let receiver = threads.spawn(|| {
                let mut played = Played::default();
                let (mut rp, mut rs) = (stream::Receiver::new(agreed.clone()), stream::Receiver::new(sound.clone()));
                let mut eyes = openh264::decoder::Decoder::new().unwrap();
                let mut ears = opus2::Decoder::new(48_000, opus2::Channels::Stereo).unwrap();
                let (mut was_white, mut was_loud) = (None, None);
                tv.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
                let (mut buf, mut sender, mut last) = ([0u8; 2048], None, Instant::now());
                while !done.load(Ordering::Relaxed) {
                    if let Ok((n, from)) = tv.recv_from(&mut buf) {
                        sender = Some(from);
                        rp.take(&buf[..n], Instant::now());
                        rs.take(&buf[..n], Instant::now());
                    }
                    let now = Instant::now();
                    while let Some((p, moment)) = rs.picture_and_moment() {
                        played.sounds += 1;
                        let mut pcm = [0i16; 5760 * 2];
                        let n = ears.decode(&p, &mut pcm, false).unwrap();
                        let Some(moment) = moment else { continue };
                        played.early.push(moment - rs.sender_clock(now).unwrap());
                        // Where in the packet it turns loud.
                        let loud_at = pcm[..n * 2].iter().position(|v| v.unsigned_abs() > 2000);
                        if let (Some(at), Some(false)) = (loud_at, was_loud) {
                            played.beeps.push(moment + (at / 2) as f64 / 48_000.0);
                        }
                        was_loud = Some(loud_at.is_some());
                    }
                    while let Some((p, moment)) = rp.picture_and_moment() {
                        played.pictures += 1;
                        for nal in openh264::nal_units(&p) {
                            if let Ok(Some(yuv)) = eyes.decode(nal) {
                                use openh264::formats::YUVSource;
                                let white = yuv.y()[360 * yuv.strides().0 + 640] > 100;
                                if let (true, Some(false), Some(m)) = (white, was_white, moment) {
                                    played.flashes.push(m);
                                }
                                was_white = Some(white);
                            }
                        }
                    }
                    if let (Some(to), true) = (sender, last.elapsed() >= Duration::from_millis(10)) {
                        last = Instant::now();
                        let _ = tv.send_to(&rp.report(now), to);
                        let _ = tv.send_to(&rs.report(now), to);
                    }
                }
                played
            });
            let opts = Options {
                name: "Kagaz test".into(),
                max_height: 720,
                engine: video::Engine::Software,
                priority: video::Priority::Performance,
                length: Some(length),
                wait: Duration::from_secs(5),
            };
            let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let mode = Mode { width: 1280, height: 720, fps: 30, cea_bit: 0 };
            let mut screen = Flashing { since, slow, out: Vec::new() };
            let mut screen = crate::tv::switches::Guarded::new(&mut screen);
            let r = run(&udp, target, agreed.clone(), Some(sound.clone()), mode, &opts, &mut screen, &AtomicBool::new(false), &mut |_| {}, &mut || Ok(false));
            done.store(true, Ordering::Relaxed);
            crate::tv::switches::end();
            r.unwrap();
            receiver.join().unwrap()
        })
    }

    /// Picture and sound stay together at the TV, shown and hidden, and a
    /// picture that takes long to make does not hold the sound up.
    #[test]
    fn picture_and_sound_stay_together_and_sound_never_waits() {
        let _one = SOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        for (what, slow, hidden) in [("shown", 0, false), ("hidden", 0, true), ("a slow computer", 90, false), ("a very slow one", 1600, true)] {
            let p = flash_and_beep(Duration::from_millis(slow), hidden, Duration::from_secs(4));
            let least = p.early.iter().copied().fold(f64::MAX, f64::min) * 1000.0;
            // Each beep against the flash nearest to it.
            let apart: Vec<f64> = p
                .beeps
                .iter()
                .filter_map(|b| p.flashes.iter().map(|f| (b - f) * 1000.0).min_by(|x, y| x.abs().total_cmp(&y.abs())))
                .collect();
            eprintln!(
                "{what}: {} pictures, {} sound packets, the latest came {least:.0} ms before its moment; the sound after the picture by {:?} ms",
                p.pictures,
                p.sounds,
                apart.iter().map(|a| a.round() as i64).collect::<Vec<_>>()
            );
            assert!(p.sounds >= 180, "{what}: {} of 200 sound packets came", p.sounds);
            assert!(least > 100.0, "{what}: sound came {least:.0} ms before its moment");
            if slow < 1000 {
                assert!(apart.len() >= 3, "{what}: {} beeps, {} flashes", p.beeps.len(), p.flashes.len());
                let most = if slow == 0 { 60.0 } else { 125.0 };
                assert!(apart.iter().all(|a| a.abs() <= most), "{what}: {apart:?}");
            }
        }
    }
}

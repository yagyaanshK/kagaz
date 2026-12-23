//! Private sharing's sound without the app, for tests/private-sound: a
//! whole Cast session to the stand-in TV on this computer's loopback, with
//! only the chosen apps' sound. On its standard input: "rules {json}"
//! ({"on": [[names]], "off": [[names]], "others": bool}), "hear SECONDS"
//! (what the TV heard next, as the strength of each asked tone), "save FILE",
//! "sources", "end". Usage: private_sound RULES TONE... | private_sound list
//! | private_sound whose PID...
#[cfg(target_os = "linux")]
fn main() {
    use kagaz_core::private_share::card::Card;
    use kagaz_core::private_share::sound::{sources, Rules, ToTv};
    use kagaz_core::tv::cast::{mirror_at, stand_in};
    use kagaz_core::tv::miracast::{external, video, Options};
    use std::io::BufRead;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let rules = |text: &str| -> Rules {
        let v: serde_json::Value = serde_json::from_str(text).expect("rules");
        let list = |k: &str| serde_json::from_value(v[k].clone()).unwrap_or_default();
        Rules { on: list("on"), off: list("off"), others: v["others"] == true }
    };
    #[derive(Default)]
    struct Heard {
        samples: Vec<i16>,
        lit: usize,
    }
    struct Tv(Arc<Mutex<Heard>>, opus2::Decoder, openh264::decoder::Decoder);
    impl stand_in::Screen for Tv {
        fn picture(&mut self, data: Vec<u8>, _key: bool) {
            use openh264::formats::YUVSource;
            for unit in openh264::nal_units(&data) {
                if let Ok(Some(y)) = self.2.decode(unit) {
                    self.0.lock().unwrap().lit = y.y().iter().filter(|v| **v > 60).count();
                }
            }
        }
        fn sound(&mut self, packet: Vec<u8>, _aac: bool) {
            let mut out = [0i16; 5760 * 2];
            if let Ok(n) = self.1.decode(&packet, &mut out, false) {
                self.0.lock().unwrap().samples.extend_from_slice(&out[..n * 2]);
            }
        }
        fn say(&mut self, _line: String) {}
    }
    // Only asks: "list" says which apps have a sound open now.
    if std::env::args().nth(1).as_deref() == Some("list") {
        let s = sources().unwrap();
        s.apps.iter().for_each(|a| println!("{} ({}){}", a.app.name, a.app.id, if a.playing { ", playing" } else { "" }));
        return println!("{} playing of no known app", s.unknown);
    }
    // "whose PID...": the app each program would be taken for.
    if std::env::args().nth(1).as_deref() == Some("whose") {
        use kagaz_core::private_share::launchers::{all, app_of, Who};
        let apps = all();
        for pid in std::env::args().skip(2) {
            let who = Who::of(pid.parse().ok(), None, None, vec![]);
            println!("{pid}: {}", app_of(&who, &apps).map_or("no known app".into(), |a| format!("{} ({})", a.name, a.id)));
        }
        return;
    }
    let tones: Vec<f64> = std::env::args().skip(2).map(|t| t.parse().unwrap()).collect();
    let sound = ToTv::start(rules(&std::env::args().nth(1).unwrap())).expect("sound");
    let heard = Arc::new(Mutex::new(Heard::default()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let (done, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (d, h) = (done.clone(), heard.clone());
    let tv = std::thread::spawn(move || {
        let mut s = Tv(h, opus2::Decoder::new(48_000, opus2::Channels::Stereo).unwrap(), openh264::decoder::Decoder::new().unwrap());
        stand_in::receive(listener, None, &d, &mut s).map(|_| ())
    });
    let s = stop.clone();
    let session = std::thread::spawn(move || {
        let opts = Options {
            name: "test".into(),
            max_height: 720,
            engine: video::Engine::Software,
            priority: video::Priority::Battery,
            length: None,
            wait: Duration::from_secs(5),
        };
        mirror_at(at, &opts, &mut Card::new().unwrap(), &s, |_| {})
    });
    // Until the TV hears something, be it silence.
    let since = std::time::Instant::now();
    while heard.lock().unwrap().samples.is_empty() && since.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("on taken {} failed {:?}", external::sound_taken(), sound.failed());
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(r) = line.strip_prefix("rules ") {
            sound.set(rules(r));
            println!("set");
        } else if let Some(t) = line.strip_prefix("hear ") {
            // What is on its way: heard by the TV within the wait.
            std::thread::sleep(Duration::from_millis(300));
            heard.lock().unwrap().samples.clear();
            std::thread::sleep(Duration::from_secs_f64(t.parse().unwrap()));
            let h = heard.lock().unwrap();
            let x: Vec<f64> = h.samples.iter().step_by(2).map(|s| *s as f64).collect();
            // The strongest tenth of a second of each tone, so that a blip counts;
            // whole tenths only, as a tone cut short reads as others too.
            let peak = |hz: f64| x.chunks_exact(4800).map(|c| strength(c, hz)).fold(0.0, f64::max);
            let all: Vec<String> = tones.iter().map(|t| format!("{:.0}", peak(*t))).collect();
            let most = h.samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            println!("heard {} seconds {:.2} lit {} most {most}", all.join(" "), x.len() as f64 / 48_000.0, h.lit);
        } else if let Some(f) = line.strip_prefix("save ") {
            // What the TV heard since the last question, as it is.
            let h = heard.lock().unwrap();
            std::fs::write(f, h.samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            println!("saved {}", h.samples.len());
        } else if line == "sources" {
            let s = sources().unwrap();
            println!("{}", serde_json::to_string(&(&s.apps, s.unknown)).unwrap());
        } else {
            break;
        }
    }
    let failed = sound.failed();
    drop(sound);
    stop.store(true, Ordering::SeqCst);
    let report = session.join().unwrap();
    done.store(true, Ordering::SeqCst);
    let _ = tv.join();
    println!("off failed {failed:?} {:?}", report.map(|r| r.frames));
}

/// How strong one tone is (Goertzel).
#[cfg(target_os = "linux")]
fn strength(x: &[f64], hz: f64) -> f64 {
    let k = 2.0 * (2.0 * std::f64::consts::PI * hz / 48_000.0).cos();
    let (mut a, mut b) = (0.0, 0.0);
    for v in x {
        (a, b) = (v + k * a - b, a);
    }
    2.0 * (a * a + b * b - k * a * b).max(0.0).sqrt() / x.len().max(1) as f64
}

#[cfg(not(target_os = "linux"))]
fn main() {}

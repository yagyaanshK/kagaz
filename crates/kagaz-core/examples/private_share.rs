//! Private sharing without the app, for tests/private-share: opens the
//! window and turns the copy on, says the window's size, then does as told
//! on its standard input ("set {json}", "pictures", "tv [gpu] [off]", "end").
#[cfg(target_os = "linux")]
fn main() {
    use kagaz_core::private_share::{start, InPlace, Options};
    use kagaz_core::tv::miracast::Pictures;
    use std::io::BufRead;
    use std::time::Duration;
    let read = |text: &str| -> Options {
        let v: serde_json::Value = serde_json::from_str(text).expect("options");
        Options {
            hidden: v["hidden"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
            look: if v["look"] == "glass" { InPlace::Glass } else { InPlace::Gone },
            monitor: v["monitor"].as_i64().map(|x| x as i32),
            second: v["second"].as_i64().map(|x| x as i32),
        }
    };
    let sharing = match start("kagaz-desktop", &read(&std::env::args().nth(1).unwrap_or("{}".into()))) {
        Ok(s) => s,
        Err(e) => return println!("error {e}"),
    };
    println!("on {}x{}", sharing.size().0, sharing.size().1);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(o) = line.strip_prefix("set ") {
            println!("{:?}", sharing.set(&read(o)));
        } else if line == "ended" {
            println!("{:?}", sharing.ended());
        } else if line.starts_with("tv") {
            println!("{}", tv(&sharing, line.contains("gpu"), line.contains("off")).unwrap_or_else(|e| format!("error {e}")));
        } else if line.starts_with("pictures") {
            // Magenta seen, blue seen, over a second, both ways of memory.
            let gpu = line.ends_with("gpu");
            match sharing.pictures(gpu) {
                Err(e) => println!("error {e}"),
                Ok(mut c) => {
                    let (mut pink, mut blue, from) = (0, 0, c.delivered());
                    for _ in 0..30 {
                        std::thread::sleep(Duration::from_millis(33));
                        for px in c.picture(Duration::ZERO, 640, 400).chunks_exact(4) {
                            pink += usize::from(px[0] > 200 && px[1] < 60 && px[2] > 200);
                            blue += usize::from(px[0] < 60 && px[1] < 60 && px[2] > 200);
                        }
                    }
                    println!("pictures {} pink {pink} blue {blue}", c.delivered() - from);
                }
            }
        } else {
            break;
        }
    }
    drop(sharing);
    println!("off");
}

/// A whole Google Cast session of the copy to the stand-in TV, on this
/// computer's own loopback; the video it received, decoded, is searched
/// for magenta (the hidden app) and blue (the slides). `off`: the picture is
/// turned off for the second third of it, and how many pictures had the
/// slides in each third is said too.
#[cfg(target_os = "linux")]
fn tv(sharing: &kagaz_core::private_share::Sharing, gpu: bool, off: bool) -> Result<String, String> {
    use kagaz_core::tv::cast::{mirror_at, stand_in};
    use kagaz_core::tv::miracast::{video, Options};
    use openh264::formats::YUVSource;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    #[derive(Default)]
    struct Kept(Vec<Vec<u8>>);
    impl stand_in::Screen for Kept {
        fn picture(&mut self, data: Vec<u8>, _key: bool) {
            self.0.push(data);
        }
        fn say(&mut self, _line: String) {}
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let at = listener.local_addr().map_err(|e| e.to_string())?;
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let d = done.clone();
    let tv = std::thread::spawn(move || {
        let mut kept = Kept::default();
        stand_in::receive(listener, None, &d, &mut kept).map(|_| kept.0)
    });
    let opts = Options {
        name: "test".into(),
        max_height: 1080,
        engine: if gpu { video::Engine::Hardware } else { video::Engine::Software },
        priority: video::Priority::Battery,
        length: Some(Duration::from_secs(if off { 9 } else { 5 })),
        wait: Duration::from_secs(5),
    };
    let no_picture = AtomicBool::new(false);
    let over = AtomicBool::new(false);
    let report = std::thread::scope(|s| {
        if off {
            s.spawn(|| {
                let begun = std::time::Instant::now();
                while !over.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                    no_picture.store((3000..6000).contains(&begun.elapsed().as_millis()), Ordering::SeqCst);
                }
            });
        }
        let r = kagaz_core::private_share::card::Shown::new(Some(sharing.pictures(gpu)?), &no_picture, || sharing.pictures(gpu).ok())
            .and_then(|mut shown| mirror_at(at, &opts, &mut shown, &AtomicBool::new(false), |_| {}));
        over.store(true, Ordering::SeqCst);
        r
    });
    std::thread::sleep(Duration::from_millis(300));
    done.store(true, Ordering::SeqCst);
    let kept = tv.join().map_err(|_| "the stand-in failed")??;
    let report = report?;
    let mut decoder = openh264::decoder::Decoder::new().map_err(|e| e.to_string())?;
    // Runs of pictures with the slides, and without.
    let mut runs: Vec<(bool, usize)> = Vec::new();
    let (mut n, mut pink, mut blue, mut size) = (0, 0, 0, (0, 0));
    for data in &kept {
        for unit in openh264::nal_units(data) {
            let Ok(Some(y)) = decoder.decode(unit) else { continue };
            n += 1;
            size = y.dimensions();
            let mut rgb = vec![0u8; size.0 * size.1 * 3];
            y.write_rgb8(&mut rgb);
            let blue_before = blue;
            for p in rgb.chunks_exact(3) {
                pink += usize::from(p[0] > 180 && p[1] < 80 && p[2] > 180);
                blue += usize::from(p[0] < 60 && p[1] < 60 && p[2] > 180);
            }
            let slides = blue > blue_before;
            match runs.last_mut().filter(|r| r.0 == slides) {
                Some(r) => r.1 += 1,
                None => runs.push((slides, 1)),
            }
        }
    }
    Ok(format!("sent {} decoded {n} at {}x{} pink {pink} blue {blue}{}", report.frames, size.0, size.1, if off { format!(" runs {runs:?}") } else { String::new() }))
}

#[cfg(not(target_os = "linux"))]
fn main() {}

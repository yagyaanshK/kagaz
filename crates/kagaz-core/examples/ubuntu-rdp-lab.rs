//! Opt-in integration check against an isolated local GNOME RDP lab.
//! Never connects to a real user's desktop or records screen pixels.
use kagaz_core::remote::{Event, Input, Piece, Settings, SignIn, Trust, View};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::{Duration, Instant},
};

fn press(session: &kagaz_core::remote::Session) {
    for (key, code, down) in [
        ("Control", "ControlLeft", true),
        ("v", "KeyV", true),
        ("v", "KeyV", false),
        ("Control", "ControlLeft", false),
    ] {
        session.send(Input::Key {
            key: key.into(),
            code: code.into(),
            down,
        });
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args
        .next()
        .ok_or("Pass an isolated lab port and profile directory")?
        .parse()?;
    let root = PathBuf::from(args.next().ok_or("Missing isolated lab directory")?);
    let metadata: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("status.json"))?)?;
    if metadata["isolated_profile"] != true || metadata["port"].as_u64() != Some(port as u64) {
        return Err("Not an isolated GNOME lab".into());
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let session = kagaz_core::remote::rdp::open(
        address,
        &SignIn {
            user: Some("lab-user".into()),
            password: Some("synthetic-lab-password".into()),
        },
        &Settings {
            mute: std::env::var_os("KAGAZ_ISOLATED_RDP_SOUND").is_none(),
            ..Default::default()
        },
        &Trust::default(),
        Some(View {
            width: 800,
            height: 600,
            scale: 100,
            video: false,
        }),
        Duration::from_secs(15),
    )?;
    let wait = |seconds: u64| -> Result<(usize, bool), Box<dyn std::error::Error>> {
        let until = Instant::now() + Duration::from_secs(seconds);
        let mut pictures = 0;
        let mut clipboard = false;
        while Instant::now() < until {
            if session.screen.wait(Duration::from_millis(50)) {
                let update = session.screen.take();
                pictures += update
                    .pieces
                    .iter()
                    .filter(|p| matches!(p, Piece::Picture { .. } | Piece::Video(_)))
                    .count();
                for event in update.events {
                    match event {
                        Event::Ended(_) => return Err("GNOME closed the isolated test session".into()),
                        Event::Clipboard(text) => clipboard |= text == "GNOME clipboard fixture",
                        Event::Sending(kagaz_core::remote::Sending::Fetched { paths, .. }) => {
                            let ok = paths.len() == 1 && std::fs::read(&paths[0])? == b"GNOME file fixture";
                            std::fs::write(
                                root.join("server-files-result.json"),
                                serde_json::to_vec(&serde_json::json!({"ok":ok}))?,
                            )?;
                        }
                        _ => {}
                    }
                }
                session.screen.shown();
            }
        }
        Ok((pictures, clipboard))
    };
    let (pictures, _) = wait(3)?;
    if pictures == 0 || session.numbers.read().updates == 0 {
        return Err("GNOME sent no decoded screen updates; start the isolated PipeWire session manager".into());
    }
    println!("screen_updates=true");
    std::fs::write(root.join("phase"), "client-text")?;
    session.send(Input::ClipboardAsked("Kagaz clipboard fixture".into()));
    wait(1)?;
    press(&session);
    wait(2)?;
    println!(
        "input_and_clipboard_to_gnome={}",
        std::fs::read_to_string(root.join("client-text.json")).unwrap_or_else(|_| "{}".into())
    );
    std::fs::write(root.join("phase"), "server-text")?;
    println!("clipboard_from_gnome={}", wait(3)?.1);
    let documents = root.join("client-files/documents");
    std::fs::create_dir_all(documents.join("empty"))?;
    std::fs::create_dir_all(documents.join("notes"))?;
    std::fs::write(documents.join("notes/a.txt"), b"synthetic data")?;
    std::fs::write(root.join("phase"), "client-files")?;
    session.send(Input::Files(vec![documents]));
    wait(2)?;
    press(&session);
    wait(4)?;
    println!(
        "folders_to_gnome={}",
        std::fs::read_to_string(root.join("client-files.json")).unwrap_or_else(|_| "{}".into())
    );
    std::fs::write(root.join("phase"), "server-files")?;
    wait(2)?;
    session.send(Input::TheirFiles { big: false });
    wait(5)?;
    println!(
        "files_from_gnome={}",
        std::fs::read_to_string(root.join("server-files-result.json")).unwrap_or_else(|_| "{}".into())
    );
    session.send(Input::Resize {
        width: 1000,
        height: 700,
    });
    wait(3)?;
    println!(
        "dynamic_resize={}, actual_size={:?}, via={}",
        session.screen.size() == (1000, 700),
        session.screen.size(),
        session.numbers.via()
    );
    if std::env::var_os("KAGAZ_ISOLATED_RDP_SOUND").is_some() {
        std::fs::write(root.join("phase"), "audio")?;
        wait(6)?;
        println!("remote_audio_bytes={}", session.numbers.read().sound);
    }
    session.close();
    Ok(())
}

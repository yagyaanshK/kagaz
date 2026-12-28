//! Opt-in native-drag interoperability check against an isolated GNOME lab.
use kagaz_core::remote::{
    self,
    helper::{self, Command},
    Event, Input, Settings, SignIn, Trust, View,
};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::{Duration, Instant},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().ok_or("Missing isolated lab port")?.parse()?;
    let root = PathBuf::from(args.next().ok_or("Missing isolated lab profile")?);
    let token = args.next().ok_or("Missing single-use lab token")?;
    let metadata: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("status.json"))?)?;
    if metadata["isolated_profile"] != true || metadata["port"].as_u64() != Some(port as u64) {
        return Err("Not an isolated GNOME lab".into());
    }
    let session = remote::rdp::open(
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        &SignIn {
            user: Some("lab-user".into()),
            password: Some("synthetic-lab-password".into()),
        },
        &Settings {
            mute: true,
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
    let mut ready = None;
    let mut wait = |millis: u64| -> Result<(), Box<dyn std::error::Error>> {
        let end = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < end {
            if session.screen.wait(Duration::from_millis(20)) {
                for event in session.screen.take().events {
                    match event {
                        Event::Clipboard(text) => {
                            if let Some(r) = helper::Ready::parse(&text, &token) {
                                ready = Some(r)
                            }
                        }
                        Event::Ended(_) => return Err("Isolated GNOME session ended".into()),
                        _ => {}
                    }
                }
                session.screen.shown();
            }
        }
        Ok(())
    };
    // Launch the helper only after this isolated RDP seat is active.
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 0,
    });
    std::fs::write(root.join("launch-helper"), "ready")?;
    wait(2000)?;
    // The synthetic test presses the helper consent button with Enter.
    for down in [true, false] {
        session.send(Input::Key {
            key: "Enter".into(),
            code: "Enter".into(),
            down,
        });
    }
    wait(3000)?;
    println!("decoded_updates_before_helper={}", session.numbers.read().updates);
    let ready = ready
        .take()
        .ok_or("No session-helper announcement arrived through RDP")?;
    let mut client = helper::Client::connect(Ipv4Addr::LOCALHOST.into(), &ready, Duration::from_secs(3))?;
    println!("session_helper_authenticated=true");
    // Transfer the selected folder normally, then let GTK carry its received
    // RDP clipboard URIs as a native copy-only drag.
    let documents = root.join("client-files/documents");
    std::fs::create_dir_all(documents.join("empty"))?;
    std::fs::create_dir_all(documents.join("notes"))?;
    std::fs::write(documents.join("notes/a.txt"), b"synthetic data")?;
    session.send(Input::Files(vec![documents]));
    let wait = |millis: u64| {
        let end = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < end {
            session.screen.wait(Duration::from_millis(20));
            session.screen.take();
            session.screen.shown();
        }
    };
    wait(1000);
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 0,
    });
    wait(100);
    std::fs::write(root.join("phase"), "helper-drop")?;
    wait(800);
    let id = uuid::Uuid::new_v4().to_string();
    client.command(Command::PrepareDrag {
        id: id.clone(),
        screen: [800, 600],
    })?;
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if client.command(Command::DragStatus { id: id.clone() })?["count"]
            .as_u64()
            .unwrap_or(0)
            > 0
        {
            break;
        }
        if Instant::now() > end {
            return Err("No RDP clipboard URIs reached the native helper".into());
        }
        wait(100);
    }
    client.command(Command::StartDrag {
        id: id.clone(),
        names: vec!["Selected folder".into()],
        x: 400,
        y: 300,
    })?;
    wait(700);
    if std::env::var_os("KAGAZ_ISOLATED_RDP_LAB").is_some() {
        let (w, h, pixels) = session.screen.snapshot();
        let out = std::fs::File::create(root.join("drag-before.png"))?;
        let mut encoder = png::Encoder::new(out, u32::from(w), u32::from(h));
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 0,
    });
    wait(100);
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 1,
    });
    wait(150);
    for n in 0..12 {
        session.send(Input::Pointer {
            x: 400 + n * 4,
            y: 300 + n * 2,
            buttons: 1,
        });
        wait(80);
    }
    session.send(Input::Pointer {
        x: 444,
        y: 322,
        buttons: 0,
    });
    wait(1500);
    let result = client.command(Command::DragStatus { id: id.clone() })?;
    println!(
        "native_drag_finished={}, drop_effect={}, failure={}, files_supplied={}",
        result["done"], result["effect"], result["failure"], result["supplied"]
    );
    println!(
        "native_folder_drop={}",
        std::fs::read_to_string(root.join("helper-drop.json")).unwrap_or_else(|_| "{}".into())
    );
    let placed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("helper-drop.json")).unwrap_or_else(|_| "{}".into()))?;
    let success = result["done"] == true && result["effect"].as_i64().unwrap_or(0) > 0 && placed["ok"] == true;
    std::fs::write(root.join("phase"), "helper-source")?;
    wait(800);
    let receive = uuid::Uuid::new_v4().to_string();
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 0,
    });
    wait(80);
    session.send(Input::Pointer {
        x: 400,
        y: 300,
        buttons: 1,
    });
    wait(100);
    session.send(Input::Pointer {
        x: 400,
        y: 280,
        buttons: 1,
    });
    wait(200);
    client.command(Command::Receive {
        id: receive.clone(),
        rect: [300, 20, 200, 50],
        screen: [800, 600],
    })?;
    wait(600);
    for n in 0..26 {
        session.send(Input::Pointer {
            x: 400,
            y: 300 - n * 10,
            buttons: 1,
        });
        wait(50);
    }
    let end = Instant::now() + Duration::from_secs(3);
    let mut caught = false;
    while Instant::now() < end {
        if client.command(Command::ReceiveStatus { id: receive.clone() })?["count"] == 1 {
            caught = true;
            break;
        }
        wait(80);
    }
    println!("native_receive_caught={caught}");
    for down in [true, false] {
        session.send(Input::Key {
            key: "Escape".into(),
            code: "Escape".into(),
            down,
        });
    }
    session.send(Input::Pointer {
        x: 400,
        y: 50,
        buttons: 0,
    });
    wait(250);
    let mut fetched = false;
    if caught {
        client.command(Command::ReceiveCommit { id: receive })?;
        wait(500);
        session.send(Input::TheirFiles { big: false });
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            session.screen.wait(Duration::from_millis(30));
            let update = session.screen.take();
            session.screen.shown();
            for event in update.events {
                if let Event::Sending(remote::Sending::Fetched { paths, .. }) = event {
                    fetched = paths.len() == 1 && std::fs::read(&paths[0])? == b"GNOME file fixture";
                }
            }
            if fetched {
                break;
            }
        }
    }
    println!("native_receive_file_intact={fetched}");
    client.command(Command::Close)?;
    drop(client);
    wait(500);
    session.close();
    if !caught || !fetched {
        return Err("The native reverse drop was not completed".into());
    }
    if !success {
        return Err("The native folder drop was not completed".into());
    }
    Ok(())
}

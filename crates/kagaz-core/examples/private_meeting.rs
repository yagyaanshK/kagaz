//! Private sharing's microphone without the app, for tests/private-sound:
//! the chosen apps' sound and the voice, in Kagaz's microphone. On its
//! standard input: "rules {json}" ({"on": [[names]], "off": [[names]],
//! "others": bool}), "mute", "speak", "status", "end". Usage:
//! private_meeting RULES
#[cfg(target_os = "linux")]
fn main() {
    use kagaz_core::private_share::meeting::{available, Microphone};
    use kagaz_core::private_share::sound::Rules;
    use std::io::BufRead;

    let rules = |text: &str| -> Rules {
        let v: serde_json::Value = serde_json::from_str(text).expect("rules");
        let list = |k: &str| serde_json::from_value(v[k].clone()).unwrap_or_default();
        Rules { on: list("on"), off: list("off"), others: v["others"] == true }
    };
    assert!(available(), "PipeWire 1.0 or later, with its tools");
    let mic = Microphone::start(rules(&std::env::args().nth(1).unwrap()), false, || {}).expect("microphone");
    println!("on");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("rules", r) => mic.set(rules(r)),
            ("mute", _) => mic.mute(true),
            ("speak", _) => mic.mute(false),
            ("status", _) => {}
            _ => break,
        }
        println!("{}", serde_json::to_string(&mic.status()).unwrap());
    }
    drop(mic);
    println!("off");
}

#[cfg(not(target_os = "linux"))]
fn main() {}

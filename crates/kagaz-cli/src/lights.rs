//! `kagaz lights` and `kagaz light`: smart lights from the command line.

use anyhow::{anyhow, bail, Result};
use kagaz_core::accounts::Accounts;
use kagaz_core::lights::store::Keys;
use kagaz_core::lights::sync;
use kagaz_core::lights::wipro::{self, AppIdentity, Session};
use kagaz_core::lights::wipro_sidecar::SidecarSigner;
use kagaz_core::lights::{self, Colour, Command, Lights, Mode, State, Talk};
use std::io::Write as _;
use std::time::Duration;

fn words(s: &State) -> String {
    if !s.on {
        return "off".into();
    }
    let look = match (s.mode, s.colour, s.cool) {
        (Mode::Colour, Some(c), _) => format!("colour {} at {}%", c.hue, c.strength),
        (Mode::Scene, ..) => "a scene".into(),
        (_, _, Some(cool)) => format!("white, {cool}% cool"),
        _ => "on".into(),
    };
    s.brightness.map_or(look.clone(), |b| format!("{look}, brightness {b}%"))
}

pub fn list(seconds: f32) -> Result<()> {
    let heard = lights::scan(Duration::from_secs_f32(seconds.clamp(1.0, 60.0)))?;
    let list = Lights::update(&Lights::default_path(), |l| {
        l.note_found(&heard);
        Ok(())
    })?;
    for l in &list.lights {
        let here = if heard.iter().any(|f| f.id == l.id) { "" } else { ", not heard now" };
        let state = l.last_state.as_ref().map_or("not read yet".into(), words);
        println!("{}{}: {state}{here}", l.name, if l.room.is_empty() { String::new() } else { format!(" ({})", l.room) });
    }
    let new: Vec<_> = heard.iter().filter(|f| list.find(&f.id).is_none()).collect();
    for f in &new {
        println!("Found, not connected yet: {} at {} (version {})", f.id, f.address, f.version);
    }
    if list.lights.is_empty() && new.is_empty() {
        println!("No lights found. Are they switched on at the wall, and on this Wi-Fi?");
    }
    Ok(())
}

/// "on", "off", "40%", "warm", "cool", "daylight", or a colour's name.
fn command(word: &str) -> Result<Command> {
    let colour = |hue| Command::Colour(Colour { hue, strength: 100 });
    Ok(match word.to_lowercase().as_str() {
        "on" => Command::Power(true),
        "off" => Command::Power(false),
        "warm" => Command::Cool(0),
        "soft" => Command::Cool(35),
        "cool" => Command::Cool(70),
        "daylight" => Command::Cool(100),
        "red" => colour(0),
        "orange" => colour(28),
        "yellow" => colour(50),
        "green" => colour(120),
        "cyan" => colour(175),
        "blue" => colour(215),
        "purple" => colour(265),
        "pink" => colour(315),
        w => match w.strip_suffix('%').unwrap_or(w).parse::<u8>() {
            Ok(p @ 1..=100) => Command::Brightness(p),
            _ => bail!("not something to tell a light: {word}. Say on, off, 1% to 100%, warm, soft, cool, daylight, or a colour"),
        },
    })
}

pub fn light(name: &str, to: &[String], bluetooth: bool) -> Result<()> {
    let orders = to.iter().map(|w| command(w)).collect::<Result<Vec<_>>>()?;
    let at = Lights::default_path();
    let list = Lights::load(&at)?;
    let l = list.lights.iter().find(|l| l.name.eq_ignore_ascii_case(name) || l.id == name).ok_or_else(|| anyhow!("no light called \"{name}\"; `kagaz lights` lists them"))?;
    let key = Keys::load(&Keys::default_path())?.get(&l.id).ok_or_else(|| anyhow!("{} is not connected yet: connect your lights in the Kagaz window", l.name))?;
    let apply = |mut send: Box<dyn FnMut(&Command) -> Result<State>>| -> Result<State> {
        let mut now = send(&Command::Read)?;
        for o in &orders {
            now = send(o)?;
        }
        Ok(now)
    };
    let now = if bluetooth {
        let key = std::str::from_utf8(&key).map_err(|_| anyhow!("{}'s key cannot be used over Bluetooth", l.name))?;
        let mut talk = lights::ble::BleTalk::open(&l.uuid, &l.id, key, 10.0)?;
        apply(Box::new(move |c| talk.send(c).map_err(Into::into)))?
    } else {
        let mut talk = Talk::open(l, &key)?;
        apply(Box::new(move |c| talk.send(c).map_err(Into::into)))?
    };
    Lights::update(&at, |x| {
        x.note_state(&l.id, &now);
        Ok(())
    })?;
    println!("{}: {}", l.name, words(&now));
    Ok(())
}

/// Signs in to a Wipro / Smart Life account and syncs its lights' keys, so
/// that from then on Kagaz drives them on the home network. Re-running it
/// picks up lights added to the account since: new ones are added, and every
/// light's key is refreshed (a re-paired bulb's key changes), while lights the
/// user has already named or placed in a room keep those. The password is read
/// without echoing and is not stored by the command line (the app remembers it
/// in the system vault so its sync can run on its own).
pub fn login(email: &str, country: &str, room: &str) -> Result<()> {
    let password = read_password(&format!("Password for {email}: "))?;
    if password.is_empty() {
        bail!("no password given");
    }

    println!("Signing in…");
    let signer = SidecarSigner::spawn().map_err(|e| anyhow!("{e}"))?;
    let identity = AppIdentity::load().map_err(|e| anyhow!("{e}"))?;
    let mut session = Session::start(&signer, &wipro::send, identity).map_err(|e| anyhow!("{e}"))?;
    session.login_email(country, email, &password).map_err(|e| anyhow!("{e}"))?;

    let haul = session.lights().map_err(|e| anyhow!("{e}"))?;
    if haul.lights.is_empty() {
        println!("Signed in, but the account has no Wi-Fi lights Kagaz can add{}.", if haul.others > 0 { format!(" ({} other device(s))", haul.others) } else { String::new() });
        return Ok(());
    }

    // Marked with the account only if the app has it: the command line does
    // not stay signed in, so on its own it adds no account to the list.
    let id = kagaz_core::accounts::id("wipro", email);
    let listed = Accounts::load(&Lights::accounts_path())?.find(&id).is_some();
    let report = sync::absorb(&haul, room, if listed { &id } else { "" })?;
    if !report.added.is_empty() {
        println!("Added {} light(s):", report.added.len());
        for name in &report.added {
            println!("  {name}");
        }
    }
    if !report.updated.is_empty() {
        println!("Up to date: {} light(s) already connected.", report.updated.len());
    }
    println!("Run `kagaz lights` to find them on the network.");
    Ok(())
}

/// Reads a line from the terminal without showing it (for a password). On a
/// terminal the echo is turned off and back on; from a pipe it just reads.
fn read_password(prompt: &str) -> Result<String> {
    use std::io::BufRead as _;
    print!("{prompt}");
    std::io::stdout().flush().ok();
    let restore = echo_off();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    if restore.is_some() {
        println!();
    }
    restore_echo(restore);
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

#[cfg(unix)]
fn echo_off() -> Option<libc::termios> {
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::isatty(0) != 1 || libc::tcgetattr(0, &mut t) != 0 {
            return None;
        }
        let original = t;
        t.c_lflag &= !libc::ECHO;
        (libc::tcsetattr(0, libc::TCSANOW, &t) == 0).then_some(original)
    }
}

#[cfg(unix)]
fn restore_echo(original: Option<libc::termios>) {
    if let Some(t) = original {
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &t);
        }
    }
}

#[cfg(not(unix))]
fn echo_off() -> Option<()> {
    None
}
#[cfg(not(unix))]
fn restore_echo(_: Option<()>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_orders() {
        assert_eq!(command("On").unwrap(), Command::Power(true));
        assert_eq!(command("40%").unwrap(), Command::Brightness(40));
        assert_eq!(command("7").unwrap(), Command::Brightness(7));
        assert_eq!(command("blue").unwrap(), Command::Colour(Colour { hue: 215, strength: 100 }));
        assert!(command("0%").is_err() && command("101").is_err() && command("loud").is_err());
    }
}

//! `kagaz lights` and `kagaz light`: smart lights from the command line.

use anyhow::{anyhow, bail, Result};
use kagaz_core::lights::store::Keys;
use kagaz_core::lights::{self, Colour, Command, Lights, Mode, State, Talk};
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

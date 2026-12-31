//! Setting up a new light (or one that was reset) in an account the person
//! is signed in to, as the lights' own app does:
//!
//! 1. the account's server gives a setup code, good for some minutes;
//! 2. the blinking light is told the Wi-Fi and that code (`air`);
//! 3. it joins the Wi-Fi, shows the server the code, and is then the
//!    account's;
//! 4. meanwhile the server is asked every two seconds who came.
//!
//! From there it is like any light of the account: its key comes with the
//! account's list (`Session::lights`).

pub mod air;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The Wi-Fi a new light is to join.
pub struct Wifi {
    pub name: String,
    pub password: String,
}

impl Wifi {
    /// What a light could not be told, before anything is asked for.
    pub fn check(&self) -> Result<(), &'static str> {
        match (self.name.len(), self.password.len()) {
            (0, _) => Err("Type the name of your Wi-Fi."),
            (33.., _) => Err("That Wi-Fi name is too long: a name has at most 32 letters."),
            (_, 1..=7) => Err("A Wi-Fi password has at least 8 characters."),
            (_, 65..) => Err("That Wi-Fi password is too long for a light."),
            _ => Ok(()),
        }
    }
}

/// A setup code from the account's server.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    /// Where the account lives, two letters.
    pub region: String,
    pub token: String,
    pub secret: String,
}

impl Code {
    fn says(&self) -> String {
        format!("{}{}{}", self.region, self.token, self.secret)
    }
}

/// Who came with a setup code, as the server has it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Arrived {
    /// The ids of lights now in the account.
    pub joined: Vec<String>,
    /// Why others were turned away.
    pub refused: Vec<String>,
}

/// How a setup came out, when nothing broke.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Joined(Vec<String>),
    /// A light came, and the server did not take it: why.
    Refused(String),
    /// None came in time.
    Nobody,
    /// The person stopped it.
    Stopped,
}

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// As long as the lights' own app waits, and a little.
const LOOKS: usize = 60;
/// Looks that may fail in a row: the internet can drop for a moment.
const MISSES: usize = 5;

/// Calls the light with `send` (until told it is done) while asking
/// `arrived` who came. `pause` waits between looks.
pub fn run(
    wifi: &Wifi,
    code: &Code,
    send: &(dyn Fn(&air::Message, &dyn Fn() -> bool) -> Result<(), String> + Sync),
    arrived: &dyn Fn() -> Result<Arrived, String>,
    stop: &AtomicBool,
    pause: &dyn Fn(Duration),
) -> Result<Outcome, String> {
    wifi.check()?;
    let message = air::message(&wifi.name, &wifi.password, &code.says());
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        let calling = s.spawn(|| send(&message, &|| over.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed)));
        let out = watch(arrived, stop, pause, &|| calling.is_finished());
        over.store(true, Ordering::Relaxed);
        // If the calling itself failed, that is the reason nobody came.
        let called = calling.join().map_err(|_| "Calling the light broke off.".to_string())?;
        match out {
            Ok(Outcome::Nobody) => called.map(|_| Outcome::Nobody),
            out => out,
        }
    })
}

fn watch(arrived: &dyn Fn() -> Result<Arrived, String>, stop: &AtomicBool, pause: &dyn Fn(Duration), quiet: &dyn Fn() -> bool) -> Result<Outcome, String> {
    let mut misses = 0;
    for _ in 0..LOOKS {
        pause(LOOK_EVERY);
        if stop.load(Ordering::Relaxed) {
            return Ok(Outcome::Stopped);
        }
        match arrived() {
            Ok(a) if !a.joined.is_empty() => return Ok(Outcome::Joined(a.joined)),
            Ok(a) if !a.refused.is_empty() => return Ok(Outcome::Refused(a.refused.join(" "))),
            Ok(_) => misses = 0,
            Err(e) => {
                misses += 1;
                if misses == MISSES {
                    return Err(e);
                }
            }
        }
        if quiet() {
            break;
        }
    }
    Ok(Outcome::Nobody)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;

    fn wifi() -> Wifi {
        Wifi { name: "Example Net".into(), password: "correct horse".into() }
    }
    fn code() -> Code {
        Code { region: "EU".into(), token: "AbCd1234".into(), secret: "wXyZ".into() }
    }
    /// Sends nothing, until it is over.
    fn hum(_: &air::Message, done: &dyn Fn() -> bool) -> Result<(), String> {
        while !done() {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
    fn answers(list: Vec<Result<Arrived, String>>) -> impl Fn() -> Result<Arrived, String> {
        let list = RefCell::new(list.into_iter());
        move || list.borrow_mut().next().unwrap_or(Ok(Arrived::default()))
    }
    fn came(id: &str) -> Result<Arrived, String> {
        Ok(Arrived { joined: vec![id.into()], ..Default::default() })
    }

    #[test]
    fn a_light_that_hears_the_wifi_and_the_code_comes() {
        let told = Mutex::new(None);
        // The light: it needs the message whole, then shows up.
        let send = |m: &air::Message, done: &dyn Fn() -> bool| {
            *told.lock().unwrap() = air::tests::heard_lengths(&m.body);
            hum(m, done)
        };
        let arrived = || match &*told.lock().unwrap() {
            Some((_, _, code)) if code == "EUAbCd1234wXyZ" => came("light-1"),
            _ => Ok(Arrived::default()),
        };
        let out = run(&wifi(), &code(), &send, &arrived, &AtomicBool::new(false), &|_| std::thread::sleep(Duration::from_millis(2)));
        assert_eq!(out, Ok(Outcome::Joined(vec!["light-1".into()])));
        assert_eq!(*told.lock().unwrap(), Some(("Example Net".into(), "correct horse".into(), "EUAbCd1234wXyZ".into())));
    }

    #[test]
    fn a_moment_without_internet_does_not_end_it() {
        let go = |list| run(&wifi(), &code(), &hum, &answers(list), &AtomicBool::new(false), &|_| {});
        let miss = || Err("no internet".to_string());
        assert_eq!(go(vec![miss(), miss(), Ok(Arrived::default()), miss(), came("a")]), Ok(Outcome::Joined(vec!["a".into()])));
        assert_eq!(go((0..5).map(|_| miss()).collect()), Err("no internet".into()));
    }

    #[test]
    fn it_says_why_no_light_came() {
        let never = AtomicBool::new(false);
        assert_eq!(run(&wifi(), &code(), &hum, &answers(vec![]), &never, &|_| {}), Ok(Outcome::Nobody));
        let refused = vec![Ok(Arrived { refused: vec!["It is in another account.".into()], ..Default::default() })];
        assert_eq!(run(&wifi(), &code(), &hum, &answers(refused), &never, &|_| {}), Ok(Outcome::Refused("It is in another account.".into())));
        // Calling did not work at all: that, at once, and not two minutes on.
        let broken = |_: &air::Message, _: &dyn Fn() -> bool| Err("no network".to_string());
        let looks = RefCell::new(0);
        let none = || {
            *looks.borrow_mut() += 1;
            Ok(Arrived::default())
        };
        assert_eq!(run(&wifi(), &code(), &broken, &none, &never, &|_| std::thread::sleep(Duration::from_millis(5))), Err("no network".into()));
        assert!(*looks.borrow() < LOOKS);
        assert_eq!(run(&wifi(), &code(), &hum, &answers(vec![]), &AtomicBool::new(true), &|_| {}), Ok(Outcome::Stopped));
    }

    #[test]
    fn a_wifi_a_light_cannot_be_told_is_turned_down_first() {
        let check = |n: &str, p: &str| Wifi { name: n.into(), password: p.into() }.check();
        assert!(check("", "correct horse").is_err());
        assert!(check(&"n".repeat(33), "correct horse").is_err());
        assert!(check("Example Net", "short").is_err());
        assert!(check("Example Net", &"p".repeat(65)).is_err());
        assert!(check("Example Net", "").is_ok(), "an open Wi-Fi");
        assert!(check("Example Net", &"p".repeat(64)).is_ok());
    }
}

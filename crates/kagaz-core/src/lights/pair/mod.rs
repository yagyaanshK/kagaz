//! Onboarding a brand‑new Wipro/Tuya bulb into the account the user is already
//! signed into. This file is the *orchestration* only — the shape of the flow,
//! which is the same whichever way the bulb is reached:
//!
//!   1. ask the cloud for a short‑lived pairing token, tied to the account
//!      (and a home) — [`Token`];
//!   2. hand the bulb the Wi‑Fi credentials and that token over the LAN, by
//!      [`Method::Ap`] (its own Wi‑Fi) and/or [`Method::Ez`] (a broadcast);
//!   3. wait while the bulb joins Wi‑Fi and activates against the cloud;
//!   4. poll the cloud until the bulb (or bulbs) shows up with its `localKey`.
//!
//! The pieces that talk to the cloud (steps 1 and 4) and to the bulb (step 2)
//! are passed in as closures, the way the rest of `lights` injects its I/O
//! (see `wipro::Session`'s `send` and `connect`'s `Fetch`). That keeps this
//! flow testable on its own, and lets the real cloud calls — whose exact API
//! names still have to be captured — and the real LAN provisioning land in
//! their own files (`token`, `active`, `ap`, `ez`) without touching this one.
//!
//! The result is a [`Haul`], so a successful run feeds straight into
//! [`sync::absorb`](super::sync::absorb): the new bulb is added to the store,
//! its key saved, any name/room the user already set left alone — the same
//! reconcile the account sync uses.

use super::connect::{Haul, Known};
use std::time::Duration;

/// How the bulb is told the Wi‑Fi and the token.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// The bulb offers its own open Wi‑Fi (`SmartLife‑XXXX`, slow blink); we
    /// join it and POST the config to its on‑board server.
    Ap,
    /// SmartConfig (fast blink): the config is encoded into the lengths of
    /// broadcast packets the bulb reads off the air.
    Ez,
    /// Try AP then EZ with the same credentials — Tuya's "match the app".
    Both,
}

/// A pairing token from the cloud. `region + token + secret` is what the bulb
/// needs during provisioning; the whole thing is tied to the signed‑in account
/// and lives about ten minutes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub token: String,
    pub secret: String,
    pub region: String,
}

/// What a pairing run needs from the user.
pub struct Plan {
    pub ssid: String,
    pub password: String,
    pub method: Method,
    /// How long to keep waiting for the bulb to come online.
    pub wait: Duration,
    /// How often to ask the cloud whether it has, while waiting.
    pub poll_every: Duration,
}

impl Plan {
    /// Sensible defaults: wait two minutes, ask every two seconds (the token
    /// itself is good for about ten).
    pub fn new(ssid: impl Into<String>, password: impl Into<String>, method: Method) -> Plan {
        Plan { ssid: ssid.into(), password: password.into(), method, wait: Duration::from_secs(120), poll_every: Duration::from_secs(2) }
    }
}

/// A step a caller can show while a run is in progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The cloud gave us a pairing token.
    GotToken,
    /// Telling the bulb, this way.
    Provisioning(Method),
    /// Provisioned; waiting for the bulb to activate.
    Waiting,
    /// This many new bulbs have come online.
    Found(usize),
    /// The wait ran out with nothing new.
    TimedOut,
}

/// Run a pairing, start to finish.
///
/// - `get_token` asks the cloud for the pairing token (the real one goes
///   through `Session`; unknown API name — a capture target).
/// - `provision` hands one method's config to the bulb over the LAN.
/// - `poll` asks the cloud which bulbs have activated against the token so far
///   (empty while none have); a non‑empty answer ends the wait.
/// - `report` is called at each [`Step`]; pass `|_| {}` to ignore it.
/// - `sleep` waits between polls (real time in the app, a no‑op in tests).
///
/// Returns the new bulbs as a [`Haul`] ready for [`sync::absorb`](super::sync::absorb).
pub fn run(
    plan: &Plan,
    get_token: impl FnOnce() -> Result<Token, String>,
    provision: impl Fn(Method, &Token) -> Result<(), String>,
    poll: impl Fn(&Token) -> Result<Vec<Known>, String>,
    mut report: impl FnMut(Step),
    sleep: impl Fn(Duration),
) -> Result<Haul, String> {
    if plan.ssid.trim().is_empty() {
        return Err("a Wi‑Fi name is needed to set up a bulb".into());
    }
    if plan.poll_every.is_zero() {
        return Err("the poll interval must be more than zero".into());
    }

    let token = get_token()?;
    report(Step::GotToken);

    provision_all(plan.method, &token, &provision)?;
    report(Step::Waiting);

    // Count attempts rather than watch the clock, so the loop is the same in
    // the app and in a test with a no‑op sleep.
    let attempts = (plan.wait.as_millis() / plan.poll_every.as_millis()).max(1);
    for i in 0..attempts {
        let found = poll(&token)?;
        if !found.is_empty() {
            report(Step::Found(found.len()));
            return Ok(Haul { lights: found, others: 0 });
        }
        if i + 1 < attempts {
            sleep(plan.poll_every);
        }
    }
    report(Step::TimedOut);
    Err("the bulb did not come online in time — check it is in pairing mode and the Wi‑Fi password is right".into())
}

/// Provision by the chosen method(s). `Both` tries AP then EZ and only fails
/// if neither could be delivered.
fn provision_all(method: Method, token: &Token, provision: &impl Fn(Method, &Token) -> Result<(), String>) -> Result<(), String> {
    match method {
        Method::Ap => provision(Method::Ap, token),
        Method::Ez => provision(Method::Ez, token),
        Method::Both => {
            let ap = provision(Method::Ap, token);
            let ez = provision(Method::Ez, token);
            match (ap, ez) {
                (Err(a), Err(e)) => Err(format!("neither way of reaching the bulb worked (over its own Wi‑Fi: {a}; over the air: {e})")),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn token() -> Token {
        Token { token: "0123abcd".into(), secret: "0101".into(), region: "AY".into() }
    }
    fn a_bulb(id: &str) -> Known {
        Known { id: id.into(), name: "New bulb".into(), room: String::new(), key: "0123456789abcdef".into(), uuid: String::new() }
    }

    #[test]
    fn comes_online_after_a_few_polls() {
        let plan = Plan { poll_every: Duration::from_millis(10), wait: Duration::from_millis(1000), ..Plan::new("MyWifi", "pw", Method::Ap) };
        let tries = Cell::new(0);
        let steps = std::cell::RefCell::new(vec![]);
        let haul = run(
            &plan,
            || Ok(token()),
            |_m, _t| Ok(()),
            |_t| {
                let n = tries.get();
                tries.set(n + 1);
                Ok(if n >= 3 { vec![a_bulb("dev1")] } else { vec![] })
            },
            |s| steps.borrow_mut().push(s),
            |_| {},
        )
        .unwrap();
        assert_eq!(haul.lights.len(), 1);
        assert_eq!(haul.lights[0].id, "dev1");
        assert_eq!(tries.get(), 4); // empty, empty, empty, then found
        assert_eq!(*steps.borrow(), vec![Step::GotToken, Step::Waiting, Step::Found(1)]);
    }

    #[test]
    fn times_out_when_nothing_activates() {
        let plan = Plan { poll_every: Duration::from_millis(10), wait: Duration::from_millis(50), ..Plan::new("MyWifi", "pw", Method::Ez) };
        let Err(err) = run(&plan, || Ok(token()), |_m, _t| Ok(()), |_t| Ok(vec![]), |_| {}, |_| {}) else { panic!("should have timed out") };
        assert!(err.contains("did not come online"), "got: {err}");
    }

    #[test]
    fn both_needs_only_one_way_to_deliver() {
        let plan = Plan { poll_every: Duration::from_millis(10), wait: Duration::from_millis(30), ..Plan::new("MyWifi", "pw", Method::Both) };
        // AP delivery fails, EZ succeeds — the run should still proceed to poll.
        let out = run(
            &plan,
            || Ok(token()),
            |m, _t| if m == Method::Ap { Err("no SoftAP".into()) } else { Ok(()) },
            |_t| Ok(vec![a_bulb("dev2")]),
            |_| {},
            |_| {},
        )
        .unwrap();
        assert_eq!(out.lights[0].id, "dev2");
    }

    #[test]
    fn both_fails_only_when_neither_delivers() {
        let plan = Plan::new("MyWifi", "pw", Method::Both);
        let Err(err) = run(&plan, || Ok(token()), |_m, _t| Err("down".into()), |_t| Ok(vec![]), |_| {}, |_| {}) else { panic!("should fail when neither delivers") };
        assert!(err.contains("neither way"), "got: {err}");
    }

    #[test]
    fn a_missing_wifi_name_is_refused_before_any_cloud_call() {
        let plan = Plan::new("  ", "pw", Method::Ap);
        let called = Cell::new(false);
        let Err(err) = run(&plan, || { called.set(true); Ok(token()) }, |_m, _t| Ok(()), |_t| Ok(vec![]), |_| {}, |_| {}) else { panic!("should refuse an empty Wi‑Fi name") };
        assert!(err.contains("Wi‑Fi name"));
        assert!(!called.get(), "must not ask the cloud for a token without a network");
    }
}

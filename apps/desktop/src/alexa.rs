//! Desktop AlexaPy process and OS-vault session storage. Secrets travel only
//! over anonymous pipes. No token, cookie, or password is sent to the webview.

use kagaz_core::accounts::Account;
use kagaz_core::lights::{Command, Mode, State};
use serde::Deserialize;

pub const BRAND: &str = "alexa";

#[derive(Deserialize)]
pub struct Light {
    pub entity: String,
    pub name: String,
    pub state: CloudState,
}

#[derive(Default, Deserialize)]
pub struct CloudState {
    power: Option<String>,
    brightness: Option<f64>,
}

impl CloudState {
    pub fn state(&self) -> Result<State, String> {
        let on = match self.power.as_deref() {
            Some("ON") => true,
            Some("OFF") => false,
            _ => return Err("Alexa has not returned this light's current state. Try again.".into()),
        };
        let brightness = self.brightness.filter(|v| v.is_finite() && (0.0..=100.0).contains(v)).map(|v| v.round().clamp(1.0, 100.0) as u8);
        Ok(State { on, mode: Mode::White, brightness, cool: None, colour: None, scene: None })
    }
}

/// An Alexa routine in words: what it waits for and what it does.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Routine {
    pub name: String,
    pub on: bool,
    /// What one says to start it, and what else does.
    pub says: Vec<String>,
    pub starts: Vec<String>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Step {
    pub what: String,
    /// It is about something in the home, not music or talk.
    pub home: bool,
    pub who: Vec<String>,
    pub does: Vec<String>,
}

/// Separate namespaces avoid collisions with LAN IDs and other accounts.
pub fn light_id(account: &str, entity: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    format!("alexa:{}:{}", URL_SAFE_NO_PAD.encode(account), URL_SAFE_NO_PAD.encode(entity))
}

fn entity(account: &str, id: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let prefix = format!("alexa:{}:", URL_SAFE_NO_PAD.encode(account));
    let raw = id.strip_prefix(&prefix).ok_or("This light does not belong to that Alexa account.")?;
    String::from_utf8(URL_SAFE_NO_PAD.decode(raw).map_err(|_| "Invalid Alexa light.")?).map_err(|_| "Invalid Alexa light.".into())
}

fn action(command: &Command) -> Result<serde_json::Value, String> {
    use serde_json::json;
    Ok(match command {
        Command::Read => json!({"action":"read"}),
        Command::Power(on) => json!({"action":if *on {"on"} else {"off"}}),
        Command::Brightness(value) if (1..=100).contains(value) => json!({"action":"brightness","brightness":value}),
        _ => return Err("This Alexa connection supports on/off and brightness. Colour, Daylight and light shows need a local light connection.".into()),
    })
}

#[cfg(target_os = "linux")]
mod desktop {
    use super::*;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, Command as Process, Stdio};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use std::time::Duration;

    const STORE: &str = "Unlock your system's credential store and try again. Kagaz has not saved this Alexa session.";
    const BROKEN: &str = "The Alexa helper stopped responding. Connect with Alexa again.";
    const LIMIT: u64 = 2 * 1024 * 1024;

    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("app.kagaz.alexa", account).map_err(|_| STORE.into())
    }

    struct Helper {
        child: Child,
        input: ChildStdin,
        output: mpsc::Receiver<Result<Value, ()>>,
        profile: PathBuf,
        account: String,
        saved: Option<String>,
    }

    impl Helper {
        fn spawn(account: &str) -> Result<Self, String> {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            let profile = std::env::temp_dir().join(format!("kagaz-alexa-{}", uuid::Uuid::new_v4()));
            std::fs::DirBuilder::new().mode(0o700).create(&profile).map_err(|_| "Could not create the private Alexa runtime folder.")?;
            let spawned = (|| {
                // A developer may supply a Python environment; distributed
                // builds carry a frozen helper and require no Python install.
                let mut process = if let Some(python) = std::env::var_os("KAGAZ_ALEXA_PYTHON") {
                    let script = profile.join("helper.py");
                    let shared = profile.join("lights_alexa.py");
                    for (path, bytes) in [(script.clone(), include_bytes!("../../../scripts/lights-alexa-helper.py").as_slice()), (shared, include_bytes!("../../../scripts/lights_alexa.py").as_slice())] {
                        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|_| "Could not prepare the Alexa helper.")?;
                        f.write_all(bytes).map_err(|_| "Could not prepare the Alexa helper.")?;
                    }
                    let mut p = Process::new(python);
                    p.arg(script);
                    p
                } else {
                    #[cfg(alexa_helper)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let exe = profile.join("alexa-helper");
                        let bytes = include_bytes!(env!("KAGAZ_ALEXA_HELPER_FILE"));
                        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o700).open(&exe).map_err(|_| "Could not prepare the Alexa helper.")?;
                        f.write_all(bytes).map_err(|_| "Could not prepare the Alexa helper.")?;
                        f.set_permissions(std::fs::Permissions::from_mode(0o700)).map_err(|_| "Could not prepare the Alexa helper.")?;
                        drop(f);
                        Process::new(exe)
                    }
                    #[cfg(not(alexa_helper))]
                    return Err("This build does not include Alexa support. Use the Ubuntu build with the Alexa helper.".to_string());
                };
                use std::os::unix::process::CommandExt;
                let parent = std::process::id();
                unsafe {
                    process.pre_exec(move || {
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        if libc::getppid() as u32 != parent {
                            return Err(std::io::Error::other("Kagaz closed before the helper started"));
                        }
                        Ok(())
                    });
                }
                let mut child = process.process_group(0).args(["--profile"]).arg(&profile).env("PYTHONDONTWRITEBYTECODE", "1").env("TMPDIR", &profile)
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| "Could not start the Alexa helper.")?;
                let input = child.stdin.take().ok_or("Could not open the private Alexa pipe.")?;
                let output = child.stdout.take().ok_or("Could not open the private Alexa pipe.")?;
                let (tx, rx) = mpsc::sync_channel(1);
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut reader = BufReader::new(output);
                    loop {
                        let mut line = String::new();
                        let got = reader.by_ref().take(LIMIT + 1).read_line(&mut line);
                        if matches!(got, Ok(0)) { break; }
                        let value = match got {
                            Ok(n) if n as u64 <= LIMIT && line.ends_with('\n') => serde_json::from_str(&line).map_err(|_| ()),
                            _ => Err(()),
                        };
                        let failed = value.is_err();
                        if tx.send(value).is_err() || failed { break; }
                    }
                });
                let mut helper = Self { child, input, output: rx, profile: profile.clone(), account: account.into(), saved: None };
                let hello = helper.receive()?;
                if hello.get("ready") != Some(&Value::Bool(true)) || hello.get("protocol").and_then(Value::as_u64) != Some(1) {
                    return Err(BROKEN.into());
                }
                Ok(helper)
            })();
            if spawned.is_err() { let _ = std::fs::remove_dir_all(&profile); }
            spawned
        }

        fn receive(&mut self) -> Result<Value, String> {
            self.output.recv_timeout(Duration::from_secs(110)).map_err(|_| BROKEN.to_string())?.map_err(|_| BROKEN.into())
        }

        fn request(&mut self, data: Value) -> Result<Value, String> {
            if self.child.try_wait().map_err(|_| BROKEN)?.is_some() { return Err(BROKEN.into()); }
            let written = serde_json::to_writer(&mut self.input, &data).is_ok()
                && self.input.write_all(b"\n").is_ok() && self.input.flush().is_ok();
            if !written { return Err(BROKEN.into()); }
            let mut reply = match self.receive() {
                Ok(value) => value,
                Err(e) => {
                    unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL); }
                    return Err(e);
                }
            };
            // Always remove secrets before any caller builds a view.
            // An API error can follow a successful token refresh: preserve
            // that refreshed session even when the device read itself failed.
            let secret = reply.as_object_mut().and_then(|v| v.remove("secret"));
            if let Some(Value::String(secret)) = secret {
                if self.saved.as_deref() != Some(&secret) {
                    entry(&self.account)?.set_password(&secret).map_err(|_| STORE)?;
                    self.saved = Some(secret);
                }
            }
            if reply.get("ok") != Some(&Value::Bool(true)) {
                // The helper emits only fixed, sanitized messages; never
                // forward a library exception or its raw response payload.
                return Err(reply.get("message").and_then(Value::as_str).unwrap_or(BROKEN).to_string());
            }
            Ok(reply)
        }

    }

    impl Drop for Helper {
        fn drop(&mut self) {
            // Let a frozen helper's bootloader clean its runtime extraction.
            // On a hung request, kill the whole group, including its child.
            let _ = self.input.write_all(b"{\"op\":\"close\"}\n");
            let _ = self.input.flush();
            let finished = |child: &mut Child| child.try_wait().ok().flatten().is_some();
            for _ in 0..20 {
                if finished(&mut self.child) { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
            if !finished(&mut self.child) {
                unsafe { libc::kill(-(self.child.id() as i32), libc::SIGTERM); }
                for _ in 0..10 {
                    if finished(&mut self.child) { break; }
                    std::thread::sleep(Duration::from_millis(50));
                }
                unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL); }
            }
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.profile);
        }
    }

    type Slot = Arc<Mutex<Helper>>;
    struct Pending { turn: String, account: Account, helper: Slot }
    #[derive(Default)]
    struct Pool { pending: Option<Pending>, sessions: HashMap<String, Slot> }
    static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
    fn pool() -> &'static Mutex<Pool> { POOL.get_or_init(|| Mutex::new(Pool::default())) }

    fn session(account: &Account) -> Result<Slot, String> {
        let mut pool = pool().lock().map_err(|_| BROKEN)?;
        if let Some(slot) = pool.sessions.get(&account.id()) { return Ok(slot.clone()); }
        let secret = entry(&account.id())?.get_password().map_err(|e| match e {
            keyring::Error::NoEntry => "Connect with Alexa to restore this account.".to_string(),
            _ => STORE.to_string(),
        })?;
        let mut helper = Helper::spawn(&account.id())?;
        helper.request(json!({"op":"restore", "secret":secret}))?;
        let helper = Arc::new(Mutex::new(helper));
        pool.sessions.insert(account.id(), helper.clone());
        Ok(helper)
    }

    pub fn begin(account: Account) -> Result<(String, String), String> {
        let mut helper = Helper::spawn(&account.id())?;
        let reply = helper.request(json!({"op":"begin", "market":account.country, "email":account.login}))?;
        let url = reply.get("url").and_then(Value::as_str).ok_or(BROKEN)?.to_string();
        let turn = uuid::Uuid::new_v4().to_string();
        pool().lock().map_err(|_| BROKEN)?.pending = Some(Pending { turn:turn.clone(), account, helper:Arc::new(Mutex::new(helper)) });
        Ok((turn, url))
    }

    pub fn check(turn: &str) -> Result<Option<(Account, Vec<Light>)>, String> {
        let mut pool = pool().lock().map_err(|_| BROKEN)?;
        let pending = pool.pending.as_ref().filter(|p| p.turn == turn).ok_or("This Alexa sign-in was cancelled or replaced.")?;
        let reply = pending.helper.lock().map_err(|_| BROKEN)?.request(json!({"op":"poll"}))?;
        match reply.get("phase").and_then(Value::as_str) {
            Some("ready") => {
                let lights = rows(&reply)?;
                let pending = pool.pending.take().ok_or(BROKEN)?;
                pool.sessions.insert(pending.account.id(), pending.helper);
                Ok(Some((pending.account, lights)))
            }
            Some("failed") => Err("Alexa sign-in or discovery did not finish. Connect with Alexa again.".into()),
            _ => Ok(None),
        }
    }

    fn rows(reply: &Value) -> Result<Vec<Light>, String> {
        serde_json::from_value(reply.get("lights").cloned().ok_or(BROKEN)?).map_err(|_| BROKEN.into())
    }

    pub fn discover(account: &Account) -> Result<Vec<Light>, String> {
        rows(&session(account)?.lock().map_err(|_| BROKEN)?.request(json!({"op":"discover"}))?)
    }

    /// Only asks; runs and changes none.
    pub fn routines(account: &Account) -> Result<Vec<Routine>, String> {
        let reply = session(account)?.lock().map_err(|_| BROKEN)?.request(json!({"op":"routines"}))?;
        serde_json::from_value(reply.get("routines").cloned().ok_or(BROKEN)?).map_err(|_| BROKEN.into())
    }

    pub fn send(account: &Account, id: &str, command: &Command) -> Result<State, String> {
        let mut data = action(command)?;
        data["op"] = json!("send"); data["entity"] = json!(entity(&account.id(), id)?);
        let reply = session(account)?.lock().map_err(|_| BROKEN)?.request(data)?;
        serde_json::from_value::<CloudState>(reply.get("state").cloned().ok_or(BROKEN)?).map_err(|_| BROKEN.to_string())?.state()
    }

    pub fn cancel(turn: &str) {
        let mut pool = pool().lock().unwrap_or_else(|e| e.into_inner());
        if pool.pending.as_ref().is_some_and(|p| p.turn == turn) { pool.pending = None; }
    }

    pub fn forget(id: &str) -> Result<(), String> {
        let mut pool = pool().lock().map_err(|_| BROKEN)?;
        if pool.pending.as_ref().is_some_and(|p| p.account.id() == id) { pool.pending = None; }
        if let Some(slot) = pool.sessions.remove(id) {
            // Wait out an in-flight refresh, then clear its in-memory session
            // before deleting the vault entry so it cannot save tokens again.
            let _ = slot.lock().map_err(|_| BROKEN)?.request(json!({"op":"cancel"}));
        }
        match entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {},
            Err(_) => return Err(STORE.into()),
        }
        Ok(())
    }

    pub fn shutdown() {
        let mut pool = pool().lock().unwrap_or_else(|e| e.into_inner());
        pool.pending = None; pool.sessions.clear();
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        #[cfg(alexa_helper)]
        fn bundled_process_starts_and_rejects_control_before_signin() {
            let mut helper = Helper::spawn("alexa:synthetic@example.test").unwrap();
            let profile = helper.profile.clone();
            let failure = helper.request(json!({"op":"send", "entity":"synthetic", "action":"on"})).err().unwrap();
            assert!(failure.contains("Connect with Alexa"));
            assert!(!std::fs::read_dir(&profile).unwrap().any(|p| p.unwrap().path().extension().is_some_and(|s| s == "cookies")));
            drop(helper);
            assert!(!profile.exists());
        }

        #[test]
        #[ignore = "requires an unlocked OS credential store"]
        fn system_vault_roundtrip_and_forget() {
            let name = format!("synthetic-test:{}", uuid::Uuid::new_v4());
            let key = entry(&name).unwrap();
            struct Cleanup(keyring::Entry);
            impl Drop for Cleanup { fn drop(&mut self) { let _ = self.0.delete_credential(); } }
            let key = Cleanup(key);
            key.0.set_password("synthetic-session-only").unwrap();
            assert_eq!(key.0.get_password().unwrap(), "synthetic-session-only");
            key.0.delete_credential().unwrap();
            assert!(matches!(key.0.get_password(), Err(keyring::Error::NoEntry)));
        }
    }
}

#[cfg(target_os = "linux")]
pub use desktop::{begin, cancel, check, discover, forget, routines, send, shutdown};

#[cfg(not(target_os = "linux"))]
mod unavailable {
    use super::*;
    const UNAVAILABLE: &str = "Alexa light control is currently available in Kagaz for Ubuntu.";
    pub fn begin(_: Account) -> Result<(String, String), String> { Err(UNAVAILABLE.into()) }
    pub fn cancel(_: &str) {}
    pub fn check(_: &str) -> Result<Option<(Account, Vec<Light>)>, String> { Err(UNAVAILABLE.into()) }
    pub fn discover(_: &Account) -> Result<Vec<Light>, String> { Err(UNAVAILABLE.into()) }
    pub fn routines(_: &Account) -> Result<Vec<Routine>, String> { Err(UNAVAILABLE.into()) }
    pub fn forget(_: &str) -> Result<(), String> { Err(UNAVAILABLE.into()) }
    pub fn send(_: &Account, _: &str, _: &Command) -> Result<State, String> { Err(UNAVAILABLE.into()) }
    pub fn shutdown() {}
}
#[cfg(not(target_os = "linux"))]
pub use unavailable::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cloud_and_lan_and_other_accounts_cannot_share_an_id() {
        let id = light_id("alexa:one@example.test", "entity:one");
        assert_eq!(entity("alexa:one@example.test", &id).unwrap(), "entity:one");
        assert!(entity("alexa:two@example.test", &id).is_err());
        assert!(entity("alexa:one@example.test", "lan-device").is_err());
    }
    #[test]
    fn missing_cloud_state_is_not_a_fabricated_off_light() {
        assert!(CloudState::default().state().is_err());
        let state: CloudState = serde_json::from_str(r#"{"power":"ON","brightness":35}"#).unwrap();
        assert_eq!(state.state().unwrap().brightness, Some(35));
        assert!(action(&Command::Cool(20)).is_err());
        assert!(action(&Command::Brightness(0)).is_err());
    }
}

//! The desktop [`Signer`](super::wipro::Signer): the one part of a Wipro
//! sign-in that cannot be done in the open — Tuya's request signature — run
//! by its own native code under an ARM emulator in a small Java helper
//! (`WiproSigner`), spoken to over a line of JSON each way. Kagaz starts
//! the helper when it signs in, asks it for the `chKey`, each request's
//! `encKey` and each `sign`, and stops it when nothing needs it any more.
//!
//! The helper and the native blob it runs are not in the public source. A
//! build can carry them, packed ([`carry`]); they are unpacked into the
//! cache when first needed. In development `KAGAZ_WIPRO_SIGNER` names a
//! folder with them instead. Android does not use this: there the real
//! library loads directly through JNI.
//!
//! The folder holds `cp.txt` (the Java class path, one line), the
//! certificate, and, when packed, its own Java (`jre`) and the native blob
//! (`blob`: the library, its assets and the app identity).

use super::wipro::Signer;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The helper packed in this build: its name, which changes with what is in
/// it, and the `.tar.gz`.
static CARRIED: OnceLock<(&str, &[u8])> = OnceLock::new();
/// One unpacking at a time.
static UNPACKING: Mutex<()> = Mutex::new(());

/// Called once at startup by an app that carries the helper.
pub fn carry(name: &'static str, packed: &'static [u8]) {
    let _ = CARRIED.set((name, packed));
}

/// The helper's folder: the one `KAGAZ_WIPRO_SIGNER` names, else this
/// build's own, unpacked now if it has not been.
fn folder() -> Result<PathBuf, String> {
    if let Some(d) = std::env::var_os("KAGAZ_WIPRO_SIGNER").filter(|d| !d.is_empty()) {
        return Ok(d.into());
    }
    let (name, packed) = CARRIED.get().ok_or("this copy of Kagaz was built without the Wipro sign-in")?;
    unpack(&crate::paths::cache_dir().join("extras"), name, packed).map_err(|e| format!("the Wipro sign-in could not be unpacked: {e}"))
}

/// The native blob's folder (`wipro::AppIdentity` is read from it too).
pub(super) fn blob() -> Result<PathBuf, String> {
    match std::env::var_os("KAGAZ_WIPRO_BLOB").filter(|d| !d.is_empty()) {
        Some(d) => Ok(d.into()),
        None => Ok(folder()?.join("blob")),
    }
}

/// Unpacks into `<extras>/<name>`, moved into place once it is whole, so one
/// cut short is never used. Those of other builds are removed.
fn unpack(extras: &Path, name: &str, packed: &[u8]) -> std::io::Result<PathBuf> {
    use std::fs;
    let _one = UNPACKING.lock().unwrap_or_else(|e| e.into_inner());
    let to = extras.join(name);
    if to.is_dir() {
        return Ok(to);
    }
    fs::create_dir_all(extras)?;
    let fresh = extras.join(format!("{name}.{}.new", std::process::id()));
    let _ = fs::remove_dir_all(&fresh);
    fs::create_dir(&fresh)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o700))?;
    }
    let done = tar::Archive::new(flate2::read::GzDecoder::new(packed)).unpack(&fresh).and_then(|()| fs::rename(&fresh, &to));
    if let Err(e) = done {
        let _ = fs::remove_dir_all(&fresh);
        // Another Kagaz may have put it there meanwhile.
        return if to.is_dir() { Ok(to) } else { Err(e) };
    }
    for old in fs::read_dir(extras)?.flatten() {
        let other = old.file_name();
        if other.to_string_lossy().starts_with("wipro-helper-") && other != *name {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    Ok(to)
}

/// A running signer helper. One request, one answer, under a lock so calls
/// from different lights never cross on the pipe.
pub struct SidecarSigner {
    pipe: Mutex<Pipe>,
}

struct Pipe {
    child: Child,
    /// Closed to end the helper.
    stdin: Option<ChildStdin>,
    out: BufReader<ChildStdout>,
    next_id: u64,
    /// What the emulator puts aside while it runs.
    scratch: PathBuf,
}

impl SidecarSigner {
    /// Starts the helper and waits for it to be ready.
    pub fn spawn() -> Result<SidecarSigner, String> {
        SidecarSigner::spawn_in(&folder()?, &blob()?)
    }

    /// Starts the helper in a given folder, with its own Java if it has one,
    /// else `KAGAZ_JAVA` or the system's.
    fn spawn_in(dir: &Path, blob: &Path) -> Result<SidecarSigner, String> {
        let classpath = std::fs::read_to_string(dir.join("cp.txt")).map_err(|e| format!("the Wipro signer's class path ({}/cp.txt) could not be read: {e}", dir.display()))?;
        let own = dir.join("jre/bin").join(if cfg!(windows) { "java.exe" } else { "java" });
        let java = if own.is_file() { own } else { std::env::var_os("KAGAZ_JAVA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("java")) };
        let cert = dir.join("wipro-cert.hex");

        let scratch = std::env::temp_dir().join(format!("kagaz-wipro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&scratch).map_err(|e| format!("the Wipro signer has no place to work in: {e}"))?;

        let mut cmd = Command::new(java);
        cmd.current_dir(dir).arg("-cp").arg(classpath.trim()).arg(format!("-Dcert.file={}", cert.display())).arg(format!("-Dblob.dir={}", blob.display())).arg(format!("-Djava.io.tmpdir={}", scratch.display()));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        let mut child = cmd
            .arg("lab.WiproSigner")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The emulator's own chatter; kept off our clean JSON channel.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                let _ = std::fs::remove_dir_all(&scratch);
                format!("the Wipro signer could not be started (is Java installed?): {e}")
            })?;

        let stdin = child.stdin.take().ok_or("the Wipro signer has no input")?;
        let out = BufReader::new(child.stdout.take().ok_or("the Wipro signer has no output")?);
        let mut pipe = Pipe { child, stdin: Some(stdin), out, next_id: 1, scratch };
        // The first line it prints says it is ready.
        let hello = pipe.read_line()?;
        if hello["ready"] != true {
            return Err("the Wipro signer did not start up".into());
        }
        Ok(SidecarSigner { pipe: Mutex::new(pipe) })
    }

    /// Whether the helper still runs.
    pub fn alive(&self) -> bool {
        self.pipe.lock().is_ok_and(|mut p| matches!(p.child.try_wait(), Ok(None)))
    }

    fn ask(&self, mut request: Value) -> Result<Value, String> {
        let mut pipe = self.pipe.lock().map_err(|_| "the Wipro signer is in a bad state".to_string())?;
        let id = pipe.next_id;
        pipe.next_id += 1;
        request["id"] = json!(id);
        pipe.write_line(&request)?;
        let answer = pipe.read_line()?;
        if let Some(e) = answer.get("error").and_then(Value::as_str) {
            return Err(format!("the Wipro signer failed: {e}"));
        }
        Ok(answer)
    }
}

impl Pipe {
    fn write_line(&mut self, v: &Value) -> Result<(), String> {
        let line = v.to_string();
        let stdin = self.stdin.as_mut().ok_or("the Wipro signer has stopped")?;
        stdin.write_all(line.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush()).map_err(|e| format!("could not reach the Wipro signer: {e}"))
    }

    /// Reads one JSON object. The channel is clean, but a stray blank line
    /// is skipped rather than taken for a broken answer.
    fn read_line(&mut self) -> Result<Value, String> {
        loop {
            let mut line = String::new();
            let n = self.out.read_line(&mut line).map_err(|e| format!("could not read from the Wipro signer: {e}"))?;
            if n == 0 {
                return Err("the Wipro signer stopped unexpectedly".into());
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            return serde_json::from_str(line).map_err(|_| format!("the Wipro signer said something unexpected: {line}"));
        }
    }
}

impl Drop for Pipe {
    /// Lets the helper end by itself, which clears up what it unpacked;
    /// one that does not is ended.
    fn drop(&mut self) {
        self.stdin = None;
        let until = Instant::now() + Duration::from_secs(3);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

impl Signer for SidecarSigner {
    fn ch_key(&self) -> Result<String, String> {
        let a = self.ask(json!({ "op": "chkey" }))?;
        a["chKey"].as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| "the Wipro signer gave no chKey".into())
    }

    fn enc_key(&self, request_id: &str, ecode: Option<&str>) -> Result<[u8; 16], String> {
        let a = self.ask(json!({ "op": "enckey", "requestId": request_id, "ecode": ecode }))?;
        let hex = a["key"].as_str().ok_or("the Wipro signer gave no key")?;
        let bytes = from_hex(hex).ok_or("the Wipro signer gave a key Kagaz could not read")?;
        bytes.try_into().map_err(|_| "the Wipro signer gave a key of the wrong size".into())
    }

    fn sign(&self, sign_string: &str) -> Result<String, String> {
        let a = self.ask(json!({ "op": "sign", "data": sign_string }))?;
        a["sign"].as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_string).ok_or_else(|| "the Wipro signer gave no signature".into())
    }
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        assert_eq!(from_hex("30313233343536373839616263646566").unwrap(), b"0123456789abcdef");
        assert!(from_hex("zz").is_none() && from_hex("abc").is_none());
    }

    #[test]
    fn a_packed_helper_is_unpacked_once_whole_and_replaces_older_ones() {
        let extras = std::env::temp_dir().join(format!("kagaz-helper-{}", uuid::Uuid::new_v4()));
        let packed = |text: &str| {
            let mut t = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
            let mut h = tar::Header::new_gnu();
            h.set_size(text.len() as u64);
            h.set_mode(0o700);
            t.append_data(&mut h, "jre/bin/java", text.as_bytes()).unwrap();
            t.into_inner().unwrap().finish().unwrap()
        };
        std::fs::create_dir_all(extras.join("go2rtc")).unwrap();
        let (one, two) = (packed("one"), packed("two"));
        let at = unpack(&extras, "wipro-helper-1", &one).unwrap();
        assert_eq!(std::fs::read_to_string(at.join("jre/bin/java")).unwrap(), "one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(at.join("jre/bin/java")).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(std::fs::metadata(&at).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // Cut short: nothing is left that looks usable, and the one there stays.
        assert!(unpack(&extras, "wipro-helper-2", &two[..two.len() / 2]).is_err());
        let names = || {
            let mut n: Vec<_> = std::fs::read_dir(&extras).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n
        };
        assert_eq!(names(), ["go2rtc", "wipro-helper-1"]);
        unpack(&extras, "wipro-helper-2", &two).unwrap();
        assert_eq!(names(), ["go2rtc", "wipro-helper-2"]);
        std::fs::remove_dir_all(&extras).unwrap();
    }

    /// With the signer helper and the native blob in place, it signs and
    /// gives back well-formed values. If a captured sign string and its
    /// expected signature are provided (`KAGAZ_WIPRO_REPLAY_SIGNSTRING` and
    /// `KAGAZ_WIPRO_REPLAY_SIGN`, file paths — kept outside the repo, as
    /// they carry the app's identity), it also checks the signature matches
    /// a real device byte for byte. Off by default: needs Java and the
    /// bundled blob (see `KAGAZ_WIPRO_SIGNER` / `KAGAZ_WIPRO_BLOB`).
    #[test]
    #[ignore = "needs the Java signer helper and the native blob"]
    fn the_signer_works_and_can_match_a_real_device() {
        let s = SidecarSigner::spawn().unwrap();
        let ch = s.ch_key().unwrap();
        assert!(ch.len() == 8 && ch.bytes().all(|b| b.is_ascii_hexdigit()), "chKey is 8 hex: {ch}");
        let key = s.enc_key("a0d574f8-e300-4070-9ee5-ab7f71c6b338", None).unwrap();
        assert_eq!(key.len(), 16);

        let vector = |path: &str| std::env::var(path).ok().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string());
        match (vector("KAGAZ_WIPRO_REPLAY_SIGNSTRING"), vector("KAGAZ_WIPRO_REPLAY_SIGN")) {
            (Some(sign_string), Some(expected)) => assert_eq!(s.sign(&sign_string).unwrap(), expected, "the sign must match the captured device signature"),
            _ => {
                // No vectors given: still prove a sign comes back well-formed.
                let out = s.sign(&format!("a=smartlife.m.token.get||chKey={ch}||time=1700000000||v=1.0")).unwrap();
                assert!(out.len() == 64 && out.bytes().all(|b| b.is_ascii_hexdigit()));
            }
        }
    }
}

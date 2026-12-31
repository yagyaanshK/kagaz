//! The desktop [`Signer`](super::wipro::Signer): the one part of a Wipro
//! sign-in that cannot be done in the open — Tuya's request signature — run
//! by its own native code under an ARM emulator in a small Java helper
//! (`WiproSigner`), spoken to over a line of JSON each way. Kagaz starts
//! the helper when it signs in, asks it for the `chKey`, each request's
//! `encKey` and each `sign`, and stops it when nothing needs it any more.
//!
//! The helper and the native blob it runs are not in the public source;
//! they are bundled into the built app, so a download works as it is. In
//! development they sit in a folder named by `KAGAZ_WIPRO_SIGNER` (its
//! default is the research harness). Android does not use this: there the
//! real library loads directly through JNI.

use super::wipro::Signer;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

/// A running signer helper. One request, one answer, under a lock so calls
/// from different lights never cross on the pipe.
pub struct SidecarSigner {
    pipe: Mutex<Pipe>,
}

struct Pipe {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    next_id: u64,
}

impl SidecarSigner {
    /// Starts the helper from the folder `KAGAZ_WIPRO_SIGNER` names, or the
    /// research harness by default, and waits for it to be ready.
    pub fn spawn() -> Result<SidecarSigner, String> {
        let dir = std::env::var_os("KAGAZ_WIPRO_SIGNER").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/data/build/unidbg-lab/harness"));
        SidecarSigner::spawn_in(&dir)
    }

    /// Starts the helper in a given folder. The folder holds `cp.txt` (the
    /// Java class path, one line) and the certificate. The native blob (the
    /// library and its assets) is a folder of its own: `KAGAZ_WIPRO_BLOB`
    /// names it, else the helper's built-in default is used.
    pub fn spawn_in(dir: &Path) -> Result<SidecarSigner, String> {
        let classpath = std::fs::read_to_string(dir.join("cp.txt")).map_err(|e| format!("the Wipro signer's class path ({}/cp.txt) could not be read: {e}", dir.display()))?;
        let java = std::env::var_os("KAGAZ_JAVA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("java"));
        let cert = dir.join("wipro-cert.hex");

        let mut cmd = Command::new(java);
        cmd.current_dir(dir).arg("-cp").arg(classpath.trim()).arg(format!("-Dcert.file={}", cert.display()));
        if let Some(blob) = std::env::var_os("KAGAZ_WIPRO_BLOB") {
            cmd.arg(format!("-Dblob.dir={}", Path::new(&blob).display()));
        }
        let mut child = cmd
            .arg("lab.WiproSigner")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The emulator's own chatter; kept off our clean JSON channel.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("the Wipro signer could not be started (is Java installed?): {e}"))?;

        let stdin = child.stdin.take().ok_or("the Wipro signer has no input")?;
        let out = BufReader::new(child.stdout.take().ok_or("the Wipro signer has no output")?);
        let mut pipe = Pipe { child, stdin, out, next_id: 1 };
        // The first line it prints says it is ready.
        let hello = pipe.read_line()?;
        if hello["ready"] != true {
            let _ = pipe.child.kill();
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
        self.stdin.write_all(line.as_bytes()).and_then(|_| self.stdin.write_all(b"\n")).and_then(|_| self.stdin.flush()).map_err(|e| format!("could not reach the Wipro signer: {e}"))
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

impl Drop for SidecarSigner {
    fn drop(&mut self) {
        if let Ok(mut pipe) = self.pipe.lock() {
            let _ = pipe.child.kill();
            let _ = pipe.child.wait();
        }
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

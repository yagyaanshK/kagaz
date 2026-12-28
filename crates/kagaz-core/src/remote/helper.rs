//! Session-only control connection for native file dragging. File contents
//! continue through RDP clipboard redirection. The one-time secret and
//! certificate fingerprint are exchanged inside the authenticated RDP session.

use super::link;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const NOTICE: &str = "Kagaz session helper 1 ";
pub const PORT: u16 = 47651;
pub const IDLE: Duration = Duration::from_secs(15);

#[derive(Clone, Deserialize, Serialize)]
pub struct Ready {
    pub token: String,
    pub port: u16,
    pub certificate: String,
}

impl Ready {
    pub fn clipboard(&self) -> String {
        format!("{NOTICE}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn parse(text: &str, expected: &str) -> Option<Self> {
        if text.len() > 512 {
            return None;
        }
        let ready: Self = serde_json::from_str(text.strip_prefix(NOTICE)?).ok()?;
        (link::same(&ready.token, expected)
            && valid_token(&ready.token)
            && ready.port != 0
            && ready.certificate.len() == 64
            && ready.certificate.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(ready)
    }
}

pub fn token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

pub fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Command {
    Ping,
    Workarea {
        screen: [u16; 2],
    },
    PrepareDrag {
        id: String,
        screen: [u16; 2],
    },
    StartDrag {
        id: String,
        names: Vec<String>,
        x: i32,
        y: i32,
    },
    DragStatus {
        id: String,
    },
    CancelDrag {
        id: String,
    },
    Receive {
        id: String,
        rect: [i32; 4],
        screen: [u16; 2],
    },
    ReceiveStatus {
        id: String,
    },
    ReceiveCommit {
        id: String,
    },
    ReceiveCancel {
        id: String,
    },
    Close,
}

impl Command {
    fn valid(&self) -> bool {
        let id = match self {
            Self::Ping | Self::Close => return true,
            Self::Workarea { screen } => return screen.iter().all(|v| (200..=16384).contains(v)),
            Self::DragStatus { id }
            | Self::CancelDrag { id }
            | Self::ReceiveStatus { id }
            | Self::ReceiveCommit { id }
            | Self::ReceiveCancel { id } => id,
            Self::StartDrag { id, names, x, y } => {
                if !(0..=16384).contains(x)
                    || !(0..=16384).contains(y)
                    || names.is_empty()
                    || names.len() > 256
                    || names.iter().any(|n| {
                        n.is_empty() || n.len() > 1024 || n.chars().any(char::is_control) || n.contains(['/', '\\'])
                    })
                {
                    return false;
                }
                id
            }
            Self::PrepareDrag { id, screen } => {
                if screen.iter().any(|v| !(200..=16384).contains(v)) {
                    return false;
                }
                id
            }
            Self::Receive {
                id,
                rect: [x, y, width, height],
                screen,
            } => {
                if !(0..=16384).contains(x)
                    || !(0..=16384).contains(y)
                    || !(1..=512).contains(width)
                    || !(1..=256).contains(height)
                    || screen.iter().any(|v| !(200..=16384).contains(v))
                {
                    return false;
                }
                id
            }
        };
        uuid::Uuid::parse_str(id).is_ok()
    }
}

fn fail(message: &'static str) -> io::Error {
    io::Error::other(message)
}
fn authentication(token: &str, nonce: &str) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(token.as_bytes()).expect("HMAC accepts any key size");
    mac.update(b"Kagaz session helper authentication 1\0");
    mac.update(nonce.as_bytes());
    mac
}

/// A fresh listener; no key or token is ever written to disk.
pub struct Listener {
    socket: TcpListener,
    tls: Arc<rustls::ServerConfig>,
    ready: Ready,
}

impl Listener {
    pub fn bind(token: String, address: SocketAddr) -> io::Result<Self> {
        if !valid_token(&token) {
            return Err(fail("Invalid session helper token"));
        }
        let certificate = rcgen::generate_simple_self_signed(vec!["kagaz-session-helper".into()])
            .map_err(|_| fail("Could not create session helper certificate"))?;
        let fingerprint = link::hex(&Sha256::digest(certificate.cert.der().as_ref()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| fail("TLS is unavailable"))?
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der()).into(),
            )
            .map_err(|_| fail("Could not configure helper TLS"))?;
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        let ready = Ready {
            token,
            port: socket.local_addr()?.port(),
            certificate: fingerprint,
        };
        Ok(Self {
            socket,
            tls: Arc::new(tls),
            ready,
        })
    }

    pub fn ready(&self) -> Ready {
        self.ready.clone()
    }

    /// At most one authenticated connection. A missing client, a closed
    /// session or stopped heartbeats ends the helper instead of leaving it on.
    pub fn serve(
        self,
        waiting: Duration,
        mut act: impl FnMut(Command) -> Result<serde_json::Value, String>,
    ) -> io::Result<()> {
        let result = self.serve_one(waiting, &mut act);
        let _ = act(Command::Close);
        result
    }

    fn serve_one(
        &self,
        waiting: Duration,
        act: &mut impl FnMut(Command) -> Result<serde_json::Value, String>,
    ) -> io::Result<()> {
        let end = Instant::now() + waiting;
        while Instant::now() < end {
            let (socket, _) = match self.socket.accept() {
                Ok(accepted) => accepted,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                    continue;
                }
                Err(e) => return Err(e),
            };
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            socket.set_write_timeout(Some(Duration::from_secs(2)))?;
            socket.set_nodelay(true)?;
            let connection = rustls::ServerConnection::new(self.tls.clone()).map_err(|_| fail("TLS is unavailable"))?;
            let mut stream = rustls::StreamOwned::new(connection, socket);
            let nonce = token();
            if link::write_frame(&mut stream, &serde_json::json!({ "v": 1, "nonce": nonce })).is_err() {
                continue;
            }
            let Ok(answer) = link::read_frame(&mut stream) else {
                continue;
            };
            let proof = answer["proof"].as_str().and_then(link::unhex).unwrap_or_default();
            if authentication(&self.ready.token, &nonce).verify_slice(&proof).is_err() {
                continue;
            }
            link::write_frame(&mut stream, &serde_json::json!({ "ok": true }))?;
            stream.sock.set_read_timeout(Some(IDLE))?;
            loop {
                let value = link::read_frame(&mut stream)?;
                let command: Command = serde_json::from_value(value).map_err(|_| fail("Invalid helper command"))?;
                if !command.valid() {
                    return Err(fail("Invalid helper command"));
                }
                let close = matches!(command, Command::Close);
                let result = if matches!(command, Command::Ping) {
                    Ok(serde_json::json!({ "ok": true }))
                } else {
                    act(command)
                };
                let result = match result {
                    Ok(value) => serde_json::json!({ "ok": true, "result": value }),
                    // The local error is never sent: it could include a path.
                    Err(_) => serde_json::json!({ "ok": false }),
                };
                link::write_frame(&mut stream, &result)?;
                if close {
                    return Ok(());
                }
            }
        }
        Err(fail("No viewer connected to the session helper"))
    }
}

pub struct Client {
    stream: rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
}

impl Client {
    /// The address is the already connected RDP host, never supplied by
    /// clipboard text. Pin the helper before sending its authentication proof.
    pub fn connect(host: IpAddr, ready: &Ready, timeout: Duration) -> io::Result<Self> {
        if !valid_token(&ready.token) || ready.port == 0 {
            return Err(fail("Invalid session helper details"));
        }
        let socket = TcpStream::connect_timeout(&SocketAddr::new(host, ready.port), timeout)?;
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
        let tls = super::reach::any_certificate_tls().ok_or_else(|| fail("TLS is unavailable"))?;
        let connection = rustls::ClientConnection::new(tls, rustls::pki_types::ServerName::IpAddress(host.into()))
            .map_err(|_| fail("TLS is unavailable"))?;
        let mut stream = rustls::StreamOwned::new(connection, socket);
        stream.flush()?;
        let shown = stream
            .conn
            .peer_certificates()
            .and_then(|c| c.first())
            .ok_or_else(|| fail("No session helper certificate"))?;
        if link::hex(&Sha256::digest(shown.as_ref())) != ready.certificate {
            return Err(fail("The session helper certificate did not match"));
        }
        let greeting = link::read_frame(&mut stream)?;
        let nonce = greeting["nonce"]
            .as_str()
            .filter(|n| valid_token(n))
            .ok_or_else(|| fail("Invalid session helper greeting"))?;
        if greeting["v"] != 1 {
            return Err(fail("Unsupported session helper version"));
        }
        let proof = link::hex(&authentication(&ready.token, nonce).finalize().into_bytes());
        link::write_frame(&mut stream, &serde_json::json!({ "proof": proof }))?;
        if link::read_frame(&mut stream)?["ok"] != true {
            return Err(fail("Session helper authentication failed"));
        }
        Ok(Self { stream })
    }

    pub fn command(&mut self, command: Command) -> io::Result<serde_json::Value> {
        if !command.valid() {
            return Err(fail("Invalid session helper command"));
        }
        link::write_frame(&mut self.stream, &serde_json::to_value(command)?)?;
        let response = link::read_frame(&mut self.stream)?;
        if response["ok"] != true {
            return Err(fail("The session helper could not complete this action"));
        }
        Ok(response["result"].clone())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stream.sock.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    #[test]
    fn checked_rdp_notice_authenticates_one_encrypted_session_and_closes() {
        let listener = Listener::bind(token(), SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let ready = listener.ready();
        assert!(Ready::parse(&ready.clipboard(), &ready.token).is_some());
        assert!(Ready::parse(&ready.clipboard(), &token()).is_none());
        let worker = std::thread::spawn(move || {
            listener.serve(Duration::from_secs(5), |_| Ok(serde_json::json!({ "ready": true })))
        });
        let mut client = Client::connect(Ipv4Addr::LOCALHOST.into(), &ready, Duration::from_secs(3)).unwrap();
        assert_eq!(client.command(Command::Ping).unwrap()["ok"], true);
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            client.command(Command::PrepareDrag { id, screen: [800, 600] }).unwrap()["ready"],
            true
        );
        client.command(Command::Close).unwrap();
        drop(client);
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn wrong_certificate_and_authentication_cannot_run_desktop_commands() {
        let listener = Listener::bind(token(), SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let mut ready = listener.ready();
        let worker = std::thread::spawn(move || {
            listener.serve(
                Duration::from_millis(600),
                |_| Err("No desktop actions expected".into()),
            )
        });
        ready.certificate = "00".repeat(32);
        assert!(Client::connect(Ipv4Addr::LOCALHOST.into(), &ready, Duration::from_secs(2)).is_err());
        assert!(worker.join().unwrap().is_err());
        assert!(!Command::Receive {
            id: uuid::Uuid::new_v4().to_string(),
            rect: [-1, 0, 200, 32],
            screen: [800, 600]
        }
        .valid());
        assert!(!Command::StartDrag {
            id: uuid::Uuid::new_v4().to_string(),
            names: vec!["../private".into()],
            x: 0,
            y: 0
        }
        .valid());
    }
}

//! Follow an authenticated RDP server's session handoff. The target's
//! certificate comes through the already checked TLS connection and must
//! match before a cookie is sent. Cookies are never saved or logged.

use super::{ClientConnector, Config, OpenError};
use ironrdp_pdu::gcc::{ClientClusterData, RedirectionFlags, RedirectionVersion};
use ironrdp_pdu::rdp::server_redirection::{ServerRedirectionFlags, ServerRedirectionPdu};
use std::net::{SocketAddr, ToSocketAddrs};

pub(super) const MAX_HANDOFFS: usize = 4;

pub(super) struct Handoff {
    pub address: SocketAddr,
    packet: Box<ServerRedirectionPdu>,
    certificate: Vec<u8>,
    routing: Option<String>,
}

fn invalid() -> OpenError {
    OpenError::Refused(
        "The RDP server sent an incomplete or unsupported session handoff. No credentials were forwarded.".into(),
    )
}

pub(super) fn cluster(session: Option<u32>) -> ClientClusterData {
    ClientClusterData {
        flags: RedirectionFlags::REDIRECTION_SUPPORTED
            | if session.is_some() {
                RedirectionFlags::REDIRECTED_SESSION_FIELD_VALID
            } else {
                RedirectionFlags::empty()
            },
        redirection_version: RedirectionVersion::V6,
        redirected_session_id: session.unwrap_or(0),
    }
}

impl Handoff {
    pub fn new(packet: Box<ServerRedirectionPdu>, previous: SocketAddr, hops: usize) -> Result<Self, OpenError> {
        if hops >= MAX_HANDOFFS {
            return Err(OpenError::Refused(
                "The RDP server redirected this session too many times. Reconnect and try again.".into(),
            ));
        }
        if packet.is_informational() || packet.flags.contains(ServerRedirectionFlags::SMARTCARD_LOGON) {
            return Err(invalid());
        }
        let certificate = packet
            .target_certificate
            .as_ref()
            .and_then(|c| c.certificate_der())
            .filter(|c| !c.is_empty() && c.len() <= 65536)
            .ok_or_else(invalid)?
            .to_vec();
        let password = packet
            .password
            .as_ref()
            .filter(|p| !p.is_empty() && p.len() <= 65536)
            .ok_or_else(invalid)?;
        let _ = password; // Opaque bytes, presented only to the pinned target.
        if packet
            .username
            .as_ref()
            .is_none_or(|u| u.is_empty() || u.len() > 512 || u.chars().any(char::is_control))
            || packet
                .domain
                .as_ref()
                .is_some_and(|d| d.len() > 512 || d.chars().any(char::is_control))
        {
            return Err(invalid());
        }
        if packet.flags.contains(ServerRedirectionFlags::PASSWORD_IS_PK_ENCRYPTED)
            && packet
                .redirection_guid
                .as_ref()
                .is_none_or(|g| g.is_empty() || g.len() > 512)
        {
            return Err(invalid());
        }
        let routing = packet
            .load_balance_info
            .as_ref()
            .map(|data| {
                if data.len() > 65536 {
                    return Err(invalid());
                }
                let value = std::str::from_utf8(data).map_err(|_| invalid())?;
                if value.contains('\0') {
                    return Err(invalid());
                }
                Ok(value.to_owned())
            })
            .transpose()?;
        let target = packet.target_net_address.as_deref().or(packet.target_fqdn.as_deref());
        let address = match target.filter(|t| !t.is_empty()) {
            None => previous,
            Some(target) => {
                if target.len() > 253 || target.chars().any(char::is_control) {
                    return Err(invalid());
                }
                if let Ok(ip) = target.parse() {
                    SocketAddr::new(ip, previous.port())
                } else if let Ok(addr) = target.parse::<SocketAddr>() {
                    addr
                } else {
                    (target, previous.port())
                        .to_socket_addrs()
                        .map_err(|_| invalid())?
                        .next()
                        .ok_or_else(invalid)?
                }
            }
        };
        Ok(Self {
            address,
            packet,
            certificate,
            routing,
        })
    }

    pub fn verify_certificate(&self, shown: &[u8]) -> Result<(), OpenError> {
        if shown != self.certificate {
            return Err(OpenError::CertificateChanged);
        }
        Ok(())
    }

    pub fn configure(&self, config: &mut Config) {
        config.credentials = ironrdp_connector::Credentials::UsernamePassword {
            username: self.packet.username.clone().unwrap_or_default(),
            password: String::new(),
        };
        config.domain = self.packet.domain.clone();
        // A handoff uses the server's one-time cookie, never the original
        // account password. RDSTLS selects its own security negotiation.
        config.enable_credssp = false;
        config.autologon = true;
    }

    pub fn connector(&self, mut connector: ClientConnector) -> ClientConnector {
        connector = connector.with_cluster_data(cluster(Some(self.packet.session_id)));
        if let Some(routing) = &self.routing {
            connector = connector.with_load_balance_info(routing.clone());
        }
        let password = self.packet.password.clone().unwrap_or_default();
        if self
            .packet
            .flags
            .contains(ServerRedirectionFlags::PASSWORD_IS_PK_ENCRYPTED)
        {
            connector.with_rdstls_redirection(self.packet.redirection_guid.clone().unwrap_or_default(), password)
        } else {
            connector.with_redirection_password_cookie(password)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_pdu::rdp::server_redirection::TargetCertificateContainer;

    fn packet() -> Box<ServerRedirectionPdu> {
        Box::new(ServerRedirectionPdu {
            session_id: 7,
            flags: ServerRedirectionFlags::PASSWORD_IS_PK_ENCRYPTED,
            username: Some("session-user".into()),
            password: Some(vec![1, 2, 3]),
            redirection_guid: Some(vec![4, 0, 5, 0]),
            target_certificate: Some(TargetCertificateContainer::from_certificate_der(vec![6, 7, 8])),
            ..Default::default()
        })
    }

    #[test]
    fn a_handoff_keeps_the_broker_address_and_requires_the_advertised_certificate() {
        let addr = "192.0.2.20:3389".parse().unwrap();
        let h = Handoff::new(packet(), addr, 0).unwrap();
        assert_eq!(h.address, addr);
        assert!(h.verify_certificate(&[6, 7, 8]).is_ok());
        assert!(matches!(
            h.verify_certificate(&[6, 7, 9]),
            Err(OpenError::CertificateChanged)
        ));
        let mut config =
            super::super::config("original-user", "synthetic-password", (800, 600), 100, true, true).unwrap();
        h.configure(&mut config);
        match config.credentials {
            ironrdp_connector::Credentials::UsernamePassword { username, password } => {
                assert_eq!(username, "session-user");
                assert!(password.is_empty());
            }
            _ => panic!("unexpected credentials"),
        }
        assert!(!config.enable_credssp);
    }

    #[test]
    fn incomplete_or_excessive_handoffs_never_get_a_connector() {
        let addr = "192.0.2.20:3389".parse().unwrap();
        for missing in 0..4 {
            let mut p = packet();
            match missing {
                0 => p.password = None,
                1 => p.target_certificate = None,
                2 => p.redirection_guid = None,
                _ => p.username = None,
            }
            assert!(Handoff::new(p, addr, 0).is_err());
        }
        assert!(Handoff::new(packet(), addr, MAX_HANDOFFS).is_err());
        let mut p = packet();
        p.load_balance_info = Some(vec![0xFF]);
        assert!(Handoff::new(p, addr, 0).is_err());
        let mut p = packet();
        p.flags |= ServerRedirectionFlags::NO_REDIRECT;
        assert!(Handoff::new(p, addr, 0).is_err());
    }

    #[test]
    fn a_numeric_target_preserves_the_service_port_and_session_id() {
        let mut p = packet();
        p.target_net_address = Some("192.0.2.21".into());
        let h = Handoff::new(p, "192.0.2.20:3390".parse().unwrap(), 1).unwrap();
        assert_eq!(h.address, "192.0.2.21:3390".parse().unwrap());
        let c = cluster(Some(7));
        assert_eq!(c.redirected_session_id, 7);
        assert!(c.flags.contains(RedirectionFlags::REDIRECTED_SESSION_FIELD_VALID));
        assert!(!cluster(None)
            .flags
            .contains(RedirectionFlags::REDIRECTED_SESSION_FIELD_VALID));
    }

    #[test]
    fn redirected_authentication_never_reuses_the_original_account_password() {
        let h = Handoff::new(packet(), "192.0.2.20:3389".parse().unwrap(), 0).unwrap();
        let mut config = super::super::config(
            "original-user",
            "synthetic-original-password",
            (800, 600),
            100,
            true,
            true,
        )
        .unwrap();
        h.configure(&mut config);
        assert!(
            matches!(config.credentials, ironrdp_connector::Credentials::UsernamePassword { ref username, ref password }
            if username == "session-user" && password.is_empty())
        );
        assert!(!config.enable_credssp);
        assert!(config.autologon);
    }
}

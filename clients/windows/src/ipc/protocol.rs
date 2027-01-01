// SPDX-License-Identifier: MIT
use crate::session;
use serde::{Deserialize, Serialize};
use vault_core::settings::{EdgeSettings, SettingsField, ValidatedEdgeSettings};

pub(super) const VERSION: u8 = 2;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    body: Command,
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Command {
    GetStatus {},
    GetLogs {},
    ClearLogs {},
    CreatePeerId {},
    Validate {
        profile: Profile,
    },
    Connect {
        generation: String,
        profile: Profile,
        #[serde(rename = "peerId")]
        peer_id: String,
    },
    Disconnect {
        generation: String,
    },
    RetryCleanup {
        generation: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Profile {
    host: String,
    port: String,
    password: String,
    #[serde(default, rename = "dnsIpv4")]
    dns_ipv4: String,
    #[serde(default, rename = "dnsIpv6")]
    dns_ipv6: String,
    #[serde(default)]
    mtu: String,
}

impl Profile {
    pub(super) fn validate(self) -> Result<ValidatedEdgeSettings, &'static str> {
        EdgeSettings {
            host: self.host,
            port: self.port,
            password: self.password,
            dns_ipv4: self.dns_ipv4,
            dns_ipv6: self.dns_ipv6,
            mtu: self.mtu,
            ..Default::default()
        }
        .validate()
        .map_err(|field| match field {
            SettingsField::Host => "host",
            SettingsField::Port => "port",
            SettingsField::Password => "password",
            SettingsField::DnsIpv4 => "dnsIpv4",
            SettingsField::DnsIpv6 => "dnsIpv6",
            SettingsField::Mtu => "mtu",
            _ => "configuration",
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Reply {
    pub(super) version: u8,
    pub(super) generation: String,
    pub(super) cleanup_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) logs: Option<String>,
    pub(super) running: bool,
    pub(super) stopping: bool,
    pub(super) error: Option<&'static str>,
    pub(super) peer_id: Option<String>,
    pub(super) failure_stage: Option<&'static str>,
    #[serde(flatten)]
    pub(super) status: session::Status,
}

impl Reply {
    pub(super) fn denied(code: &'static str) -> Self {
        Self {
            version: VERSION,
            generation: String::new(),
            cleanup_pending: false,
            logs: None,
            running: false,
            stopping: false,
            error: Some(code),
            peer_id: None,
            failure_stage: None,
            status: Default::default(),
        }
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Command, &'static str> {
    // A bare status request lets either UI detect an incompatible service.
    match serde_json::from_slice::<Request>(bytes) {
        Ok(request) if request.version == VERSION => Ok(request.body),
        Ok(_) => Err("version"),
        Err(_) => match serde_json::from_slice::<Command>(bytes) {
            Ok(Command::GetStatus {}) => Ok(Command::GetStatus {}),
            Ok(_) => Err("version"),
            Err(_) => Err("protocol"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/ipc-v2.json")).unwrap();
        let parse = |value: &serde_json::Value| decode(&serde_json::to_vec(value).unwrap());
        assert!(matches!(parse(&cases["status"]), Ok(Command::GetStatus {})));
        let Command::Connect {
            profile,
            generation,
            peer_id,
        } = parse(&cases["connect"]).unwrap()
        else {
            panic!("expected connect");
        };
        assert_eq!(peer_id, cases["connect"]["body"]["peerId"]);
        assert!(profile.validate().is_ok());
        let idle = Reply {
            generation,
            error: None,
            ..Reply::denied("protocol")
        };
        assert_eq!(serde_json::to_value(idle).unwrap(), cases["idle"]);
        for case in cases["rejected"].as_array().unwrap() {
            assert_eq!(parse(&case[0]).err(), case[1].as_str());
        }
        for invalid in [
            b"".as_slice(),
            b"{",
            b"\xff",
            br#"{"command":"getStatus","command":"getLogs"}"#,
        ] {
            assert_eq!(decode(invalid).err(), Some("protocol"));
        }
    }
}

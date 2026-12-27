//! Launch validation is intentionally stricter than catalog import.
//! No Debug, Clone, filesystem serialization or user-controlled diagnostics.
use crate::{import, session::Attempt};
use std::fmt;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    Invalid,
    Unsupported,
    Ports,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Invalid => "Проверьте адрес и параметры VLESS TCP/REALITY.",
            Self::Unsupported => "Параметры сервера не поддерживаются этой сборкой.",
            Self::Ports => "Нужны два разных локальных порта.",
        })
    }
}
impl std::error::Error for ConfigError {}

pub struct ValidatedConfig {
    attempt: Attempt,
    // Only the owning adapter may read the validated link. The simulation
    // deliberately never forwards it to the child.
    _uri: Zeroizing<String>,
}

fn dns(name: &str) -> bool {
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

impl ValidatedConfig {
    pub fn parse(attempt: Attempt, input: &str) -> Result<Self, ConfigError> {
        use ConfigError::*;
        let ports = attempt.ports;
        if ports.http.port() == ports.socks.port()
            || [ports.http, ports.socks]
                .iter()
                .any(|a| !a.ip().is_loopback() || a.port() == 0)
        {
            return Err(Ports);
        }
        let raw = input.split_once('#').map_or(input, |(url, _)| url);
        if raw.chars().any(char::is_whitespace) {
            return Err(Invalid);
        }
        let url = import::parse_uri(raw).ok_or(Invalid)?;
        let check = Self::check_options(&url);
        let uri = Zeroizing::new(String::from(url));
        check?;
        Ok(Self { attempt, _uri: uri })
    }

    fn check_options(url: &url::Url) -> Result<(), ConfigError> {
        use ConfigError::*;
        let host = url.host_str().ok_or(Invalid)?;
        if !(dns(host) || matches!(url.host(), Some(url::Host::Ipv6(_)))) {
            return Err(Invalid);
        }
        if url
            .query()
            .unwrap_or_default()
            .split('&')
            .any(|p| !p.contains('='))
        {
            return Err(Invalid);
        }
        for (key, value) in url.query_pairs() {
            let v = value.as_ref();
            match key.as_ref() {
                "sni" if !dns(v) => return Err(Invalid),
                "sid"
                    if v.len() > 16
                        || !v.len().is_multiple_of(2)
                        || !v.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    return Err(Invalid);
                }
                "flow" if !matches!(v, "" | "xtls-rprx-vision") => return Err(Unsupported),
                "fp" if !matches!(
                    v,
                    "chrome"
                        | "firefox"
                        | "safari"
                        | "edge"
                        | "ios"
                        | "android"
                        | "random"
                        | "randomized"
                ) =>
                {
                    return Err(Unsupported);
                }
                "security" | "type" | "encryption" | "pbk" | "sni" | "sid" | "flow" | "fp" => {}
                _ => return Err(Unsupported),
            }
        }
        Ok(())
    }
    pub fn attempt(&self) -> Attempt {
        self.attempt
    }

    pub(super) fn synthetic(attempt: Attempt) -> Result<Self, ConfigError> {
        Self::parse(attempt, SAMPLE)
    }
}

const SAMPLE: &str = "vless://11111111-2222-4333-8444-555555555555@node.invalid:443?security=reality&type=tcp&encryption=none&sni=test.invalid&pbk=AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Effect, Session};
    fn attempt() -> Attempt {
        let Effect::Launch(a) = Session::default().start(Some(11), 10808, 10809).unwrap() else {
            unreachable!()
        };
        a
    }
    #[test]
    fn only_validated_link_without_label_is_retained() {
        let a = attempt();
        let config = ValidatedConfig::parse(
            a,
            &format!("{SAMPLE}&fp=chrome&flow=xtls-rprx-vision&sid=1234#LABEL"),
        )
        .unwrap();
        assert_eq!(config.attempt(), a);
        assert!(!config._uri.contains("LABEL"));
        assert!(ValidatedConfig::parse(a, &SAMPLE.replace("node.invalid", "[::1]")).is_ok());
    }
    #[test]
    fn malformed_parameters_do_not_pass() {
        for input in [
            SAMPLE.replace("11111111", "xyz"),
            SAMPLE.replace("443", "0"),
            SAMPLE.replace("test.invalid", "bad..name"),
            SAMPLE.replace("AQEBA", "%"),
            format!("{SAMPLE}&sid=F"),
            format!("{SAMPLE}&sni=dup.invalid"),
            format!("{SAMPLE}&"),
        ] {
            assert_eq!(
                ValidatedConfig::parse(attempt(), &input).err(),
                Some(ConfigError::Invalid)
            );
        }
        let mut a = attempt();
        a.ports.http = a.ports.socks;
        assert_eq!(
            ValidatedConfig::parse(a, SAMPLE).err(),
            Some(ConfigError::Ports)
        );
    }
    #[test]
    fn unknown_options_are_rejected_without_leaks() {
        for key in ["flow", "fp", "extra"] {
            let err = ValidatedConfig::parse(attempt(), &format!("{SAMPLE}&{key}=SECRET"))
                .err()
                .unwrap();
            assert_eq!(err, ConfigError::Unsupported);
            let log = format!("{err:?} {err}");
            for secret in ["SECRET", "node.invalid", "11111111", "AQEBA"] {
                assert!(!log.contains(secret));
            }
        }
    }
}

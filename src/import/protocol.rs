use super::{base64_text, metadata::clean};
use base64::prelude::*;
use percent_encoding::percent_decode_str;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Vless,
    Vmess,
    Trojan,
    Shadowsocks,
    Socks5,
    Hysteria2,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Tcp,
    WebSocket,
    Grpc,
    Xhttp,
    Quic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    None,
    Tls,
    Reality,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub protocol: Protocol,
    pub transport: Transport,
    pub security: Security,
}
pub struct Record {
    pub key: String,
    pub name: String,
    pub profile: Profile,
}
#[derive(Clone, Copy)]
pub(super) enum Invalid {
    Damaged,
    Unsupported,
}
use Invalid::*;
pub(super) type Parsed<T> = Result<T, Invalid>;

impl Protocol {
    pub(super) fn recognize(s: &str) -> Parsed<Self> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "vless" => Self::Vless,
            "vmess" => Self::Vmess,
            "trojan" => Self::Trojan,
            "ss" | "shadowsocks" => Self::Shadowsocks,
            "socks" | "socks5" => Self::Socks5,
            "hysteria2" | "hy2" => Self::Hysteria2,
            _ => return Err(Unsupported),
        })
    }
    fn label(self) -> &'static str {
        match self {
            Self::Vless => "VLESS",
            Self::Vmess => "VMess",
            Self::Trojan => "Trojan",
            Self::Shadowsocks => "Shadowsocks",
            Self::Socks5 => "SOCKS5",
            Self::Hysteria2 => "Hysteria2",
        }
    }
}
impl Profile {
    pub(super) fn new(protocol: Protocol, network: &str, security: &str) -> Parsed<Self> {
        let transport = match network.to_ascii_lowercase().as_str() {
            "" if protocol == Protocol::Hysteria2 => Transport::Quic,
            "" | "tcp" | "raw" => Transport::Tcp,
            "websocket" | "ws" => Transport::WebSocket,
            "grpc" => Transport::Grpc,
            "xhttp" | "splithttp" => Transport::Xhttp,
            "quic" if protocol == Protocol::Hysteria2 => Transport::Quic,
            _ => return Err(Unsupported),
        };
        let security = match security.to_ascii_lowercase().as_str() {
            "" if matches!(protocol, Protocol::Trojan | Protocol::Hysteria2) => Security::Tls,
            "" | "none" | "false" => Security::None,
            "tls" | "true" => Security::Tls,
            "reality" => Security::Reality,
            _ => return Err(Unsupported),
        };
        Ok(Self {
            protocol,
            transport,
            security,
        })
    }
    pub fn description(self) -> String {
        let transport = match self.transport {
            Transport::Tcp => "TCP",
            Transport::WebSocket => "WebSocket",
            Transport::Grpc => "gRPC",
            Transport::Xhttp => "XHTTP",
            Transport::Quic => "QUIC",
        };
        let security = match self.security {
            Security::None => "",
            Security::Tls => " / TLS",
            Security::Reality => " / REALITY",
        };
        format!("{} / {transport}{security}", self.protocol.label())
    }
    pub(super) fn record(self, key: String, name: &str) -> Record {
        Record {
            key,
            profile: self,
            name: clean(name, 128)
                .filter(|s| !s.contains("://"))
                .unwrap_or_else(|| format!("Сервер {}", self.protocol.label())),
        }
    }
}
pub(super) fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
pub(super) fn host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "/@?#%".contains(c))
        && (value.parse::<std::net::IpAddr>().is_ok()
            || url::Host::parse(value).is_ok_and(|h| match h {
                url::Host::Domain(d) => d.trim_end_matches('.').split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                }),
                _ => true,
            }))
}
pub(super) fn reality(key: &str, sni: &str) -> bool {
    host(sni)
        && BASE64_URL_SAFE_NO_PAD
            .decode(key.trim_end_matches('='))
            .is_ok_and(|v| v.len() == 32)
}
fn decoded(s: &str) -> Parsed<String> {
    percent_decode_str(s)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| Damaged)
}
fn credentials(s: &str) -> bool {
    s.split_once(':')
        .is_some_and(|(method, password)| !method.is_empty() && !password.is_empty())
}
pub(super) fn uri(line: &str) -> Parsed<Record> {
    if line.len() > 8192 || line.chars().any(char::is_control) {
        return Err(Damaged);
    }
    let (scheme, tail) = line.split_once("://").ok_or(Damaged)?;
    let proto = Protocol::recognize(scheme)?;
    let (raw, label) = tail.split_once('#').unwrap_or((tail, ""));
    let name = decoded(label)?;
    if proto == Protocol::Vmess && !raw.contains('@') {
        let json = base64_text(raw).ok_or(Damaged)?;
        let value = serde_json::from_str(&json).map_err(|_| Damaged)?;
        return super::json::object(value, Some(proto), &name);
    }
    let expanded;
    let raw = if proto == Protocol::Shadowsocks && !raw.contains('@') {
        expanded = base64_text(raw).ok_or(Damaged)?;
        &expanded
    } else {
        raw
    };
    if raw.chars().any(char::is_whitespace) {
        return Err(Damaged);
    }
    let mut url =
        Url::parse(&format!("{}://{raw}", scheme.to_ascii_lowercase())).map_err(|_| Damaged)?;
    if !host(url.host_str().ok_or(Damaged)?)
        || url.port().unwrap_or_default() == 0
        || !matches!(url.path(), "" | "/")
    {
        return Err(Damaged);
    }
    let login = decoded(url.username())?;
    match proto {
        Protocol::Vless | Protocol::Vmess if !uuid(&login) || url.password().is_some() => {
            return Err(Damaged);
        }
        Protocol::Trojan | Protocol::Hysteria2 if login.is_empty() => return Err(Damaged),
        Protocol::Shadowsocks
            if login.is_empty()
                || !(url.password().is_some_and(|v| !v.is_empty())
                    || base64_text(&login).is_some_and(|v| credentials(&v))
                    || credentials(&login)) =>
        {
            return Err(Damaged);
        }
        _ => {}
    }
    let mut fields = std::collections::BTreeMap::new();
    for (k, v) in url.query_pairs() {
        if fields.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(Damaged);
        }
    }
    let field = |k: &str| fields.get(k).map_or("", String::as_str);
    let profile = Profile::new(proto, field("type"), field("security"))?;
    if profile.security == Security::Reality && !reality(field("pbk"), field("sni")) {
        return Err(Damaged);
    }
    if !fields.is_empty() {
        url.query_pairs_mut().clear().extend_pairs(fields);
    }
    Ok(profile.record(url.into(), &name))
}

//! Launch validation is intentionally stricter than catalog import.
//! No Debug, Clone, filesystem serialization or user-controlled diagnostics.
use crate::{import, session::Attempt};
use std::fmt;
use zeroize::Zeroizing;
mod outbound;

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
    routing: Option<crate::routing::Profile>,
}

fn configure_routes(
    c: &mut serde_json::Value,
    p: &crate::routing::Profile,
) -> Result<(), ConfigError> {
    use crate::routing::{Action, Kind};
    use serde_json::json;
    let out = c["outbounds"].as_array_mut().unwrap();
    let uses = |a| p.fallback == a || p.rules.iter().any(|r| r.action == a);
    if uses(Action::Direct) && !out.iter().any(|o| o["tag"] == "direct") {
        out.push(json!({"tag":"direct","protocol":"freedom"}));
    }
    if uses(Action::Block) {
        out.push(json!({"tag":"block","protocol":"blackhole"}));
    }
    let inputs = c["inbounds"].as_array_mut().unwrap();
    if p.rules
        .iter()
        .any(|r| matches!(r.kind, Kind::Domain | Kind::GeoSite))
        && let Some(tun) = inputs.iter_mut().find(|i| i["tag"] == "tun")
    {
        tun["sniffing"] =
            json!({"enabled":true,"destOverride":["http","tls","quic"],"routeOnly":true});
    }
    let tags: Vec<_> = inputs.iter().map(|i| i["tag"].clone()).collect();
    // Keep TUN DNS first and apply legacy Direct exceptions before the fallback.
    let mut rules = c["routing"]["rules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let split = rules
        .iter()
        .position(|r| r["outboundTag"] == "direct")
        .unwrap_or(rules.len());
    let exceptions = rules.split_off(split);
    for r in &p.rules {
        let (key, value) = r.matcher().ok_or(ConfigError::Invalid)?;
        let mut rule = json!({"inboundTag":tags,(key):[value],"outboundTag":r.action});
        if r.kind == Kind::Process {
            rule["inboundTag"] = json!(["tun"]);
        }
        rules.push(rule);
    }
    rules.extend(exceptions);
    rules.push(json!({"inboundTag":tags,"outboundTag":p.fallback}));
    c["routing"] = json!({"domainStrategy":"AsIs","rules":rules});
    Ok(())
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
        let converted;
        let raw = if input.trim_start().starts_with('{') {
            converted = outbound::to_link(input)?;
            converted.as_str()
        } else {
            input.split_once('#').map_or(input, |(url, _)| url)
        };
        if raw.chars().any(char::is_whitespace) {
            return Err(Invalid);
        }
        if !raw.to_ascii_lowercase().starts_with("vless://") {
            return Err(Unsupported);
        }
        let url = import::parse_uri(raw).ok_or(Invalid)?;
        let check = Self::check_options(&url);
        let uri = Zeroizing::new(String::from(url));
        check?;
        Ok(Self {
            attempt,
            _uri: uri,
            routing: None,
        })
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
    pub fn with_routing(mut self, profile: Option<crate::routing::Profile>) -> Self {
        self.routing = profile;
        self
    }
    /// Construct a fresh allowlisted configuration. Never forward provider JSON.
    pub fn xray_json(&self) -> Result<Zeroizing<Vec<u8>>, ConfigError> {
        self.serialize(None, None)
    }
    pub fn with_metrics(&self, port: u16) -> Result<Zeroizing<Vec<u8>>, ConfigError> {
        self.for_session(port, None)
    }
    pub fn for_session(
        &self,
        port: u16,
        tun: Option<&super::tun::Plan>,
    ) -> Result<Zeroizing<Vec<u8>>, ConfigError> {
        let ports = self.attempt.ports;
        if [0, ports.http.port(), ports.socks.port()].contains(&port) {
            return Err(ConfigError::Ports);
        }
        self.serialize(Some(port), tun)
    }
    fn serialize(
        &self,
        metrics: Option<u16>,
        tun: Option<&super::tun::Plan>,
    ) -> Result<Zeroizing<Vec<u8>>, ConfigError> {
        use serde_json::json;
        let u = import::parse_uri(&self._uri).ok_or(ConfigError::Invalid)?;
        let field = |key: &str, default: &str| {
            u.query_pairs()
                .find(|(k, _)| k == key)
                .map_or_else(|| default.to_owned(), |(_, v)| v.into_owned())
        };
        let address = u
            .host_str()
            .ok_or(ConfigError::Invalid)?
            .trim_matches(['[', ']']);
        let ports = self.attempt.ports;
        let mut config = json!({
            "log":{"loglevel":"none","access":"none","error":"none"},
            "inbounds":[
                {"tag":"socks","listen":"127.0.0.1","port":ports.socks.port(),"protocol":"socks","settings":{"auth":"noauth","udp":false}},
                {"tag":"http","listen":"127.0.0.1","port":ports.http.port(),"protocol":"http","settings":{}}
            ],
            "outbounds":[{"tag":"proxy","protocol":"vless",
                "settings":{"address":address,"port":u.port().ok_or(ConfigError::Invalid)?,
                    "id":u.username(),"encryption":"none","flow":field("flow","")},
                "streamSettings":{"network":"tcp","security":"reality","realitySettings":{
                    "serverName":field("sni",""),"fingerprint":field("fp","chrome"),
                    "password":field("pbk",""),"shortId":field("sid","")
                }}
            }]
        });
        if let Some(port) = metrics {
            config["metrics"] = json!({"listen":format!("127.0.0.1:{port}")});
            config["stats"] = json!({});
            config["policy"] =
                json!({"system":{"statsOutboundUplink":true,"statsOutboundDownlink":true}});
        }
        if let Some(plan) = tun {
            plan.configure(&mut config);
        }
        if let Some(profile) = &self.routing {
            configure_routes(&mut config, profile)?;
        }
        serde_json::to_vec(&config)
            .map(Zeroizing::new)
            .map_err(|_| ConfigError::Invalid)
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
    fn routed() -> ValidatedConfig {
        use crate::routing::{Action, Kind, Profile, Rule};
        ValidatedConfig::parse(attempt(), SAMPLE)
            .unwrap()
            .with_routing(Some(Profile {
                name: "PRIVATE".into(),
                fallback: Action::Direct,
                rules: vec![
                    Rule {
                        kind: Kind::Domain,
                        value: "Example.org".into(),
                        action: Action::Block,
                    },
                    Rule {
                        kind: Kind::Ip,
                        value: "192.0.2.0/24".into(),
                        action: Action::Proxy,
                    },
                    Rule {
                        kind: Kind::Process,
                        value: "app.exe".into(),
                        action: Action::Direct,
                    },
                ],
            }))
    }
    fn test_tun() -> crate::engine::tun::Plan {
        crate::engine::tun::Options {
            enabled: true,
            exclude: "192.0.2.0/24".into(),
            ..Default::default()
        }
        .plan()
        .unwrap()
        .unwrap()
    }
    #[test]
    fn routing_keeps_dns_and_user_priority() {
        let config = routed();
        for tun in [None, Some(test_tun())] {
            let bytes = config.for_session(12001, tun.as_ref()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE"));
            let c: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let rules = c["routing"]["rules"].as_array().unwrap();
            let tags: Vec<_> = rules
                .iter()
                .map(|r| r["outboundTag"].as_str().unwrap())
                .collect();
            let start = if tun.is_some() {
                assert_eq!(
                    tags,
                    [
                        "tun-dns", "proxy", "block", "proxy", "direct", "direct", "direct"
                    ]
                );
                assert_eq!(c["inbounds"][2]["sniffing"]["routeOnly"], true);
                2
            } else {
                assert_eq!(tags, ["block", "proxy", "direct", "direct"]);
                0
            };
            assert_eq!(rules[start]["domain"][0], "domain:example.org");
            assert_eq!(rules[start + 1]["ip"][0], "192.0.2.0/24");
            assert_eq!(rules[start + 2]["process"][0], "app");
            assert_eq!(rules[start + 2]["inboundTag"][0], "tun");
            for tag in tags {
                assert_eq!(
                    c["outbounds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|o| o["tag"] == tag)
                        .count(),
                    1
                );
            }
        }
    }
    #[test]
    fn geo_rules_use_typed_fields_and_tun_sniffing() {
        use crate::routing::Kind;
        let mut config = routed();
        let rules = &mut config.routing.as_mut().unwrap().rules;
        rules[0].kind = Kind::GeoSite;
        rules[0].value = "google".into();
        rules[1].kind = Kind::GeoIp;
        rules[1].value = "private".into();
        for tun in [None, Some(test_tun())] {
            let bytes = config.for_session(12001, tun.as_ref()).unwrap();
            let c: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let offset = if tun.is_some() {
                assert_eq!(c["inbounds"][2]["sniffing"]["routeOnly"], true);
                2
            } else {
                0
            };
            let rules = &c["routing"]["rules"];
            assert_eq!(rules[offset]["domain"][0], "geosite:google");
            assert_eq!(rules[offset + 1]["ip"][0], "geoip:private");
        }
    }

    #[test]
    #[ignore = "requires verified local Xray executable, syntax check only"]
    fn routing_xray_syntax() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        for tun in [None, Some(test_tun())] {
            let bytes = routed().for_session(12001, tun.as_ref()).unwrap();
            let mut child = Command::new(std::env::var_os("HAPPRS_TEST_XRAY").unwrap())
                .args(["run", "-test", "-config", "stdin:", "-format", "json"])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(&bytes).unwrap();
            assert!(child.wait().unwrap().success());
        }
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
    fn xray_only_contains_validated_settings() {
        let c = ValidatedConfig::parse(
            attempt(),
            &format!("{SAMPLE}&fp=firefox&sid=1234&flow=xtls-rprx-vision#PRIVATE"),
        )
        .unwrap();
        let data = c.xray_json().unwrap();
        assert!(!String::from_utf8_lossy(&data).contains("PRIVATE"));
        let v: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let out = &v["outbounds"][0];
        assert_eq!(
            out["streamSettings"]["realitySettings"]["fingerprint"],
            "firefox"
        );
        assert_eq!(out["streamSettings"]["realitySettings"]["shortId"], "1234");
        assert_eq!(out["settings"]["flow"], "xtls-rprx-vision");
        assert_eq!(v["inbounds"][0]["port"], 10808);
        assert_eq!(v["inbounds"][1]["port"], 10809);
        assert!(
            v["inbounds"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["listen"] == "127.0.0.1")
        );
        assert_eq!(v["outbounds"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn catalog_json_and_link_produce_identical_core_config() {
        use serde_json::json;
        let u = import::parse_uri(SAMPLE).unwrap();
        let key = u.query_pairs().find(|(k, _)| k == "pbk").unwrap().1;
        let user = json!({"id":u.username(),"encryption":"none","flow":"xtls-rprx-vision"});
        let mut out = json!({"protocol":"vless","tag":"PRIVATE",
            "settings":{"vnext":[{"address":"node.invalid","port":443,"users":[user]}]},
            "streamSettings":{"network":"tcp","security":"reality","realitySettings":{
                "serverName":"test.invalid","publicKey":key,"shortId":"00ab","fingerprint":"firefox"
            },"sockopt":{"interface":"PRIVATE"}}});
        let doc = json!([{"remarks":"PRIVATE","routing":{"rules":["PRIVATE"]},
            "outbounds":[out,{"protocol":"freedom"}]}]);
        let batch = import::parse(&doc.to_string(), Default::default()).unwrap();
        assert_eq!(batch.records.len(), 1);
        let expected = ValidatedConfig::parse(
            attempt(),
            &format!("{SAMPLE}&fp=firefox&sid=00ab&flow=xtls-rprx-vision"),
        )
        .unwrap()
        .xray_json()
        .unwrap();
        let check = |input: &str| {
            let config = ValidatedConfig::parse(attempt(), input).unwrap();
            assert!(config.xray_json().unwrap() == expected);
        };
        check(&batch.records[0].key);
        out["settings"] = user;
        out["settings"]["address"] = json!("node.invalid");
        out["settings"]["port"] = json!("443");
        out["streamSettings"]["network"] = json!("raw");
        let reality = &mut out["streamSettings"]["realitySettings"];
        reality.as_object_mut().unwrap().remove("publicKey");
        reality["password"] = json!(key);
        check(&out.to_string());
        for (path, bad) in [
            ("/settings/address", json!("host:443@other")),
            ("/settings/id", json!("bad")),
            ("/settings/port", json!(65536)),
            ("/settings/flow", json!("PRIVATE")),
            ("/settings/encryption", json!("PRIVATE")),
            ("/streamSettings/network", json!("xhttp")),
            ("/streamSettings/security", json!("tls")),
            ("/streamSettings/realitySettings/shortId", json!("f")),
            ("/streamSettings/realitySettings/password", json!("bad")),
            (
                "/streamSettings/realitySettings/serverName",
                json!("host&sid=aa"),
            ),
        ] {
            let mut item = out.clone();
            *item.pointer_mut(path).unwrap() = bad;
            assert!(
                ValidatedConfig::parse(attempt(), &item.to_string()).is_err(),
                "{path}"
            );
        }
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

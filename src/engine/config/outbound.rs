//! Adapt one catalog outbound, never a provider's full Xray configuration.
use super::{ConfigError, dns};
use ConfigError::{Invalid, Unsupported};
use serde_json::Value;
use zeroize::Zeroizing;

fn one(value: &Value) -> Result<&Value, ConfigError> {
    match value.as_array().map(Vec::as_slice) {
        Some([item]) => Ok(item),
        Some([_, _, ..]) => Err(Unsupported),
        _ => Err(Invalid),
    }
}

fn optional<'a>(value: &'a Value, key: &str, default: &'a str) -> Result<&'a str, ConfigError> {
    value
        .get(key)
        .map_or(Ok(default), |v| v.as_str().ok_or(Invalid))
}

pub(super) fn to_link(input: &str) -> Result<Zeroizing<String>, ConfigError> {
    let out: Value = serde_json::from_str(input).map_err(|_| Invalid)?;
    let stream = &out["streamSettings"];
    if out["protocol"] != "vless"
        || !matches!(optional(stream, "network", "tcp")?, "tcp" | "raw")
        || stream["security"] != "reality"
        || out.get("proxySettings").is_some()
        || stream["sockopt"].get("dialerProxy").is_some()
        || out["mux"]["enabled"] == true
    {
        return Err(Unsupported);
    }
    for key in ["tcpSettings", "rawSettings"] {
        if optional(&stream[key]["header"], "type", "none")? != "none" {
            return Err(Unsupported);
        }
    }
    let settings = &out["settings"];
    let (server, user) = if let Some(nodes) = settings.get("vnext") {
        let server = one(nodes)?;
        (server, one(&server["users"])?)
    } else {
        (settings, settings)
    };
    if optional(user, "encryption", "none")? != "none" {
        return Err(Unsupported);
    }
    let address = server["address"].as_str().ok_or(Invalid)?;
    let host = if let Ok(ip) = address.parse::<std::net::Ipv6Addr>() {
        format!("[{ip}]")
    } else if dns(address) {
        address.to_owned()
    } else {
        return Err(Invalid);
    };
    let port = server["port"]
        .as_u64()
        .or_else(|| server["port"].as_str()?.parse().ok())
        .filter(|n| (1..=65535).contains(n))
        .ok_or(Invalid)?;
    let id = user["id"].as_str().ok_or(Invalid)?;
    if !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return Err(Invalid);
    }
    let reality = &stream["realitySettings"];
    let key = optional(reality, "password", "")?;
    let public = optional(reality, "publicKey", "")?;
    if !key.is_empty() && !public.is_empty() && key != public {
        return Err(Invalid);
    }
    let key = if key.is_empty() { public } else { key };
    let mut link = Zeroizing::new(format!(
        "vless://{id}@{host}:{port}?security=reality&type=tcp&encryption=none&"
    ));
    let start = link.len();
    url::form_urlencoded::Serializer::for_suffix(&mut *link, start)
        .append_pair("sni", reality["serverName"].as_str().ok_or(Invalid)?)
        .append_pair("pbk", key.strip_suffix('=').unwrap_or(key))
        .append_pair("fp", optional(reality, "fingerprint", "chrome")?)
        .append_pair("sid", optional(reality, "shortId", "")?)
        .append_pair("flow", optional(user, "flow", "")?)
        .finish();
    Ok(link)
}

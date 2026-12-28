use super::protocol::{Invalid::*, *};
use serde_json::Value;

pub(super) fn label(value: &Value) -> &str {
    text(value, &["remarks", "ps", "name", "tag"]).unwrap_or("")
}
fn text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| value.get(k)?.as_str())
        .filter(|s| !s.trim().is_empty())
}
fn first(array: &Value) -> Parsed<&Value> {
    match array.as_array().map(Vec::as_slice) {
        Some([one]) => Ok(one),
        Some(many) if many.len() > 1 => Err(Unsupported),
        _ => Err(Damaged),
    }
}
fn server(value: &Value) -> Parsed<&Value> {
    let settings = &value["settings"];
    if let Some(nodes) = settings.get("vnext").or_else(|| settings.get("servers")) {
        first(nodes)
    } else if settings.get("address").is_some() && settings.get("port").is_some() {
        Ok(settings)
    } else {
        Ok(value)
    }
}

pub(super) fn endpoint(value: &Value) -> Parsed<(&str, u16)> {
    let server = server(value)?;
    let address = text(server, &["address", "add", "server", "host"]).ok_or(Damaged)?;
    let port = server
        .get("port")
        .or_else(|| server.get("server_port"))
        .ok_or(Damaged)?;
    let port = port
        .as_u64()
        .or_else(|| port.as_str()?.parse().ok())
        .ok_or(Damaged)?;
    if !host(address) || !(1..=65535).contains(&port) {
        return Err(Damaged);
    }
    Ok((address, port as u16))
}

pub(super) fn object(
    mut value: Value,
    forced: Option<Protocol>,
    inherited: &str,
) -> Parsed<Record> {
    let proto = if let Some(proto) = forced {
        proto
    } else if let Some(s) = text(&value, &["protocol"]) {
        Protocol::recognize(s)?
    } else if value.get("add").is_some() && value.get("id").is_some() {
        Protocol::Vmess
    } else if let Some(s) = text(&value, &["type"]) {
        Protocol::recognize(s)?
    } else {
        return Err(Unsupported);
    };
    endpoint(&value)?;
    let server = server(&value)?;
    let user = if let Some(users) = server.get("users") {
        first(users)?
    } else {
        server
    };
    match proto {
        Protocol::Vless | Protocol::Vmess if !text(user, &["id", "uuid"]).is_some_and(uuid) => {
            return Err(Damaged);
        }
        Protocol::Shadowsocks
            if text(server, &["method"]).is_none() || text(server, &["password"]).is_none() =>
        {
            return Err(Damaged);
        }
        Protocol::Trojan | Protocol::Hysteria2 if text(server, &["password", "auth"]).is_none() => {
            return Err(Damaged);
        }
        _ => {}
    }
    let stream = &value["streamSettings"];
    let network = text(stream, &["network"])
        .or_else(|| text(&value["transport"], &["type"]))
        .or_else(|| text(&value, &["net", "network", "transport"]))
        .unwrap_or("");
    let security = text(stream, &["security"])
        .or_else(|| text(&value, &["tls", "security"]))
        .unwrap_or_else(|| {
            if value["tls"]["enabled"] == true || value["tls"] == true {
                "tls"
            } else {
                ""
            }
        });
    let profile = Profile::new(proto, network, security)?;
    if profile.security == Security::Reality {
        let options = stream.get("realitySettings").unwrap_or(&value);
        let sni = text(options, &["serverName", "sni"]).ok_or(Damaged)?;
        let key = text(options, &["publicKey", "password", "pbk"]).ok_or(Damaged)?;
        if !reality(key, sni) {
            return Err(Damaged);
        }
    }
    let name = if inherited.is_empty() {
        label(&value)
    } else {
        inherited
    }
    .to_owned();
    let map = value.as_object_mut().ok_or(Damaged)?;
    for key in ["name", "remarks", "tag", "ps"] {
        map.remove(key);
    }
    if proto == Protocol::Vmess {
        map.insert("protocol".into(), Value::from("vmess"));
    }
    Ok(profile.record(value.to_string(), &name))
}

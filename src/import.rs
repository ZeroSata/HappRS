use base64::prelude::*;
use percent_encoding::percent_decode_str;
use std::collections::{HashMap, HashSet};
use url::Url;

pub const LIMIT: usize = 2 * 1024 * 1024;
pub struct Entry {
    pub key: String,
    pub name: String,
}

pub(crate) fn parse_uri(line: &str) -> Option<Url> {
    if line.len() > 8192 || line.chars().any(char::is_control) {
        return None;
    }
    let u = Url::parse(line).ok()?;
    if u.scheme() != "vless"
        || u.host_str()?.is_empty()
        || u.port()? == 0
        || u.password().is_some()
        || !u.path().is_empty()
    {
        return None;
    }
    let id = u.username();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let mut fields = HashMap::new();
    for (k, v) in u.query_pairs() {
        if fields.insert(k, v).is_some() {
            return None;
        }
    }
    if fields.get("security")? != "reality"
        || fields.get("type").is_some_and(|t| t != "tcp")
        || fields.get("encryption").is_some_and(|t| t != "none")
        || fields.get("sni")?.is_empty()
        || BASE64_URL_SAFE_NO_PAD
            .decode(fields.get("pbk")?.as_bytes())
            .ok()?
            .len()
            != 32
    {
        return None;
    }
    Some(u)
}

fn parse(line: &str) -> Option<Entry> {
    let mut u = parse_uri(line)?;
    let name = percent_decode_str(u.fragment().unwrap_or(""))
        .decode_utf8()
        .ok()?;
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let name = if name.is_empty() {
        "Сервер VLESS".into()
    } else {
        name
    };
    u.set_fragment(None);
    Some(Entry {
        key: u.into(),
        name,
    })
}
pub fn entries(body: &str) -> Result<Vec<Entry>, String> {
    if body.len() > LIMIT {
        return Err("Список превышает 2 МиБ".into());
    }
    let mut seen = HashSet::new();
    let mut errors = vec![];
    let mut nodes = vec![];
    for (i, line) in body.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match parse(line) {
            Some(n) if seen.insert(n.key.clone()) => nodes.push(n),
            Some(_) => errors.push(format!("{} — дубликат", i + 1)),
            None => {
                let reason = if !line.to_lowercase().starts_with("vless://") {
                    "нужен формат VLESS"
                } else if !line.contains("security=reality") {
                    "нужен TCP/REALITY"
                } else {
                    "проверьте UUID, адрес, порт, SNI и pbk"
                };
                errors.push(format!("{} — {reason}", i + 1));
            }
        }
        if errors.len() >= 10 {
            break;
        }
        if nodes.len() > 5000 {
            return Err("Больше 5000 серверов".into());
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "Список не импортирован. Проверьте строки\n{}",
            errors.join("\n")
        ));
    }
    if nodes.is_empty() {
        return Err("Пустой список".into());
    }
    Ok(nodes)
}
pub fn decode(body: String) -> Result<String, String> {
    if body.contains("://") {
        return Ok(body);
    }
    let compact: String = body.split_whitespace().collect();
    [
        BASE64_STANDARD,
        BASE64_STANDARD_NO_PAD,
        BASE64_URL_SAFE,
        BASE64_URL_SAFE_NO_PAD,
    ]
    .iter()
    .find_map(|e| e.decode(&compact).ok())
    .and_then(|b| String::from_utf8(b).ok())
    .ok_or_else(|| "Ожидается список ссылок или Base64".into())
}
pub fn usage(header: &str) -> crate::domain::Metadata {
    let fields: HashMap<_, _> = header
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let number = |key: &str| fields.get(key)?.parse::<u64>().ok();
    crate::domain::Metadata {
        used: number("upload")
            .zip(number("download"))
            .and_then(|(a, b)| a.checked_add(b)),
        limit: number("total"),
        unlimited: matches!(fields.get("total"), Some(&"∞") | Some(&"unlimited")),
        expires: number("expire").and_then(|v| v.try_into().ok()),
        ..Default::default()
    }
}
pub fn announcement(value: &str) -> Option<String> {
    let body = if let Some(b) = value.strip_prefix("base64:") {
        String::from_utf8(BASE64_STANDARD.decode(b.trim()).ok()?).ok()?
    } else {
        value.to_string()
    };
    let text: String = body
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect();
    (!text.is_empty()).then_some(text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_batch_is_private() {
        let err = entries("\nwrong-SECRET\n\nxyz").err().unwrap();
        assert!(err.contains("2 —") && err.contains("4 —") && !err.contains("SECRET"));
        assert_eq!(decode(BASE64_STANDARD.encode("test")).unwrap(), "test");
        let meta = usage("download=2; upload=3; total=0");
        assert_eq!((meta.used, meta.limit), (Some(5), Some(0)));
        assert!(usage("total=∞").unlimited);
        assert_eq!(usage("").used, None);
        assert_eq!(announcement("base64:SGk=").as_deref(), Some("Hi"));
    }
}

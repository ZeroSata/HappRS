use base64::prelude::*;
use std::collections::HashMap;
use url::Url;

pub const FIELDS: [&str; 7] = [
    "profile-title",
    "profile-update-interval",
    "subscription-userinfo",
    "announce",
    "announce-url",
    "support-url",
    "profile-web-page-url",
];
pub const LIMIT: usize = 2 * 1024 * 1024;
mod batch;
mod json;
mod metadata;
mod protocol;
pub use batch::{Batch, ImportError, parse};
pub use metadata::{announcement, apply as apply_metadata, usage};
pub use protocol::{Profile, Protocol, Record, Security, Transport};

/// Read only the destination from a normalized catalog record.
pub fn endpoint(record: &str) -> Option<(String, u16)> {
    if record.starts_with('{') {
        let value = serde_json::from_str(record).ok()?;
        let (host, port) = json::endpoint(&value).ok()?;
        return Some((host.to_owned(), port));
    }
    let url = Url::parse(record).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']);
    Some((host.to_owned(), url.port().filter(|p| *p != 0)?))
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
    if !protocol::uuid(u.username()) {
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

fn base64_text(body: &str) -> Option<String> {
    let compact: String = body.split_whitespace().collect();
    [
        BASE64_STANDARD,
        BASE64_STANDARD_NO_PAD,
        BASE64_URL_SAFE,
        BASE64_URL_SAFE_NO_PAD,
    ]
    .iter()
    .find_map(|engine| engine.decode(&compact).ok())
    .and_then(|b| String::from_utf8(b).ok())
}

pub fn decode(body: String) -> Result<String, String> {
    if body.len() > LIMIT {
        return Err(ImportError::Size.to_string());
    }
    let raw = body.trim_start_matches('\u{feff}').trim_start();
    if raw.starts_with(['#', '{', '[', '<']) || body.contains("://") {
        return Ok(body);
    }
    base64_text(raw).ok_or_else(|| ImportError::Format.to_string())
}

pub fn entries(body: &str) -> Result<Vec<Record>, String> {
    let batch = parse(body, Default::default()).map_err(|e| e.to_string())?;
    if batch.counts.damaged + batch.counts.unsupported + batch.counts.duplicates > 0 {
        return Err(batch.counts.to_string());
    }
    Ok(batch.records)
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

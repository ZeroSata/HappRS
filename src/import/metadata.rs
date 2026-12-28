use super::base64_text;
use crate::domain::Metadata;
use url::Url;

pub fn usage(header: &str) -> Metadata {
    let mut m = Metadata::default();
    let (mut up, mut down) = (None, None);
    for field in header.split(';') {
        let Some((key, value)) = field.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        let number = value.parse::<u64>().ok();
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => up = number,
            "download" => down = number,
            "total" => {
                m.limit = number;
                m.unlimited =
                    value == "∞" || value.eq_ignore_ascii_case("unlimited") || number == Some(0);
            }
            "expire" => {
                m.expires = number
                    .filter(|v| (1..=253402300799).contains(v))
                    .map(|n| n as i64)
            }
            _ => {}
        }
    }
    m.used = match (up, down) {
        (Some(a), Some(b)) => a.checked_add(b),
        _ => None,
    };
    m
}
pub(super) fn clean(value: &str, limit: usize) -> Option<String> {
    let s: String = value
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(limit)
        .collect();
    (!s.is_empty()).then_some(s)
}
fn text(value: &str, limit: usize) -> Option<String> {
    let decoded;
    let value = if let Some(encoded) = value.strip_prefix("base64:") {
        decoded = base64_text(encoded)?;
        &decoded
    } else {
        value
    };
    clean(value, limit)
}
pub fn announcement(value: &str) -> Option<String> {
    text(value, 512)
}

fn link(value: &str) -> Option<String> {
    let u = Url::parse(value).ok()?;
    (u.scheme() == "https"
        && u.has_host()
        && u.username().is_empty()
        && u.password().is_none()
        && !value.chars().any(char::is_control))
    .then(|| u.into())
}
pub fn apply(m: &mut Metadata, key: &str, value: &str) {
    let v = value.trim();
    if v.len() > 8192 {
        return;
    }
    match key.trim().to_ascii_lowercase().as_str() {
        "profile-title" => m.title = text(v, 25).filter(|s| !s.contains("://")),
        "profile-update-interval" => m.hours = v.parse().ok().filter(|n| *n > 0),
        "announce" => m.notice = announcement(v),
        "announce-url" => m.announce_url = link(v),
        "support-url" => m.support_url = link(v),
        "profile-web-page-url" => m.web_url = link(v),
        "subscription-userinfo" => {
            let u = usage(v);
            m.used = u.used;
            m.limit = u.limit;
            m.unlimited = u.unlimited;
            m.expires = u.expires;
        }
        _ => {}
    }
}
pub(super) fn merge(mut body: Metadata, headers: Metadata) -> Metadata {
    body.title = headers.title.or(body.title);
    body.notice = headers.notice.or(body.notice);
    body.hours = headers.hours.or(body.hours);
    body.used = headers.used.or(body.used);
    body.expires = headers.expires.or(body.expires);
    if headers.limit.is_some() || headers.unlimited {
        body.limit = headers.limit;
        body.unlimited = headers.unlimited;
    }
    body.announce_url = headers.announce_url.or(body.announce_url);
    body.support_url = headers.support_url.or(body.support_url);
    body.web_url = headers.web_url.or(body.web_url);
    body
}

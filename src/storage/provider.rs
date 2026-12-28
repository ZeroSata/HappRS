use crate::{domain::Metadata, import::Record};
use serde_json::{Value, json};
use zeroize::Zeroizing;

// Labels are untrusted provider data. Keep them out of the plaintext index.
// They follow the same order as the protected configurations and SQL positions.
pub(crate) fn encode(info: &Metadata, records: &[Record]) -> Zeroizing<Vec<u8>> {
    let names: Vec<_> = records.iter().map(|n| n.name.as_str()).collect();
    Zeroizing::new(
        json!({
            "title":info.title,"notice":info.notice,
            "support":info.support_url,"web":info.web_url,"announcement":info.announce_url,
            "names":names
        })
        .to_string()
        .into_bytes(),
    )
}

pub(super) fn restore(value: &Value, info: &mut Metadata) {
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    info.title = text("title");
    info.announce_url = text("announcement");
    info.support_url = text("support");
    info.web_url = text("web");
    info.notice = text("notice").or_else(|| info.notice.take());
}

pub(crate) fn remove(bytes: Vec<u8>, index: usize) -> Option<Zeroizing<Vec<u8>>> {
    let mut value: Value = serde_json::from_slice(&Zeroizing::new(bytes)).ok()?;
    let names = value["names"].as_array_mut()?;
    if index >= names.len() {
        return None;
    }
    names.remove(index);
    Some(Zeroizing::new(value.to_string().into_bytes()))
}

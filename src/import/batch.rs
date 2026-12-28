use super::{
    LIMIT, base64_text, json, metadata,
    protocol::{self, Invalid, Parsed, Record},
};
use crate::domain::{Counts, Metadata};
use serde_json::Value;
use std::{collections::HashSet, fmt};

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    Size,
    TooMany,
    Empty,
    Format,
    Html,
    Json,
    NoRecords(Counts, Vec<usize>),
}
impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Size => "Список превышает 2 МиБ",
            Self::TooMany => "Больше 5000 серверов",
            Self::Empty => "Пустой список",
            Self::Format => "Ожидается список ссылок, JSON или Base64",
            Self::Html => "Вместо подписки получена страница HTML",
            Self::Json => "Повреждён документ JSON",
            Self::NoRecords(counts, lines) => {
                write!(f, "{counts}")?;
                for n in lines {
                    write!(f, "\n{n} — запись не импортирована")?
                }
                return Ok(());
            }
        })
    }
}
impl std::error::Error for ImportError {}

#[derive(Default)]
pub struct Batch {
    pub records: Vec<Record>,
    pub metadata: Metadata,
    pub counts: Counts,
}
#[derive(Default)]
struct Parser {
    batch: Batch,
    seen: HashSet<String>,
    errors: Vec<usize>,
}
impl Parser {
    fn push(&mut self, entry: Parsed<Record>, index: usize) -> Result<(), ImportError> {
        let counts = &mut self.batch.counts;
        match entry {
            Ok(item) if self.seen.insert(item.key.clone()) => {
                if counts.imported >= 5000 {
                    return Err(ImportError::TooMany);
                }
                self.batch.records.push(item);
                counts.imported += 1;
            }
            Ok(_) => counts.duplicates += 1,
            Err(error) => {
                match error {
                    Invalid::Damaged => counts.damaged += 1,
                    Invalid::Unsupported => counts.unsupported += 1,
                }
                if self.errors.len() < 10 {
                    self.errors.push(index)
                }
            }
        }
        Ok(())
    }
    fn value(&mut self, mut value: Value, i: usize) -> Result<(), ImportError> {
        if let Some(fields) = value.as_object_mut() {
            for name in super::FIELDS {
                if let Some(v) = fields.remove(name) {
                    if let Some(text) = v.as_str() {
                        metadata::apply(&mut self.batch.metadata, name, text);
                    } else if v.is_u64() {
                        metadata::apply(&mut self.batch.metadata, name, &v.to_string());
                    }
                }
            }
        }
        if let Some(link) = value.as_str() {
            return self.push(protocol::uri(link.trim()), i);
        }
        if value.get("outbounds").is_some() {
            let name = metadata::clean(json::label(&value), 128).unwrap_or_default();
            let Some(list) = value["outbounds"].as_array_mut().filter(|a| !a.is_empty()) else {
                return self.push(Err(Invalid::Damaged), i);
            };
            let mut candidates = 0;
            for outbound in list.drain(..) {
                if matches!(
                    outbound["protocol"].as_str(),
                    Some("freedom" | "blackhole" | "dns")
                ) {
                    continue;
                }
                candidates += 1;
                self.push(json::object(outbound, None, &name), i)?;
            }
            if candidates == 0 {
                return self.push(Err(Invalid::Unsupported), i);
            }
            return Ok(());
        }
        if !value.is_object() {
            return self.push(Err(Invalid::Damaged), i);
        }
        self.push(json::object(value, None, ""), i)
    }
    fn json(&mut self, v: Value, i: usize) -> Result<(), ImportError> {
        if let Value::Array(values) = v {
            for (n, item) in values.into_iter().enumerate() {
                self.value(item, n + 1)?;
            }
            Ok(())
        } else {
            self.value(v, i)
        }
    }
    fn read(&mut self, body: &str, encoded: bool) -> Result<(), ImportError> {
        let body = body.trim_start_matches('\u{feff}');
        if body.contains('\0') {
            return Err(ImportError::Format);
        }
        let mut lines = Vec::new();
        for (i, s) in body.lines().enumerate() {
            let s = s.trim();
            if s.is_empty() || s.starts_with("//") || s.starts_with(';') {
                continue;
            }
            if let Some(comment) = s.strip_prefix('#') {
                if let Some((key, value)) = comment.split_once(':') {
                    metadata::apply(&mut self.batch.metadata, key, value)
                }
                continue;
            }
            if s.starts_with('<')
                || s.as_bytes()
                    .windows(5)
                    .any(|p| p.eq_ignore_ascii_case(b"<html"))
            {
                return Err(ImportError::Html);
            }
            lines.push((i + 1, s));
        }
        let Some(&(first, start)) = lines.first() else {
            return Err(ImportError::Empty);
        };
        if start.starts_with(['[', '{']) {
            let text = lines.iter().map(|(_, s)| *s).collect::<Vec<_>>().join("\n");
            if let Ok(doc) = serde_json::from_str(&text) {
                return self.json(doc, first);
            }
            // Never salvage individual lines from a broken JSON document.
            let mixed = lines.iter().any(|(_, s)| {
                s.split_once("://").is_some_and(|(scheme, _)| {
                    !scheme.is_empty() && scheme.bytes().all(|c| c.is_ascii_alphanumeric())
                })
            });
            if lines.len() == 1 || (!mixed && !start.ends_with(['}', ']'])) {
                return Err(ImportError::Json);
            }
        } else if !encoded
            && !lines
                .iter()
                .any(|(_, s)| s.contains("://") || s.starts_with(['{', '[']))
        {
            let text = lines.iter().map(|(_, s)| *s).collect::<String>();
            if let Some(decoded) = base64_text(&text) {
                return self.read(&decoded, true);
            }
        }
        for (i, line) in lines {
            if line.starts_with(['{', '[']) {
                if let Ok(doc) = serde_json::from_str(line) {
                    self.json(doc, i)?
                } else {
                    self.push(Err(Invalid::Damaged), i)?
                }
            } else {
                self.push(protocol::uri(line), i)?
            }
        }
        Ok(())
    }
}
pub fn parse(body: &str, headers: Metadata) -> Result<Batch, ImportError> {
    if body.len() > LIMIT {
        return Err(ImportError::Size);
    }
    let mut p = Parser::default();
    p.read(body, false)?;
    if p.batch.records.is_empty() {
        return Err(ImportError::NoRecords(p.batch.counts, p.errors));
    }
    p.batch.metadata = metadata::merge(p.batch.metadata, headers);
    Ok(p.batch)
}

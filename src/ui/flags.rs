use super::{icons, theme::MUTED};
use eframe::egui::*;

#[derive(Clone, Debug)]
pub struct Label {
    pub text: String,
    pub key: Option<String>,
}
fn indicator(c: char) -> Option<char> {
    let n = (c as u32).checked_sub(0x1f1e6)?;
    (n < 26).then(|| char::from(b'A' + n as u8))
}
impl Label {
    pub fn parse(name: &str, explicit: Option<&str>) -> Self {
        let neutral = || Self {
            text: name.into(),
            key: None,
        };
        let trimmed = name.trim_start();
        let mut chars = trimmed.chars();
        let mut codes = Vec::new();
        if let Some(code) = explicit {
            codes.push(code.to_ascii_uppercase());
        }
        let mut text = name;
        if let Some(a) = chars.next().and_then(indicator) {
            let Some(b) = chars.next().and_then(indicator) else {
                return neutral();
            };
            codes.push(format!("{a}{b}"));
            text = chars.as_str().trim_start();
            if text.chars().next().and_then(indicator).is_some() {
                return neutral();
            }
        }
        for token in text.split_whitespace() {
            if let Some(c) = token.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                && c.len() == 2
                && c.bytes().all(|b| b.is_ascii_alphabetic())
            {
                codes.push(c.to_ascii_uppercase());
            }
        }
        let Some(code) = codes.first() else {
            return neutral();
        };
        let key = format!("flags/{code}");
        if !icons::exists(&key) || codes.iter().any(|c| c != code) {
            return neutral();
        }
        Self {
            text: if text.is_empty() {
                code.clone()
            } else {
                text.into()
            },
            key: Some(key),
        }
    }
    pub fn paint(&self, p: &Painter, pos: Pos2, size: f32) {
        if let Some(key) = &self.key {
            icons::paint(p, key, pos, size, Color32::WHITE);
            p.circle_stroke(
                pos,
                size / 2.,
                Stroke::new(0.7, Color32::from_white_alpha(60)),
            );
        } else {
            icons::icon(p, "globe", pos, size, MUTED);
        }
    }
}
#[test]
fn markers() {
    for s in [
        "FINANCE",
        "Хельсинки",
        "🇫🇮 [SE]",
        "🇫🇮🇸🇪",
        "🇫🇮 🇸🇪",
        "[XX]",
        "FI Test",
        "foo[FI]",
    ] {
        assert!(Label::parse(s, None).key.is_none(), "{s}");
    }
    assert_eq!(Label::parse("🇫🇮 Хельсинки 🎮", None).text, "Хельсинки 🎮");
    assert_eq!(
        Label::parse("[nl] Амстердам", None).key.as_deref(),
        Some("flags/NL")
    );
    assert!(Label::parse("🇩🇪 Тест", Some("FI")).key.is_none());
    assert!(Label::parse("Сеть", Some("eu")).key.is_some());
}

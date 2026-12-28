use super::*;
use happrs::domain::Metadata;

fn bytes(value: Option<u64>) -> String {
    let Some(n) = value else { return "—".into() };
    let mut x = n as f64;
    let mut unit = "Б";
    for u in ["КБ", "МБ", "ГБ", "ТБ"] {
        if x < 1000. {
            break;
        }
        x /= 1000.;
        unit = u;
    }
    format!(
        "{} {unit}",
        format!("{x:.1}").trim_end_matches(".0").replace('.', ",")
    )
}
fn ratio(m: &Metadata) -> Option<f32> {
    let total = m.limit?;
    if total == 0 || m.unlimited {
        return None;
    }
    Some((m.used? as f64 / total as f64).min(1.) as f32)
}
fn remaining(m: &Metadata) -> Option<String> {
    if m.unlimited {
        return Some("Безлимитный трафик".into());
    }
    let bytes_left = m.limit?.saturating_sub(m.used?);
    Some(format!("Осталось {}", bytes(Some(bytes_left))))
}
fn days(expires: i64, now: i64) -> String {
    let seconds = expires.saturating_sub(now);
    if seconds <= 0 {
        return "Срок истёк".into();
    }
    format!("Осталось {} дн.", (seconds as u64).div_ceil(86400))
}
pub(super) fn card(ui: &mut Ui, m: &Metadata, w: f32) {
    let color = Color32::from_gray(53);
    if let Some(time) = &m.updated {
        let (r, _) = ui.allocate_exact_size(vec2(w, 21.), Sense::hover());
        ui.painter().rect_filled(r, 0, color);
        let hours = m.hours.map_or_else(String::new, |v| format!("  ·  {v} ч"));
        let galley = line(
            ui,
            &format!("Обновлено {time}{hours}"),
            w - 41.,
            FontId::proportional(11.),
            MUTED,
        );
        ui.painter().galley(r.min + vec2(33., 0.), galley, MUTED);
    }
    if m.used.is_some() || m.limit.is_some() || m.unlimited || m.expires.is_some() {
        let narrow = w < 345. && m.date.is_some();
        let left = remaining(m);
        let height = if narrow {
            76.
        } else if left.is_some() || m.date.is_some() {
            54.
        } else {
            36.
        };
        let (r, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 0, color);
        icons::icon(p, "info", r.min + vec2(17., 16.), 16., MUTED);
        let width = if narrow || m.date.is_none() {
            w - 46.
        } else {
            w - 180.
        };
        let bar = Rect::from_min_size(r.min + vec2(33., 5.), vec2(width, 22.));
        p.rect_filled(bar, 6, Color32::from_gray(32));
        if let Some(v) = ratio(m) {
            p.rect_filled(
                Rect::from_min_size(bar.min, vec2(width * v, 22.)),
                6,
                if m.used > m.limit {
                    Color32::from_rgb(157, 65, 57)
                } else {
                    Color32::from_rgb(89, 77, 184)
                },
            );
        }
        let quota = if m.unlimited {
            "∞".into()
        } else {
            bytes(m.limit)
        };
        let amount = format!("{} / {quota}", bytes(m.used));
        let text = line(ui, &amount, width - 6., semibold(12.), Color32::WHITE);
        p.galley(bar.center() - text.size() / 2., text, Color32::WHITE);
        ui.interact(bar, ui.scope_id().with("quota"), Sense::hover())
            .on_hover_text(amount);
        if let Some(left) = left {
            let g = line(ui, &left, width, FontId::proportional(11.), MUTED);
            p.galley(bar.left_bottom() + vec2(1., 4.), g, MUTED);
        }
        if let (Some(date), Some(expiry)) = (&m.date, m.expires) {
            let now = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs() as i64;
            let color = if expiry <= now {
                Color32::LIGHT_RED
            } else {
                Color32::WHITE
            };
            let caption = if expiry <= now {
                format!("Истёк {date}")
            } else {
                format!("До {date}")
            };
            let duration = days(expiry, now);
            if narrow {
                let msg = if expiry <= now {
                    caption
                } else {
                    format!("{caption} · {duration}")
                };
                let g = line(ui, &msg, w - 42., FontId::proportional(12.), color);
                p.galley(r.min + vec2(33., 51.), g, color);
            } else {
                p.text(
                    bar.right_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    caption,
                    FontId::proportional(12.),
                    color,
                );
                let g = line(ui, &duration, 122., FontId::proportional(11.), MUTED);
                p.galley(bar.right_bottom() + vec2(14., 4.), g, MUTED);
            }
        }
    }
    if let Some(message) = &m.notice {
        let text = ui.painter().layout(
            message.clone(),
            FontId::proportional(12.),
            Color32::from_rgb(216, 210, 255),
            w - 32.,
        );
        let (r, _) = ui.allocate_exact_size(vec2(w, text.size().y + 14.), Sense::hover());
        ui.painter()
            .rect_filled(r, 0, Color32::from_rgb(54, 50, 73));
        ui.painter()
            .galley(r.center() - text.size() / 2., text, Color32::WHITE);
    }
}
#[test]
fn format_limits() {
    assert_eq!(bytes(Some(1_500_000_000)), "1,5 ГБ");
    assert_eq!(bytes(Some(0)), "0 Б");
    assert_eq!(bytes(None), "—");
    let mut m = Metadata {
        used: Some(2),
        limit: Some(0),
        ..Default::default()
    };
    assert_eq!(ratio(&m), None);
    m.limit = Some(1);
    assert_eq!(ratio(&m), Some(1.));
    m.unlimited = true;
    assert_eq!(ratio(&m), None);
}
#[test]
fn balance_and_expiration() {
    let mut m = Metadata {
        limit: Some(10),
        used: Some(20),
        ..Default::default()
    };
    assert_eq!(remaining(&m).as_deref(), Some("Осталось 0 Б"));
    m.used = None;
    assert!(remaining(&m).is_none());
    m.unlimited = true;
    assert_eq!(remaining(&m).as_deref(), Some("Безлимитный трафик"));
    assert_eq!(days(42, 42), "Срок истёк");
    assert_eq!(days(86401, 0), "Осталось 2 дн.");
}

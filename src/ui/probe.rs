//! HTTPS through the current Xray HTTP listener, never a direct fallback.
use eframe::egui::{Button, Rect, Ui};
use happrs::session::{Attempt, Phase};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Repeat {
    #[default]
    Once,
    Reuse,
    Fresh,
}
type Measurement = Option<(u64, Option<u64>)>;
#[derive(Default)]
pub(super) struct Probe {
    attempt: Option<Attempt>,
    pending: Option<mpsc::Receiver<Measurement>>,
    cancel: Option<mpsc::Sender<()>>,
    head: bool,
    repeat: Repeat,
    label: Option<String>,
}
impl Probe {
    pub fn settings(&mut self, ui: &mut Ui) {
        ui.label("HTTPS через активный прокси · example.com");
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut changed = ui.selectable_value(&mut self.head, false, "GET").changed();
                changed |= ui.selectable_value(&mut self.head, true, "HEAD").changed();
                ui.separator();
                for (value, label) in [
                    (Repeat::Once, "Один запрос"),
                    (Repeat::Reuse, "Повтор с keep-alive"),
                    (Repeat::Fresh, "Новое соединение"),
                ] {
                    changed |= ui
                        .selectable_value(&mut self.repeat, value, label)
                        .changed();
                }
                if changed {
                    self.label = None;
                }
            });
        });
        ui.weak("Кнопка проверки находится под подключённым сервером. GET проверяет также содержимое ответа.");
    }
    pub fn poll(&mut self, phase: Phase) -> Option<(bool, bool)> {
        let active = match phase {
            Phase::Connected(a, _) => Some(a),
            _ => None,
        };
        if active != self.attempt {
            self.pending = None;
            self.cancel = None;
            self.attempt = active;
            self.label = None;
        }
        let result = match self.pending.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            r => r.unwrap_or(None),
        };
        self.pending = None;
        self.cancel = None;
        self.label = Some(match result {
            Some((first, Some(second))) => format!("200 · {first}/{second} мс"),
            Some((first, None)) => format!("200 · {first} мс"),
            None => "Сбой · повторить".into(),
        });
        Some((self.head, result.is_some()))
    }
    pub fn show(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let Some(attempt) = self.attempt else {
            return false;
        };
        let method = if self.head { "HEAD" } else { "GET" };
        let label = if self.pending.is_some() {
            "Проверка…"
        } else {
            self.label.as_deref().unwrap_or("Проверить HTTPS")
        };
        if ui
            .put(rect, Button::new(format!("{method} · {label}")))
            .on_hover_text("HTTPS через Xray · example.com")
            .clicked()
            && self.pending.is_none()
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            let (stop, cancelled) = mpsc::channel();
            self.cancel = Some(stop);
            let (head, repeat) = (self.head, self.repeat);
            std::thread::spawn(move || {
                let value = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()
                    .and_then(|rt| {
                        rt.block_on(async {
                            let mut request = std::pin::pin!(check(attempt, head, repeat));
                            while cancelled.try_recv() == Err(mpsc::TryRecvError::Empty) {
                                if let Ok(value) =
                                    tokio::time::timeout(Duration::from_millis(40), &mut request)
                                        .await
                                {
                                    return value;
                                }
                            }
                            None
                        })
                    });
                let _ = tx.send(value);
            });
        }
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        true
    }
}
async fn check(attempt: Attempt, head: bool, repeat: Repeat) -> Option<(u64, Option<u64>)> {
    let client = || {
        let proxy = reqwest::Proxy::all(format!("http://{}", attempt.ports.http)).ok()?;
        reqwest::Client::builder()
            .no_proxy()
            .proxy(proxy)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12))
            .user_agent(concat!("HappRS/", env!("CARGO_PKG_VERSION")))
            .build()
            .ok()
    };
    let mut conn = client()?;
    let first = once(&conn, head).await?;
    if repeat == Repeat::Once {
        return Some((first, None));
    }
    if repeat == Repeat::Fresh {
        conn = client()?;
    }
    Some((first, Some(once(&conn, head).await?)))
}
async fn once(client: &reqwest::Client, head: bool) -> Option<u64> {
    let start = Instant::now();
    let mut response = client
        .request(
            if head {
                reqwest::Method::HEAD
            } else {
                reqwest::Method::GET
            },
            "https://example.com/",
        )
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    if !head {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > 16384 - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        if !String::from_utf8_lossy(&bytes).contains("Example Domain") {
            return None;
        }
    }
    Some(start.elapsed().as_millis() as u64)
}

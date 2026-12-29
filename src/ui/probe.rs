//! Manual check for the VM build. No direct fallback and no provider URLs.
use eframe::egui::{Button, Rect, Ui};
use happrs::session::{Attempt, Phase};
use std::{sync::mpsc, time::Duration};

#[derive(Default)]
pub(super) struct Probe {
    attempt: Option<Attempt>,
    pending: Option<mpsc::Receiver<bool>>,
    result: Option<bool>,
}

impl Probe {
    pub fn poll(&mut self, phase: Phase) -> Option<bool> {
        let Phase::Connected(attempt, _) = phase else {
            *self = Self::default();
            return None;
        };
        if self.attempt != Some(attempt) {
            *self = Self {
                attempt: Some(attempt),
                ..Default::default()
            };
        }
        let ok = match self.pending.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            result => result.unwrap_or(false),
        };
        self.pending = None;
        self.result = Some(ok);
        Some(ok)
    }
    pub fn show(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let Some(attempt) = self.attempt else {
            return false;
        };
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui.put(
                rect,
                Button::new("Проверка HTTPS…").sense(eframe::egui::Sense::hover()),
            );
            return true;
        }
        let label = match self.result {
            None => "Проверить HTTPS",
            Some(true) => "HTTPS 200 · ответ верный",
            Some(false) => "Сбой HTTPS · повторить",
        };
        if ui
            .put(rect, Button::new(label))
            .on_hover_text("Запрос к example.com через HTTP-прокси Xray")
            .clicked()
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let ok = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .is_ok_and(|rt| rt.block_on(check(attempt)).unwrap_or(false));
                let _ = tx.send(ok);
            });
            ui.ctx().request_repaint();
        }
        true
    }
}

async fn check(attempt: Attempt) -> Result<bool, reqwest::Error> {
    let proxy = reqwest::Proxy::all(format!("http://{}", attempt.ports.http))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .user_agent(concat!("HappRS/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut res = client.get("https://example.com/").send().await?;
    if res.status() != reqwest::StatusCode::OK {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        if chunk.len() > 16384 - bytes.len() {
            return Ok(false);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).contains("Example Domain"))
}

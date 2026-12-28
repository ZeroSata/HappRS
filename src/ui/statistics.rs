use super::*;
use happrs::engine::traffic::{Bytes, Traffic};
use std::time::{Instant, SystemTime};

const EMPTY: &str = "Нет данных";

#[derive(Default)]
pub(super) struct Clock {
    id: Option<u64>,
    started: Option<String>,
}

impl Clock {
    pub fn sync(&mut self, phase: Phase) {
        let Phase::Connected(attempt, since) = phase else {
            *self = Self::default();
            return;
        };
        if self.id != Some(attempt.id) {
            self.id = Some(attempt.id);
            self.started = local_start(since);
        }
    }
}

fn local_start(since: Instant) -> Option<String> {
    let start = SystemTime::now()
        .checked_sub(since.elapsed())?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs();
    // Same local time conversion as the catalog. Only once per connected attempt.
    rusqlite::Connection::open_in_memory()
        .ok()?
        .query_row(
            "SELECT strftime('%d.%m.%Y %H:%M:%S', ?, 'unixepoch','localtime')",
            [i64::try_from(start).ok()?],
            |row| row.get(0),
        )
        .ok()
}

fn amount(value: Option<u64>, rate: bool) -> String {
    let Some(value) = value else {
        return EMPTY.into();
    };
    let digits = value.to_string();
    let mut result = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(' ');
        }
        result.push(c);
    }
    result.push_str(if rate { " Б/с" } else { " Б" });
    result
}

fn row(ui: &mut Ui, title: &str, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.colored_label(MUTED, title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(text)
                    .font(semibold(15.))
                    .color(if text == EMPTY { MUTED } else { color }),
            );
        });
    });
}

fn card(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(Color32::from_gray(38))
        .corner_radius(8.)
        .inner_margin(14.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .color(Color32::WHITE)
                    .font(semibold(16.)),
            );
            ui.add_space(6.);
            content(ui);
        });
    ui.add_space(8.);
}

fn counters(ui: &mut Ui, title: &str, speed: Option<Bytes>, total: Option<Bytes>) {
    card(ui, title, |ui| {
        row(
            ui,
            "Загрузка",
            &amount(speed.map(|n| n.down), true),
            Color32::LIGHT_GREEN,
        );
        row(
            ui,
            "Выгрузка",
            &amount(speed.map(|n| n.up), true),
            Color32::LIGHT_BLUE,
        );
        ui.add_space(4.);
        row(
            ui,
            "Получено",
            &amount(total.map(|n| n.down), false),
            Color32::WHITE,
        );
        row(
            ui,
            "Отправлено",
            &amount(total.map(|n| n.up), false),
            Color32::WHITE,
        );
    });
}

impl Client<'_> {
    pub(super) fn statistics(&self, ui: &mut Ui) {
        let elapsed = self.session_state.elapsed(Instant::now());
        let stats = if elapsed.is_some() && self.real {
            self.worker
                .as_ref()
                .map(SessionWorker::traffic)
                .unwrap_or_default()
        } else {
            Traffic::default()
        };
        let duration = elapsed.map(|d| {
            let t = d.as_secs();
            format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
        });
        let start = self.session_clock.started.as_deref().unwrap_or(EMPTY);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card(ui, "Сеанс", |ui| {
                    if let Some(server) = &self.active_server && elapsed.is_some() {
                        row(ui, "Сервер", &server.label.text, Color32::WHITE);
                    }
                    row(ui, "Начало", start, Color32::WHITE);
                    row(ui, "Длительность", duration.as_deref().unwrap_or(EMPTY), Color32::WHITE);
                });
                counters(ui, "Через прокси", stats.speed.proxy, stats.total.proxy);
                counters(ui, "Прямой трафик Xray", stats.speed.direct, stats.total.direct);
                let hint = "Учитываются только данные текущего сеанса Xray. Трафик приложений в обход ядра не измеряется.";
                ui.colored_label(MUTED, hint);
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_data_differs_from_zero_and_clock_resets() {
        assert_eq!(amount(None, true), EMPTY);
        assert_eq!(amount(Some(0), false), "0 Б");
        assert_eq!(amount(Some(1_234_567), true), "1 234 567 Б/с");
        let happrs::session::Effect::Launch(a) = happrs::session::Session::default()
            .start(Some(1), 10808, 10809)
            .unwrap()
        else {
            panic!()
        };
        let mut clock = Clock::default();
        clock.sync(Phase::Connected(a, Instant::now()));
        assert_eq!(clock.started.as_ref().unwrap().len(), 19);
        clock.sync(Phase::Idle);
        assert!(clock.started.is_none());
    }
}

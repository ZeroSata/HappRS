//! Session-only diagnostics. Never accept UI text, provider data or raw errors here.
use happrs::{engine::EngineError, subscriptions::DownloadError};
use std::{
    collections::VecDeque,
    fmt::Write as _,
    fs,
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 200;
#[derive(Debug)]
pub enum Event {
    Open,
    Catalog,
    Import,
    Storage,
    Download(DownloadError),
    Switch,
    Launch,
    Connected,
    TunConnected,
    Idle,
    Recovery,
    Engine(EngineError),
    Tcp {
        total: usize,
        failed: usize,
    },
    TcpError,
    #[cfg(feature = "vm-renderer")]
    Https {
        head: bool,
        ok: bool,
    },
}
impl Event {
    pub fn describe(&self) -> (&'static str, bool, String) {
        use DownloadError as D;
        use EngineError as E;
        use Event::*;
        match self {
            Open => ("Приложение", false, "HappRS запущен".into()),
            Catalog => ("Каталог", false, "Изменения сохранены".into()),
            Import => (
                "Импорт",
                true,
                "Не удалось добавить или обновить данные. Проверьте ссылку и формат профиля."
                    .into(),
            ),
            Storage => (
                "Каталог",
                true,
                "Не удалось изменить каталог. Проверьте доступ к локальным данным и повторите."
                    .into(),
            ),
            Download(D::Cancelled) => ("Загрузка", false, "Загрузка отменена".into()),
            Download(e) => {
                let (kind, hint) = match e {
                    D::Size | D::Empty | D::Html | D::Invalid => {
                        ("Импорт", "Проверьте прямую ссылку и формат подписки.")
                    }
                    D::Dns | D::Timeout | D::Network => {
                        ("Сеть", "Проверьте подключение и повторите.")
                    }
                    D::Tls => ("Сеть", "Проверьте дату и сертификат сервера."),
                    D::Status(403 | 429) | D::ForbiddenAuth | D::ForbiddenHtml => ("Загрузка", ""),
                    _ => ("Загрузка", "Проверьте ссылку или обратитесь к поставщику."),
                };
                (
                    kind,
                    true,
                    if hint.is_empty() {
                        e.to_string()
                    } else {
                        format!("{e}. {hint}")
                    },
                )
            }
            Switch => ("Сеанс", false, "Запрошена смена сервера".into()),
            Launch => ("Xray", false, "Запуск ядра".into()),
            TunConnected => (
                "Windows",
                false,
                "Xray TUN · адаптер, маршруты и DNS проверены".into(),
            ),
            Connected => ("Windows", false, "Локальный прокси включён".into()),
            Idle => ("Сеанс", false, "Сеанс завершён".into()),
            Recovery => (
                "Восстановление",
                true,
                "Очистка не завершена. Нажмите кнопку питания для повторной попытки.".into(),
            ),
            Engine(e) => {
                let (kind, hint) = match e {
                    E::Occupied => ("Порты", ""),
                    E::TunAdmin
                    | E::TunBusy
                    | E::TunDriver
                    | E::TunIpv6
                    | E::TunNetwork
                    | E::TunOptions => ("TUN", ""),
                    E::Journal | E::Cleanup | E::TunRecovery => ("Восстановление", ""),
                    E::Proxy => ("Windows", " Проверьте системный прокси."),
                    E::Config(_) | E::Profile => ("Профиль", " Выберите совместимый сервер."),
                    E::Busy => ("Сеанс", " Завершите предыдущий сеанс."),
                    _ => ("Ядро", ""),
                };
                (kind, true, format!("{e}{hint}"))
            }
            Tcp { total, failed } => (
                "TCP",
                *failed != 0,
                if *failed == 0 {
                    format!("Доступно серверов — {total}")
                } else {
                    format!(
                        "Без ответа или без TCP — {failed} из {total}. Проверьте сеть и параметры сервера."
                    )
                },
            ),
            TcpError => (
                "TCP",
                true,
                "Не удалось выполнить проверку. Выберите сервер и повторите.".into(),
            ),
            #[cfg(feature = "vm-renderer")]
            Https { head, ok } => (
                if *head { "HTTPS HEAD" } else { "HTTPS GET" },
                !*ok,
                if *ok {
                    "Прокси вернул HTTP 200, ответ проверен"
                } else {
                    "Не получен ожидаемый ответ через прокси. Повторите или смените сервер."
                }
                .into(),
            ),
        }
    }
}

fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}
pub struct Journal(VecDeque<(u64, Event)>);

/// The text reviewed in the UI is the same text written to disk.
pub struct Report(String);

impl Report {
    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn save(&self, dir: &Path) -> io::Result<String> {
        fs::create_dir_all(dir)?;
        let name = format!("HappRS-{}.txt", now().as_millis());
        let mut file = fs::File::create_new(dir.join(&name))?;
        file.write_all(self.0.as_bytes())?;
        file.flush()?;
        Ok(name)
    }
}
impl Default for Journal {
    fn default() -> Self {
        let mut j = Self(VecDeque::new());
        j.push(Event::Open);
        j
    }
}
impl Journal {
    pub fn push(&mut self, event: Event) {
        if self.0.len() == LIMIT {
            self.0.pop_back();
        }
        self.0.push_front((now().as_secs(), event));
    }
    pub fn rows(
        &self,
        errors: bool,
    ) -> impl Iterator<Item = (String, &'static str, bool, String)> + '_ {
        self.0.iter().filter_map(move |(t, e)| {
            let (category, error, text) = e.describe();
            (!errors || error).then(|| {
                (
                    format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60),
                    category,
                    error,
                    text,
                )
            })
        })
    }
    pub fn report(&self, errors: bool) -> Report {
        let filter = if errors {
            "Ошибки"
        } else {
            "Все события"
        };
        let mut text = format!("HappRS {} | UTC | {filter}\n", env!("CARGO_PKG_VERSION"));
        for (time, kind, error, msg) in self.rows(errors) {
            writeln!(
                text,
                "{time} {} {kind} · {msg}",
                if error { "!" } else { "-" }
            )
            .expect("formatting into String cannot fail");
        }
        Report(text)
    }
}

//! Process lifecycle. All methods run on a worker, never on the UI thread.
pub mod config;
pub mod mock;
mod process;
mod simulation;
pub mod traffic;
pub mod tun;
pub use process::{ProcessEngine, isolated};
pub use simulation::SessionWorker;
pub type Simulation = SessionWorker;

use crate::session::Attempt;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Health {
    Starting,
    Ready,
    Connected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EngineError {
    Config(config::ConfigError),
    Integrity,
    TunDriver,
    TunAdmin,
    TunBusy,
    TunNetwork,
    TunRecovery,
    TunOptions,
    TunIpv6,
    Proxy,
    Journal,
    Occupied,
    Profile,
    Routing,
    Busy,
    Spawn,
    Protocol,
    Timeout,
    Exited,
    Cleanup,
    Worker,
}
impl fmt::Display for EngineError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Config(err) => return err.fmt(out),
            Self::Integrity => "Нужен проверенный xray.exe v26.12.22 рядом с HappRS.",
            Self::TunDriver => "Нужен проверенный wintun.dll из комплекта HappRS.",
            Self::TunAdmin => "Для TUN запустите HappRS от имени администратора.",
            Self::TunBusy => "HappRS-TUN или маршруты туннеля уже заняты.",
            Self::TunNetwork => "Не удалось подтвердить адаптер, маршруты или DNS TUN.",
            Self::TunRecovery => {
                "Проверьте адаптер HappRS-TUN, маршруты и DNS. Повторите проверку."
            }
            Self::TunOptions => "Проверьте IP сервера DNS, сети CIDR и имена процессов TUN.",
            Self::TunIpv6 => "IPv6 отключён в Windows. Выберите IPv4.",
            Self::Proxy => "Не удалось применить прокси Windows или его настройки изменены извне.",
            Self::Journal => "Проверьте журнал восстановления прокси. Повторите восстановление.",
            Self::Occupied => "Порт 10808 или 10809 занят. Освободите его и повторите.",
            Self::Profile => "Не удалось прочитать защищённый профиль. Обновите каталог.",
            Self::Routing => "Проверьте профиль маршрутизации в настройках подписки.",
            Self::Busy => "Уже запущен другой сеанс.",
            Self::Spawn => "Не удалось запустить процесс. Проверьте сборку и повторите.",
            Self::Protocol => "Ядро не подтвердило готовность. Проверьте версию.",
            Self::Timeout => "Время ожидания ядра истекло. Повторите запуск.",
            Self::Exited => "Процесс ядра неожиданно завершился. Повторите запуск.",
            Self::Cleanup => "Не удалось завершить процесс. Повторите очистку.",
            Self::Worker => "Сбой фоновой задачи. Повторите запуск.",
        })
    }
}
impl std::error::Error for EngineError {}
pub trait Engine: Send + 'static {
    fn launch(&mut self, attempt: Attempt) -> Result<(), EngineError>;
    fn poll(&mut self) -> Result<Health, EngineError>;
    fn counters(&self) -> traffic::Counters {
        traffic::Counters::default()
    }
    fn stop(&mut self) -> Result<(), EngineError>;
}

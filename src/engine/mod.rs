//! Process lifecycle. All methods run on a worker, never on the UI thread.
pub mod config;
pub mod mock;
mod process;
mod simulation;
pub use process::ProcessEngine;
pub use simulation::Simulation;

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
    fn stop(&mut self) -> Result<(), EngineError>;
}

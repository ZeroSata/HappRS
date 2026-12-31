use std::{fmt, io::Write};

#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Update,
    UpdateTrial,
    Restore,
    Link,
    Window,
    Renderer,
    Mode,
    Recovery,
    Storage,
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Update => f.write_str("Обновление не установлено. Закройте другие копии HappRS, проверьте пакет, права и свободное место."),
            Self::UpdateTrial => f.write_str("Пробный запуск обновления не завершился."),
            Self::Restore => f.write_str("Восстановление файлов прервалось. Закройте другие копии HappRS и снова откройте happrs.exe. Состояние восстановления сохранено в .happrs-update."),
            Self::Link => f.write_str("Не удалось передать ссылку. Проверьте окно HappRS и повторите попытку."),
            Self::Mode => f.write_str("Раздельные режимы запуска — --demo --simulate и --xray для Windows."),
            Self::Recovery=>f.write_str("Не удалось восстановить прокси. Закройте другие сеансы HappRS и повторите запуск."),
            Self::Storage => {
                f.write_str("Ошибка каталога. Проверьте права на папку данных и версию базы.")
            }
            Self::Renderer => f.write_str("Для --wgpu нужна сборка с функцией vm-renderer."),
            Self::Window => {
                f.write_str("Не удалось открыть окно. Проверьте поддержку OpenGL или DirectX 12 и повторите запуск.")
            }
        }
    }
}
impl std::error::Error for Failure {}

pub const START: &str = "HappRS: запуск";
pub fn run(
    output: &mut impl Write,
    launch: impl FnOnce() -> Result<(), Failure>,
) -> Result<(), Failure> {
    let _ = writeln!(output, "{START}");
    let result = launch();
    match result {
        Ok(()) => {
            let _ = writeln!(output, "HappRS: завершение");
        }
        Err(error) => {
            let _ = writeln!(output, "HappRS: {error}");
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_window_does_not_log_backend_details() {
        let mut log = Vec::new();
        let fake = || Err::<(), _>("https://example.invalid/?secret=TEST_KEY");
        assert!(run(&mut log, || fake().map_err(|_| Failure::Window)).is_err());
        let log = String::from_utf8_lossy(&log);
        assert!(log.contains("OpenGL"));
        assert!(!log.contains("TEST_KEY"));
    }
}

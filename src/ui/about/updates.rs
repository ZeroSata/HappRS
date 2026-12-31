use super::*;
use crate::install::Request;
use happrs::update::{
    Error,
    github::{Failure, Offer, Progress, Source},
};
use std::{
    sync::Arc,
    thread::{Builder, JoinHandle},
    time::Duration,
};

enum Outcome {
    Idle,
    Current,
    Available(Box<Offer>),
    Saved(Request),
    Failed(Failure),
}

struct Task {
    handle: JoinHandle<Result<Outcome, Failure>>,
    progress: Arc<Progress>,
    size: Option<u64>,
}

pub(in crate::ui) struct Updates {
    source: Result<Source, Failure>,
    result: Outcome,
    task: Option<Task>,
    confirming: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            source: Source::configured(),
            result: Outcome::Idle,
            task: None,
            confirming: false,
        }
    }
}

impl Updates {
    pub(in crate::ui) fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub(in crate::ui) fn cancel(&self) {
        if let Some(task) = &self.task {
            task.progress.cancel();
        }
    }

    pub(in crate::ui) fn poll(&mut self, ctx: &Context) {
        let Some(task) = &self.task else { return };
        if task.handle.is_finished() {
            let task = self.task.take().unwrap();
            self.result = task
                .handle
                .join()
                .unwrap_or(Err(Failure::Network))
                .unwrap_or_else(Outcome::Failed);
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn start(&mut self, source: Source) {
        if self.busy() {
            return;
        }
        let previous = std::mem::replace(&mut self.result, Outcome::Idle);
        let size = match &previous {
            Outcome::Available(o) => Some(o.size()),
            _ => None,
        };
        let progress = Arc::new(Progress::default());
        let job = Arc::clone(&progress);
        let handle = Builder::new().spawn(move || {
            if let Outcome::Available(offer) = previous {
                let root = crate::platform::data_dir()
                    .map_err(|_| Failure::Storage)?
                    .join("Updates");
                let dir = offer.download(&root, &job)?;
                Ok(Outcome::Saved(Request { offer, dir }))
            } else {
                Ok(match source.check(&job)? {
                    Some(offer) => Outcome::Available(Box::new(offer)),
                    None => Outcome::Current,
                })
            }
        });
        match handle {
            Ok(handle) => {
                self.task = Some(Task {
                    handle,
                    progress,
                    size,
                })
            }
            Err(_) => self.result = Outcome::Failed(Failure::Network),
        }
    }

    pub(in crate::ui) fn cancel_confirmation(&mut self) {
        self.confirming = false;
    }

    pub(super) fn show(&mut self, ui: &mut Ui, blocker: Option<&str>) -> Option<Request> {
        let mut install = false;
        ui.horizontal_wrapped(|ui| {
            if let Some(task) = &self.task {
                if ui.button("Отмена").clicked() {
                    self.cancel();
                }
                if let Some(size) = task.size {
                    let received = task.progress.received();
                    let text = if received == size {
                        "Проверка SHA-256…".to_owned()
                    } else {
                        format!("{:.1} из {:.1} МиБ", mib(received), mib(size))
                    };
                    ui.add(
                        ProgressBar::new(received as f32 / size as f32)
                            .desired_width(220.)
                            .text(text),
                    );
                } else {
                    ui.spinner();
                    ui.label("Проверка выпуска на GitHub…");
                }
                return;
            }
            let label = match &self.result {
                Outcome::Available(offer) => {
                    format!("Скачать {} · {:.1} МиБ", offer.version(), mib(offer.size()))
                }
                _ => "Проверить обновления".to_string(),
            };
            let clicked = ui
                .add_enabled(self.source.is_ok(), Button::new(label))
                .clicked();
            let source = match &self.source {
                Err(error) => {
                    ui.label(RichText::new(message(error)).color(MUTED));
                    return;
                }
                Ok(source) => source,
            };
            if clicked {
                self.confirming = false;
                self.start(source.clone());
                ui.ctx().request_repaint();
                return;
            }
            match &self.result {
                Outcome::Idle => {
                    ui.label(RichText::new("GitHub Releases · стабильный канал").color(MUTED));
                }
                Outcome::Current => {
                    ui.label("Новой версии нет.");
                }
                Outcome::Available(_) => {
                    ui.label("Подпись манифеста верна.");
                    if ui.button("Позже").clicked() {
                        self.result = Outcome::Idle;
                    }
                }
                Outcome::Saved(Request { dir, offer }) => {
                    ui.label(
                        RichText::new("Пакет проверен и сохранён.").color(Color32::LIGHT_GREEN),
                    );
                    if let Some(folder) = dir.file_name() {
                        ui.label(format!(
                            r"%LOCALAPPDATA%\HappRS\Updates\{}",
                            folder.to_string_lossy()
                        ));
                    }
                    if offer.database_schema() != happrs::storage::SCHEMA {
                        ui.label("Для установки нужна поддержка миграции каталога.");
                    } else if let Some(reason) = blocker {
                        self.confirming = false;
                        ui.label(reason);
                    } else if self.confirming {
                        ui.label(
                            "HappRS сохранит каталог, закроется и проверит запуск новой версии.",
                        );
                        install = ui
                            .button(format!("Закрыть и установить {}", offer.version()))
                            .clicked();
                        if ui.button("Отмена").clicked() {
                            self.confirming = false;
                        }
                    } else if ui
                        .button(format!("Установить {}", offer.version()))
                        .clicked()
                    {
                        self.confirming = true;
                    }
                }
                Outcome::Failed(e) => {
                    let color = if e == &Failure::Cancelled {
                        MUTED
                    } else {
                        Color32::LIGHT_RED
                    };
                    ui.label(RichText::new(message(e)).color(color));
                }
            }
        });
        if install
            && let Outcome::Saved(request) = std::mem::replace(&mut self.result, Outcome::Idle)
        {
            return Some(request);
        }
        None
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.
}

fn message(e: &Failure) -> &'static str {
    match e {
        Failure::NotConfigured => "Репозиторий GitHub не задан.",
        Failure::Repository => "Ошибка в имени репозитория GitHub.",
        Failure::Network => "Ошибка связи с GitHub. Повторите попытку.",
        Failure::RateLimit => "GitHub ограничил доступ. Повторите позже.",
        Failure::NotFound => "Репозиторий, выпуск или файл недоступен.",
        Failure::Metadata => "Неполный выпуск или неверный размер файла.",
        Failure::Redirect => "Загрузка с постороннего адреса запрещена.",
        Failure::Storage => "Проверьте доступ к папке Updates и место на диске.",
        Failure::Cancelled => "Операция отменена.",
        Failure::Verification(error) => match error {
            Error::NoTrustedKey => "В сборке нет доверенного ключа.",
            Error::Signature => "Подпись манифеста не подтверждена.",
            Error::NotNewer | Error::OlderSchema => "Выпуск устарел или несовместим с каталогом.",
            Error::Digest => "SHA-256 пакета не совпадает с манифестом.",
            Error::Size => "Неверный размер файла обновления.",
            _ => "Манифест не соответствует выпуску HappRS.",
        },
    }
}

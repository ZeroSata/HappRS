use super::*;
use crate::xray::integrity::{self, Problem, Report};
use std::thread::{Builder, JoinHandle};

#[derive(Default)]
pub(in crate::ui) enum Check {
    #[default]
    Idle,
    Running(JoinHandle<Report>),
    Done(Report),
}

impl Check {
    fn start(&mut self) {
        *self = match Builder::new().spawn(integrity::inspect) {
            Ok(worker) => Self::Running(worker),
            Err(_) => Self::Done([Err(Problem::Unreadable); 2]),
        };
    }

    pub(in crate::ui) fn leave(&mut self) {
        // Keep at most one reader alive even during rapid page switching.
        if !matches!(self, Self::Running(worker) if !worker.is_finished()) {
            *self = Self::Idle;
        }
    }

    pub(super) fn poll(&mut self, ctx: &Context) {
        if matches!(self, Self::Idle) {
            self.start();
        }
        if let Self::Running(worker) = self {
            if !worker.is_finished() {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            } else if let Self::Running(worker) = std::mem::take(self) {
                *self = Self::Done(worker.join().unwrap_or([Err(Problem::Unreadable); 2]));
            }
        }
    }

    pub(super) fn button(&mut self, ui: &mut Ui) {
        let running = matches!(self, Self::Running(_));
        if ui
            .add_enabled(!running, Button::new("Проверить SHA-256"))
            .on_hover_text("Сравнить xray.exe и wintun.dll рядом с HappRS с эталонами этой сборки")
            .clicked()
        {
            self.start();
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn status(&self, ui: &mut Ui, index: usize) {
        let (label, color, detail) = match self {
            Self::Idle | Self::Running(_) => ("Проверка…", MUTED, "Чтение файла"),
            Self::Done(results) => match results[index] {
                Ok(()) => (
                    "Проверен",
                    Color32::LIGHT_GREEN,
                    "SHA-256 совпадает с эталоном сборки",
                ),
                Err(Problem::Missing) => (
                    "Файл не найден",
                    Color32::YELLOW,
                    "Распакуйте полный комплект рядом с HappRS",
                ),
                Err(Problem::Unreadable) => (
                    "Ошибка проверки",
                    Color32::LIGHT_RED,
                    "Проверьте доступ к файлу и повторите проверку",
                ),
                Err(Problem::Mismatch) => (
                    "SHA-256 не совпадает",
                    Color32::LIGHT_RED,
                    "Файл отличается от эталона. Восстановите его из исходного комплекта",
                ),
            },
        };
        let name = ["xray.exe", "wintun.dll"][index];
        ui.label(RichText::new(label).color(color))
            .on_hover_text(format!("{name}\n{detail}"));
    }
}

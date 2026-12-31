use super::*;
impl Client<'_> {
    pub(super) fn logs(&mut self, ui: &mut Ui) {
        // The application background stays dark even when Windows uses light mode.
        *ui.visuals_mut() = theme::dark_visuals();
        ui.visuals_mut().override_text_color = Some(Color32::from_gray(225));
        if self.report.is_some() {
            self.report_preview(ui);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.errors_only, false, "Все события");
            ui.selectable_value(&mut self.errors_only, true, "Ошибки");
            ui.add_space(12.);
            if ui
                .button("Просмотреть отчёт")
                .on_hover_text("Подготовить отчёт по выбранному фильтру")
                .clicked()
            {
                self.report = Some(self.journal.report(self.errors_only));
                self.saved = None;
                ui.ctx().request_repaint();
            }
        });
        ui.label(
            RichText::new("До 200 событий текущего запуска · время UTC · новые сверху")
                .color(MUTED),
        );
        if let Some(msg) = &self.saved {
            ui.label(msg);
        }
        ui.add_space(8.);
        ScrollArea::vertical()
            .id_salt(("events", self.errors_only))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut rows = self.journal.rows(self.errors_only).peekable();
                if rows.peek().is_none() {
                    ui.label("Ошибок нет");
                }
                for (time, kind, error, msg) in rows {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.monospace(time);
                        ui.label(RichText::new(kind).font(semibold(15.)).color(if error {
                            Color32::from_rgb(255, 154, 135)
                        } else {
                            Color32::from_rgb(169, 162, 255)
                        }));
                        if error {
                            ui.label("Ошибка");
                        }
                    });
                    ui.label(msg);
                    ui.add_space(5.);
                }
            });
    }

    fn report_preview(&mut self, ui: &mut Ui) {
        let Some(report) = &self.report else { return };
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            back = ui.button("К событиям").clicked();
            if ui.button("Сохранить отчёт").clicked() {
                self.saved = Some(match crate::platform::data_dir() {
                    Ok(dir) => match report.save(&dir.join("Reports")) {
                        Ok(name) => format!(r"Сохранено в %LOCALAPPDATA%\HappRS\Reports\{name}"),
                        Err(_) => save_error(),
                    },
                    Err(_) => save_error(),
                });
            }
        });
        if back {
            self.report = None;
            ui.ctx().request_repaint();
            return;
        }
        ui.label(RichText::new("Диагностический отчёт").font(semibold(18.)));
        ui.label(
            RichText::new("Проверьте содержимое перед передачей. TXT сохраняется локально.")
                .color(MUTED),
        );
        if let Some(msg) = &self.saved {
            ui.label(msg);
        }
        ui.separator();
        ScrollArea::vertical()
            .id_salt("diagnostic_report")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    Label::new(RichText::new(report.text()).monospace())
                        .wrap()
                        .selectable(true),
                );
            });
    }
}

fn save_error() -> String {
    "Не удалось сохранить отчёт. Проверьте права записи и свободное место.".into()
}

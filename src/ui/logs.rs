use super::*;
impl Client<'_> {
    pub(super) fn logs(&mut self, ui: &mut Ui) {
        // The application background stays dark even when Windows uses light mode.
        *ui.visuals_mut() = Visuals::dark();
        ui.visuals_mut().override_text_color = Some(Color32::from_gray(225));
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.errors_only, false, "Все события");
            ui.selectable_value(&mut self.errors_only, true, "Ошибки");
            ui.add_space(12.);
            if ui
                .button("Сохранить отчёт")
                .on_hover_text("Сохранить видимые по фильтру события в TXT")
                .clicked()
            {
                self.saved = Some(
                    match crate::platform::data_dir().ok().and_then(|dir| {
                        self.journal
                            .save(&dir.join("Reports"), self.errors_only)
                            .ok()
                    }) {
                        Some(name) => format!(r"Сохранено в %LOCALAPPDATA%\HappRS\Reports\{name}"),
                        None => {
                            "Не удалось сохранить отчёт. Проверьте права записи и свободное место."
                                .into()
                        }
                    },
                );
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
}

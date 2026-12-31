use super::*;
mod updates;
pub(super) use updates::Updates;
#[cfg(windows)]
mod check;
#[cfg(windows)]
pub(super) use check::Check;

pub(super) struct License {
    name: &'static str,
    terms: &'static str,
    text: &'static str,
}

static LICENSES: [License; 4] = [
    License {
        name: "Xray",
        terms: "Mozilla Public License 2.0",
        text: include_str!("../../assets/LICENSE-Xray"),
    },
    License {
        name: "Wintun",
        terms: "Prebuilt Binaries License",
        text: include_str!("../../assets/LICENSE-Wintun"),
    },
    License {
        name: "Lucide",
        terms: "ISC и MIT",
        text: include_str!("../../assets/LICENSE-lucide"),
    },
    License {
        name: "Circle Flags",
        terms: "MIT",
        text: include_str!("../../assets/LICENSE-circle-flags"),
    },
];

// Versions pinned by the Windows package, independent of files beside this executable.
const VERSIONS: [(&str, &str); 3] = [
    ("HappRS", env!("CARGO_PKG_VERSION")),
    ("Xray", "26.12.22"),
    ("Wintun", "0.14.1"),
];

impl Client<'_> {
    pub(super) fn about(&mut self, ui: &mut Ui) {
        *ui.visuals_mut() = theme::dark_visuals();
        if let Some(license) = self.license {
            ui.horizontal_wrapped(|ui| {
                let back = ui.button("‹  Назад");
                if back.clicked()
                    || (!self.add
                        && self.dialog.is_none()
                        && !self.options.confirm
                        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
                {
                    self.license = None;
                }
                ui.label(RichText::new(license.name).font(semibold(17.)));
                ui.label(RichText::new(license.terms).color(MUTED));
            });
            ui.separator();
            ScrollArea::vertical()
                .id_salt(("license", license.name))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(Label::new(license.text).wrap().selectable(true));
                });
            return;
        }

        ScrollArea::vertical()
            .id_salt("about")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                #[cfg(windows)]
                self.component_check.poll(ui.ctx());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Версии этой сборки").font(semibold(18.)));
                    #[cfg(windows)]
                    self.component_check.button(ui);
                });
                ui.add_space(5.);
                for (i, (name, version)) in VERSIONS.iter().enumerate() {
                    Frame::NONE
                        .fill(Color32::from_gray(if i % 2 == 0 { 38 } else { 45 }))
                        .inner_margin(Margin::symmetric(14, 8))
                        .corner_radius(5)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(*name).font(semibold(15.)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.monospace(*version);
                                    if i == 0 {
                                        ui.add_space(16.);
                                        ui.label(
                                            RichText::new(if self.real {
                                                "Локальный каталог · Xray"
                                            } else {
                                                "Локальный каталог"
                                            })
                                            .color(MUTED),
                                        );
                                    }
                                    #[cfg(windows)]
                                    if i > 0 {
                                        ui.add_space(16.);
                                        self.component_check.status(ui, i - 1);
                                    }
                                });
                            });
                        });
                }
                ui.add_space(5.);
                let blocker = self.install_blocker();
                if let Some(request) = self.updates.show(ui, blocker)
                    && let Some(slot) = &mut self.install
                {
                    **slot = Some(request);
                    self.closing = true;
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    ui.disable();
                }
                ui.add_space(6.);
                ui.label(RichText::new("Лицензии").font(semibold(18.)));
                ui.add_space(5.);
                let count = if ui.available_width() >= 440. { 2 } else { 1 };
                for row in LICENSES.chunks(count) {
                    ui.columns(count, |columns| {
                        for (col, license) in columns.iter_mut().zip(row) {
                            let label = format!("{}  ›\n{}", license.name, license.terms);
                            if col
                                .add(
                                    Button::new(label)
                                        .wrap()
                                        .min_size(vec2(col.available_width(), 52.)),
                                )
                                .clicked()
                            {
                                self.license = Some(license);
                            }
                        }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests;

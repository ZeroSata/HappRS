mod catalog;
mod metadata;
mod navigation;
mod panel;
#[cfg(test)]
mod tests;
use eframe::egui::*;

mod flags;
pub mod icons;
pub mod theme;
use theme::*;

use crate::jobs::Job;
use happrs::{domain::Catalog, subscriptions::Request};
pub struct Client<'a> {
    data: &'a mut Catalog,
    demo: bool,
    query: String,
    labels: std::collections::HashMap<i64, flags::Label>,
    session_state: happrs::session::Session,
    active_server: Option<panel::Server>,
    expanded: bool,
    page: usize,
    add: bool,
    closing: bool,
    job: &'a mut Job,
    remote: bool,
    name: String,
    input: String,
    message: String,
}

impl eframe::App for Client<'_> {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}
impl<'a> Client<'a> {
    pub fn new(data: &'a mut Catalog, demo: bool, job: &'a mut Job) -> Self {
        Self {
            expanded: data.expanded,
            session_state: Default::default(),
            active_server: None,
            labels: Default::default(),
            data,
            demo,
            query: String::new(),
            page: 0,
            add: false,
            closing: false,
            job,
            remote: true,
            name: String::new(),
            input: String::new(),
            message: String::new(),
        }
    }
    fn draw(&mut self, ui: &mut Ui) {
        if let Some(message) = self.job.poll(self.data) {
            self.message = message.unwrap_or_else(|e| e);
            self.labels.clear();
        }
        if self.job.busy() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            if ui.input(|i| i.viewport().close_requested()) {
                self.job.cancel();
                ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
                self.closing = true;
            }
        } else if self.closing {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if self.labels.is_empty() {
            for n in self.data.groups.iter().flat_map(|g| &g.nodes) {
                self.labels
                    .insert(n.id, flags::Label::parse(&n.name, n.region.as_deref()));
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::from_gray(25)))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let mut nav = area;
                nav.set_width(
                    68. + 96.
                        * ui.ctx().animate_bool_with_time(
                            Id::unique("expand"),
                            self.expanded,
                            0.16,
                        ),
                );
                self.navigation(ui, nav);
                let mut body = area;
                body.min.x = nav.right();
                if self.page == 0 {
                    let mut right = body;
                    right.min.x = body.center().x;
                    body.max.x = right.left();
                    self.session_panel(ui, right);
                }
                let mut content = ui.new_child(UiBuilder::new().max_rect(body.shrink(24.)));
                content.heading(
                    RichText::new(
                        ["Серверы", "Настройки", "Статистика", "Логи", "О программе"][self.page],
                    )
                    .font(semibold(24.))
                    .strong()
                    .color(Color32::WHITE),
                );
                content.add_space(16.);
                match self.page {
                    0 => self.catalog(&mut content),
                    1 => {
                        if content
                            .checkbox(&mut self.expanded, "Раскрывать меню")
                            .changed()
                        {
                            self.data.expanded = self.expanded;
                        }
                    }
                    2 => {
                        ScrollArea::vertical().show(&mut content, |ui| {
                            for (title, labels) in [
                                ("Сеанс", ["Начало", "Длительность"]),
                                ("Скорость через прокси", ["Загрузка", "Выгрузка"]),
                                ("Объём через прокси", ["Получено", "Отправлено"]),
                                ("Прямой объём", ["Получено", "Отправлено"]),
                            ] {
                                ui.strong(title);
                                Frame::group(ui.style()).show(ui, |ui| {
                                    for label in labels {
                                        ui.horizontal(|ui| {
                                            ui.label(label);
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.weak("Нет данных");
                                                },
                                            );
                                        });
                                    }
                                });
                                ui.add_space(12.);
                            }
                        });
                    }
                    3 => {
                        content.label("Журнал приложения");
                        content.monospace(happrs::diagnostics::START);
                    }
                    4 => {
                        content.label(concat!("HappRS ", env!("CARGO_PKG_VERSION")));
                        content.label("Локальный каталог • сетевое ядро не подключено");
                    }
                    _ => {
                        self.page = 0;
                    }
                }
                if self.add {
                    let modal = Modal::new(Id::unique("add")).show(ui.ctx(), |ui| {
                        ui.set_width(460.);
                        ui.heading("Добавить конфигурацию");
                        if self.demo {
                            ui.label("Для импорта запустите приложение без --demo.");
                        } else {
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut self.remote, true, "Подписка");
                                ui.selectable_value(&mut self.remote, false, "Конфигурации");
                            });
                            ui.label("Название группы");
                            ui.add(
                                TextEdit::singleline(&mut self.name)
                                    .desired_width(f32::INFINITY)
                                    .char_limit(100),
                            );
                            ui.label(if self.remote {
                                "URL подписки HTTPS"
                            } else {
                                "VLESS TCP/REALITY, одна ссылка на строку"
                            });
                            let edit = if self.remote {
                                TextEdit::singleline(&mut self.input)
                            } else {
                                TextEdit::multiline(&mut self.input).desired_rows(6)
                            };
                            ScrollArea::vertical().max_height(145.).show(ui, |ui| {
                                ui.add(
                                    edit.desired_width(f32::INFINITY)
                                        .char_limit(happrs::import::LIMIT)
                                        .password(true),
                                );
                            });
                            if ui
                                .add_enabled(
                                    !self.job.busy()
                                        && !self.name.trim().is_empty()
                                        && !self.input.trim().is_empty(),
                                    Button::new("Добавить").fill(ACCENT),
                                )
                                .clicked()
                            {
                                self.message = self
                                    .job
                                    .start(Request::Add {
                                        name: std::mem::take(&mut self.name),
                                        input: std::mem::take(&mut self.input),
                                        remote: self.remote,
                                    })
                                    .err()
                                    .unwrap_or_default();
                                self.page = 0;
                                self.query.clear();
                                ui.close();
                            }
                        }

                        if ui.button("Закрыть").clicked() {
                            ui.close();
                        }
                    });
                    if modal.should_close() {
                        self.add = false;
                        self.input.clear();
                        self.name.clear();
                    }
                }
            });
    }
}

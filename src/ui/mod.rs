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
            self.message = message;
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
                nav.set_width(if self.expanded { 164. } else { 68. });
                self.navigation(ui, nav);
                let mut body = area;
                body.min.x = nav.right();
                if self.page == 0 {
                    let mut right = body;
                    right.min.x = body.center().x;
                    body.max.x = right.left();
                    session(
                        ui,
                        self.data.selected.and_then(|id| self.labels.get(&id)),
                        right,
                        self.data
                            .selected_name()
                            .as_deref()
                            .unwrap_or("Сервер не выбран"),
                    );
                }
                let mut content = ui.new_child(UiBuilder::new().max_rect(body.shrink(24.)));
                content.heading(
                    RichText::new(
                        ["Серверы", "Настройки", "Статистика", "Логи", "О программе"][self.page],
                    )
                    .size(24.)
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
impl Client<'_> {
    fn navigation(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, Color32::from_gray(30));
        let items = [
            (
                if self.expanded {
                    "arrow-left"
                } else {
                    "arrow-right"
                },
                "Меню",
            ),
            ("square-plus", "Добавить"),
            ("globe", "Серверы"),
            ("settings", "Настройки"),
            ("activity", "Статистика"),
            ("terminal", "Логи"),
            ("info", "О программе"),
        ];
        for (i, (icon, title)) in items.into_iter().enumerate() {
            let y = if i == 6 {
                r.bottom() - 52.
            } else {
                r.top() + 12. + 44. * i as f32
            };
            let rect = Rect::from_min_size(pos2(r.left() + 6., y), vec2(r.width() - 12., 40.));
            let response = ui
                .interact(rect, Id::unique(("nav", i)), Sense::click())
                .on_hover_text(title);
            let active = i == self.page + 2;
            let p = ui.painter();
            if active || response.hovered() || response.has_focus() {
                p.rect_filled(rect, 6, Color32::from_gray(if active { 16 } else { 54 }));
            }
            if active {
                p.rect_filled(
                    Rect::from_center_size(rect.left_center(), vec2(4., 20.)),
                    2,
                    ACCENT,
                );
            }
            icons::icon(
                p,
                icon,
                pos2(
                    if self.expanded {
                        r.left() + 26.
                    } else {
                        rect.center().x
                    },
                    rect.center().y,
                ),
                21.,
                Color32::WHITE,
            );
            if self.expanded {
                p.text(
                    rect.left_center() + vec2(46., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(14.),
                    Color32::WHITE,
                );
            }
            if response.clicked() {
                match i {
                    0 => {
                        self.expanded = !self.expanded;
                        self.data.expanded = self.expanded;
                    }
                    1 => self.add = true,
                    _ => self.page = i - 2,
                }
            }
        }
    }
    fn catalog(&mut self, ui: &mut Ui) {
        if self.demo {
            ui.colored_label(Color32::LIGHT_BLUE, "Демонстрационный каталог");
        }
        if self.job.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Обновление");
                if ui.button("Отмена").clicked() {
                    self.job.cancel();
                }
            });
        } else if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if !self.data.groups.is_empty() {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [ui.available_width() - 40., 34.],
                    TextEdit::singleline(&mut self.query)
                        .hint_text("Поиск серверов")
                        .desired_width(0.),
                );
                if ui.button("×").on_hover_text("Очистить поиск").clicked() {
                    self.query.clear();
                }
            });
            ui.add_space(10.);
            let q = self.query.trim().to_lowercase();
            let mut found = false;
            let mut reorder = false;
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for group in &mut self.data.groups {
                        let nodes = group.matching(&q);
                        if nodes.is_empty() && !q.is_empty() {
                            continue;
                        }
                        found = true;
                        let mut fold = false;
                        let mut pin = false;
                        ui.push_id(group.id, |ui| {
                            Frame::NONE
                                .fill(Color32::from_gray(53))
                                .inner_margin(6)
                                .corner_radius(5)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let arrow = if group.folded && q.is_empty() {
                                            "▸"
                                        } else {
                                            "▾"
                                        };
                                        fold = ui
                                            .add_enabled(
                                                q.is_empty(),
                                                Button::new(format!("{arrow}  {}", group.name))
                                                    .truncate()
                                                    .min_size(vec2(
                                                        ui.available_width() - 98.,
                                                        28.,
                                                    )),
                                            )
                                            .clicked();
                                        pin = ui
                                            .button(if group.pinned {
                                                "Открепить"
                                            } else {
                                                "Закрепить"
                                            })
                                            .clicked();
                                    });
                                });
                            if let Some(details) = &group.details {
                                ui.add(Label::new(RichText::new(details).small()).wrap());
                            }
                            if group.remote
                                && ui
                                    .add_enabled(!self.job.busy(), Button::new("Обновить"))
                                    .clicked()
                            {
                                self.message = self
                                    .job
                                    .start(Request::Refresh(group.id))
                                    .err()
                                    .unwrap_or_default();
                            }
                            if !group.folded || !q.is_empty() {
                                for node in nodes {
                                    let selected = self.data.selected == Some(node.id);
                                    let (rect, response) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 48.),
                                        Sense::click(),
                                    );
                                    let p = ui.painter();
                                    p.rect_filled(
                                        rect,
                                        3,
                                        Color32::from_gray(if selected {
                                            69
                                        } else if response.hovered() || response.has_focus() {
                                            54
                                        } else {
                                            38
                                        }),
                                    );
                                    if selected {
                                        p.rect_filled(
                                            Rect::from_min_size(rect.min, vec2(4., 48.)),
                                            2,
                                            ACCENT,
                                        );
                                    }
                                    let label = &self.labels[&node.id];
                                    label.paint(p, rect.left_center() + vec2(22., 0.), 20.);
                                    for (text, y, size, color) in [
                                        (&label.text, 15., 14., Color32::WHITE),
                                        (&node.description, 33., 11., MUTED),
                                    ] {
                                        let mut job = text::LayoutJob::simple_singleline(
                                            text.clone(),
                                            FontId::proportional(size),
                                            color,
                                        );
                                        job.wrap.max_width = rect.width() - 52.;
                                        job.wrap.max_rows = 1;
                                        job.wrap.break_anywhere = true;
                                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                                        p.galley(
                                            rect.min + vec2(42., y - galley.size().y / 2.),
                                            galley,
                                            color,
                                        );
                                    }
                                    if response.on_hover_text(&node.name).clicked() {
                                        self.data.selected = Some(node.id);
                                    }
                                }
                            }
                        });
                        if fold {
                            group.folded = !group.folded;
                        }
                        if pin {
                            group.pinned = !group.pinned;
                            reorder = true;
                        }
                        ui.add_space(10.);
                    }
                    if !found {
                        ui.label("Ничего не найдено");
                        if ui.button("Очистить поиск").clicked() {
                            self.query.clear();
                        }
                    }
                });
            if reorder {
                self.data.sort();
            }
            return;
        }
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.32);
            ui.heading("Пока нет серверов");
            ui.add_space(12.);
            if ui
                .add_sized(
                    [158., 36.],
                    Button::new(RichText::new("Добавить").color(Color32::WHITE)).fill(ACCENT),
                )
                .clicked()
            {
                self.add = true;
            }
        });
    }
}

fn session(ui: &mut Ui, label: Option<&flags::Label>, r: Rect, name: &str) {
    let p = ui.painter_at(r);
    p.rect_filled(r, 0, Color32::from_rgb(30, 31, 42));
    for i in 0..6 {
        let start = r.left_center() + vec2(-40., i as f32 * 32.);
        p.add(Shape::line(
            (0..80)
                .map(|k| {
                    let x = k as f32 * 18.;
                    start + vec2(x, 55. * (x / 135.).sin() - x * 0.25)
                })
                .collect(),
            Stroke::new(14., Color32::from_white_alpha(3)),
        ));
    }
    let c = r.center_top() + vec2(0., 180.);
    for (radius, color) in [
        (110., Color32::from_white_alpha(8)),
        (90., Color32::from_black_alpha(60)),
        (66., Color32::from_rgb(47, 48, 64)),
    ] {
        p.circle_filled(c, radius, color);
    }
    let power = c - vec2(0., 22.);
    p.add(Shape::line(
        (0..=48)
            .map(|i| power + Vec2::angled(-1. + i as f32 * 5.14 / 48.) * 15.)
            .collect(),
        Stroke::new(3., ACCENT),
    ));
    p.line_segment([power - vec2(0., 19.), power], Stroke::new(3., ACCENT));
    for (pos, text, size) in [
        (c + vec2(0., 14.), "ОТКЛЮЧЕНО", 11.),
        (c + vec2(0., 34.), "00:00:00", 14.),
        (r.right_top() + vec2(-80., 38.), "Прокси · недоступно", 12.),
    ] {
        p.text(
            pos,
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(size),
            MUTED,
        );
    }
    ui.place(
        Rect::from_center_size(
            r.center_bottom() - vec2(0., 94.),
            vec2(r.width() - 36., 30.),
        ),
        Label::new(RichText::new(name).size(16.).color(Color32::WHITE)).truncate(),
    );
    if let Some(label) = label {
        label.paint(&p, r.center_bottom() - vec2(0., 132.), 34.);
    }
    let ping = Rect::from_center_size(r.center_bottom() - vec2(0., 40.), vec2(192., 32.));
    p.rect_filled(ping, 5, Color32::from_gray(54));
    p.text(
        ping.center(),
        Align2::CENTER_CENTER,
        "Тест пинга",
        FontId::proportional(13.),
        MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_at_both_scales() {
        for scale in [1., 1.5] {
            let mut db = rusqlite::Connection::open_in_memory().unwrap();
            let mut data = happrs::storage::load(&mut db, true).unwrap();
            let mut job = Job::default();
            let mut client = Client::new(&mut data, true, &mut job);
            let ctx = Context::default();
            theme::install(&ctx);
            let frame = |app: &mut Client, events| {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1002., 726.))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut output = ctx.run_ui(input, |ui| app.draw(ui));
                output.textures_delta.clear();
                assert_eq!(output.pixels_per_point, scale);
                output
                    .shapes
                    .into_iter()
                    .filter_map(|s| match s.shape {
                        Shape::Text(t) => {
                            Some((t.galley.text().to_owned(), t.pos, t.galley.size()))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            for expanded in [false, true] {
                client.expanded = expanded;
                let _ = frame(&mut client, vec![]);
                let labels = frame(&mut client, vec![]);
                let rows: Vec<_> = labels.iter().filter(|(s, _, _)| s == "Хельсинки").collect();
                assert_eq!(rows.len(), 2, "{labels:?}");
                let (_, p, size) = labels
                    .iter()
                    .find(|(s, _, _)| s.starts_with("Амстердам"))
                    .unwrap();
                assert!(p.x + size.x < if expanded { 583. } else { 535. });
                let pos = rows[1].1 + vec2(4., 6.);
                for pressed in [true, false] {
                    frame(
                        &mut client,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                    );
                }
                assert_eq!(client.data.selected, Some(21));
                client.query = "[zz]".into();
                assert!(
                    frame(&mut client, vec![])
                        .iter()
                        .any(|(s, _, _)| s == "Очистить поиск")
                );
                client.query.clear();
                assert_eq!(client.data.selected, Some(21));
            }
        }
    }
}

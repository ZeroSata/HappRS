use eframe::egui::*;

const ACCENT: Color32 = Color32::from_rgb(124, 112, 250);
const MUTED: Color32 = Color32::from_gray(170);

#[derive(Default)]
pub struct Client {
    expanded: bool,
    page: usize,
    add: bool,
}

impl eframe::App for Client {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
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
                    session(ui, right, "Сервер не выбран");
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
                    4 => {
                        content.label(concat!("HappRS ", env!("CARGO_PKG_VERSION")));
                        content.label("Локальный каталог • сетевое ядро не подключено");
                    }
                    _ => {
                        content.label("Раздел в разработке");
                    }
                }
                if self.add {
                    let modal = Modal::new(Id::unique("add")).show(ui.ctx(), |ui| {
                        ui.set_width(340.);
                        ui.heading("Добавить конфигурацию");
                        ui.label("Импорт подписок пока недоступен.");
                        if ui.button("Закрыть").clicked() {
                            ui.close();
                        }
                    });
                    if modal.should_close() {
                        self.add = false;
                    }
                }
            });
    }
}
impl Client {
    fn navigation(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, Color32::from_gray(30));
        let items = [
            (if self.expanded { "←" } else { "→" }, "Меню"),
            ("+", "Добавить"),
            ("◎", "Серверы"),
            ("⚙", "Настройки"),
            ("∿", "Статистика"),
            ("<>", "Логи"),
            ("ⓘ", "О программе"),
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
            p.text(
                pos2(
                    if self.expanded {
                        r.left() + 26.
                    } else {
                        rect.center().x
                    },
                    rect.center().y,
                ),
                Align2::CENTER_CENTER,
                icon,
                FontId::proportional(20.),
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
                    0 => self.expanded = !self.expanded,
                    1 => self.add = true,
                    _ => self.page = i - 2,
                }
            }
        }
    }
    fn catalog(&mut self, ui: &mut Ui) {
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

fn session(ui: &mut Ui, r: Rect, name: &str) {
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

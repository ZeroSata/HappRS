use super::*;
use happrs::edit::{Change, Target};
use std::time::{Duration, Instant};

pub(super) struct Edit {
    target: Target,
    title: String,
    group: String,
    remote: bool,
    name: Option<String>,
}
pub(super) fn actions(
    ui: &mut Ui,
    g: &happrs::domain::Group,
    node: Option<&happrs::domain::Node>,
    dialog: &mut Option<Edit>,
) {
    let title = node.map_or(&g.name, |n| &n.name);
    for (delete, key, caption) in [
        (false, "pencil", "Переименовать"),
        (true, "trash", "Удалить"),
    ] {
        let (r, response) = ui.allocate_exact_size(vec2(176., 32.), Sense::click());
        let p = ui.painter();
        if response.hovered() || response.has_focus() {
            p.rect_filled(r, 5, Color32::from_white_alpha(20));
        }
        theme::focus_ring(ui, &response, 5);
        let color = if delete {
            Color32::LIGHT_RED
        } else {
            Color32::WHITE
        };
        icons::icon(p, key, r.left_center() + vec2(16., 0.), 16., color);
        p.text(
            r.left_center() + vec2(36., 0.),
            Align2::LEFT_CENTER,
            caption,
            FontId::proportional(14.),
            color,
        );
        if response.clicked() {
            *dialog = Some(Edit {
                target: Target {
                    source: g.id,
                    node: node.map(|n| n.id),
                    revision: g.revision,
                },
                title: title.clone(),
                name: (!delete).then(|| title.clone()),
                group: g.name.clone(),
                remote: g.remote,
            });
            ui.close();
        }
    }
}

pub(super) fn modal(ctx: &Context, key: &str) -> Modal {
    Modal::new(Id::unique(key))
        .backdrop_color(Color32::from_black_alpha(162))
        .frame(
            Frame::new()
                .fill(Color32::from_gray(38))
                .corner_radius(12)
                .inner_margin(if ctx.content_rect().height() < 560. {
                    20
                } else {
                    32
                }),
        )
}
fn heading(ui: &mut Ui, title: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
    ui.painter().text(
        r.left_center(),
        Align2::LEFT_CENTER,
        title,
        semibold(21.),
        Color32::WHITE,
    );
    tool(
        ui,
        r.right_center() - vec2(14., 0.),
        "x",
        "Закрыть (Esc)",
        true,
        false,
    )
    .clicked()
}
impl Client<'_> {
    pub(super) fn dismiss(&mut self, ctx: &Context) {
        for remote in [false, true] {
            ctx.data_mut(|d| d.remove::<text_edit::TextEditState>(Id::unique(("draft", remote))));
        }
        self.kind = Default::default();
        self.paste = false;
        self.form_open = false;
        self.from_browser = false;
        ctx.request_repaint();
        self.add = false;
        self.dialog = None;
        self.submitting = false;
        zeroize::Zeroize::zeroize(&mut self.input);
        self.name.clear();
        self.refill = None;
        self.form_error.clear();
        self.reveal = false;
    }
    pub(super) fn notify(&mut self, text: String) {
        self.message = text;
        self.notice_until = Some(Instant::now() + Duration::from_secs(5));
    }
    pub(super) fn dialogs(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if self.add {
            let height = ctx.content_rect().height();
            let opening = !self.form_open;
            if opening {
                self.form_open = true;
                self.restore_focus = ctx.memory(|m| m.focused()).or(Some(Id::unique(("nav", 1))));
            }
            let mut close = false;
            let m = modal(ctx, "add").show(ctx, |ui| {
                *ui.visuals_mut() = theme::dark_visuals();
                ui.set_width((ctx.content_rect().width() - 110.).clamp(280., 730.));
                close = heading(ui, "Добавить конфигурацию");
                ui.add_space(12.);
                ScrollArea::vertical()
                    .max_height((height - 178.).clamp(125., 465.))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 9.;
                        ui.add_enabled_ui(!self.submitting, |ui| {
                            ui.label("Тип");
                            self.input_mode(ui);
                            if self.remote {
                                self.refill = None
                            }
                            for g in self
                                .data
                                .groups
                                .iter()
                                .filter(|g| !self.remote && !g.remote && g.nodes.is_empty())
                            {
                                let mut checked = self.refill == Some(g.id);
                                if ui
                                    .checkbox(
                                        &mut checked,
                                        format!("Заполнить «{}» №{} с её профилями", g.name, g.id),
                                    )
                                    .changed()
                                {
                                    self.refill = checked.then_some(g.id);
                                }
                            }
                            if self.refill.is_none() {
                                ui.label("Название группы (необязательно)");
                                ui.add(
                                    TextEdit::singleline(&mut self.name)
                                        .desired_width(f32::INFINITY)
                                        .char_limit(100)
                                        .margin(Margin::symmetric(10, 8)),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.label(if self.remote {
                                    "URL подписки HTTPS"
                                } else {
                                    if self.kind == intake::Kind::Json {
                                        "JSON · объект или массив"
                                    } else {
                                        "Список ссылок, JSON или Base64"
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::splat(28.), Sense::hover());
                                    if tool(
                                        ui,
                                        r.center(),
                                        if self.reveal { "eye-off" } else { "eye" },
                                        "Показать или скрыть ввод",
                                        true,
                                        self.reveal,
                                    )
                                    .clicked()
                                    {
                                        self.reveal = !self.reveal;
                                    }
                                });
                            });
                            let edit = if self.remote {
                                TextEdit::singleline(&mut self.input)
                            } else {
                                TextEdit::multiline(&mut self.input)
                                    .desired_rows(if height < 430. { 4 } else { 7 })
                                    .lock_focus(false)
                            };
                            let field = ui.add(
                                edit.id(Id::unique(("draft", self.remote)))
                                    .desired_width(f32::INFINITY)
                                    .margin(Margin::symmetric(10, 8))
                                    .char_limit(happrs::import::LIMIT)
                                    .password(!self.reveal),
                            );
                            if opening {
                                field.request_focus();
                                field.scroll_to_me(None);
                            }
                            if field.changed() && self.kind == intake::Kind::Standard {
                                let was_remote = self.remote;
                                let draft = self.input.trim_start();
                                if draft.starts_with(['{', '[']) {
                                    self.kind = intake::Kind::Json;
                                    self.remote = false;
                                } else if !self.remote
                                    && happrs::subscriptions::subscription_host(draft.trim())
                                        .is_some()
                                {
                                    self.remote = true;
                                }
                                if was_remote != self.remote {
                                    ui.memory_mut(|m| {
                                        m.request_focus(Id::unique(("draft", self.remote)))
                                    });
                                }
                            }
                            if self.remote
                                && let Some(host) =
                                    happrs::subscriptions::subscription_host(self.input.trim())
                            {
                                ui.colored_label(
                                    Color32::LIGHT_BLUE,
                                    format!("Проверьте адрес сервера перед добавлением — {host}"),
                                );
                            }
                            ui.weak(if self.remote {
                                "Адрес будет защищён для текущего пользователя Windows."
                            } else {
                                "Можно смешивать протоколы. Повреждённые записи пропускаются."
                            });
                        });
                        if self.demo {
                            ui.colored_label(
                                Color32::LIGHT_BLUE,
                                "Деморежим. Для импорта откройте обычный каталог.",
                            );
                        }
                        if !self.form_error.is_empty() {
                            let error = ui.colored_label(Color32::LIGHT_RED, &self.form_error);
                            if self.show_error {
                                error.scroll_to_me(Some(Align::Min));
                                self.show_error = false;
                            }
                        }
                    });
                ui.add_space(18.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.submitting {
                        if ui.button("Отменить загрузку").clicked() {
                            self.job.cancel();
                        }
                        ui.spinner();
                    } else {
                        if ui
                            .add_enabled(
                                !self.demo && !self.job.busy() && !self.input.trim().is_empty(),
                                Button::new("Добавить")
                                    .min_size(vec2(116., 34.))
                                    .fill(theme::PRIMARY),
                            )
                            .clicked()
                        {
                            self.form_error.clear();
                            self.reveal = false;
                            if self.kind == intake::Kind::Json
                                || self
                                    .input
                                    .trim()
                                    .get(..7)
                                    .is_some_and(|s| s.eq_ignore_ascii_case("happ://"))
                            {
                                match intake::classify(&self.input, self.kind == intake::Kind::Json)
                                {
                                    Ok((remote, s)) => {
                                        self.remote = remote;
                                        self.input = s;
                                        if remote {
                                            self.form_error =
                                                "Проверьте адрес и подтвердите добавление.".into();
                                            return;
                                        }
                                    }
                                    Err(msg) => {
                                        self.form_error = msg.into();
                                        self.show_error = true;
                                        self.journal.push(Record::Import);
                                        return;
                                    }
                                }
                            }
                            let request = if let Some(source) = self.refill.filter(|_| !self.remote)
                            {
                                Request::Refill {
                                    source,
                                    input: self.input.clone(),
                                }
                            } else {
                                Request::Add {
                                    name: self.name.clone(),
                                    input: self.input.clone(),
                                    remote: self.remote,
                                }
                            };
                            match self.job.start(request) {
                                Ok(()) => self.submitting = true,
                                Err(e) => self.form_error = e,
                            }
                        }
                        if ui.button("Отмена").clicked() {
                            close = true;
                        }
                    }
                });
            });
            if close || m.should_close() {
                if self.submitting {
                    self.job.cancel();
                } else {
                    self.dismiss(ctx);
                }
            }
        } else if let Some(edit) = self.dialog.as_mut() {
            let mut close = false;
            let m = modal(ctx, "edit").show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 100.).min(420.));
                let deleting = edit.name.is_none();
                close = heading(
                    ui,
                    if deleting {
                        "Подтвердите удаление"
                    } else {
                        "Изменить название"
                    },
                );
                ui.add_space(12.);
                let node = edit.target.node.is_some();
                let summary = if node {
                    format!("Сервер «{}» в группе «{}»", edit.title, edit.group)
                } else {
                    format!("Группа «{}»", edit.title)
                };
                ui.add(Label::new(summary).truncate());
                if let Some(name) = &mut edit.name {
                    ui.add(
                        TextEdit::singleline(name)
                            .desired_width(f32::INFINITY)
                            .char_limit(128),
                    );
                }
                if node && edit.remote {
                    ui.weak("При обновлении поставщик может вернуть сервер и исходное имя.");
                }
                if deleting && !node {
                    ui.label("Удаление группы сотрёт все её серверы и профили маршрутизации.");
                    if !edit.remote
                        && !self.demo
                        && ui
                            .add_enabled(
                                !self.job.busy(),
                                Button::new("Очистить серверы и сохранить профили"),
                            )
                            .clicked()
                    {
                        match self.job.edit(self.demo, edit.target, Change::ClearLocal) {
                            Ok(()) => self.submitting = true,
                            Err(e) => self.form_error = e,
                        }
                    }
                }
                if !self.form_error.is_empty() {
                    ui.colored_label(Color32::LIGHT_RED, &self.form_error);
                }
                ui.add_space(16.);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.job.busy()
                                && edit.name.as_ref().is_none_or(|s| !s.trim().is_empty()),
                            Button::new(if deleting {
                                "Удалить"
                            } else {
                                "Сохранить"
                            })
                            .fill(if deleting {
                                Color32::from_rgb(180, 55, 60)
                            } else {
                                theme::PRIMARY
                            }),
                        )
                        .clicked()
                    {
                        let change = edit.name.clone().map_or(Change::Delete, Change::Rename);
                        match self.job.edit(self.demo, edit.target, change) {
                            Ok(()) => self.submitting = true,
                            Err(e) => self.form_error = e,
                        }
                    }
                    if ui.button("Отмена").clicked() {
                        close = true;
                    }
                });
            });
            if !self.submitting && (close || m.should_close()) {
                self.dismiss(ctx);
            }
        } else if let Some(left) = self
            .notice_until
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            ctx.request_repaint_after(left);
            Area::new(Id::unique("toast"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_TOP, vec2(0., 14.))
                .show(ctx, |ui| {
                    Frame::popup(ui.style()).inner_margin(12).show(ui, |ui| {
                        ui.set_max_width(360.);
                        ui.horizontal(|ui| {
                            ui.label(&self.message);
                            if ui.small_button("OK").clicked() {
                                self.notice_until = None;
                            }
                        });
                    });
                });
        }
    }
}

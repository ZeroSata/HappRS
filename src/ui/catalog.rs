use super::*;

impl Client<'_> {
    fn search(&mut self, ui: &mut Ui) {
        let compact = ui.available_width() < 250.;
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), if compact { 72. } else { 40. }),
            Sense::hover(),
        );
        let field = Rect::from_min_max(
            r.min,
            r.max
                - if compact {
                    vec2(0., 32.)
                } else {
                    vec2(68., 0.)
                },
        );
        let actions = r.right_center() + vec2(0., if compact { 20. } else { 0. });
        let p = ui.painter().clone();
        p.rect_filled(field, 5, Color32::from_gray(35));
        p.rect_stroke(
            field,
            5,
            Stroke::new(1., Color32::from_gray(69)),
            StrokeKind::Inside,
        );
        let area = Rect::from_min_max(field.min + vec2(12., 0.), field.max - vec2(36., 0.));
        let edit = ui.place(
            area,
            TextEdit::singleline(&mut self.query)
                .id(Id::unique("search"))
                .frame(Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .desired_width(area.width())
                .hint_text("Поиск серверов"),
        );
        if edit.has_focus() {
            p.line_segment(
                [
                    field.left_bottom() + vec2(3., -1.),
                    field.right_bottom() - vec2(3., 1.),
                ],
                Stroke::new(2., ACCENT),
            );
        }
        let end = field.right_center() - vec2(18., 0.);
        if self.query.is_empty() {
            icons::icon(&p, "search", end, 18., MUTED);
        } else if tool(ui, end, "x", "Очистить поиск", true, false).clicked() {
            self.query.clear();
            edit.request_focus();
        }
        let busy = self.latency.progress().is_some();
        if tool(
            ui,
            actions - vec2(47., 0.),
            if busy { "x" } else { "gauge" },
            if busy {
                "Отменить проверку TCP"
            } else {
                "Проверить TCP всех серверов напрямую"
            },
            !self.demo,
            busy,
        )
        .clicked()
        {
            if busy {
                self.latency.cancel();
            } else {
                self.check_tcp(Scope::All);
            }
        }
        let menu = tool(
            ui,
            actions - vec2(14., 0.),
            "ellipsis",
            "Действия каталога",
            true,
            false,
        );
        Popup::menu(&menu).show(|ui| {
            if !self.demo
                && ui
                    .checkbox(&mut self.latency.sorted, "Сортировать по задержке")
                    .clicked()
            {
                ui.close();
            }
            if ui.button("Добавить конфигурацию").clicked() {
                self.add = true;
                ui.close();
            }
            if ui.button("Вставить конфигурации").clicked() {
                self.add = true;
                self.remote = false;
                self.paste = true;
                ui.close();
            }
            for (value, caption) in [(true, "Свернуть все"), (false, "Раскрыть все")]
            {
                if ui.button(caption).clicked() {
                    for g in &mut self.data.groups {
                        g.folded = value;
                    }
                    ui.close();
                }
            }
        });
    }
    pub(super) fn catalog(&mut self, ui: &mut Ui) {
        if self.data.groups.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.32);
                ui.heading("Пока нет серверов");
                ui.add_space(12.);
                if ui
                    .add_sized([158., 36.], Button::new("Добавить").fill(theme::PRIMARY))
                    .clicked()
                {
                    self.add = true;
                }
            });
            return;
        }
        self.search(ui);
        ui.add_space(8.);
        if let Some((done, total)) = self.latency.progress() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("TCP · {done} из {total}"));
                if ui.button("Отмена").clicked() {
                    self.latency.cancel();
                }
            });
        }
        if self.demo {
            ui.label(
                RichText::new("Демонстрационный каталог")
                    .size(12.)
                    .color(MUTED),
            );
        }
        let connected = match self.session_state.phase() {
            Phase::Connected(a, _) => Some(a.server),
            _ => None,
        };
        let q = self.query.trim().to_lowercase();
        let mut found = false;
        let mut reorder = false;
        let mut chosen = None;
        let mut check = None;
        let can_check = !self.demo && self.latency.progress().is_none();
        let width = ui.available_width() - 8.;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                for g in &mut self.data.groups {
                    let mut nodes = g.matching(&q);
                    if self.latency.sorted && self.latency.has_results() {
                        nodes.sort_by_cached_key(|n| self.latency.rank(n.id));
                    } else if self.schedule.policy(g.id).alphabet {
                        nodes.sort_by_cached_key(|n| n.name.to_lowercase());
                    }
                    if !q.is_empty() && nodes.is_empty() {
                        continue;
                    }
                    found = true;
                    let mut fold = false;
                    let mut pin = false;
                    ui.push_id(g.id, |ui| {
                        let compact = width < 250.;
                        let title_height = if g.details.updated.is_some() && !g.folded {
                            36.
                        } else {
                            46.
                        };
                        let (r, _) = ui.allocate_exact_size(
                            vec2(width, title_height + if compact { 34. } else { 0. }),
                            Sense::hover(),
                        );
                        ui.painter().rect_filled(
                            r,
                            CornerRadius {
                                nw: 6,
                                ne: 6,
                                sw: 0,
                                se: 0,
                            },
                            Color32::from_gray(53),
                        );
                        let header = Rect::from_min_size(r.min, vec2(width, title_height));
                        let c = header.left_center();
                        let right = if compact {
                            r.right_bottom() - vec2(18., 17.)
                        } else {
                            r.right_center() - vec2(18., 0.)
                        };
                        let can_fold = q.is_empty();
                        let hit = ui
                            .interact(
                                Rect::from_min_max(
                                    header.min,
                                    header.max - vec2(if compact { 0. } else { 128. }, 0.),
                                ),
                                ui.scope_id().with("fold"),
                                if can_fold {
                                    Sense::click()
                                } else {
                                    Sense::hover()
                                },
                            )
                            .on_hover_text(format!("{}\nСерверов {}", g.name, g.nodes.len()));
                        fold = hit.clicked();
                        theme::focus_ring(ui, &hit, 4);
                        icons::icon(
                            ui.painter(),
                            if g.folded && can_fold {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            c + vec2(17., 0.),
                            17.,
                            MUTED,
                        );
                        let x = if (g.remote || self.demo) && width >= 310. {
                            icons::icon(
                                ui.painter(),
                                "globe",
                                c + vec2(40., 0.),
                                16.,
                                Color32::from_rgb(170, 159, 255),
                            );
                            55.
                        } else {
                            33.
                        };
                        let count = ui.painter().layout_no_wrap(
                            g.nodes.len().to_string(),
                            semibold(12.),
                            MUTED,
                        );
                        let title = line(
                            ui,
                            &g.name,
                            width - if compact { 22. } else { 146. } - x - count.size().x,
                            semibold(14.),
                            Color32::WHITE,
                        );
                        ui.painter().galley(
                            c + vec2(x + title.size().x + 9., -count.size().y / 2.),
                            count,
                            MUTED,
                        );
                        ui.painter().galley(
                            c + vec2(x, -title.size().y / 2.),
                            title,
                            Color32::WHITE,
                        );
                        pin = tool(
                            ui,
                            right - vec2(90., 0.),
                            if g.pinned { "pin-off" } else { "pin" },
                            if g.pinned {
                                "Открепить"
                            } else {
                                "Закрепить"
                            },
                            true,
                            g.pinned,
                        )
                        .clicked();
                        if tool(
                            ui,
                            right - vec2(60., 0.),
                            "refresh-cw",
                            if g.remote {
                                "Обновить"
                            } else {
                                "Локальная группа"
                            },
                            g.remote && !self.job.busy(),
                            false,
                        )
                        .clicked()
                            && let Err(err) = self
                                .job
                                .start_with(Request::Refresh(g.id), self.schedule.policy(g.id))
                        {
                            self.job.failed = Some((g.id, err));
                        }
                        if tool(
                            ui,
                            right - vec2(30., 0.),
                            "gauge",
                            "Проверить TCP всей группы напрямую",
                            can_check,
                            false,
                        )
                        .clicked()
                        {
                            check = Some(Scope::Group(g.id));
                        }
                        let menu = tool(ui, right, "ellipsis", "Меню группы", true, false);
                        let mut group_menu = |ui: &mut Ui| {
                            ui.set_max_width(240.);
                            ui.strong(&g.name);
                            ui.weak(format!("Серверов {}", g.nodes.len()));
                            if let Some(name) = &g.details.title
                                && name != &g.name
                            {
                                ui.label(format!("Имя у поставщика · {name}"));
                            }
                            if g.remote
                                && ui
                                    .add_enabled(!self.job.busy(), Button::new("Обновить подписку"))
                                    .clicked()
                            {
                                if let Err(e) = self
                                    .job
                                    .start_with(Request::Refresh(g.id), self.schedule.policy(g.id))
                                {
                                    self.job.failed = Some((g.id, e))
                                }
                                ui.close();
                            }
                            dialogs::actions(ui, g, None, &mut self.dialog);
                            if ui
                                .button(if g.pinned {
                                    "Открепить"
                                } else {
                                    "Закрепить"
                                })
                                .clicked()
                            {
                                pin = true;
                                ui.close();
                            }
                        };
                        Popup::menu(&menu).show(&mut group_menu);
                        hit.context_menu(group_menu);
                        if self.job.refreshing == Some(g.id) && self.job.busy() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Обновление");
                                if ui.button("Отмена").clicked() {
                                    self.job.cancel();
                                }
                            });
                        }
                        if let Some((id, error)) = &self.job.failed
                            && *id == g.id
                        {
                            ui.colored_label(Color32::LIGHT_RED, error);
                            if ui.button("Повторить").clicked()
                                && let Err(err) = self
                                    .job
                                    .start_with(Request::Refresh(g.id), self.schedule.policy(g.id))
                            {
                                self.job.failed = Some((g.id, err));
                            }
                        }
                        if !g.folded || !q.is_empty() {
                            if let Some(title) = &g.details.title
                                && title != &g.name
                            {
                                let (r, response) =
                                    ui.allocate_exact_size(vec2(width, 20.), Sense::hover());
                                ui.painter().rect_filled(r, 0, Color32::from_gray(53));
                                let text = line(
                                    ui,
                                    title,
                                    width - 44.,
                                    FontId::proportional(12.),
                                    Color32::LIGHT_BLUE,
                                );
                                ui.painter().galley(r.min + vec2(33., 0.), text, MUTED);
                                response.on_hover_text("Название у поставщика");
                            }
                            metadata::card(ui, &g.details, width);
                            let (list, _) = ui.allocate_exact_size(
                                vec2(width, nodes.len() as f32 * 48.),
                                Sense::hover(),
                            );
                            let index = |y: f32| ((y - list.top()) / 48.).max(0.) as usize;
                            let first = index(ui.clip_rect().top());
                            let end = index(ui.clip_rect().bottom()) + 1;
                            for (i, node) in nodes.iter().enumerate().take(end).skip(first) {
                                let rect = Rect::from_min_size(
                                    list.min + vec2(0., 48. * i as f32),
                                    vec2(width, 48.),
                                );
                                let response = ui.interact(
                                    rect,
                                    ui.scope_id().with(("node", node.id)),
                                    Sense::click(),
                                );
                                let selected = self.data.selected == Some(node.id);
                                let p = ui.painter();
                                p.rect_filled(
                                    rect,
                                    0,
                                    Color32::from_gray(if selected {
                                        69
                                    } else if response.is_pointer_button_down_on() {
                                        61
                                    } else if response.hovered() || response.has_focus() {
                                        52
                                    } else {
                                        38
                                    }),
                                );
                                p.hline(
                                    rect.x_range(),
                                    rect.bottom() - 0.5,
                                    Stroke::new(1., Color32::from_gray(60)),
                                );
                                if selected {
                                    p.rect_filled(
                                        Rect::from_min_size(rect.min, vec2(4., 48.)),
                                        0,
                                        ACCENT,
                                    );
                                }
                                theme::focus_ring(ui, &response, 3);
                                if response.has_focus() {
                                    ui.memory_mut(|mem| {
                                        mem.set_focus_lock_filter(
                                            response.id,
                                            EventFilter {
                                                vertical_arrows: true,
                                                ..Default::default()
                                            },
                                        )
                                    });
                                    for (key, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
                                        if ui.input_mut(|input| {
                                            input.consume_key(Modifiers::NONE, key)
                                        }) && let Some(next) = i.checked_add_signed(step)
                                            && let Some(next_node) = nodes.get(next)
                                        {
                                            let row = rect.translate(vec2(0., 48. * step as f32));
                                            ui.scroll_to_rect(row, None);
                                            ui.memory_mut(|mem| {
                                                mem.request_focus(
                                                    ui.scope_id().with(("node", next_node.id)),
                                                )
                                            });
                                        }
                                    }
                                }
                                let active = connected == Some(node.id);
                                if active {
                                    p.circle_filled(
                                        rect.right_center() - vec2(16., 0.),
                                        4.,
                                        Color32::LIGHT_GREEN,
                                    );
                                } else if selected {
                                    icons::icon(
                                        p,
                                        "check",
                                        rect.right_center() - vec2(16., 0.),
                                        16.,
                                        ACCENT,
                                    );
                                }
                                let label = &self.labels[&node.id];
                                let reading = self.latency.reading(node.id);
                                if let Some(value) = reading {
                                    let (text, color) = reading_label(value);
                                    p.text(
                                        rect.right_center() - vec2(30., 0.),
                                        Align2::RIGHT_CENTER,
                                        text,
                                        semibold(12.),
                                        color,
                                    );
                                }
                                label.paint(p, rect.left_center() + vec2(22., 0.), 20.);
                                for (text, y, size, color) in [
                                    (&label.text, 15., 14., Color32::WHITE),
                                    (&node.description, 34., 11., MUTED),
                                ] {
                                    let text = line(
                                        ui,
                                        text,
                                        width
                                            - if reading.is_some() {
                                                157.
                                            } else if active || selected {
                                                76.
                                            } else {
                                                56.
                                            },
                                        FontId::proportional(size),
                                        color,
                                    );
                                    p.galley(
                                        rect.min + vec2(44., y - text.size().y / 2.),
                                        text,
                                        color,
                                    );
                                }
                                let status = if active {
                                    if self.real && self.options.tun.enabled {
                                        "Адаптер Xray TUN активен"
                                    } else if self.real {
                                        "Прокси Windows включён"
                                    } else {
                                        "Активная имитация"
                                    }
                                } else if self.real && node.description == "VLESS / TCP / REALITY" {
                                    "Xray · проверка параметров при запуске"
                                } else if self.demo {
                                    "Демонстрационный сервер"
                                } else {
                                    "Только каталог · подключение недоступно"
                                };
                                let response = response.on_hover_text(format!(
                                    "{}\n{}\n{status}",
                                    node.name, node.description
                                ));
                                if response.clicked() {
                                    response.request_focus();
                                    chosen = Some(node.id);
                                }
                                let mut node_menu = |ui: &mut Ui| {
                                    ui.set_max_width(240.);
                                    ui.horizontal(|ui| {
                                        let (r, _) = ui
                                            .allocate_exact_size(Vec2::splat(20.), Sense::hover());
                                        label.paint(ui.painter(), r.center(), 20.);
                                        ui.strong(&label.text);
                                    });
                                    ui.weak(&node.description);
                                    ui.weak(status);
                                    ui.separator();
                                    if ui.button("Выбрать").clicked() {
                                        chosen = Some(node.id);
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            can_check,
                                            Button::new("Проверить TCP напрямую"),
                                        )
                                        .clicked()
                                    {
                                        check = Some(Scope::Node(node.id));
                                        ui.close();
                                    }
                                    dialogs::actions(ui, g, Some(node), &mut self.dialog);
                                };
                                response.context_menu(&mut node_menu);
                                let popup = Popup::from_response(&response)
                                    .id(response.id.with("keyboard"));
                                if response.has_focus()
                                    && ui.input(|i| i.modifiers.shift && i.key_pressed(Key::F10))
                                {
                                    Popup::open_id(ui.ctx(), response.id.with("keyboard"));
                                }
                                popup.open_memory(None).show(node_menu);
                            }
                        }
                    });
                    if fold {
                        g.folded = !g.folded;
                    }
                    if pin {
                        g.pinned = !g.pinned;
                        reorder = true;
                    }
                    ui.add_space(12.);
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
        if let Some(scope) = check {
            self.check_tcp(scope);
        }
        if let Some(id) = chosen {
            self.choose_server(id);
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn reading_label(value: Reading) -> (String, Color32) {
    match value {
        Reading::Ms(ms) => (
            format!("{ms} мс"),
            match ms {
                0..=100 => Color32::LIGHT_GREEN,
                101..=250 => Color32::GOLD,
                _ => Color32::LIGHT_RED,
            },
        ),
        Reading::Timeout => ("Таймаут".into(), Color32::LIGHT_RED),
        Reading::Unreachable => ("Нет связи".into(), Color32::LIGHT_RED),
        Reading::NoTcp => ("Без TCP".into(), MUTED),
        Reading::NoProfile => ("Нет данных".into(), MUTED),
    }
}

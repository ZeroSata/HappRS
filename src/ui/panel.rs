use super::*;
use happrs::engine::{ProcessEngine, mock::Scenario};

#[derive(Clone)]
pub(super) struct Server {
    pub id: i64,
    pub group: String,
    pub label: flags::Label,
}
impl Client<'_> {
    pub(super) fn candidate(&self, id: i64) -> bool {
        self.data
            .groups
            .iter()
            .flat_map(|g| &g.nodes)
            .any(|n| n.id == id && n.description == "VLESS / TCP / REALITY")
    }
    pub(super) fn choose_server(&mut self, id: i64) {
        if self.real && self.worker.as_ref().is_some_and(SessionWorker::busy) && !self.candidate(id)
        {
            self.notify("Для переключения нужен сервер VLESS TCP/REALITY.".into());
            return;
        }
        self.data.selected = Some(id);
        let Some(sim) = &mut self.worker else {
            return;
        };
        if self.closing {
            return;
        }
        match self.session_state.phase() {
            Phase::Connected(a, _) | Phase::Starting(a) | Phase::ApplyingProxy(a)
                if a.server != id =>
            {
                if self.real {
                    self.journal.push(Record::Switch);
                }
                self.pending_switch = Some(id);
                sim.stop(&mut self.session_state);
            }
            Phase::Stopping(_) if self.pending_switch.is_some() => {
                self.pending_switch = Some(id);
            }
            _ => {}
        }
    }

    // Only an explicit choice queues a restart. Wait for the worker to exit.
    pub(super) fn take_switch(&mut self, close_requested: bool) -> Option<Server> {
        let id = self.pending_switch?;
        if close_requested || self.closing || self.worker.as_ref()?.error().is_some() {
            self.pending_switch = None;
            return None;
        }
        if self.session_state.phase() != Phase::Idle {
            return None;
        }
        self.pending_switch = None;
        self.displayed().filter(|server| server.id == id)
    }

    pub(super) fn toggle(&mut self, selected: Option<&Server>) {
        let Some(sim) = &mut self.worker else {
            return;
        };
        if self.closing {
            return;
        }
        if sim.busy() {
            sim.stop(&mut self.session_state);
            return;
        }
        let Some(server) = selected else { return };
        #[cfg(windows)]
        if self.real {
            self.journal.push(Record::Launch);
            match sim.start(
                &mut self.session_state,
                server.id,
                crate::xray::Xray::new(self.options.tun.clone()),
            ) {
                Ok(()) => self.active_server = Some(server.clone()),
                Err(error) => {
                    self.journal.push(Record::Engine(error));
                    self.notify(error.to_string())
                }
            }
            return;
        }
        let Ok(path) = std::env::current_exe() else {
            self.notify("Не удалось определить путь к HappRS.".into());
            return;
        };
        let core =
            ProcessEngine::simulation(path, Scenario::Normal, std::time::Duration::from_secs(5));
        match sim.start(&mut self.session_state, server.id, core) {
            Ok(()) => self.active_server = Some(server.clone()),
            Err(error) => {
                self.journal.push(Record::Engine(error));
                self.notify(error.to_string())
            }
        }
    }

    pub(super) fn displayed(&self) -> Option<Server> {
        let active = match self.session_state.phase() {
            Phase::Idle => None,
            Phase::Starting(a)
            | Phase::ApplyingProxy(a)
            | Phase::Connected(a, _)
            | Phase::Stopping(a)
            | Phase::NeedsRecovery(a) => Some(a.server),
        };
        if let Some(snapshot) = &self.active_server
            && Some(snapshot.id) == active
        {
            return Some(snapshot.clone());
        }
        let id = active.or(self.data.selected)?;
        self.data
            .groups
            .iter()
            .find(|g| g.nodes.iter().any(|n| n.id == id))
            .and_then(|g| {
                Some(Server {
                    id,
                    group: g.name.clone(),
                    label: self.labels.get(&id)?.clone(),
                })
            })
    }
    pub(super) fn session_panel(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter_at(r);
        background(&p, r);
        let testing = self.demo && self.worker.is_some();
        let mode = if testing {
            Rect::from_center_size(r.center_top() + vec2(0., 40.), vec2(212., 32.))
        } else {
            Rect::from_min_size(r.right_top() + vec2(-164., 24.), vec2(140., 32.))
        };
        p.rect_filled(mode, 5, Color32::from_white_alpha(18));
        p.rect_stroke(
            mode,
            5,
            Stroke::new(1., Color32::from_white_alpha(18)),
            StrokeKind::Inside,
        );
        if testing {
            p.text(
                mode.center(),
                Align2::CENTER_CENTER,
                "ИМИТАЦИЯ · БЕЗ СЕТИ",
                semibold(13.),
                Color32::LIGHT_BLUE,
            );
        } else {
            p.text(
                mode.left_center() + vec2(12., 0.),
                Align2::LEFT_CENTER,
                if self.real && self.options.tun.enabled {
                    "Xray · TUN"
                } else if self.real {
                    "Xray · Прокси"
                } else {
                    "Прокси"
                },
                FontId::proportional(14.),
                MUTED,
            );
            icons::icon(
                &p,
                "chevron-down",
                mode.right_center() - vec2(17., 0.),
                16.,
                MUTED,
            );
            ui.interact(mode, Id::unique("mode"), Sense::hover())
                .on_hover_text(if self.options.tun.enabled {
                    "Xray TUN · режим и исключения в настройках"
                } else if self.real {
                    "HTTP 127.0.0.1:10809 · SOCKS5 127.0.0.1:10808 · без авторизации"
                } else {
                    "Для Xray запустите HappRS с --xray"
                });
        }
        let compact = r.height() < 430.;
        let scale = if compact { 0.74 } else { 1. };
        let c = r.center_top() + vec2(0., if compact { 130. } else { 180. });
        let power_rect = Rect::from_center_size(c, Vec2::splat(180. * scale));
        let error = self.worker.as_ref().and_then(SessionWorker::error);
        let (status, color) = match self.session_state.phase() {
            Phase::Idle if error.is_some() => ("ОШИБКА", Color32::LIGHT_RED),
            Phase::Idle => ("ОТКЛЮЧЕНО", ACCENT),
            Phase::Starting(_) => ("ЗАПУСК", Color32::LIGHT_BLUE),
            Phase::ApplyingProxy(_) => ("ПОДКЛЮЧЕНИЕ", Color32::LIGHT_BLUE),
            Phase::Connected(_, _) => (
                if self.real && self.options.tun.enabled {
                    "TUN ВКЛЮЧЁН"
                } else if self.real {
                    "ПРОКСИ ВКЛЮЧЁН"
                } else {
                    "ПОДКЛЮЧЕНО"
                },
                Color32::LIGHT_GREEN,
            ),
            Phase::Stopping(_) if self.pending_switch.is_some() => {
                ("СМЕНА СЕРВЕРА", Color32::LIGHT_BLUE)
            }
            Phase::Stopping(_) => ("ОСТАНОВКА", Color32::LIGHT_BLUE),
            Phase::NeedsRecovery(_) => ("ВОССТАНОВЛЕНИЕ", Color32::LIGHT_RED),
        };
        for i in (0..20).rev() {
            p.circle_filled(
                c + vec2(0., 7.),
                (91. + i as f32) * scale,
                Color32::from_black_alpha(6),
            );
        }
        p.circle_stroke(
            c,
            110. * scale,
            Stroke::new(1., Color32::from_white_alpha(24)),
        );
        p.circle_stroke(
            c,
            105. * scale,
            Stroke::new(1., Color32::from_white_alpha(10)),
        );
        for i in (0..25).rev() {
            let t = i as u8;
            p.circle_filled(
                c,
                (66. + i as f32) * scale,
                Color32::from_rgb(25 + t / 2, 25 + t / 2, 36 + t),
            );
        }
        p.circle_stroke(
            c,
            90. * scale,
            Stroke::new(1., Color32::from_white_alpha(36)),
        );
        p.circle_filled(c, 66. * scale, Color32::from_rgb(37, 37, 48));
        p.circle_stroke(c, 66. * scale, Stroke::new(1.5, color.gamma_multiply(0.65)));
        icons::icon(&p, "power", c - vec2(0., 23. * scale), 30. * scale, color);
        p.text(
            c + vec2(0., 9.),
            Align2::CENTER_CENTER,
            status,
            semibold(11.),
            Color32::from_gray(221),
        );
        let elapsed = self
            .session_state
            .elapsed(std::time::Instant::now())
            .unwrap_or_default()
            .as_secs();
        if matches!(self.session_state.phase(), Phase::Connected(..)) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        p.text(
            c + vec2(0., 30. * scale),
            Align2::CENTER_CENTER,
            format!(
                "{:02}:{:02}:{:02}",
                elapsed / 3600,
                elapsed / 60 % 60,
                elapsed % 60
            ),
            semibold(16.),
            Color32::WHITE,
        );
        let selected = self.displayed();
        if !matches!(self.session_state.phase(), Phase::Idle) {
            self.active_server = selected.clone();
        } else {
            self.active_server = None;
        }
        let (enabled, hint) = match self.session_state.phase() {
            _ if !testing && !self.real => (false, "Подключение пока недоступно"),
            Phase::Stopping(_) => (false, "Дождитесь остановки"),
            Phase::NeedsRecovery(_) => (true, "Повторить завершение процесса"),
            Phase::Idle if selected.is_none() => (false, "Выберите сервер"),
            Phase::Idle
                if self.real && selected.as_ref().is_some_and(|s| !self.candidate(s.id)) =>
            {
                (false, "Поддерживаются ссылки VLESS TCP/REALITY")
            }
            Phase::Idle if self.real && self.options.tun.enabled => {
                (true, "Запустить TUN и настроить маршруты и DNS")
            }
            Phase::Connected(..) if self.real && self.options.tun.enabled => {
                (true, "Остановить TUN и проверить восстановление сети")
            }
            Phase::Idle if self.real => (true, "Запустить Xray и включить прокси Windows"),
            Phase::Connected(..) if self.real => (true, "Остановить Xray и восстановить прокси"),
            Phase::Idle => (true, "Запустить имитацию"),
            Phase::Connected(..) => (true, "Остановить имитацию"),
            _ => (true, "Отменить запуск"),
        };
        let sense = if enabled && !self.closing {
            Sense::click()
        } else {
            Sense::hover()
        };
        let power = ui
            .interact(power_rect, Id::unique("power"), sense)
            .on_hover_text(if let Some(e) = error {
                format!("{e}\n{hint}")
            } else {
                hint.into()
            });
        if power.has_focus() {
            p.circle_stroke(c, 90. * scale, Stroke::new(2., ACCENT));
        }
        power.widget_info(|| WidgetInfo::labeled(Role::Button, enabled && ui.is_enabled(), hint));
        if power.clicked() && !power.double_clicked() && !power.triple_clicked() {
            self.toggle(selected.as_ref());
            ui.ctx().request_repaint();
        }
        let bottom = r.center_bottom();
        let center = bottom - vec2(0., 136.);
        if let Some(server) = &selected {
            server.label.paint(&p, center, 34.);
            let gone = !self.labels.contains_key(&server.id);
            let sub = if gone {
                "Удалён из каталога"
            } else {
                &server.group
            };
            centered(
                ui,
                bottom - vec2(0., 82.),
                r.width() - 36.,
                sub,
                FontId::proportional(12.),
                MUTED,
            );
        } else {
            icons::icon(&p, "globe", center, 34., MUTED);
        }
        centered(
            ui,
            bottom - vec2(0., 104.),
            r.width() - 36.,
            selected
                .as_ref()
                .map_or("Сервер не выбран", |s| &s.label.text),
            semibold(16.),
            Color32::WHITE,
        );
        if !self.demo && selected.is_some() {
            centered(
                ui,
                bottom - vec2(0., 63.),
                r.width() - 28.,
                if self.real && matches!(self.session_state.phase(), Phase::Connected(..)) {
                    "HTTP 10809 · SOCKS5 10808 · без авторизации"
                } else if self.real && selected.as_ref().is_some_and(|s| self.candidate(s.id)) {
                    "Xray · проверка параметров при запуске"
                } else {
                    "Только каталог · подключение недоступно"
                },
                FontId::proportional(11.),
                MUTED,
            );
        }
        let ping = Rect::from_center_size(bottom - vec2(0., 33.), vec2(192., 32.));
        #[cfg(feature = "vm-renderer")]
        if self.real && self.probe.show(ui, ping) {
            return;
        }
        let busy = self.latency.progress().is_some();
        let enabled = !self.demo && (busy || selected.is_some());
        let action = ui.interact(
            ping,
            Id::unique("ping"),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let (caption, color) = if busy {
            ("Отменить тест".into(), Color32::WHITE)
        } else if let Some(value) = selected
            .as_ref()
            .and_then(|server| self.latency.reading(server.id))
        {
            let (label, color) = catalog::reading_label(value);
            (format!("TCP · {label}"), color)
        } else {
            (
                "Тест пинга".into(),
                if enabled { Color32::WHITE } else { MUTED },
            )
        };
        p.rect_filled(
            ping,
            5,
            if enabled && action.hovered() {
                Color32::from_white_alpha(36)
            } else {
                Color32::from_white_alpha(19)
            },
        );
        theme::focus_ring(ui, &action, 5);
        action.widget_info(|| {
            WidgetInfo::labeled(Role::Button, enabled && ui.is_enabled(), &caption)
        });
        icons::icon(
            &p,
            if busy { "x" } else { "gauge" },
            ping.center() - vec2(65., 0.),
            17.,
            color,
        );
        p.text(
            ping.center() + vec2(10., 0.),
            Align2::CENTER_CENTER,
            caption,
            semibold(13.),
            color,
        );
        if action
            .on_hover_text(if self.demo {
                "В демо сеть отключена"
            } else if busy {
                "Отменить проверку TCP"
            } else if selected.is_none() {
                "Выберите сервер"
            } else {
                "Прямое TCP-соединение с выбранным сервером"
            })
            .clicked()
        {
            if busy {
                self.latency.cancel();
            } else if let Some(server) = selected {
                self.check_tcp(Scope::Node(server.id));
            }
        }
    }
}
fn centered(ui: &mut Ui, c: Pos2, w: f32, s: &str, font: FontId, color: Color32) {
    let galley = super::theme::line(ui, s, w, font, color);
    let rect = Rect::from_center_size(c, galley.size());
    ui.painter().galley(rect.min, galley, color);
    ui.interact(rect, ui.next_auto_id().with(c.y.to_bits()), Sense::hover())
        .on_hover_text(s);
}
fn background(p: &Painter, r: Rect) {
    p.rect_filled(r, 0, Color32::from_rgb(28, 29, 39));
    for (offset, alpha) in [(-110., 9), (116., 8), (318., 7)] {
        let mut mesh = Mesh::default();
        for i in 0..=48 {
            let t = i as f32 / 48.;
            let x = r.left() + t * r.width();
            let y = r.top()
                + r.height() * (0.03 + 0.57 * t + 0.07 * (t * 6.4 + offset / 90.).sin())
                + offset;
            mesh.colored_vertex(
                pos2(x, y),
                Color32::from_rgba_unmultiplied(146, 139, 220, alpha),
            );
            mesh.colored_vertex(pos2(x, y + 165.), Color32::TRANSPARENT);
            if i > 0 {
                let a = i * 2;
                mesh.add_triangle(a - 2, a - 1, a);
                mesh.add_triangle(a - 1, a, a + 1);
            }
        }
        p.add(Shape::mesh(mesh));
    }
}

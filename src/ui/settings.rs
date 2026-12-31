use super::*;
#[cfg(windows)]
use crate::platform::desktop;
use crate::{platform, schedule};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Options {
    routes: super::routes::Panel,
    pub tun: happrs::engine::tun::Options,
    #[cfg(windows)]
    tray: Option<desktop::Tray>,
    pub(super) startup: Option<bool>,
    pub connect: bool,
    pub confirm: bool,
    pub automatic: bool,
    pub check_at: Option<Instant>,
    #[cfg(windows)]
    echo: Option<(i64, std::sync::mpsc::Receiver<Option<u32>>)>,
    #[cfg(windows)]
    measured: Option<(i64, Option<u32>)>,
    status: String,
}
impl Options {
    pub(super) fn editing(&self) -> bool {
        #[cfg(windows)]
        if self.echo.is_some() {
            return true;
        }
        self.routes.editing()
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            #[cfg(windows)]
            tray: self.tray.take(),
            startup: self.startup.map(|_| false),
            ..Default::default()
        };
    }
}
impl Client<'_> {
    #[cfg(windows)]
    pub fn desktop(&mut self, ctx: Context, connect: bool) {
        self.options.tray = desktop::Tray::new(ctx, icons::logo());
        self.options.startup = desktop::startup().ok();
        self.options.connect = connect;
    }

    pub(super) fn commands(&mut self, ctx: &Context) {
        #[cfg(windows)]
        if let Some(cmd) = self
            .options
            .tray
            .as_ref()
            .and_then(|tray| tray.commands.try_recv().ok())
        {
            match cmd.as_str() {
                "exit" => ctx.send_viewport_cmd(ViewportCommand::Close),
                "stop" => {
                    self.pending_switch = None;
                    if let Some(worker) = &mut self.worker {
                        worker.stop(&mut self.session_state);
                    }
                }
                "connect" => self.options.connect = true,
                _ => {}
            }
        }
        if self.options.confirm && !self.add && self.dialog.is_none() {
            let name = self
                .data
                .selected_name()
                .unwrap_or_else(|| "Сервер не выбран".into());
            let modal = Modal::new(Id::unique("command")).show(ctx, |ui| {
                ui.set_max_width(360.);
                ui.heading("Запрос из внешней ссылки");
                ui.label(if self.options.tun.enabled {
                    "Подключить выбранный сервер через TUN и изменить маршруты и DNS?"
                } else {
                    "Подключить выбранный сервер и включить прокси Windows?"
                });
                ui.label(name);
                ui.horizontal(|ui| {
                    if ui.button("Отмена").clicked() {
                        self.options.confirm = false;
                    }
                    if ui
                        .add_enabled(
                            self.data.selected.is_some()
                                && self.session_state.phase() == Phase::Idle
                                && self.real,
                            Button::new("Подключить"),
                        )
                        .clicked()
                    {
                        self.options.confirm = false;
                        self.options.connect = true;
                    }
                });
            });
            if modal.should_close() {
                self.options.confirm = false;
            }
        }
        if std::mem::take(&mut self.options.connect)
            && self.real
            && self.session_state.phase() == Phase::Idle
            && !self.add
            && self.dialog.is_none()
        {
            self.page = 0;
            if let Some(server) = self.displayed().filter(|s| self.candidate(s.id)) {
                self.toggle(Some(&server));
            } else {
                self.notify("Выберите сервер VLESS TCP/REALITY.".into());
            }
        }
    }

    pub(super) fn automatic(&mut self, ctx: &Context) {
        if self.demo
            || self.job.busy()
            || self.add
            || self.dialog.is_some()
            || self.options.confirm
            || self.closing
        {
            return;
        }
        if self.schedule.groups.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(10));
        if self.options.check_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.options.check_at = Some(Instant::now() + Duration::from_secs(10));
        let at = schedule::now();
        if let Some(id) = self.schedule.due(self.data, at) {
            #[cfg(windows)]
            if !platform::wininet::online() {
                return;
            }
            if self
                .job
                .start_with(Request::Refresh(id), self.schedule.policy(id))
                .is_ok()
            {
                self.options.automatic = true;
                ctx.request_repaint();
            }
        }
    }

    #[cfg(windows)]
    fn icmp(&mut self, ui: &mut Ui) {
        let Some(id) = self.data.selected else {
            return;
        };
        let active = self.session_state.phase() != Phase::Idle;
        if let Some((server, rx)) = &self.options.echo {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                result => {
                    self.options.measured = Some((*server, result.unwrap_or(None)));
                    self.options.echo = None;
                }
            }
        }
        ui.label("ICMP · прямой запрос IPv4 к выбранному серверу. Сервер увидит ваш IP.");
        if ui
            .add_enabled(
                !active && self.options.echo.is_none() && !self.demo,
                Button::new("Проверить ICMP"),
            )
            .clicked()
        {
            self.options.measured = None;
            let (tx, rx) = std::sync::mpsc::channel();
            self.options.echo = Some((id, rx));
            std::thread::spawn(move || {
                let _ = tx.send(echo(id));
            });
            ui.ctx().request_repaint();
        }
        if active {
            ui.weak("Для ICMP сначала отключите прокси.");
        }
        if let Some((node, ms)) = self.options.measured
            && node == id
        {
            ui.label(ms.map_or_else(
                || "ICMP · нет ответа или IPv4 недоступен".into(),
                |n| format!("ICMP · {n} мс"),
            ));
        }
    }

    pub(super) fn settings(&mut self, ui: &mut Ui) {
        *ui.visuals_mut() = theme::dark_visuals();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.settings_body(ui);
                ui.separator();
                if ui.button("О программе  ›").clicked() {
                    self.page = 4;
                }
            });
    }
    fn settings_body(&mut self, ui: &mut Ui) {
        let mut changed = false;

        ui.spacing_mut().item_spacing.y = 9.;
        if ui.checkbox(&mut self.expanded, "Раскрывать меню").changed() {
            self.data.expanded = self.expanded;
        }
        if self.demo {
            ui.label("Настройки подключений доступны в обычном режиме.");
            return;
        }
        if self.real {
            ui.heading("Режим подключения");
            let editable =
                self.session_state.phase() == Phase::Idle && self.pending_switch.is_none();
            ui.add_enabled_ui(editable, |ui| {
                let t = &mut self.options.tun;
                ui.checkbox(&mut t.enabled, "Xray TUN · экспериментальный");
                if t.enabled {
                    ui.weak("Только для стенда. Нужны права администратора и wintun.dll. При перезапуске выбран прокси.");
                    ui.checkbox(&mut t.dual, "IPv4 + IPv6");
                    if !t.dual {
                        ui.label("Только IPv4. Трафик IPv6 может идти вне туннеля.");
                    }
                    let fields = [
                        ("DNS туннеля · IP", &mut t.dns),
                        ("Напрямую · сети CIDR через запятую", &mut t.exclude),
                        ("Напрямую · имена процессов через запятую", &mut t.processes),
                    ];
                    for (label, field) in fields {
                        ui.label(label);
                        ui.add(TextEdit::singleline(field).char_limit(2048).desired_width(ui.available_width()));
                    }
                    ui.weak("Исключения действуют в Xray. Запросы на порты 53 и 853 идут через прокси.");
                    if let Err(e) = t.plan() {
                        ui.colored_label(Color32::LIGHT_RED, e.to_string());
                    }
                }
            });
        }
        #[cfg(windows)]
        if self.links.is_some() {
            ui.heading("Windows");
            if let Some(on) = self.options.startup.as_mut() {
                if ui
                    .checkbox(on, "Запускать HappRS при входе в Windows")
                    .changed()
                    && desktop::set_startup(*on).is_err()
                {
                    *on = !*on;
                    self.options.status = "Не удалось изменить автозапуск.".into();
                }
            } else {
                ui.weak("Автозапуск недоступен или занят другой копией.");
            }
            changed |= ui
                .checkbox(
                    &mut self.schedule.auto_connect,
                    "При обычном запуске подключать выбранный сервер",
                )
                .changed();
            if self.options.tray.is_some() {
                if ui.button("Скрыть в трей").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
                }
            } else {
                ui.weak("Значок трея недоступен.");
            }
        }
        ui.separator();
        ui.heading("Проверка соединения");
        #[cfg(feature = "vm-renderer")]
        self.probe.settings(ui);
        #[cfg(windows)]
        self.icmp(ui);
        ui.separator();
        ui.heading("Подписки");
        ui.weak("Автообновление работает при открытом клиенте. Параметры применяются отдельно для каждой группы. Идентификаторы устройства не отправляются.");
        for group in self.data.groups.iter().filter(|g| g.remote) {
            let mut policy = self.schedule.policy(group.id);
            ui.push_id(group.id, |ui| {
                ui.collapsing(&group.name, |ui| {
                    ui.checkbox(&mut policy.open, "Обновлять при открытии");
                    ui.checkbox(
                        &mut policy.provider,
                        "Использовать интервал поставщика, если указан",
                    );
                    ui.label(group.details.hours.map_or_else(
                        || "Поставщик не указал интервал".to_owned(),
                        |h| format!("Интервал поставщика · {h} ч"),
                    ));
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Свой интервал, ч · 0 отключает");
                        ui.add(DragValue::new(&mut policy.hours).range(0..=720));
                        ui.label("Таймаут, с");
                        ui.add(DragValue::new(&mut policy.timeout).range(5..=60));
                    });
                    ui.checkbox(
                        &mut policy.alphabet,
                        "По алфавиту, если нет сортировки по задержке",
                    );
                    ui.checkbox(
                        &mut policy.reject_duplicates,
                        "Отклонять обновление при повторах",
                    );
                    ui.checkbox(&mut policy.notify, "Сообщать об успешном автообновлении");
                    if self.job.refreshing == Some(group.id)
                        && ui.button("Отменить обновление").clicked()
                    {
                        self.job.cancel();
                    }
                });
            });
            if policy != self.schedule.policy(group.id) {
                changed = true;
                self.schedule.groups.insert(group.id, policy);
                self.options.check_at = None;
            }
        }
        if changed {
            let ok = platform::database(false)
                .ok()
                .and_then(|p| rusqlite::Connection::open(p).ok())
                .is_some_and(|db| self.schedule.save(&db).is_ok());
            self.options.status = if ok {
                "Настройки сохранены"
            } else {
                "Не удалось сохранить настройки. Проверьте доступ к каталогу."
            }
            .into();
        }
        if !self.options.status.is_empty() {
            ui.label(&self.options.status);
        }
        ui.separator();
        ui.heading("Маршрутизация");
        self.options.routes.show(ui, self.data);
        ui.separator();
        self.maintenance_rows(ui);
    }
}
#[cfg(windows)]
fn echo(id: i64) -> Option<u32> {
    use std::net::ToSocketAddrs;
    let db = rusqlite::Connection::open_with_flags(
        platform::database(false).ok()?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let profile =
        happrs::storage::server_profile(&db, id, |data| platform::protect(data, false).ok())?;
    let (host, port) = happrs::import::endpoint(&profile)?;
    let ip = (host.as_str(), port)
        .to_socket_addrs()
        .ok()?
        .find_map(|s| match s.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            _ => None,
        })?;
    platform::wininet::echo(ip)
}

use super::*;
use crate::maintenance::{Request, Reset};
use std::thread::JoinHandle;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Reset(Reset),
    Tunnel,
    Restart,
}

use Action::{Restart, Tunnel};
const SETTINGS: Action = Action::Reset(Reset::Settings);
const ERASE: Action = Action::Reset(Reset::Data);

impl Action {
    fn title(self) -> &'static str {
        match self {
            SETTINGS => "Сбросить настройки",
            ERASE => "Удалить данные HappRS",
            Tunnel => "Восстановить туннель",
            Restart => "Перезапустить Xray",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            SETTINGS => {
                "Вернуть стандартные параметры. Серверы, подписки, выбор и профили сохранятся."
            }
            ERASE => "Удалить все группы, серверы, секреты и профили. Отменить удаление нельзя.",
            Tunnel => "Остановить TUN этого сеанса и вернуть стандартные параметры туннеля.",
            Restart => {
                "Переподключиться к тому же серверу. Отдельная служба Windows не используется."
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    confirm: Option<Action>,
    acknowledged: bool,
    focus_cancel: bool,
    task: Option<JoinHandle<Result<(), &'static str>>>,
    recovering: bool,
}
impl Panel {
    pub(super) fn active(&self) -> bool {
        self.confirm.is_some() || self.task.is_some() || self.recovering
    }
}

impl Client<'_> {
    pub(super) fn install_blocker(&self) -> Option<&'static str> {
        if self.install.is_none() {
            return Some("Для установки откройте переносимую сборку без аргументов.");
        }
        self.unavailable(SETTINGS)
    }

    fn unavailable(&self, action: Action) -> Option<&'static str> {
        if self.demo
            || self.closing
            || (self.updates.busy() && matches!(action, Action::Reset(_)))
            || self.job.busy()
            || self.submitting
            || self.add
            || self.dialog.is_some()
            || self.options.confirm
            || self.pending_switch.is_some()
            || self.options.editing()
            || self.latency.progress().is_some()
            || self.maintenance.task.is_some()
            || self.maintenance.recovering
        {
            return Some("Завершите текущую операцию и закройте редактор профилей.");
        }
        let phase = self.session_state.phase();
        match action {
            Action::Reset(_)
                if phase != Phase::Idle
                    || self.worker.as_ref().is_some_and(SessionWorker::busy) =>
            {
                Some("Сначала отключитесь и дождитесь восстановления сети.")
            }
            Tunnel if !self.real => Some("Нужен режим Xray."),
            Tunnel
                if phase != Phase::Idle
                    && !(self.options.tun.enabled
                        && matches!(phase, Phase::Connected(..) | Phase::NeedsRecovery(_))) =>
            {
                Some("Дождитесь подключения TUN или отключитесь.")
            }
            Restart if !matches!(phase, Phase::Connected(a, _) if self.real && self.data.selected == Some(a.server) && self.candidate(a.server)) => {
                Some("Нужно активное подключение к выбранному серверу Xray.")
            }
            _ => None,
        }
    }

    pub(super) fn maintenance_rows(&mut self, ui: &mut Ui) {
        ui.heading("Сброс и восстановление");
        for action in [SETTINGS, Tunnel, Restart, ERASE] {
            let reason = self.unavailable(action);
            let tint = if action == ERASE {
                Color32::LIGHT_RED
            } else {
                Color32::WHITE
            };
            let text = format!("{}  ›\n{}", action.title(), action.detail());
            let response = ui.add_enabled(
                reason.is_none(),
                Button::new(RichText::new(text).color(tint))
                    .wrap()
                    .min_size(vec2(ui.available_width(), 54.)),
            );
            if let Some(reason) = reason {
                response.on_disabled_hover_text(reason);
            } else if response.clicked() {
                self.restore_focus = Some(response.id);
                self.maintenance.confirm = Some(action);
                self.maintenance.acknowledged = false;
                self.maintenance.focus_cancel = true;
            }
        }
    }

    fn consequences(&mut self, ui: &mut Ui, action: Action) {
        ui.label(action.detail());
        match action {
            Action::Reset(reset) => {
                ui.label("Сбросятся меню, автоподключение, расписания и параметры подписок, проверок и TUN.");
                if self.options.startup == Some(true) {
                    ui.label("Автозапуск этой копии HappRS будет отключён.");
                }
                if reset == Reset::Data {
                    let nodes: usize = self.data.groups.iter().map(|g| g.nodes.len()).sum();
                    ui.colored_label(
                        Color32::LIGHT_RED,
                        format!("Групп — {}, серверов — {nodes}.", self.data.groups.len()),
                    );
                    ui.label("Журнал окна и результаты проверок будут очищены.");
                    ui.label(
                        "Останутся сохранённые отчёты, файлы геобаз и журнал восстановления сети.",
                    );
                    ui.checkbox(
                        &mut self.maintenance.acknowledged,
                        "Я понимаю, что каталог нельзя восстановить из HappRS",
                    );
                }
            }
            Tunnel => {
                ui.label("Сбросятся DNS, IPv6 и исключения TUN. Следующее подключение будет в режиме прокси. Чужие адаптеры не изменятся.");
                if self.session_state.phase() == Phase::Idle {
                    ui.label("Активного туннеля нет. Изменятся только параметры.");
                }
            }
            Restart => {
                ui.label("Связь временно прервётся. До повторного подключения трафик может идти напрямую. Применятся текущие настройки и сохранённые правила.");
            }
        }
    }

    pub(super) fn maintenance_dialog(&mut self, ctx: &Context) {
        let Some(action) = self.maintenance.confirm else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let running = self.maintenance.task.is_some();
        let response = dialogs::modal(ctx, "maintenance").show(ctx, |ui| {
            *ui.visuals_mut() = theme::dark_visuals();
            ui.set_width((ctx.content_rect().width() - 90.).clamp(230., 430.));
            ui.heading(action.title());
            if running {
                ui.spinner();
                ui.label("Применяем изменения…");
                return;
            }
            ui.add_space(8.);
            ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 190.).max(95.))
                .show(ui, |ui| {
                    self.consequences(ui, action);
                });
            if let Some(reason) = self.unavailable(action) {
                ui.label(reason);
            }
            ui.add_space(12.);
            ui.horizontal_wrapped(|ui| {
                let dismiss = ui.button("Отмена");
                if std::mem::take(&mut self.maintenance.focus_cancel) {
                    dismiss.request_focus();
                }
                cancel = dismiss.clicked();
                let enabled = self.unavailable(action).is_none()
                    && (action != ERASE || self.maintenance.acknowledged);
                let mut button = Button::new(action.title());
                if action == ERASE {
                    button = button.fill(Color32::from_rgb(162, 44, 43));
                }
                accept = ui.add_enabled(enabled, button).clicked();
            });
        });
        if !running {
            if cancel || response.should_close() {
                self.maintenance.confirm = None;
                ctx.request_repaint();
            } else if accept {
                self.execute_maintenance(Request::run);
                ctx.request_repaint();
            }
        }
    }

    fn execute_maintenance(
        &mut self,
        run: impl FnOnce(Request) -> Result<(), &'static str> + Send + 'static,
    ) {
        let Some(action) = self.maintenance.confirm else {
            return;
        };
        if self.unavailable(action).is_some() || (action == ERASE && !self.maintenance.acknowledged)
        {
            return;
        }
        match action {
            Action::Reset(reset) => {
                let request = Request::new(reset, self.data, self.options.startup == Some(true));
                self.maintenance.task = Some(std::thread::spawn(move || run(request)));
            }
            Tunnel | Restart => {
                self.maintenance.confirm = None;
                if action == Tunnel {
                    self.maintenance.recovering = true;
                } else {
                    self.pending_switch = self.data.selected;
                    self.page = 0;
                }
                if let Some(worker) = &mut self.worker {
                    worker.stop(&mut self.session_state);
                }
            }
        }
    }

    pub(super) fn poll_tunnel_reset(&mut self) {
        if self.maintenance.recovering {
            match self.session_state.phase() {
                Phase::Idle => {
                    self.options.tun = Default::default();
                    self.maintenance.recovering = false;
                    self.notify("Параметры туннеля сброшены. Выбран режим прокси.".into());
                }
                Phase::NeedsRecovery(_) => {
                    self.maintenance.recovering = false;
                    self.notify("Не удалось освободить туннель. Повторите восстановление.".into());
                }
                _ => {}
            }
        }
    }

    pub(super) fn poll_reset(&mut self, ctx: &Context) -> bool {
        let Some(task) = self.maintenance.task.as_ref() else {
            return false;
        };
        if !task.is_finished() {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.closing = true;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return true;
        }
        let task = self.maintenance.task.take().unwrap();
        let action = self.maintenance.confirm.take();
        match task
            .join()
            .unwrap_or(Err("Не удалось завершить сброс. Откройте каталог заново."))
        {
            Err(message) => self.notify(message.into()),
            Ok(()) => {
                self.options.reset();
                self.schedule = Default::default();
                self.expanded = false;
                self.data.expanded = false;
                self.errors_only = false;
                self.report = None;
                #[cfg(feature = "vm-renderer")]
                {
                    self.probe = Default::default();
                }
                if action == Some(ERASE) {
                    self.dismiss(ctx);
                    ctx.data_mut(|d| d.remove_by_type::<text_edit::TextEditState>());
                    *self.data = Catalog::default();
                    self.labels.clear();
                    self.query.clear();
                    self.latency = Default::default();
                    self.journal = Default::default();
                    self.saved = None;
                    self.active_server = None;
                    self.page = 0;
                    self.notify("Каталог очищен. Настройки сброшены.".into());
                } else {
                    self.schedule.track_new(self.data);
                    self.notify("Настройки сброшены. Каталог и профили сохранены.".into());
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod live;

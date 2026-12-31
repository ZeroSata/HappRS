mod about;
mod catalog;
mod dialogs;
mod intake;
mod logs;
mod maintenance;
mod metadata;
use crate::logbook::{Event as Record, Journal};
mod navigation;
mod panel;
#[cfg(feature = "vm-renderer")]
mod probe;
mod routes;
mod settings;
mod statistics;
#[cfg(test)]
mod tests;
use eframe::egui::*;

mod flags;
pub mod icons;
pub mod theme;
use theme::*;

use crate::jobs::Job;
use crate::latency::{Latency, Reading, Scope};
use happrs::engine::SessionWorker;
use happrs::session::Phase;
use happrs::{domain::Catalog, subscriptions::Request};
pub struct Client<'a> {
    // Two UI passes followed by a close request from the trial rather than the user.
    pub trial_frames: Option<&'a mut u8>,
    pub install: Option<&'a mut Option<crate::install::Request>>,
    data: &'a mut Catalog,
    pub schedule: crate::schedule::Schedule,
    options: settings::Options,
    maintenance: maintenance::Panel,
    journal: Journal,
    errors_only: bool,
    report: Option<crate::logbook::Report>,
    saved: Option<String>,
    demo: bool,
    query: String,
    latency: Latency,
    labels: std::collections::HashMap<i64, flags::Label>,
    session_state: happrs::session::Session,
    session_clock: statistics::Clock,
    worker: Option<SessionWorker>,
    real: bool,
    #[cfg(feature = "vm-renderer")]
    probe: probe::Probe,
    active_server: Option<panel::Server>,
    pending_switch: Option<i64>,
    expanded: bool,
    page: usize,
    #[cfg(windows)]
    component_check: about::Check,
    updates: about::Updates,
    license: Option<&'static about::License>,
    add: bool,
    kind: intake::Kind,
    paste: bool,
    form_open: bool,
    links: Option<std::sync::mpsc::Receiver<zeroize::Zeroizing<String>>>,
    from_browser: bool,
    restore_focus: Option<Id>,
    show_error: bool,
    dialog: Option<dialogs::Edit>,
    submitting: bool,
    reveal: bool,
    form_error: String,
    notice_until: Option<std::time::Instant>,
    closing: bool,
    job: &'a mut Job,
    remote: bool,
    name: String,
    input: String,
    refill: Option<i64>,
    message: String,
}

impl eframe::App for Client<'_> {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if let Some(frames) = &mut self.trial_frames {
            if **frames == 2 && !ctx.input(|i| i.viewport().close_requested()) {
                **frames = 3;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        // The worker and schedule must also run when hidden in the tray.
        self.tick(ctx);
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if let Some(frames) = &mut self.trial_frames {
            if **frames < 2 {
                **frames += 1;
                ui.ctx().request_repaint();
            }
            ui.disable();
        }
        self.paint(ui);
    }
}
impl<'a> Client<'a> {
    pub fn new(data: &'a mut Catalog, demo: bool, job: &'a mut Job) -> Self {
        Self {
            expanded: data.expanded,
            schedule: Default::default(),
            options: Default::default(),
            maintenance: Default::default(),
            journal: Journal::default(),
            errors_only: false,
            report: None,
            saved: None,
            session_state: Default::default(),
            session_clock: Default::default(),
            worker: None,
            real: false,
            #[cfg(feature = "vm-renderer")]
            probe: Default::default(),
            active_server: None,
            pending_switch: None,
            labels: Default::default(),
            data,
            demo,
            query: String::new(),
            latency: Latency::default(),
            page: 0,
            #[cfg(windows)]
            component_check: Default::default(),
            updates: Default::default(),
            install: None,
            trial_frames: None,
            license: None,
            add: false,
            kind: Default::default(),
            paste: false,
            form_open: false,
            links: None,
            from_browser: false,
            restore_focus: None,
            show_error: false,
            dialog: None,
            submitting: false,
            reveal: false,
            form_error: String::new(),
            notice_until: None,
            closing: false,
            job,
            remote: true,
            name: String::new(),
            input: String::new(),
            refill: None,
            message: String::new(),
        }
    }
    pub fn enable_simulation(&mut self) {
        if self.demo && self.worker.is_none() {
            self.worker = Some(SessionWorker::default());
        }
    }

    #[cfg(windows)]
    pub fn enable_xray(&mut self) {
        if !self.demo && self.worker.is_none() {
            self.real = true;
            self.worker = Some(SessionWorker::default());
        }
    }
    #[cfg(any(windows, test))]
    pub fn listen(&mut self, links: std::sync::mpsc::Receiver<zeroize::Zeroizing<String>>) {
        self.links = Some(links);
    }

    fn poll_link(&mut self) {
        if self.demo
            || self.closing
            || self.options.confirm
            || self.add
            || self.dialog.is_some()
            || self.submitting
        {
            return;
        }
        let Some(link) = self.links.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        if link.eq_ignore_ascii_case("happ://show") {
            return;
        }
        if link.eq_ignore_ascii_case("happ://connect") {
            self.options.confirm = true;
            return;
        }
        self.page = 0;
        self.remote = true;
        self.add = true;
        self.paste = false;
        self.reveal = false;
        self.from_browser = true;
        self.form_error.clear();
        match happrs::subscriptions::browser_subscription(&link) {
            Ok(mut address) => self.input = std::mem::take(&mut *address),
            Err(message) => {
                self.journal.push(Record::Import);
                self.form_error = message.to_owned()
            }
        }
    }

    fn check_tcp(&mut self, scope: Scope) {
        if !self.demo
            && let Err(message) = self.latency.start(self.data, scope)
        {
            self.journal.push(Record::TcpError);
            self.notify(message.into());
        }
    }

    fn tick(&mut self, ctx: &Context) {
        if self.install.as_deref().is_some_and(Option::is_some) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.updates.poll(ctx);
        if self.poll_reset(ctx) {
            return;
        }
        let refreshing = self.job.refreshing;
        let previous_selection = self.data.selected;
        if let Some(message) = self.job.poll(self.data, &mut self.journal) {
            let automatic = std::mem::take(&mut self.options.automatic);
            if let Some(id) = refreshing {
                self.schedule.attempted(id, crate::schedule::now());
            }
            match message {
                Ok(msg) => {
                    // A catalog replacement invalidates the batch and its result channel.
                    self.latency.invalidate();
                    if self.submitting && self.add {
                        self.schedule.track_new(self.data);
                    }
                    if self.submitting {
                        if self.add {
                            self.query.clear();
                            self.page = 0;
                        }
                        self.dismiss(ctx);
                    }
                    if !automatic
                        || refreshing.is_none_or(|id| self.schedule.policy(id).notify)
                        || (previous_selection.is_some() && self.data.selected.is_none())
                    {
                        self.notify(msg);
                    }
                }
                Err(error) if self.submitting => {
                    self.form_error = error;
                    self.show_error = true;
                    self.submitting = false;
                }
                Err(error) => self.notify(error),
            }
            self.labels.clear();
        }
        if let Some(sim) = &mut self.worker {
            let before = self.session_state.phase();
            let previous = sim.error();
            sim.poll(&mut self.session_state);
            self.session_clock.sync(self.session_state.phase());
            if let Some(err) = sim.error()
                && previous != Some(err)
            {
                self.journal.push(Record::Engine(err));
                self.notify(err.to_string());
            }
            if self.real && before != self.session_state.phase() {
                match self.session_state.phase() {
                    Phase::Connected(..) if self.options.tun.enabled => {
                        self.journal.push(Record::TunConnected)
                    }
                    Phase::Connected(..) => self.journal.push(Record::Connected),
                    Phase::Idle => self.journal.push(Record::Idle),
                    Phase::NeedsRecovery(_) => self.journal.push(Record::Recovery),
                    _ => {}
                }
            }
            if matches!(self.session_state.phase(), Phase::Idle) {
                self.active_server = None;
            }
            if matches!(self.session_state.phase(), Phase::NeedsRecovery(_)) {
                self.closing = false;
                if before != self.session_state.phase() {
                    self.page = 0;
                }
            }
        }
        self.poll_tunnel_reset();
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested {
            self.latency.cancel();
        }
        #[cfg(feature = "vm-renderer")]
        if let Some((head, ok)) = self.probe.poll(self.session_state.phase()) {
            self.journal.push(Record::Https { head, ok });
        }
        match self.latency.poll() {
            Some(Ok((total, failed))) => self.journal.push(Record::Tcp { total, failed }),
            Some(Err(message)) => {
                self.journal.push(Record::TcpError);
                self.notify(message.into());
            }
            None => {}
        }
        if self.latency.progress().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        if !close_requested && !self.maintenance.active() {
            self.poll_link();
        }
        if self.labels.is_empty() {
            for n in self.data.groups.iter().flat_map(|g| &g.nodes) {
                self.labels
                    .insert(n.id, flags::Label::parse(&n.name, n.region.as_deref()));
            }
        }
        if !close_requested && !self.closing && !self.maintenance.active() {
            self.automatic(ctx);
        }
        if let Some(server) = self.take_switch(close_requested) {
            self.toggle(Some(&server));
        }
        if self.updates.busy()
            || self.job.busy()
            || self.worker.as_ref().is_some_and(SessionWorker::busy)
        {
            let delay =
                if !self.job.busy() && matches!(self.session_state.phase(), Phase::Connected(..)) {
                    250
                } else {
                    80
                };
            ctx.request_repaint_after(std::time::Duration::from_millis(delay));
            if close_requested {
                self.updates.cancel();
                self.job.cancel();
                if let Some(sim) = &mut self.worker {
                    sim.stop(&mut self.session_state);
                }
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.closing = true;
            }
        } else if self.closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    #[cfg(test)]
    fn draw(&mut self, ui: &mut Ui) {
        self.tick(ui.ctx());
        self.paint(ui);
    }
    fn paint(&mut self, ui: &mut Ui) {
        if !self.add
            && self.dialog.is_none()
            && !self.maintenance.active()
            && let Some(id) = self.restore_focus
        {
            if ui.memory(|mem| mem.top_modal_layer().is_none()) {
                ui.memory_mut(|mem| mem.request_focus(id));
                self.restore_focus = None;
            } else {
                ui.ctx().request_repaint();
            }
        }
        if self.trial_frames.is_none()
            && !self.closing
            && !self.maintenance.active()
            && !ui.input(|i| i.viewport().close_requested())
        {
            self.commands(ui.ctx());
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::from_gray(25)))
            .show(ui, |ui| {
                if self.maintenance.active() || self.closing {
                    ui.disable();
                }
                let area = ui.max_rect();
                let compact = area.width() < 700.;
                let mut nav = area;
                nav.set_width(if compact {
                    60.
                } else {
                    68. + 96.
                        * ui.ctx()
                            .animate_bool_with_time(Id::unique("expand"), self.expanded, 0.16)
                });
                self.navigation(ui, nav);
                if self.page != 3 {
                    self.report = None;
                }
                if self.page != 4 {
                    self.updates.cancel_confirmation();
                    self.license = None;
                    #[cfg(windows)]
                    self.component_check.leave();
                }
                let mut body = area;
                body.min.x = nav.right();
                if self.page == 0 {
                    let mut right = body;
                    right.min.x = if compact {
                        body.right() - 218.
                    } else {
                        body.center().x
                    };
                    body.max.x = right.left();
                    self.session_panel(ui, right);
                }
                let mut content =
                    ui.new_child(UiBuilder::new().max_rect(body.shrink(if compact {
                        12.
                    } else {
                        24.
                    })));
                content.heading(
                    RichText::new(
                        ["Серверы", "Настройки", "Статистика", "Логи", "О программе"][self.page],
                    )
                    .font(semibold(24.))
                    .strong()
                    .color(Color32::WHITE),
                );
                content.add_space(if self.page == 0 { 4. } else { 16. });
                match self.page {
                    0 => self.catalog(&mut content),
                    1 => self.settings(&mut content),
                    2 => self.statistics(&mut content),
                    3 => self.logs(&mut content),
                    4 => self.about(&mut content),
                    _ => {
                        self.page = 0;
                    }
                }
                if !self.maintenance.active() {
                    self.dialogs(ui);
                }
            });
        self.maintenance_dialog(ui.ctx());
    }
}

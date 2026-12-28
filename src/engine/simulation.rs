//! Shared worker for the demo and the Xray adapter. Cleanup precedes every restart.
use super::traffic::Traffic;
use super::{Engine, EngineError, Health};
use crate::session::{Attempt, Effect, Event, Phase, Session};
use std::sync::{Arc, Mutex};
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

enum Command {
    Stop,
    Retry,
}
struct Notice {
    event: Event,
    at: Instant,
    error: Option<EngineError>,
}
struct Task {
    traffic: Arc<Mutex<Traffic>>,
    id: u64,
    commands: Sender<Command>,
    notices: Receiver<Notice>,
    handle: JoinHandle<()>,
}

fn supervise(
    mut core: impl Engine,
    attempt: Attempt,
    commands: Receiver<Command>,
    notices: Sender<Notice>,
    traffic: Arc<Mutex<Traffic>>,
) {
    let report = |event, error| {
        notices
            .send(Notice {
                event,
                at: Instant::now(),
                error,
            })
            .is_ok()
    };
    let mut run = || -> Result<(), EngineError> {
        if !matches!(commands.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Ok(());
        }
        core.launch(attempt)?;
        let mut last = Health::Starting;
        let mut next = Instant::now();
        loop {
            let current = core.poll()?;
            if current != last {
                let event = match (last, current) {
                    (Health::Starting, Health::Ready) => Event::InputsReady,
                    (Health::Ready, Health::Connected) => Event::ProxyApplied,
                    _ => return Err(EngineError::Protocol),
                };
                if !report(event, None) {
                    break;
                }
                last = current;
            }
            if current == Health::Connected && Instant::now() >= next {
                let counters = core.counters();
                let now = Instant::now();
                if let Ok(mut stats) = traffic.lock() {
                    stats.update(now, counters);
                }
                next = now + Duration::from_secs(1);
            }
            let delay = if current == Health::Connected {
                200
            } else {
                30
            };
            if !matches!(
                commands.recv_timeout(Duration::from_millis(delay)),
                Err(RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
        Ok(())
    };
    if let Err(e) = run() {
        report(Event::Failed, Some(e));
    }
    while let Err(e) = core.stop() {
        if !report(Event::CleanupFailed, Some(e)) {
            return;
        }
        // A stop queued just before a crash cannot count as a retry.
        loop {
            match commands.recv() {
                Ok(Command::Retry) => break,
                Ok(Command::Stop) => continue,
                Err(_) => return,
            }
        }
    }
    // Worker completion after drop is the completion barrier.
}

#[derive(Default)]
pub struct SessionWorker {
    task: Option<Task>,
    error: Option<EngineError>,
}

impl SessionWorker {
    pub fn traffic(&self) -> Traffic {
        self.task
            .as_ref()
            .and_then(|task| task.traffic.lock().ok().map(|t| *t))
            .unwrap_or_default()
    }
    pub fn error(&self) -> Option<EngineError> {
        self.error
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn start(
        &mut self,
        session: &mut Session,
        server: i64,
        core: impl Engine,
    ) -> Result<(), EngineError> {
        if self.busy() {
            return Err(EngineError::Busy);
        }
        let Ok(Effect::Launch(a)) = session.start(Some(server), 10808, 10809) else {
            return Err(EngineError::Busy);
        };
        self.error = None;
        let (commands, rx) = mpsc::channel();
        let (tx, notices) = mpsc::channel();
        let traffic = Arc::new(Mutex::new(Traffic::default()));
        let samples = Arc::clone(&traffic);
        let handle = thread::Builder::new()
            .name("happrs-session".into())
            .spawn(move || supervise(core, a, rx, tx, samples));
        let Ok(handle) = handle else {
            self.error = Some(EngineError::Worker);
            session.handle(a.id, Event::Failed, Instant::now());
            session.handle(a.id, Event::Cleaned, Instant::now());
            return Err(EngineError::Worker);
        };
        self.task = Some(Task {
            traffic,
            id: a.id,
            commands,
            notices,
            handle,
        });
        Ok(())
    }

    pub fn stop(&mut self, session: &mut Session) {
        let Some(t) = &self.task else { return };
        let (event, command) = if matches!(session.phase(), Phase::NeedsRecovery(_)) {
            self.error = None;
            (Event::Retry, Command::Retry)
        } else {
            (Event::Stop, Command::Stop)
        };
        if let Some(Effect::RestoreAndStop(_)) = session.handle(t.id, event, Instant::now()) {
            let _ = t.commands.send(command);
        }
    }

    pub fn poll(&mut self, session: &mut Session) {
        let Some(t) = &self.task else { return };
        let done = t.handle.is_finished();
        for n in t.notices.try_iter() {
            if n.event == Event::Failed && matches!(session.phase(), Phase::Stopping(_)) {
                continue;
            }
            if n.error.is_some() {
                self.error = n.error;
            }
            session.handle(t.id, n.event, n.at);
        }
        if done && let Some(t) = self.task.take() {
            if t.handle.join().is_err() {
                self.error = Some(EngineError::Worker);
                session.handle(t.id, Event::Failed, Instant::now());
            }
            session.handle(t.id, Event::Cleaned, Instant::now());
        }
    }
}
impl Drop for SessionWorker {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            drop(t.commands);
            let _ = t.handle.join();
        }
    }
}

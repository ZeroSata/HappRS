use crate::{
    logbook::{Event, Journal},
    platform,
};
type Outcome = Result<Catalog, (String, Event)>;
use happrs::{
    domain::Catalog,
    subscriptions::{self, Request},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};
#[derive(Default)]
pub struct Job {
    pub refreshing: Option<i64>,
    pub failed: Option<(i64, String)>,
    worker: Option<JoinHandle<Outcome>>,
    cancel: Arc<AtomicBool>,
}
impl Job {
    pub fn start(&mut self, req: Request) -> Result<(), String> {
        self.start_with(req, Default::default())
    }
    pub fn start_with(
        &mut self,
        req: Request,
        policy: crate::schedule::Policy,
    ) -> Result<(), String> {
        let source = match &req {
            Request::Refresh(id) => Some(*id),
            _ => None,
        };
        self.spawn(false, source, move |db, stop| {
            let mut failure = Event::Import;
            subscriptions::update_checked(
                db,
                req,
                stop,
                platform::protect,
                |address| {
                    subscriptions::fetch_timed(address, stop, policy.timeout).map_err(|e| {
                        let msg = e.to_string();
                        failure = Event::Download(e);
                        msg
                    })
                },
                policy.reject_duplicates,
            )
            .map_err(|msg| (msg, failure))
        })
    }
    pub fn edit(
        &mut self,
        demo: bool,
        t: happrs::edit::Target,
        c: happrs::edit::Change,
    ) -> Result<(), String> {
        self.spawn(demo, None, move |db, _| {
            happrs::edit::apply(db, demo, t, c, platform::protect)
                .map_err(|msg| (msg, Event::Storage))
        })
    }
    fn spawn(
        &mut self,
        demo: bool,
        source: Option<i64>,
        work: impl FnOnce(&mut rusqlite::Connection, &AtomicBool) -> Outcome + Send + 'static,
    ) -> Result<(), String> {
        if self.busy() {
            return Err("Дождитесь обновления".into());
        }
        self.refreshing = source;
        self.failed = None;
        self.cancel = Arc::default();
        let stop = self.cancel.clone();
        self.worker = Some(
            std::thread::Builder::new()
                .spawn(move || {
                    let path =
                        platform::database(demo).map_err(|e| (e.to_string(), Event::Storage))?;
                    let mut db = rusqlite::Connection::open(path)
                        .map_err(|_| ("Ошибка базы каталога".into(), Event::Storage))?;
                    work(&mut db, &stop)
                })
                .map_err(|_| "Не удалось запустить обновление")?,
        );
        Ok(())
    }
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn poll(
        &mut self,
        data: &mut Catalog,
        journal: &mut Journal,
    ) -> Option<Result<String, String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let result = self
            .worker
            .take()?
            .join()
            .unwrap_or_else(|_| Err(("Ошибка обновления".into(), Event::Storage)));
        let source = self.refreshing.take();
        match result {
            Err((e, event)) => {
                journal.push(event);
                if let Some(id) = source {
                    self.failed = Some((id, e.clone()));
                }
                Some(Err(e))
            }
            Ok(mut new) => {
                journal.push(Event::Catalog);
                for g in &mut new.groups {
                    if let Some(old) = data.groups.iter().find(|old| old.id == g.id) {
                        g.pinned = old.pinned;
                        g.folded = old.folded;
                    }
                }
                new.expanded = data.expanded;
                new.selected = data.selected;
                new.sort();
                let removed = new.selected.is_some() && new.selected_name().is_none();
                if removed {
                    new.selected = None;
                }
                *data = new;
                let mut message = data
                    .last_import
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "Каталог обновлён".into());
                if removed {
                    message.push_str("\nСервер удалён. Выберите другой")
                }
                Some(Ok(message))
            }
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
impl Job {
    pub fn failed_import(message: &'static str) -> Self {
        Self::completed(Err((message.into(), Event::Import)))
    }
    pub fn completed(result: Outcome) -> Self {
        let worker = std::thread::spawn(move || result);
        while !worker.is_finished() {
            std::thread::yield_now();
        }
        Self {
            worker: Some(worker),
            refreshing: None,
            failed: None,
            cancel: Arc::default(),
        }
    }
}

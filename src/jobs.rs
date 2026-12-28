use crate::platform;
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
    worker: Option<JoinHandle<Result<Catalog, String>>>,
    cancel: Arc<AtomicBool>,
}
impl Job {
    pub fn start(&mut self, req: Request) -> Result<(), String> {
        let source = match &req {
            Request::Refresh(id) => Some(*id),
            _ => None,
        };
        self.spawn(false, source, move |db, stop| {
            subscriptions::update(db, req, stop, platform::protect, |address| {
                subscriptions::fetch(address, stop).map_err(|e| e.to_string())
            })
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
        })
    }
    fn spawn(
        &mut self,
        demo: bool,
        source: Option<i64>,
        work: impl FnOnce(&mut rusqlite::Connection, &AtomicBool) -> Result<Catalog, String>
        + Send
        + 'static,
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
                    let path = platform::database(demo).map_err(|e| e.to_string())?;
                    let mut db =
                        rusqlite::Connection::open(path).map_err(|_| "Ошибка базы каталога")?;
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
    pub fn poll(&mut self, data: &mut Catalog) -> Option<Result<String, String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let result = self
            .worker
            .take()?
            .join()
            .unwrap_or_else(|_| Err("Ошибка обновления".into()));
        let source = self.refreshing.take();
        match result {
            Err(e) => {
                if let Some(id) = source {
                    self.failed = Some((id, e.clone()));
                }
                Some(Err(e))
            }
            Ok(mut new) => {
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
    pub fn failed_import() -> Self {
        let worker = std::thread::spawn(|| Err("Ошибка строки 2".into()));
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

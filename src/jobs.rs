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
        if self.busy() {
            return Err("Дождитесь обновления".into());
        }
        self.refreshing = match &req {
            Request::Refresh(id) => Some(*id),
            _ => None,
        };
        self.failed = None;
        self.cancel = Arc::default();
        let stop = self.cancel.clone();
        self.worker = Some(
            std::thread::Builder::new()
                .spawn(move || {
                    let path = platform::database(false).map_err(|e| e.to_string())?;
                    let mut db =
                        rusqlite::Connection::open(path).map_err(|_| "Ошибка базы каталога")?;
                    subscriptions::update(
                        &mut db,
                        req,
                        &stop,
                        platform::protect,
                        subscriptions::fetch,
                    )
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
                Some(Ok(if removed {
                    "Сервер удалён. Выберите другой"
                } else {
                    "Каталог обновлён"
                }
                .into()))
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

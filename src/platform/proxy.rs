//! A single cross-process lease per local Windows user. No network I/O here.
use super::{protect, wininet::Windows};
use happrs::engine::EngineError as Error;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::{fs::File, path::Path};
use zeroize::Zeroizing;

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub flags: u32,
    pub server: String,
    pub bypass: String,
}
impl Settings {
    fn local(port: u16) -> Self {
        Self {
            flags: 3,
            server: format!("127.0.0.1:{port}"),
            bypass: "localhost;127.*;[::1];<local>".into(),
        }
    }
    fn value(&self) -> Value {
        json!([self.flags, self.server, self.bypass])
    }
    fn parse(v: &Value) -> Option<Self> {
        Some(Self {
            flags: v[0].as_u64()?.try_into().ok()?,
            server: v[1].as_str()?.into(),
            bypass: v[2].as_str()?.into(),
        })
    }
}
pub trait Backend {
    fn read(&self) -> Result<Settings, Error>;
    /// Write changed fields only and refresh consumers, including on retry.
    fn write(&self, current: &Settings, desired: &Settings) -> Result<(), Error>;
}

pub struct Lease<B = Windows> {
    backend: B,
    db: Connection,
    _lock: File,
}
impl Lease {
    pub fn open() -> Result<Self, Error> {
        let db = super::database(false).map_err(|_| Error::Journal)?;
        Self::acquire(db.parent().ok_or(Error::Journal)?, Windows)
    }
}
impl<B: Backend> Lease<B> {
    pub(super) fn acquire(dir: &Path, backend: B) -> Result<Self, Error> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("proxy.lock"))
            .map_err(|_| Error::Journal)?;
        lock.try_lock().map_err(|_| Error::Busy)?;
        let db = Connection::open(dir.join("proxy.db")).map_err(|_| Error::Journal)?;
        db.execute_batch("PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS recovery(id INTEGER PRIMARY KEY CHECK(id=1), snapshot BLOB NOT NULL);").map_err(|_|Error::Journal)?;
        Ok(Self {
            backend,
            db,
            _lock: lock,
        })
    }
    pub fn apply(&self, port: u16) -> Result<(), Error> {
        let original = self.backend.read()?;
        let applied = Settings::local(port);
        let data = Zeroizing::new(json!([1, original.value(), applied.value()]).to_string());
        let sealed = protect(data.as_bytes(), true).map_err(|_| Error::Journal)?;
        // SQLite autocommit with synchronous FULL must finish before the first write.
        self.db
            .execute("INSERT INTO recovery VALUES(1,?)", [sealed])
            .map_err(|_| Error::Journal)?;
        if self.backend.read()? != original {
            self.clear()?;
            return Err(Error::Proxy);
        }
        self.backend.write(&original, &applied)?;
        self.verify(port)
    }
    pub fn verify(&self, port: u16) -> Result<(), Error> {
        if self.backend.read()? != Settings::local(port) {
            return Err(Error::Proxy);
        }
        Ok(())
    }
    fn clear(&self) -> Result<(), Error> {
        self.db
            .execute("DELETE FROM recovery WHERE id=1", [])
            .map_err(|_| Error::Journal)?;
        Ok(())
    }
    pub fn recover(&self) -> Result<bool, Error> {
        let blob: Option<Vec<u8>> = self
            .db
            .query_row("SELECT snapshot FROM recovery WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|_| Error::Journal)?;
        let Some(blob) = blob else { return Ok(false) };
        let data = Zeroizing::new(protect(&blob, false).map_err(|_| Error::Journal)?);
        let v: Value = serde_json::from_slice(&data).map_err(|_| Error::Journal)?;
        if v[0] != 1 {
            return Err(Error::Journal);
        }
        let original = Settings::parse(&v[1]).ok_or(Error::Journal)?;
        let applied = Settings::parse(&v[2]).ok_or(Error::Journal)?;
        let current = self.backend.read()?;
        let mut next = current.clone();
        if current.server == applied.server {
            next.server = original.server
        }
        if current.bypass == applied.bypass {
            next.bypass = original.bypass
        }
        if current.flags == applied.flags {
            next.flags = original.flags
        }
        self.backend.write(&current, &next)?;
        if self.backend.read()? != next {
            return Err(Error::Journal);
        }
        self.clear()?;
        Ok(true)
    }
}

// Called only after the ignored guest test has verified the Hyper-V machine name.
#[cfg(test)]
pub(crate) fn guest_proxy_matrix() {
    use std::net::TcpListener;
    // Keep an outer recovery journal for the original Windows settings while
    // the inner lease treats a synthetic loopback proxy as the existing one.
    let outer = Lease::open().unwrap();
    let socket = || TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let listeners = [socket(), socket(), socket()];
    let [prior, ours, external] = listeners.each_ref().map(|s| s.local_addr().unwrap().port());
    let dir = std::env::temp_dir().join(format!("happrs-matrix-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let inner = Lease::acquire(&dir, Windows).unwrap();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        outer.apply(prior).unwrap();
        inner.apply(ours).unwrap();
        assert!(inner.recover().unwrap());
        outer.verify(prior).unwrap();
        inner.apply(ours).unwrap();
        Windows
            .write(&Settings::local(ours), &Settings::local(external))
            .unwrap();
        assert_eq!(inner.verify(ours), Err(Error::Proxy));
        assert!(inner.recover().unwrap());
        assert!(!inner.recover().unwrap());
        inner.verify(external).unwrap();
    }));
    // Undo only the test's own writes, including on an assertion failure.
    let current = Windows.read().unwrap();
    if current == Settings::local(external) || current == Settings::local(ours) {
        Windows.write(&current, &Settings::local(prior)).unwrap();
    }
    outer.recover().unwrap();
    drop(inner);
    for name in ["proxy.lock", "proxy.db"] {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
    if let Err(payload) = run {
        std::panic::resume_unwind(payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    #[derive(Clone)]
    struct Fake(Rc<RefCell<Settings>>, Rc<Cell<bool>>);
    impl Backend for Fake {
        fn read(&self) -> Result<Settings, Error> {
            Ok(self.0.borrow().clone())
        }
        fn write(&self, _: &Settings, v: &Settings) -> Result<(), Error> {
            *self.0.borrow_mut() = v.clone();
            if self.1.get() {
                return Err(Error::Proxy);
            }
            Ok(())
        }
    }
    #[test]
    fn crash_retry_and_external_edits() {
        let dir = std::env::temp_dir().join(format!(
            "happrs-journal-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let initial = Settings {
            flags: 9,
            server: "previous".into(),
            bypass: String::new(),
        };
        let fake = Fake(
            Rc::new(RefCell::new(initial.clone())),
            Rc::new(Cell::new(false)),
        );
        let acquire = || Lease::acquire(&dir, fake.clone()).unwrap();
        {
            let lease = acquire();
            assert!(matches!(
                Lease::acquire(&dir, fake.clone()),
                Err(Error::Busy)
            ));
            assert!(!lease.recover().unwrap());
            lease.apply(10809).unwrap();
            assert!(lease.apply(1234).is_err());
            assert!(fake.read().unwrap() == Settings::local(10809));
        }
        let lease = acquire();
        fake.1.set(true);
        assert!(lease.recover().is_err());
        fake.1.set(false);
        assert!(lease.recover().unwrap());
        assert!(fake.read().unwrap() == initial);
        lease.apply(10809).unwrap();
        fake.0.borrow_mut().server = "other".into();
        assert_eq!(lease.verify(10809), Err(Error::Proxy));
        assert!(lease.recover().unwrap());
        assert_eq!(fake.0.borrow().server, "other");
        assert_eq!(fake.0.borrow().flags, 9);
        assert!(fake.0.borrow().bypass.is_empty());
        assert!(!lease.recover().unwrap());
        drop(lease);
        for file in ["proxy.lock", "proxy.db"] {
            std::fs::remove_file(dir.join(file)).unwrap()
        }
        std::fs::remove_dir(dir).unwrap();
    }
}

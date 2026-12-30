//! Portable updates run only after the UI exits and the final catalog save succeeds.
mod package;
#[cfg(test)]
mod tests;

use crate::platform;
use happrs::{diagnostics::Failure, storage::SCHEMA, update::github::Offer};
use rusqlite::Connection;
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub struct Request {
    pub offer: Box<Offer>,
    pub dir: PathBuf,
}

pub fn guard() -> Result<File, Failure> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(platform::data_dir()?.join("install.lock"))
        .map_err(|_| Failure::Storage)?;
    file.try_lock_shared().map_err(|_| Failure::Update)?;
    Ok(file)
}

impl Request {
    pub fn apply(self, db: &Connection, lock: File) -> Result<(), Failure> {
        lock.unlock().map_err(|_| Failure::Update)?;
        lock.try_lock().map_err(|_| Failure::Update)?;
        #[cfg(windows)]
        let _lease = platform::proxy::Lease::open().map_err(|_| Failure::Update)?;
        let exe = std::env::current_exe().map_err(|_| Failure::Update)?;
        if exe.file_name().is_none_or(|name| name != "happrs.exe")
            || self.offer.database_schema() != SCHEMA
        {
            return Err(Failure::Update);
        }
        let zip = self
            .offer
            .open_download(&self.dir)
            .map_err(|_| Failure::Update)?;
        install(
            zip,
            exe.parent().ok_or(Failure::Update)?,
            db,
            &platform::data_dir()?,
        )
    }
}

fn snapshot(db: &Connection, data: &Path) -> rusqlite::Result<()> {
    let root = data.join("Backups");
    fs::create_dir_all(&root).map_err(|_| rusqlite::Error::InvalidPath(root.clone()))?;
    let backup = tempfile::Builder::new()
        .prefix("before-update-")
        .tempdir_in(&root)
        .map_err(|_| rusqlite::Error::InvalidPath(root))?;
    let path = backup.path().join("catalog.db");
    db.execute(
        "VACUUM INTO ?1",
        [path
            .to_str()
            .ok_or_else(|| rusqlite::Error::InvalidPath(path.clone()))?],
    )?;
    {
        let copy = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let schema: i64 = copy.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let check: String = copy.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
        if schema != SCHEMA || check != "ok" {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    let _ = backup.keep();
    Ok(())
}

fn install(zip: File, app: &Path, db: &Connection, data: &Path) -> Result<(), Failure> {
    let stage = tempfile::Builder::new()
        .prefix(".happrs-stage-")
        .tempdir_in(app)
        .map_err(|_| Failure::Update)?;
    let readers = package::extract(zip, stage.path()).map_err(|_| Failure::Update)?;
    for item in package::FILES {
        if !fs::symlink_metadata(app.join(item)).is_ok_and(|m| m.is_file()) {
            return Err(Failure::Update);
        }
    }
    snapshot(db, data).map_err(|_| Failure::Update)?;
    let backup = tempfile::Builder::new()
        .prefix(".happrs-backup-")
        .tempdir_in(app)
        .map_err(|_| Failure::Update)?;
    // Never auto-delete the old program, even after an interrupted rollback.
    replace(app, stage.path(), &backup.keep(), readers)
}

fn replace(app: &Path, stage: &Path, backup: &Path, readers: Vec<File>) -> Result<(), Failure> {
    let mut moved = Vec::new();
    let result: io::Result<()> = (|| {
        for name in package::FILES {
            let target = app.join(name);
            let old = backup.join(name);
            fs::rename(&target, &old)?;
            moved.push((old, target.clone()));
            fs::rename(stage.join(name), target)?;
        }
        Ok(())
    })();
    // On Windows an open destination can prevent restoring the previous file.
    drop(readers);
    if result.is_err() {
        let mut failure = Failure::Update;
        for (old, target) in moved.into_iter().rev() {
            if fs::rename(old, target).is_err() {
                failure = Failure::Restore;
            }
        }
        return Err(failure);
    }
    Ok(())
}

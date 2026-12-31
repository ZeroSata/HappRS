//! Portable updates run only after the UI exits and the final catalog save succeeds.
#[cfg(any(windows, test))]
mod package;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{dispatch, trial_database};
#[cfg(test)]
mod tests;

use crate::platform;
#[cfg(any(windows, test))]
use happrs::storage::SCHEMA;
use happrs::{diagnostics::Failure, update::github::Offer};
#[cfg(any(windows, test))]
use rusqlite::Connection;
#[cfg(any(windows, test))]
use std::{fs, io, path::Path};
use std::{fs::File, path::PathBuf};

pub struct Request {
    pub offer: Box<Offer>,
    pub dir: PathBuf,
}

pub fn guard() -> Result<File, Failure> {
    let file = lock_file()?;
    file.try_lock_shared().map_err(|_| Failure::Update)?;
    Ok(file)
}

fn lock_file() -> Result<File, Failure> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(platform::data_dir()?.join("install.lock"))
        .map_err(|_| Failure::Storage)
}

impl Request {
    pub fn apply(self, lock: File) -> Result<(), Failure> {
        #[cfg(windows)]
        return windows::spawn_update(self, lock);
        #[cfg(not(windows))]
        {
            drop((self, lock));
            Err(Failure::Update)
        }
    }
}

#[cfg(any(windows, test))]
const PENDING: &str = ".happrs-update";
#[cfg(any(windows, test))]
const SWAPPING: &str = "swapping";

#[cfg(any(windows, test))]
fn snapshot(db: &Connection, data: &Path) -> rusqlite::Result<PathBuf> {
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
        let copy = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let schema: i64 = copy.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let check: String = copy.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
        if schema != SCHEMA || check != "ok" {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    let _ = backup.keep();
    Ok(path)
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Installed,
    RolledBack,
}

#[cfg(any(windows, test))]
fn install(
    zip: File,
    app: &Path,
    db: &Connection,
    data: &Path,
    first_launch: impl FnOnce(&Path, &Path) -> Result<(), Failure>,
) -> Result<Outcome, Failure> {
    // Validate before creating a snapshot. Keep the verified readers through the swap.
    let staging = tempfile::tempdir_in(app).map_err(|_| Failure::Update)?;
    let stage = staging.path().join("new");
    fs::create_dir(&stage).map_err(|_| Failure::Update)?;
    let readers = package::extract(zip, &stage).map_err(|_| Failure::Update)?;
    let snapshot = snapshot(db, data).map_err(|_| Failure::Update)?;
    let trial = tempfile::Builder::new()
        .prefix(".happrs-trial-")
        .tempdir_in(data)
        .map_err(|_| Failure::Update)?;
    copy_regular(&snapshot, &trial.path().join("trial.db")).map_err(|_| Failure::Update)?;
    let journal = tempfile::tempdir_in(app).map_err(|_| Failure::Update)?;
    let old = journal.path().join("old");
    fs::create_dir(&old).map_err(|_| Failure::Update)?;
    for item in package::FILES {
        copy_regular(&app.join(item), &old.join(item)).map_err(|_| Failure::Update)?;
    }
    let pending = app.join(PENDING);
    publish(journal.path(), &pending, false).map_err(|_| Failure::Update)?;
    let result = first_launch(&stage, trial.path())
        .and_then(|()| {
            File::create_new(staging.path().join(SWAPPING))
                .and_then(|file| file.sync_all())
                .and_then(|()| {
                    publish(
                        &staging.path().join(SWAPPING),
                        &pending.join(SWAPPING),
                        false,
                    )
                })
                .map_err(|_| Failure::Update)?;
            replace(app, &stage, readers)
        })
        .and_then(|()| archive(app));
    if let Err(failure) = result {
        if matches!(failure, Failure::Restore) {
            return Err(failure);
        }
        restore(app)?;
        return Ok(Outcome::RolledBack);
    }
    Ok(Outcome::Installed)
}

#[cfg(any(windows, test))]
fn copy_regular(src: &Path, dst: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(src)?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::copy(src, dst)?;
    File::options().write(true).open(dst)?.sync_all()
}

#[cfg(any(windows, test))]
fn replace(app: &Path, stage: &Path, _readers: Vec<File>) -> Result<(), Failure> {
    for name in package::FILES {
        publish(&stage.join(name), &app.join(name), true).map_err(|_| Failure::Update)?;
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn restore(app: &Path) -> Result<(), Failure> {
    let pending = app.join(PENDING);
    if !pending
        .join(SWAPPING)
        .try_exists()
        .map_err(|_| Failure::Restore)?
    {
        return archive(app).map_err(|_| Failure::Restore);
    }
    let old = pending.join("old");
    if !old.is_dir() {
        return Err(Failure::Restore);
    }
    // A rename also records progress. A repeated recovery skips files already restored.
    for name in package::FILES {
        let saved = old.join(name);
        if saved.try_exists().map_err(|_| Failure::Restore)? {
            publish(&saved, &app.join(name), true).map_err(|_| Failure::Restore)?;
        }
    }
    archive(app).map_err(|_| Failure::Restore)
}

#[cfg(any(windows, test))]
fn archive(app: &Path) -> Result<(), Failure> {
    let pending = app.join(PENDING);
    let backup = tempfile::Builder::new()
        .prefix(".happrs-backup-")
        .tempdir_in(app)
        .map_err(|_| Failure::Update)?;
    publish(&pending, &backup.path().join("transaction"), false).map_err(|_| Failure::Update)?;
    let _ = backup.keep();
    Ok(())
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    windows::move_file(from, to, replace)
}

#[cfg(all(test, not(windows)))]
fn publish(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    if !replace && to.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

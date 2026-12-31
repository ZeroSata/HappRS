use super::*;
use happrs::update::Release;
use process_wrap::std::CommandWrap;
use std::{
    env,
    ffi::{OsStr, OsString},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const EXE: &str = "happrs.exe";
const HELPER: &str = ".happrs-update-helper.exe";
const APPLY: &str = "--apply-happrs-update";
const RESTORE: &str = "--restore-happrs-update";
const TRIAL: &str = "--trial-happrs-update";

pub(super) fn spawn_update(request: Request, lock: File) -> Result<(), Failure> {
    lock.unlock().map_err(|_| Failure::Update)?;
    lock.try_lock().map_err(|_| Failure::Update)?;
    let exe = env::current_exe().map_err(|_| Failure::Update)?;
    let helper = exe.with_file_name(HELPER);
    if exe.file_name() != Some(OsStr::new(EXE))
        || exe
            .with_file_name(PENDING)
            .try_exists()
            .map_err(|_| Failure::Update)?
        || request.offer.database_schema() != SCHEMA
    {
        return Err(Failure::Update);
    }
    let stage =
        tempfile::tempdir_in(exe.parent().ok_or(Failure::Update)?).map_err(|_| Failure::Update)?;
    let copy = stage.path().join(HELPER);
    copy_regular(&exe, &copy).map_err(|_| Failure::Update)?;
    publish(&copy, &helper, true).map_err(|_| Failure::Update)?;
    Command::new(helper)
        .arg(APPLY)
        .arg(request.dir)
        .arg(request.offer.manifest_digest())
        .spawn()
        .map_err(|_| Failure::Update)?;
    Ok(())
}

pub fn dispatch() -> Result<bool, Failure> {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let exe = env::current_exe().map_err(|_| Failure::Update)?;
    let app = exe.parent().ok_or(Failure::Update)?;
    if exe.file_name() == Some(OsStr::new(HELPER)) {
        return match args.as_slice() {
            [mode, dir, digest] if mode == APPLY => {
                supervise(
                    app,
                    Some((Path::new(dir), digest.to_str().ok_or(Failure::Mode)?)),
                )?;
                Ok(true)
            }
            [mode] if mode == RESTORE => {
                supervise(app, None)?;
                Ok(true)
            }
            _ => Err(Failure::Mode),
        };
    }
    if exe.file_name() == Some(OsStr::new(EXE))
        && args.first().is_none_or(|a| a != TRIAL)
        && app
            .join(PENDING)
            .try_exists()
            .map_err(|_| Failure::Restore)?
    {
        Command::new(app.join(HELPER))
            .arg(RESTORE)
            .spawn()
            .map_err(|_| Failure::Restore)?;
        return Ok(true);
    }
    Ok(false)
}

fn supervise(app: &Path, update: Option<(&Path, &str)>) -> Result<(), Failure> {
    let lock = lock_file()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while lock.try_lock().is_err() {
        if Instant::now() >= deadline {
            return Err(Failure::Update);
        }
        thread::sleep(Duration::from_millis(100));
    }
    let pending = app.join(PENDING);
    let restored = if pending.try_exists().map_err(|_| Failure::Restore)? {
        restore(app)?;
        true
    } else if let Some((dir, digest)) = update {
        apply(app, dir, digest)? == Outcome::RolledBack
    } else {
        return Ok(());
    };
    drop(lock);
    #[cfg(feature = "portable")]
    if restored {
        platform::rolled_back();
    }
    #[cfg(not(feature = "portable"))]
    let _ = restored;
    Command::new(app.join(EXE))
        .spawn()
        .map_err(|_| Failure::Window)?;
    Ok(())
}

fn apply(app: &Path, dir: &Path, digest: &str) -> Result<Outcome, Failure> {
    let _lease = platform::proxy::Lease::open().map_err(|_| Failure::Update)?;
    let release = Release::from_selected(dir, digest).map_err(|_| Failure::Update)?;
    release
        .require_update(&format!("v{}", release.version()), 0)
        .map_err(|_| Failure::Update)?;
    if release.database_schema() != SCHEMA {
        return Err(Failure::Update);
    }
    let zip = release.open_package(dir).map_err(|_| Failure::Update)?;
    let db = Connection::open_with_flags(
        platform::database(false)?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| Failure::Storage)?;
    install(zip, app, &db, &platform::data_dir()?, |stage, trial| {
        first_launch(stage, trial, release.version(), release.release_id())
    })
}

pub(super) fn first_launch(
    app: &Path,
    trial: &Path,
    version: &str,
    id: u64,
) -> Result<(), Failure> {
    let mut command = CommandWrap::with_new(app.join(EXE), |cmd| {
        cmd.arg(TRIAL)
            .arg(version)
            .arg(id.to_string())
            .arg(trial)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    });
    happrs::engine::isolated(&mut command);
    let mut child = command.spawn().map_err(|_| Failure::UpdateTrial)?;
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() && trial.join("ready").is_file() {
                    Ok(())
                } else {
                    Err(Failure::UpdateTrial)
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            _ => {
                // A failed termination must leave the journal for a later startup.
                if child.kill().is_err() && !child.try_wait().is_ok_and(|s| s.is_some()) {
                    return Err(Failure::Restore);
                }
                child.wait().map_err(|_| Failure::Restore)?;
                return Err(Failure::UpdateTrial);
            }
        }
    }
}

pub fn trial_database() -> Result<Option<PathBuf>, Failure> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_none_or(|a| a != TRIAL) {
        return Ok(None);
    }
    let [_, version, id, trial] = args.as_slice() else {
        return Err(Failure::Mode);
    };
    let release_id = happrs::update::current_release_id().map_err(|_| Failure::Update)?;
    let exe = env::current_exe().map_err(|_| Failure::Update)?;
    let staging = exe.parent().ok_or(Failure::Mode)?;
    let app = staging
        .parent()
        .and_then(Path::parent)
        .ok_or(Failure::Mode)?;
    let trial = Path::new(trial).canonicalize().map_err(|_| Failure::Mode)?;
    let data = platform::data_dir()?
        .canonicalize()
        .map_err(|_| Failure::Storage)?;
    let path = trial.join("trial.db");
    if !cfg!(feature = "portable")
        || exe.file_name() != Some(OsStr::new(EXE))
        || staging.file_name() != Some(OsStr::new("new"))
        || !app.join(PENDING).is_dir()
        || trial.parent() != Some(data.as_path())
        || !trial
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|s| s.starts_with(".happrs-trial-"))
        || version != env!("CARGO_PKG_VERSION")
        || id != release_id.to_string().as_str()
        || !path.is_file()
        || crate::xray::integrity::inspect().iter().any(Result::is_err)
    {
        return Err(Failure::Update);
    }
    Ok(Some(path))
}

#[allow(unsafe_code)]
pub(super) fn move_file(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use ::windows::{
        Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        },
        core::PCWSTR,
    };
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let from = wide(from);
    let to = wide(to);
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    // Both paths are null-terminated and live through the synchronous call.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), flags) } {
            Ok(()) => return Ok(()),
            Err(error) => {
                let code = error.code().0 & 0xffff;
                if !matches!(code, 5 | 32 | 33) || Instant::now() >= deadline {
                    return Err(io::Error::from_raw_os_error(code));
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

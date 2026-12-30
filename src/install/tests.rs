use super::*;
use package::FILES;
use sha2::{Digest, Sha256};
use std::io::{Seek, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

fn archive(readme: &str, corrupt: bool) -> File {
    let mut zip = ZipWriter::new(tempfile::tempfile().unwrap());
    let mut sums = String::new();
    let mut pe = vec![0; 64];
    pe[..2].copy_from_slice(b"MZ");
    pe[60] = 64;
    pe.extend(b"PE\0\0\x64\x86");
    for name in FILES.into_iter().filter(|n| *n != "SHA256SUMS.txt") {
        let name = if name == "README.txt" { readme } else { name };
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&pe).unwrap();
        sums.push_str(&format!("{:X}  {name}\r\n", Sha256::digest(&pe)));
    }
    zip.start_file("SHA256SUMS.txt", SimpleFileOptions::default())
        .unwrap();
    if corrupt {
        sums.replace_range(..1, "X");
    }
    zip.write_all(sums.as_bytes()).unwrap();
    let mut file = zip.finish().unwrap();
    file.rewind().unwrap();
    file
}

fn existing(app: &Path) {
    for name in FILES {
        fs::write(app.join(name), b"previous").unwrap();
    }
}

#[test]
fn rejects_unexpected_paths_checksums_and_incompatible_catalog_before_swap() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path();
    existing(app);
    let db = Connection::open_in_memory().unwrap();
    for zip in [
        archive("../catalog.db", false),
        archive("catalog.db", false),
        archive("README.txt", true),
    ] {
        assert!(install(zip, app, &db, app).is_err());
        assert!(!app.join("Backups").exists());
    }
    assert!(install(archive("README.txt", false), app, &db, app).is_err());
    assert!(!app.join("catalog.db").exists());
    for name in FILES {
        assert_eq!(fs::read(app.join(name)).unwrap(), b"previous");
    }
}

#[test]
fn failed_move_restores_every_previous_file() {
    let app = tempfile::tempdir().unwrap();
    let stage = tempfile::tempdir_in(&app).unwrap();
    let backup = tempfile::tempdir_in(&app).unwrap();
    existing(app.path());
    let readers = package::extract(archive("README.txt", false), stage.path()).unwrap();
    fs::rename(
        stage.path().join("happrs.exe"),
        stage.path().join("missing"),
    )
    .unwrap();
    assert!(matches!(
        replace(app.path(), stage.path(), backup.path(), readers),
        Err(Failure::Update)
    ));
    for name in FILES {
        assert_eq!(fs::read(app.path().join(name)).unwrap(), b"previous");
    }
}

#[cfg(windows)]
#[test]
fn running_portable_preserves_protected_catalog() {
    use crate::{
        maintenance::tests::{protected, seed},
        schedule::Schedule,
    };
    use happrs::{
        routing::{Action, Editor},
        storage,
    };
    use std::{env, process::Command};

    let exe = env::current_exe().unwrap();
    if exe.file_name().unwrap() != "happrs.exe" {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path();
        existing(app);
        let child = app.join("happrs.exe");
        fs::copy(exe, &child).unwrap();
        assert!(
            Command::new(&child)
                .args([
                    "--exact",
                    "install::tests::running_portable_preserves_protected_catalog"
                ])
                .env("LOCALAPPDATA", app)
                .status()
                .unwrap()
                .success()
        );
        assert!(app.join("passed").exists());
        return;
    }
    let app = exe.parent().unwrap();
    assert!(app.starts_with(env::temp_dir()));
    assert_eq!(env::var_os("LOCALAPPDATA").unwrap(), app);
    assert!(!app.join("HappRS").exists());
    let data = platform::data_dir().unwrap();
    let file = platform::database(false).unwrap();
    let (mut db, mut state) = seed(Connection::open(&file).unwrap(), platform::protect);
    let saved = protected(&db);
    let id = state.groups[0].id;
    state.groups[0].folded = false;
    storage::save(&mut db, &state).unwrap();
    let lock = guard().unwrap();
    let other = guard().unwrap();
    lock.unlock().unwrap();
    assert!(lock.try_lock().is_err());
    drop(other);
    lock.try_lock().unwrap();
    assert!(guard().is_err());
    fs::write(app.join("custom.txt"), b"keep").unwrap();
    let zip = env::var_os("HAPPRS_TEST_PORTABLE_ZIP")
        .map(|p| File::open(p).unwrap())
        .unwrap_or_else(|| archive("README.txt", false));
    install(zip, app, &db, &data).unwrap();
    drop(db);
    assert_eq!(fs::read(app.join("custom.txt")).unwrap(), b"keep");
    assert_ne!(fs::read(app.join("README.txt")).unwrap(), b"previous");
    let backup = fs::read_dir(data.join("Backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for path in [file, backup.join("catalog.db")] {
        let mut db = Connection::open(path).unwrap();
        let after = storage::load_with(&mut db, false, platform::protect).unwrap();
        assert_eq!(protected(&db), saved);
        assert_eq!(after.selected, state.selected);
        assert_eq!(after.groups[0].nodes[0].id, after.selected.unwrap());
        assert!(after.expanded && after.groups[0].pinned && !after.groups[0].folded);
        let schedule = Schedule::load(&db).unwrap();
        assert!(schedule.auto_connect && schedule.policy(id).open);
        let profiles = Editor::open(&db, id, platform::protect).unwrap().profiles;
        assert_eq!(profiles.active, Some(0));
        assert!(profiles.items[0].fallback == Action::Block);
    }
    fs::write(app.join("passed"), []).unwrap();
}

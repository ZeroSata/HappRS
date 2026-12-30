//! Catalog maintenance. Never unlink the open catalog or the recovery journal.
use happrs::domain::Catalog;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reset {
    Settings,
    Data,
}

pub struct Request {
    reset: Reset,
    selected: Option<i64>,
    revisions: Vec<(i64, i64)>,
    startup: bool,
}

const STORAGE: &str = "Сброс отменён. Проверьте доступ к каталогу и повторите попытку.";

impl Request {
    pub fn new(reset: Reset, data: &Catalog, startup: bool) -> Self {
        let mut revisions: Vec<_> = data.groups.iter().map(|g| (g.id, g.revision)).collect();
        revisions.sort_unstable();
        Self {
            reset,
            selected: data.selected,
            revisions,
            startup,
        }
    }

    pub fn run(self) -> Result<(), &'static str> {
        #[cfg(windows)]
        let _lease = crate::platform::proxy::Lease::open()
            .map_err(|_| "Проверьте, что другие экземпляры HappRS отключены и журнал восстановления доступен.")?;
        let path = crate::platform::database(false).map_err(|_| STORAGE)?;
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| STORAGE)?;
        #[cfg(windows)]
        let startup = crate::platform::desktop::set_startup;
        #[cfg(not(windows))]
        let startup = |_| Ok(());
        self.apply(&mut db, startup)
    }

    fn apply(
        &self,
        db: &mut Connection,
        mut startup: impl FnMut(bool) -> std::io::Result<()>,
    ) -> Result<(), &'static str> {
        if self.reset == Reset::Data {
            db.pragma_update(None, "secure_delete", true)
                .map_err(|_| STORAGE)?;
        }
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| STORAGE)?;
        let current = tx
            .prepare("SELECT id,revision FROM sources ORDER BY id")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<(i64, i64)>>>()
            })
            .map_err(|_| STORAGE)?;
        if current != self.revisions {
            return Err("Каталог изменился. Откройте HappRS заново и проверьте список групп.");
        }
        tx.execute_batch("DELETE FROM refresh_policy; DELETE FROM launch_policy;")
            .map_err(|_| STORAGE)?;
        let selected = if self.reset == Reset::Data {
            None
        } else {
            self.selected
        };
        if tx
            .execute(
                "UPDATE preferences SET expanded=0,selected=? WHERE id=1",
                [selected],
            )
            .map_err(|_| STORAGE)?
            != 1
        {
            return Err(STORAGE);
        }
        if self.reset == Reset::Data {
            // Keep the monotonic ID counter so old references can never select a new node.
            tx.execute_batch(
                "DELETE FROM route_sets; DELETE FROM secrets;
                DELETE FROM nodes; DELETE FROM sources;",
            )
            .map_err(|_| STORAGE)?;
        }
        if self.startup {
            startup(false)
                .map_err(|_| "Не удалось отключить автозапуск. Изменения каталога отменены.")?;
        }
        if tx.commit().is_err() {
            if self.startup && startup(true).is_err() {
                return Err(
                    "Каталог не изменён. Не удалось вернуть автозапуск, проверьте его вручную.",
                );
            }
            return Err(STORAGE);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::schedule::Schedule;
    use happrs::{
        routing::{Action, Editor, Profile},
        storage, subscriptions,
    };

    fn protect(data: &[u8], _: bool) -> Result<Vec<u8>, String> {
        Ok(data.iter().map(|b| b ^ 0x55).collect())
    }

    fn fixture() -> (Connection, Catalog) {
        seed(Connection::open_in_memory().unwrap(), protect)
    }

    pub(crate) fn seed(
        mut db: Connection,
        protect: fn(&[u8], bool) -> Result<Vec<u8>, String>,
    ) -> (Connection, Catalog) {
        db.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        storage::load(&mut db, false).unwrap();
        let mut schedule = Schedule::load(&db).unwrap();
        let mut data = subscriptions::update(
            &mut db,
            subscriptions::Request::Add {
                name: "Synthetic".into(),
                input: "https://example.invalid/list".into(),
                remote: true,
            },
            &std::sync::atomic::AtomicBool::new(false),
            protect,
            |_| Ok(("socks://example.invalid:8000".into(), Default::default())),
        )
        .unwrap();
        let g = &mut data.groups[0];
        let id = g.id;
        g.pinned = true;
        g.folded = true;
        data.selected = Some(g.nodes[0].id);
        data.expanded = true;
        storage::save(&mut db, &data).unwrap();
        schedule.auto_connect = true;
        schedule.groups.entry(id).or_default().open = true;
        schedule.save(&db).unwrap();
        let mut editor = Editor::open(&db, id, protect).unwrap();
        editor.profiles.items.push(Profile {
            name: "A".into(),
            fallback: Action::Block,
            rules: vec![],
        });
        editor.profiles.active = Some(0);
        editor.profiles.assets = Some(["a".repeat(64), "b".repeat(64)]);
        editor.save(&mut db, protect).unwrap();
        (db, data)
    }

    #[test]
    #[cfg(windows)]
    fn isolated_windows_catalog() {
        use crate::platform;
        use std::{env, fs};
        const CHILD: &str = "HAPPRS_RESET_TEST";
        if let Some(root) = env::var_os(CHILD) {
            let root = std::path::PathBuf::from(root);
            assert!(root.starts_with(env::temp_dir()));
            assert_eq!(env::var_os("LOCALAPPDATA").unwrap(), root);
            let file = root.join("HappRS/catalog.db");
            assert!(!root.join("HappRS").exists());
            assert_eq!(platform::database(false).unwrap(), file);
            let (db, data) = seed(Connection::open(&file).unwrap(), platform::protect);
            let before = protected(&db);
            let held = platform::proxy::Lease::open().unwrap();
            assert!(Request::new(Reset::Data, &data, false).run().is_err());
            drop(held);
            Request::new(Reset::Settings, &data, false).run().unwrap();
            assert_eq!(protected(&db), before);
            drop(db);
            let mut db = Connection::open(&file).unwrap();
            let data = storage::load_with(&mut db, false, platform::protect).unwrap();
            assert!(data.selected.is_some() && !data.expanded);
            assert_eq!(
                Editor::open(&db, data.groups[0].id, platform::protect)
                    .unwrap()
                    .profiles
                    .active,
                Some(0)
            );
            Request::new(Reset::Data, &data, false).run().unwrap();
            drop(db);
            let mut db = Connection::open(&file).unwrap();
            assert!(
                storage::load_with(&mut db, false, platform::protect)
                    .unwrap()
                    .groups
                    .is_empty()
            );
            drop(db);
            assert!(file.with_file_name("proxy.db").exists());
            fs::write(root.join("passed"), []).unwrap();
            return;
        }
        // Only the child sees the disposable LOCALAPPDATA, even under parallel cargo test.
        let root = env::temp_dir().join(format!(
            "happrs-reset-{}-{}",
            std::process::id(),
            crate::schedule::now()
        ));
        fs::create_dir(&root).unwrap();
        let status = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", "maintenance::tests::isolated_windows_catalog"])
            .env(CHILD, &root)
            .env("LOCALAPPDATA", &root)
            .status()
            .unwrap();
        assert!(status.success() && root.join("passed").exists());
        for name in [
            "passed",
            "HappRS/catalog.db",
            "HappRS/proxy.db",
            "HappRS/proxy.lock",
        ] {
            fs::remove_file(root.join(name)).unwrap();
        }
        fs::remove_dir(root.join("HappRS")).unwrap();
        fs::remove_dir(root).unwrap();
    }

    pub(crate) fn protected(db: &Connection) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        db.query_row(
            "SELECT s.provider,k.payload,r.payload FROM sources s
             JOIN secrets k ON s.id=k.source JOIN route_sets r ON s.id=r.source",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn settings_preserve_catalog_profiles_and_selection_after_reload() {
        let (mut db, data) = fixture();
        let before = protected(&db);
        let mut calls = Vec::new();
        Request::new(Reset::Settings, &data, true)
            .apply(&mut db, |on| {
                calls.push(on);
                Ok(())
            })
            .unwrap();
        assert_eq!(calls, [false]);
        let after = storage::load_with(&mut db, false, protect).unwrap();
        assert!(!after.expanded && after.groups[0].pinned && after.groups[0].folded);
        assert_eq!(after.selected, data.selected);
        assert_eq!(protected(&db), before);
        let schedule = Schedule::load(&db).unwrap();
        assert!(!schedule.auto_connect && schedule.groups.is_empty());
        assert_eq!(schedule.due(&after, i64::MAX), None);
    }

    #[test]
    fn wipe_removes_all_catalog_rows_but_never_recycles_ids() {
        let (mut db, data) = fixture();
        let next = |db: &Connection| {
            db.query_row("SELECT next FROM sequence", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let counter = next(&db);
        Request::new(Reset::Data, &data, false)
            .apply(&mut db, |_| panic!())
            .unwrap();
        let after = storage::load_with(&mut db, false, protect).unwrap();
        assert!(after.groups.is_empty() && after.selected.is_none() && !after.expanded);
        for table in [
            "sources",
            "nodes",
            "secrets",
            "route_sets",
            "refresh_policy",
            "launch_policy",
        ] {
            let count: i64 = db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        assert_eq!(next(&db), counter);
        storage::save(&mut db, &after).unwrap();
    }

    #[test]
    fn stale_request_and_startup_failure_roll_back_deletion() {
        let (mut db, data) = fixture();
        let before = protected(&db);
        let req = Request::new(Reset::Data, &data, true);
        assert!(
            req.apply(
                &mut db,
                |_| Err(std::io::ErrorKind::PermissionDenied.into())
            )
            .is_err()
        );
        assert_eq!(protected(&db), before);
        assert!(Schedule::load(&db).unwrap().auto_connect);
        assert!(
            storage::load_with(&mut db, false, protect)
                .unwrap()
                .expanded
        );
        db.execute("UPDATE sources SET revision=revision+1", [])
            .unwrap();
        assert!(req.apply(&mut db, |_| panic!()).is_err());
        assert_eq!(protected(&db), before);
    }

    #[test]
    fn failed_commit_restores_startup_and_data() {
        let (mut db, data) = fixture();
        let before = protected(&db);
        db.execute_batch("CREATE TABLE guard(source INTEGER REFERENCES sources(id) DEFERRABLE INITIALLY DEFERRED);
          INSERT INTO guard SELECT id FROM sources;").unwrap();
        let mut calls = Vec::new();
        assert!(
            Request::new(Reset::Data, &data, true)
                .apply(&mut db, |on| {
                    calls.push(on);
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(calls, [false, true]);
        assert_eq!(protected(&db), before);
    }
}

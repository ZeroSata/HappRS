pub(crate) mod provider;
use crate::domain::{Catalog, Group, Metadata, Node};
use rusqlite::{Connection, Result, params};

pub const SCHEMA: i64 = 5;

pub fn load(db: &mut Connection, demo: bool) -> Result<Catalog> {
    load_with(db, demo, |_, _| Err("no adapter".into()))
}
pub fn load_with(
    db: &mut Connection,
    demo: bool,
    protect: impl Fn(&[u8], bool) -> std::result::Result<Vec<u8>, String>,
) -> Result<Catalog> {
    let tx = db.transaction()?;
    let version = tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
    match version {
        0 => {
            tx.execute_batch("CREATE TABLE sources(id INTEGER PRIMARY KEY,name TEXT NOT NULL,pinned INTEGER NOT NULL DEFAULT 0,folded INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE nodes(id INTEGER PRIMARY KEY,source INTEGER NOT NULL REFERENCES sources(id),name TEXT NOT NULL,description TEXT NOT NULL,position INTEGER NOT NULL);
 CREATE INDEX by_source ON nodes(source,position);
 CREATE TABLE preferences(id INTEGER PRIMARY KEY CHECK(id=1),selected INTEGER REFERENCES nodes(id) ON DELETE SET NULL,expanded INTEGER NOT NULL);
 INSERT INTO preferences VALUES(1,NULL,0);
 PRAGMA user_version=1;")?;
            if demo {
                tx.execute_batch("INSERT INTO sources(id,name) VALUES(1,'Север'),(2,'Запад');
 INSERT INTO nodes VALUES(11,1,'Хельсинки','Демонстрация',1),(12,1,'Стокгольм (центр)','Демонстрация',2),(21,2,'Хельсинки','Демонстрация',1),(22,2,'Амстердам • очень длинное название для проверки масштаба','Демонстрация',2);")?;
            }
        }
        1..=SCHEMA => (),
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    if version < 2 {
        tx.execute_batch(
            "ALTER TABLE sources ADD COLUMN details TEXT;
ALTER TABLE sources ADD COLUMN remote INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sources ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
CREATE TABLE secrets(source INTEGER PRIMARY KEY REFERENCES sources(id),payload BLOB NOT NULL);
CREATE TABLE sequence(next INTEGER NOT NULL);
INSERT INTO sequence SELECT coalesce(max(id),0)+1 FROM nodes;
PRAGMA user_version=2;",
        )?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE sources ADD COLUMN updated INTEGER;
 ALTER TABLE sources ADD COLUMN used_bytes TEXT;
 ALTER TABLE sources ADD COLUMN quota TEXT;
 ALTER TABLE sources ADD COLUMN unlimited INTEGER NOT NULL DEFAULT 0;
 ALTER TABLE sources ADD COLUMN expires INTEGER;
 ALTER TABLE sources ADD COLUMN hours INTEGER;
 ALTER TABLE sources ADD COLUMN notice BLOB;
 UPDATE sources SET updated=unixepoch(substr(details,1,16)) WHERE details IS NOT NULL;
 PRAGMA user_version=3;",
        )?;
        let mut old = tx.prepare("SELECT id,details FROM sources WHERE details IS NOT NULL")?;
        for item in old.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, detail) = item?;
            if let Some((_, tail)) = detail.split_once("UTC  ")
                && let Some((quota, date)) = tail.split_once(" · срок (Unix) ")
                && let Some((used, total)) = quota.split_once(" / ")
            {
                let count = |v: &str| {
                    v.trim_end_matches(" Б")
                        .parse::<u64>()
                        .ok()
                        .map(|n| n.to_string())
                };
                tx.execute(
                    "UPDATE sources SET used_bytes=?,quota=?,unlimited=?,expires=? WHERE id=?",
                    params![
                        count(used),
                        count(total),
                        total == "∞",
                        date.parse::<i64>().ok(),
                        id
                    ],
                )?;
            }
        }
        if demo {
            tx.execute_batch("UPDATE nodes SET description='VLESS / TCP / REALITY' WHERE description='Демонстрация';
    INSERT OR IGNORE INTO nodes VALUES(23,2,'🇯🇵 Токио 🎮','VLESS / TCP / REALITY',3),(24,2,'[EU] Европа','VLESS / TCP / REALITY',4),(25,2,'FINANCE • резерв','VLESS / TCP / REALITY',5),(26,2,'🇩🇪 Франкфурт ⚡','VLESS / TCP / REALITY',6);")?;
        }
        if demo {
            tx.execute_batch("UPDATE sources SET updated=unixepoch(),used_bytes='1500000000',quota='10000000000',hours=6,expires=unixepoch('now','+30 days') WHERE id=1;
 UPDATE sources SET unlimited=1,used_bytes='830000000',updated=unixepoch() WHERE id=2;
 UPDATE sequence SET next=(SELECT max(id)+1 FROM nodes);")?;
        }
    }
    if version < 4 {
        tx.execute_batch(
            "ALTER TABLE sources ADD COLUMN provider BLOB;
            PRAGMA user_version=4;",
        )?;
    }
    if version < 5 {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS route_sets(
                source INTEGER PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,
                revision INTEGER NOT NULL, payload BLOB NOT NULL
            );
            PRAGMA user_version=5;",
        )?;
    }
    if demo {
        tx.execute(
            "UPDATE sources SET expires=updated+2592000 WHERE id=1 AND expires IS NULL",
            [],
        )?;
    }
    let catalog = read(&tx, demo, protect)?;
    tx.commit()?;
    Ok(catalog)
}

pub(crate) fn read(
    tx: &Connection,
    demo: bool,
    protect: impl Fn(&[u8], bool) -> std::result::Result<Vec<u8>, String>,
) -> Result<Catalog> {
    let (selected, expanded) = tx.query_row(
        "SELECT selected,expanded FROM preferences WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut catalog = Catalog {
        selected,
        expanded,
        ..Default::default()
    };
    {
        let mut groups = tx.prepare("SELECT id,name,pinned,folded,strftime('%d.%m.%Y %H:%M',updated,'unixepoch','localtime'),remote,used_bytes,quota,unlimited,expires,strftime('%d.%m.%Y',expires,'unixepoch','localtime'),hours,notice,revision,provider FROM sources")?;
        let mut nodes = tx
            .prepare("SELECT id,name,description FROM nodes WHERE source=? ORDER BY position,id")?;
        let mut rows = groups.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let provider: serde_json::Value = row
                .get::<_, Option<Vec<u8>>>(14)?
                .and_then(|blob| protect(&blob, false).ok())
                .and_then(|plain| serde_json::from_slice(&zeroize::Zeroizing::new(plain)).ok())
                .unwrap_or_default();
            let mut entries = nodes
                .query_map([id], |r| {
                    Ok(Node {
                        id: r.get(0)?,
                        region: if demo {
                            match r.get::<_, i64>(0)? {
                                11 | 21 => Some("FI".into()),
                                12 => Some("SE".into()),
                                22 => Some("NL".into()),
                                _ => None,
                            }
                        } else {
                            None
                        },
                        name: r.get(1)?,
                        description: r.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>>>()?;
            for (index, node) in entries.iter_mut().enumerate() {
                if node.name.is_empty() {
                    node.name = provider["names"][index]
                        .as_str()
                        .unwrap_or("Сервер")
                        .to_owned();
                }
            }
            let mut group = Group {
                revision: row.get(13)?,
                id,
                name: row.get(1)?,
                pinned: row.get(2)?,
                folded: row.get(3)?,
                nodes: entries,
                details: Metadata {
                    updated: row.get(4)?,
                    used: row
                        .get::<_, Option<String>>(6)?
                        .and_then(|v| v.parse().ok()),
                    limit: row
                        .get::<_, Option<String>>(7)?
                        .and_then(|v| v.parse().ok()),
                    unlimited: row.get(8)?,
                    expires: row.get(9)?,
                    date: row.get(10)?,
                    hours: row.get(11)?,
                    notice: if demo && id == 1 {
                        Some("Демо • Обновление каталога каждые 6 часов".into())
                    } else {
                        row.get::<_, Option<Vec<u8>>>(12)?
                            .and_then(|bytes| protect(&bytes, false).ok())
                            .and_then(|s| String::from_utf8(s).ok())
                    },
                    ..Default::default()
                },
                remote: row.get(5)?,
            };
            provider::restore(&provider, &mut group.details);
            if group.name.is_empty() {
                group.name = group.details.title.clone().unwrap_or_else(|| {
                    if group.remote {
                        "Подписка".into()
                    } else {
                        "Серверы".into()
                    }
                });
            }
            catalog.groups.push(group);
        }
    }
    catalog.sort();
    if catalog.selected_name().is_none() {
        catalog.selected = None;
    }
    Ok(catalog)
}

/// Resolve the ID and the associated protected record in one SQLite snapshot.
pub fn server_profile(
    db: &Connection,
    id: i64,
    unseal: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Option<zeroize::Zeroizing<String>> {
    use zeroize::Zeroizing;
    let (payload,index,count):(Vec<u8>,u32,u32)=db.query_row(
        "SELECT secrets.payload,
            (SELECT count(*) FROM nodes b WHERE b.source=n.source AND (b.position,b.id)<(n.position,n.id)),
            (SELECT count(*) FROM nodes b WHERE b.source=n.source)
         FROM nodes n JOIN secrets ON secrets.source=n.source WHERE n.id=?",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).ok()?;
    let plain = Zeroizing::new(unseal(&payload)?);
    let (_, body) = std::str::from_utf8(&plain).ok()?.split_once('\n')?;
    let mut records = body.lines().map(str::trim).filter(|s| !s.is_empty());
    if records.clone().count() != count as usize {
        return None;
    }
    Some(Zeroizing::new(records.nth(index as usize)?.to_owned()))
}

pub fn save(db: &mut Connection, catalog: &Catalog) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute(
        "UPDATE preferences SET selected=(SELECT id FROM nodes WHERE id=?),expanded=? WHERE id=1",
        params![catalog.selected, catalog.expanded],
    )?;
    {
        let mut update = tx.prepare("UPDATE sources SET pinned=?,folded=? WHERE id=?")?;
        for g in &catalog.groups {
            update.execute(params![g.pinned, g.folded, g.id])?;
        }
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_after_reorder() -> Result<()> {
        let file = std::env::temp_dir().join(format!(
            "happrs-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut db = Connection::open(&file)?;
            let mut c = load(&mut db, true)?;
            assert!(c.groups[0].details.date.is_some());
            assert_eq!(c.groups[0].matching("(центр)").len(), 1);
            assert_eq!(c.groups[1].matching("[eu]").len(), 1);
            c.selected = Some(21);
            c.groups[1].pinned = true;
            c.groups[1].folded = true;
            c.expanded = true;
            save(&mut db, &c)?;
            db.execute("UPDATE nodes SET position=-position", [])?;
        }
        let mut db = Connection::open(&file)?;
        let c = load(&mut db, true)?;
        assert!(c.expanded && c.groups[0].folded);
        assert_eq!(c.groups[0].nodes.last().unwrap().id, 21);
        assert_eq!(c.selected_name().as_deref(), Some("Запад · Хельсинки"));
        db.execute("DELETE FROM nodes WHERE id=21", [])?;
        assert_eq!(load(&mut db, true)?.selected, None);
        drop(db);
        std::fs::remove_file(file).unwrap();
        Ok(())
    }
    #[test]
    fn empty_and_future_schema() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        assert!(load(&mut db, false)?.groups.is_empty());
        db.execute_batch("PRAGMA user_version=6;")?;
        assert!(load(&mut db, false).is_err());
        Ok(())
    }
}

#[test]
fn migrate_v2_with_secrets() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE sources(id INTEGER PRIMARY KEY,name TEXT,pinned INTEGER,folded INTEGER,details TEXT,remote INTEGER,revision INTEGER);
 CREATE TABLE nodes(id INTEGER PRIMARY KEY, source INTEGER,name TEXT,description TEXT,position INTEGER);
 CREATE TABLE preferences(id INTEGER,selected INTEGER,expanded INTEGER);
 CREATE TABLE secrets(source INTEGER PRIMARY KEY,payload BLOB);
 INSERT INTO preferences VALUES(1,7,0);
 INSERT INTO sources VALUES(1,'Test',1,0,'2026-01-01 10:00 UTC  0 Б / ∞ · срок (Unix) 1790951622',1,2);
 INSERT INTO nodes VALUES(7,1,'Node','VLESS',0);
 INSERT INTO secrets VALUES(1,x'0123');
 PRAGMA user_version=2;")?;
    let c = load(&mut db, false)?;
    assert_eq!(c.selected, Some(7));
    let m = &c.groups[0].details;
    assert!(m.unlimited && m.date.is_some() && m.updated.is_some());
    assert_eq!(m.used, Some(0));
    let blob: Vec<u8> = db.query_row("SELECT payload FROM secrets", [], |r| r.get(0))?;
    assert_eq!(blob, [1, 35]);
    Ok(())
}

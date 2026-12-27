use crate::domain::{Catalog, Group, Node};
use rusqlite::{Connection, Result, params};

pub fn load(db: &mut Connection, demo: bool) -> Result<Catalog> {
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
        1 | 2 => (),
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
    if demo {
        tx.execute_batch("UPDATE nodes SET description='VLESS / TCP / REALITY' WHERE description='Демонстрация';
    INSERT OR IGNORE INTO nodes VALUES(23,2,'🇯🇵 Токио 🎮','VLESS / TCP / REALITY',3),(24,2,'[EU] Европа','VLESS / TCP / REALITY',4),(25,2,'FINANCE • резерв','VLESS / TCP / REALITY',5),(26,2,'🇩🇪 Франкфурт ⚡','VLESS / TCP / REALITY',6);")?;
    }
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
        let mut groups = tx.prepare("SELECT id,name,pinned,folded,details,remote FROM sources")?;
        let mut nodes = tx
            .prepare("SELECT id,name,description FROM nodes WHERE source=? ORDER BY position,id")?;
        let mut rows = groups.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let entries = nodes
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
                .collect::<Result<_>>()?;
            catalog.groups.push(Group {
                id,
                name: row.get(1)?,
                pinned: row.get(2)?,
                folded: row.get(3)?,
                nodes: entries,
                details: row.get(4)?,
                remote: row.get(5)?,
            });
        }
    }
    tx.commit()?;
    catalog.sort();
    if catalog.selected_name().is_none() {
        catalog.selected = None;
    }
    Ok(catalog)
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
        db.execute_batch("PRAGMA user_version=3;")?;
        assert!(load(&mut db, false).is_err());
        Ok(())
    }
}

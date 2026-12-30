use crate::{domain::Catalog, storage};
use rusqlite::{Connection, params};

#[derive(Clone, Copy)]
pub struct Target {
    pub source: i64,
    pub node: Option<i64>,
    pub revision: i64,
}
pub enum Change {
    ClearLocal,
    Rename(String),
    Delete,
}
const DB: &str = "Не удалось изменить каталог";
const STALE: &str = "Список изменился. Откройте каталог заново";

pub fn apply(
    db: &mut Connection,
    demo: bool,
    t: Target,
    change: Change,
    protect: impl Fn(&[u8], bool) -> Result<Vec<u8>, String>,
) -> Result<Catalog, String> {
    let tx = db.transaction().map_err(|_| DB)?;
    if tx
        .execute(
            "UPDATE sources SET revision=revision+1 WHERE id=? AND revision=?",
            params![t.source, t.revision],
        )
        .map_err(|_| DB)?
        != 1
    {
        return Err(STALE.into());
    }
    match change {
        Change::ClearLocal => {
            if t.node.is_some()
                || tx
                    .execute(
                        "UPDATE sources SET provider=NULL WHERE id=? AND remote=0",
                        [t.source],
                    )
                    .map_err(|_| DB)?
                    != 1
            {
                return Err(STALE.into());
            }
            tx.execute("DELETE FROM nodes WHERE source=?", [t.source])
                .map_err(|_| DB)?;
            tx.execute("DELETE FROM secrets WHERE source=?", [t.source])
                .map_err(|_| DB)?;
        }
        Change::Rename(name) => {
            let title = name.trim();
            if title.is_empty()
                || title.chars().count() > 128
                || title.chars().any(char::is_control)
                || title.contains("://")
            {
                return Err("Проверьте название. Ссылки недопустимы".into());
            }
            let rows = if let Some(id) = t.node {
                tx.execute(
                    "UPDATE nodes SET name=? WHERE source=? AND id=?",
                    params![title, t.source, id],
                )
            } else {
                tx.execute(
                    "UPDATE sources SET name=? WHERE id=?",
                    params![title, t.source],
                )
            }
            .map_err(|_| DB)?;
            if rows != 1 {
                return Err(STALE.into());
            }
        }
        Change::Delete => {
            if let Some(id) = t.node {
                // Keep the protected list in exactly the same order as the remaining IDs.
                if !demo {
                    let blob: Vec<u8> = tx
                        .query_row(
                            "SELECT payload FROM secrets WHERE source=?",
                            [t.source],
                            |r| r.get(0),
                        )
                        .map_err(|_| DB)?;
                    let text = zeroize::Zeroizing::new(
                        String::from_utf8(protect(&blob, false)?).map_err(|_| DB)?,
                    );
                    let (url, body) = text.split_once('\n').ok_or(DB)?;
                    let mut lines: Vec<_> = body.lines().filter(|s| !s.trim().is_empty()).collect();
                    let mut stmt = tx
                        .prepare("SELECT id FROM nodes WHERE source=? ORDER BY position,id")
                        .map_err(|_| DB)?;
                    let ids = stmt
                        .query_map([t.source], |r| r.get::<_, i64>(0))
                        .map_err(|_| DB)?
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map_err(|_| DB)?;
                    if lines.len() != ids.len() {
                        return Err(DB.into());
                    }
                    let index = ids.iter().position(|n| *n == id).ok_or(STALE)?;
                    lines.remove(index);
                    let display: Option<Vec<u8>> = tx
                        .query_row("SELECT provider FROM sources WHERE id=?", [t.source], |r| {
                            r.get(0)
                        })
                        .map_err(|_| DB)?;
                    if let Some(blob) = display {
                        let bytes =
                            storage::provider::remove(protect(&blob, false)?, index).ok_or(DB)?;
                        let sealed = protect(&bytes, true)?;
                        tx.execute(
                            "UPDATE sources SET provider=? WHERE id=?",
                            params![sealed, t.source],
                        )
                        .map_err(|_| DB)?;
                    }
                    let payload = protect(format!("{url}\n{}", lines.join("\n")).as_bytes(), true)?;
                    tx.execute(
                        "UPDATE secrets SET payload=? WHERE source=?",
                        params![payload, t.source],
                    )
                    .map_err(|_| DB)?;
                }
                if tx
                    .execute(
                        "DELETE FROM nodes WHERE source=? AND id=?",
                        params![t.source, id],
                    )
                    .map_err(|_| DB)?
                    != 1
                {
                    return Err(STALE.into());
                }
            } else {
                for sql in [
                    "DELETE FROM nodes WHERE source=?",
                    "DELETE FROM secrets WHERE source=?",
                    "DELETE FROM route_sets WHERE source=?",
                    "DELETE FROM sources WHERE id=?",
                ] {
                    tx.execute(sql, [t.source]).map_err(|_| DB)?;
                }
            }
        }
    }
    tx.commit().map_err(|_| DB)?;
    storage::load_with(db, demo, protect).map_err(|_| DB.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_edit_conflict_and_delete() {
        let mut db = Connection::open_in_memory().unwrap();
        storage::load(&mut db, true).unwrap();
        let mut target = Target {
            source: 1,
            node: Some(11),
            revision: 0,
        };
        let run = |db: &mut Connection, t, c| apply(db, true, t, c, |_, _| panic!());
        let new = run(&mut db, target, Change::Rename("Проверка".into())).unwrap();
        assert_eq!(new.groups[0].nodes[0].name, "Проверка");
        assert!(run(&mut db, target, Change::Delete).is_err());
        target.revision = 1;
        let new = run(&mut db, target, Change::Delete).unwrap();
        assert_eq!(new.groups[0].nodes.len(), 1);
        target.node = None;
        target.revision = 2;
        assert_eq!(
            run(&mut db, target, Change::Delete).unwrap().groups.len(),
            1
        );
    }
}

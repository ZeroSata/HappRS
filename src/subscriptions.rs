use crate::{
    domain::{Catalog, Metadata},
    import, storage,
};
use rusqlite::{Connection, params};
use std::{
    collections::HashMap,
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub enum Request {
    Add {
        name: String,
        input: String,
        remote: bool,
    },
    Refresh(i64),
}
type Result<T> = std::result::Result<T, String>;
const DB: &str = "Ошибка базы каталога";
const NETWORK: &str = "Не удалось загрузить список. Проверьте адрес и сеть";
pub fn fetch(address: &str) -> Result<(String, Metadata)> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| NETWORK)?;
    let response = client.get(address).send().map_err(|_| NETWORK)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(NETWORK.into());
    }
    let mut usage = import::usage(
        response
            .headers()
            .get("subscription-userinfo")
            .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
            .unwrap_or(""),
    );
    let header = |name: &str| std::str::from_utf8(response.headers().get(name)?.as_bytes()).ok();
    usage.hours = header("profile-update-interval")
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0);
    usage.notice = header("announce").and_then(import::announcement);
    let mut body = String::new();
    response
        .take(import::LIMIT as u64 + 1)
        .read_to_string(&mut body)
        .map_err(|_| NETWORK)?;
    if body.len() > import::LIMIT {
        return Err("Ответ превышает 2 МиБ".into());
    }
    Ok((body, usage))
}

pub fn update(
    db: &mut Connection,
    request: Request,
    cancel: &AtomicBool,
    protect: impl Fn(&[u8], bool) -> Result<Vec<u8>>,
    get: impl FnOnce(&str) -> Result<(String, Metadata)>,
) -> Result<Catalog> {
    let mut previous = HashMap::new();
    let mut refresh = None;
    let (name, address, local) = match request {
        Request::Add {
            name,
            input,
            remote,
        } => {
            let name = name.trim().to_owned();
            if name.is_empty()
                || name.chars().count() > 100
                || name.contains("://")
                || name.chars().any(char::is_control)
            {
                return Err("Укажите название до 100 символов".into());
            }
            if remote {
                (name, input.trim().to_owned(), None)
            } else {
                (name, String::new(), Some(input))
            }
        }
        Request::Refresh(id) => {
            let (revision,blob):(i64,Vec<u8>)=db.query_row("SELECT revision,payload FROM sources JOIN secrets ON source=id WHERE id=? AND remote=1",[id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|DB)?;
            let text = String::from_utf8(protect(&blob, false)?).map_err(|_| DB)?;
            let (url, body) = text.split_once('\n').ok_or(DB)?;
            let old = if body.trim().is_empty() {
                Vec::new()
            } else {
                import::entries(body)?
            };
            let mut stmt = db
                .prepare("SELECT id FROM nodes WHERE source=? ORDER BY position")
                .map_err(|_| DB)?;
            let ids = stmt
                .query_map([id], |r| r.get::<_, i64>(0))
                .map_err(|_| DB)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| DB)?;
            if old.len() != ids.len() {
                return Err(DB.into());
            }
            previous.extend(old.into_iter().map(|n| n.key).zip(ids));
            refresh = Some((id, revision));
            (String::new(), url.into(), None)
        }
    };
    let (body, info) = if let Some(body) = local {
        (body, Metadata::default())
    } else {
        if address.len() > 8192
            || address.chars().any(char::is_control)
            || !url::Url::parse(&address).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.fragment().is_none()
            })
        {
            return Err("Нужен адрес HTTPS без логина и фрагмента".into());
        }
        let (body, usage) = get(&address)?;
        (import::decode(body)?, usage)
    };
    let entries = import::entries(&body)?;
    let sealed = protect(format!("{address}\n{body}").as_bytes(), true)?;
    let notice = info
        .notice
        .as_deref()
        .map(|s| protect(s.as_bytes(), true))
        .transpose()?;
    let tx = db.transaction().map_err(|_| DB)?;
    let id = if let Some((id, revision)) = refresh {
        if tx
            .execute(
                "UPDATE sources SET revision=revision+1 WHERE id=? AND revision=?",
                params![id, revision],
            )
            .map_err(|_| DB)?
            != 1
        {
            return Err("Ответ устарел".into());
        }
        id
    } else {
        tx.execute(
            "INSERT INTO sources(id,name,remote) SELECT max(next,(SELECT coalesce(max(id),0)+1 FROM sources)),?,? FROM sequence",
            params![name, !address.is_empty()],
        )
        .map_err(|_| DB)?;
        tx.last_insert_rowid()
    };
    tx.execute(
        "UPDATE sources SET updated=unixepoch(),details=NULL,used_bytes=?,quota=?,unlimited=?,expires=?,hours=?,notice=? WHERE id=?",
 params![info.used.map(|n|n.to_string()),info.limit.map(|n|n.to_string()),info.unlimited,info.expires,info.hours,notice,id],
    )
    .map_err(|_| DB)?;
    tx.execute(
        "INSERT OR REPLACE INTO secrets VALUES(?,?)",
        params![id, sealed],
    )
    .map_err(|_| DB)?;
    let mut next: i64 = tx
        .query_row("SELECT next FROM sequence", [], |r| r.get(0))
        .map_err(|_| DB)?;
    for (i, node) in (0_i64..).zip(entries) {
        if let Some(key) = previous.remove(&node.key) {
            tx.execute(
                "UPDATE nodes SET name=?,position=? WHERE id=? AND source=?",
                params![node.name, i, key, id],
            )
            .map_err(|_| DB)?;
        } else {
            tx.execute(
                "INSERT INTO nodes VALUES(?,?,?,'VLESS / TCP / REALITY',?)",
                params![next, id, node.name, i],
            )
            .map_err(|_| DB)?;
            next += 1;
        }
    }
    for key in previous.values() {
        tx.execute("DELETE FROM nodes WHERE id=?", [key])
            .map_err(|_| DB)?;
    }
    tx.execute("UPDATE sequence SET next=?", [next])
        .map_err(|_| DB)?;
    if cancel.load(Ordering::Acquire) {
        return Err("Операция отменена".into());
    }
    tx.commit().map_err(|_| DB)?;
    storage::load_with(db, false, protect).map_err(|_| DB.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_source() {
        let mut db = Connection::open_in_memory().unwrap();
        storage::load(&mut db, false).unwrap();
        let link = |host: &str| {
            format!(
                "vless://00000000-0000-0000-0000-000000000001@{host}.invalid:443?security=reality&sni=test.invalid&pbk={}#same",
                "A".repeat(43)
            )
        };
        let a = link("a");
        let b = link("b");
        let run = |db: &mut Connection, req, body: String, stop| {
            update(
                db,
                req,
                &AtomicBool::new(stop),
                |bytes, _| Ok(bytes.to_vec()),
                |_| Ok((body, Metadata::default())),
            )
        };
        let mut c = run(
            &mut db,
            Request::Add {
                name: "test".into(),
                input: "https://example.invalid/list".into(),
                remote: true,
            },
            format!("{a}\n{b}"),
            false,
        )
        .unwrap();
        c.selected = Some(2);
        storage::save(&mut db, &c).unwrap();
        assert!(
            update(
                &mut db,
                Request::Refresh(1),
                &AtomicBool::new(false),
                |bytes, _| Ok(bytes.to_vec()),
                |_| Err(NETWORK.into())
            )
            .is_err()
        );
        assert!(run(&mut db, Request::Refresh(1), format!("{a}\nbad"), false).is_err());
        assert!(run(&mut db, Request::Refresh(1), a.clone(), true).is_err());
        assert_eq!(storage::load(&mut db, false).unwrap().selected, Some(2));
        let c = run(&mut db, Request::Refresh(1), format!("{b}\n{a}"), false).unwrap();
        assert_eq!(c.groups[0].nodes[0].id, 2);
        assert_eq!(c.selected, Some(2));
        assert!(
            run(&mut db, Request::Refresh(1), a, false)
                .unwrap()
                .selected
                .is_none()
        );
    }
}

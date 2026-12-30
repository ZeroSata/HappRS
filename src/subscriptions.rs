use crate::{
    domain::{Catalog, Metadata},
    import, storage,
};
use rusqlite::{Connection, params};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;
mod download;
pub use download::{DownloadError, fetch, fetch_timed};

/// Keep the URL byte-for-byte, including encoded path separators and signed queries.
pub fn subscription_host(address: &str) -> Option<String> {
    if address.len() > 8192
        || !address.get(..8)?.eq_ignore_ascii_case("https://")
        || address
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"'))
        || address[8..].split(['/', '?', '#']).next()?.contains('@')
        || address[8..].starts_with('/')
    {
        return None;
    }
    let url = url::Url::parse(address).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return None;
    }
    Some(url[url::Position::BeforeHost..url::Position::AfterPort].to_owned())
}

pub fn browser_subscription(link: &str) -> std::result::Result<Zeroizing<String>, &'static str> {
    const INVALID: &str = "Ожидается ссылка happ://add/ с HTTPS-адресом подписки.";
    let rest = link
        .get(7..)
        .filter(|_| link[..7].eq_ignore_ascii_case("happ://"))
        .ok_or(INVALID)?;
    if rest
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("crypt"))
    {
        return Err(
            "Получена зашифрованная ссылка Happ. Нужен обычный HTTPS-адрес подписки от поставщика.",
        );
    }
    let raw = rest
        .get(4..)
        .filter(|_| rest[..4].eq_ignore_ascii_case("add/"))
        .ok_or(INVALID)?;
    if raw.len() > 3 * 8192 {
        return Err(INVALID);
    }
    let address = Zeroizing::new(
        if raw
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        {
            raw.to_owned()
        } else {
            percent_encoding::percent_decode_str(raw)
                .decode_utf8()
                .map_err(|_| INVALID)?
                .into_owned()
        },
    );
    subscription_host(&address).ok_or(INVALID)?;
    Ok(address)
}

pub enum Request {
    Add {
        name: String,
        input: String,
        remote: bool,
    },
    Refresh(i64),
    Refill {
        source: i64,
        input: String,
    },
}
type Result<T> = std::result::Result<T, String>;
const DB: &str = "Ошибка базы каталога";
pub fn update(
    db: &mut Connection,
    request: Request,
    cancel: &AtomicBool,
    protect: impl Fn(&[u8], bool) -> Result<Vec<u8>>,
    get: impl FnOnce(&str) -> Result<(String, Metadata)>,
) -> Result<Catalog> {
    update_checked(db, request, cancel, protect, get, false)
}
pub fn update_checked(
    db: &mut Connection,
    request: Request,
    cancel: &AtomicBool,
    protect: impl Fn(&[u8], bool) -> Result<Vec<u8>>,
    get: impl FnOnce(&str) -> Result<(String, Metadata)>,
    reject_duplicates: bool,
) -> Result<Catalog> {
    if cancel.load(Ordering::Acquire) {
        return Err(DownloadError::Cancelled.to_string());
    }
    let mut previous = HashMap::new();
    let mut refresh = None;
    let (name, address, local) = match request {
        Request::Add {
            name,
            input,
            remote,
        } => {
            let name = name.trim().to_owned();
            if name.chars().count() > 100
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
        Request::Refill { source, input } => {
            let revision = db
                .query_row(
                    "SELECT revision FROM sources WHERE id=? AND remote=0
                AND NOT EXISTS(SELECT 1 FROM nodes WHERE source=sources.id)",
                    [source],
                    |row| row.get(0),
                )
                .map_err(|_| "Выберите пустую локальную группу")?;
            refresh = Some((source, revision));
            (String::new(), String::new(), Some(input))
        }
        Request::Refresh(id) => {
            let (revision, blob, legacy): (i64, Vec<u8>, bool) = db
                .query_row(
                    "SELECT revision,payload,provider IS NULL
                 FROM sources JOIN secrets ON source=id WHERE id=? AND remote=1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|_| DB)?;
            let text = Zeroizing::new(String::from_utf8(protect(&blob, false)?).map_err(|_| DB)?);
            let (url, body) = text.split_once('\n').ok_or(DB)?;
            let old: Vec<_> = if legacy && !body.trim().is_empty() {
                import::entries(body)?.into_iter().map(|n| n.key).collect()
            } else {
                body.lines().map(str::to_owned).collect()
            };
            let mut stmt = db
                .prepare("SELECT id FROM nodes WHERE source=? ORDER BY position,id")
                .map_err(|_| DB)?;
            let ids = stmt
                .query_map([id], |r| r.get::<_, i64>(0))
                .map_err(|_| DB)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| DB)?;
            if old.len() != ids.len() {
                return Err(DB.into());
            }
            let count = ids.len();
            previous.extend(old.into_iter().zip(ids));
            if previous.len() != count {
                return Err(DB.into());
            }
            refresh = Some((id, revision));
            (String::new(), url.into(), None)
        }
    };
    let (body, headers) = if let Some(body) = local {
        (body, Metadata::default())
    } else {
        if subscription_host(&address).is_none() {
            return Err("Нужен адрес HTTPS без логина и фрагмента".into());
        }
        get(&address)?
    };
    let body = Zeroizing::new(body);
    if cancel.load(Ordering::Acquire) {
        return Err(DownloadError::Cancelled.to_string());
    }
    let import::Batch {
        records: entries,
        metadata: info,
        counts,
    } = import::parse(&body, headers).map_err(|e| e.to_string())?;
    if reject_duplicates && counts.duplicates > 0 {
        return Err("Обновление отклонено из-за повторов. Проверьте настройки подписки.".into());
    }
    // A truncated update must not silently delete known servers.
    if counts.damaged > 0
        && entries
            .iter()
            .filter(|n| previous.contains_key(&n.key))
            .count()
            < previous.len()
    {
        return Err(format!(
            "Обновление отклонено. Повреждённые записи могут заменить рабочие серверы. Проверено {} · повреждено {} · не поддерживается {}",
            counts.imported, counts.damaged, counts.unsupported
        ));
    }
    let remote = !address.is_empty();
    let mut plain = Zeroizing::new(address);
    for entry in &entries {
        plain.push('\n');
        plain.push_str(&entry.key);
    }
    let sealed = protect(plain.as_bytes(), true)?;
    let provider = protect(&storage::provider::encode(&info, &entries), true)?;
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
            params![name,remote],
        )
        .map_err(|_| DB)?;
        tx.last_insert_rowid()
    };
    tx.execute(
        "UPDATE sources SET updated=unixepoch(),details=NULL,used_bytes=?,quota=?,
         unlimited=?,expires=?,hours=?,notice=NULL,provider=? WHERE id=?",
        params![
            info.used.map(|n| n.to_string()),
            info.limit.map(|n| n.to_string()),
            info.unlimited,
            info.expires,
            info.hours,
            provider,
            id
        ],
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
                "UPDATE nodes SET name='',description=?,position=? WHERE id=? AND source=?",
                params![node.profile.description(), i, key, id],
            )
            .map_err(|_| DB)?;
        } else {
            tx.execute(
                "INSERT INTO nodes VALUES(?,?,'',?,?)",
                params![next, id, node.profile.description(), i],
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
    let mut catalog = storage::read(&tx, false, protect).map_err(|_| DB)?;
    catalog.last_import = Some(counts);
    if cancel.load(Ordering::Acquire) {
        return Err("Операция отменена".into());
    }
    tx.commit().map_err(|_| DB)?;
    Ok(catalog)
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
                |_| Err(DownloadError::Network.to_string())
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

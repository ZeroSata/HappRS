use happrs::{
    domain::{Catalog, Counts},
    edit::{Change, Target, apply},
    storage,
    subscriptions::{Request, update},
};
use rusqlite::Connection;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn browser_links_preserve_signed_urls_and_reject_commands() {
    use happrs::subscriptions::{browser_subscription, subscription_host};
    let url = "https://example.invalid:8443/path%2Fsub?a=1+2&b=%23TEST";
    assert_eq!(
        subscription_host(url).as_deref(),
        Some("example.invalid:8443")
    );
    for raw in [
        url.to_string(),
        percent_encoding::utf8_percent_encode(url, percent_encoding::NON_ALPHANUMERIC).to_string(),
    ] {
        assert_eq!(
            *browser_subscription(&format!("HAPP://Add/{raw}")).unwrap(),
            url
        );
    }
    for raw in [
        "happ://connect",
        "happ://routing/add/TEST",
        "happ://crypt5/TEST",
        "happ://add/http://example.invalid/TEST",
        "happ://add/https://a@b/TEST",
        "happ://add/https://a/#TEST",
        "happ://add/https%3A%2F%2Fexample.invalid%0ATEST",
        "happ://add/https://a/TEST\" --demo",
        "happ://add/https://a\\TEST",
        "happ://add/https%253A%252F%252Fa",
        "happ://add/https://",
        "happ://неверно",
        "happ://add/https://a/TEST\n",
        "happ://add/vless://TEST",
        "other://add/https://example.invalid/TEST",
    ] {
        assert!(!browser_subscription(raw).unwrap_err().contains("TEST"));
    }
    assert!(browser_subscription(&format!("happ://add/https://a/{}", "a".repeat(8192))).is_err());
}

fn memory() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    storage::load(&mut db, false).unwrap();
    db
}
fn add() -> Request {
    Request::Add {
        name: String::new(),
        input: format!("https://{}.invalid/test", "local"),
        remote: true,
    }
}
fn identity(data: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Ok(data.to_vec())
}
fn run(db: &mut Connection, req: Request, text: &str) -> Result<Catalog, String> {
    update(db, req, &AtomicBool::new(false), identity, |_| {
        Ok((text.into(), Default::default()))
    })
}
fn node(port: u16) -> String {
    format!("socks://example.invalid:{port}#Город {port}")
}
#[test]
fn mixed_refresh_preserves_identity_and_editor_order() {
    let mut db = memory();
    let json = r#"{"type":"socks","server":"some.invalid","server_port":80,"name":"🚀"}"#;
    let list = format!(
        "#profile-title: Демо\n#announce: Проверка\n{}\nfuture://invalid\n{}\n{json}\nbad",
        node(1),
        node(1)
    );
    let mut c = run(&mut db, add(), &list).unwrap();
    assert_eq!(
        c.last_import,
        Some(Counts {
            imported: 2,
            damaged: 1,
            unsupported: 1,
            duplicates: 1
        })
    );
    assert_eq!(c.groups[0].name, "Демо");
    assert_eq!(c.groups[0].details.notice.as_deref(), Some("Проверка"));
    assert_eq!(c.groups[0].nodes[0].description, "SOCKS5 / TCP");
    c.selected = Some(c.groups[0].nodes[1].id);
    storage::save(&mut db, &c).unwrap();
    let t = Target {
        source: 1,
        node: Some(1),
        revision: 0,
    };
    let c = apply(&mut db, false, t, Change::Delete, identity).unwrap();
    assert_eq!(c.groups[0].nodes[0].name, "🚀");
    let list = format!("{}\n{}\n{json}", node(2), node(1));
    let c = run(&mut db, Request::Refresh(1), &list).unwrap();
    assert_eq!(c.groups[0].nodes[2].id, 2);
    assert_eq!(c.selected, Some(2));
    assert_ne!(c.groups[0].nodes[1].id, 1);
    let c = run(&mut db, Request::Refresh(1), &node(3)).unwrap();
    assert_eq!(c.selected, None);
}
#[test]
fn rollback_after_writes_and_bad_responses() {
    let mut db = memory();
    let mut c = run(&mut db, add(), &node(1)).unwrap();
    c.selected = Some(1);
    storage::save(&mut db, &c).unwrap();
    for bad in ["", "{", "[]", "<html>", "broken", "unsupported://missing"] {
        assert!(run(&mut db, Request::Refresh(1), bad).is_err());
    }
    let stop = AtomicBool::new(false);
    let r = update(
        &mut db,
        Request::Refresh(1),
        &stop,
        |bytes, seal| {
            if seal {
                stop.store(true, Ordering::Release)
            }
            identity(bytes, seal)
        },
        |_| Ok((node(2), Default::default())),
    );
    assert!(r.is_err());
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE INSERT ON nodes BEGIN SELECT RAISE(ABORT,'PRIVATE'); END;",
    )
    .unwrap();
    let err = run(&mut db, Request::Refresh(1), &node(2)).err().unwrap();
    assert!(!err.contains("PRIVATE"));
    let c = storage::load_with(&mut db, false, identity).unwrap();
    assert_eq!(c.selected, Some(1));
    assert_eq!(c.groups[0].revision, 0);
    assert_eq!(c.groups[0].nodes[0].name, "Город 1");
}
#[test]
fn late_reply_cannot_overwrite_another_writer() {
    let uri = format!(
        "file:catalog-{}?mode=memory&cache=shared",
        std::process::id()
    );
    let mut db = Connection::open(&uri).unwrap();
    storage::load(&mut db, false).unwrap();
    run(&mut db, add(), &node(1)).unwrap();
    let mut other = Connection::open(&uri).unwrap();
    let r = update(
        &mut db,
        Request::Refresh(1),
        &AtomicBool::new(false),
        identity,
        |_| {
            run(&mut other, Request::Refresh(1), &node(2))?;
            Ok((node(3), Default::default()))
        },
    );
    assert_eq!(r.err().as_deref(), Some("Ответ устарел"));
    let c = storage::load_with(&mut db, false, identity).unwrap();
    assert_eq!(c.groups[0].nodes[0].name, "Город 2");
}
#[test]
fn v3_migration_and_parameter_reordering() {
    let mut db = memory();
    db.execute_batch(
        "ALTER TABLE sources DROP COLUMN provider; PRAGMA user_version=3;
        INSERT INTO sources(id,name,remote) VALUES(1,'Моя группа',1);
        INSERT INTO nodes VALUES(9,1,'До','VLESS',0);
        UPDATE sequence SET next=10; UPDATE preferences SET selected=9;",
    )
    .unwrap();
    let id = format!("{:08}-{:04}-{:04}-{:04}-{:012}", 1, 2, 3, 4, 5);
    let uri = format!(
        "vless://{id}@example.invalid:443?security=reality&sni=example.invalid&pbk={}",
        "A".repeat(43)
    );
    let payload = format!("https://{}.invalid/\n{uri}#До", "local").into_bytes();
    db.execute("INSERT INTO secrets VALUES(1,?)", [payload])
        .unwrap();
    assert_eq!(storage::load(&mut db, false).unwrap().selected, Some(9));
    let reordered = uri.replace("security=reality&", "") + "&security=reality#После";
    let c = run(&mut db, Request::Refresh(1), &reordered).unwrap();
    assert_eq!(c.groups[0].nodes[0].name, "После");
    assert_eq!(c.selected, Some(9));
    assert_eq!(c.groups[0].name, "Моя группа");
}
#[test]
fn protected_selection_follows_id_and_fails_closed() {
    let mut db = memory();
    run(&mut db, add(), &format!("{}\n{}", node(1), node(2))).unwrap();
    run(
        &mut db,
        Request::Refresh(1),
        &format!("{}\n{}", node(2), node(1)),
    )
    .unwrap();
    let get = |id| storage::server_profile(&db, id, |v| Some(v.to_owned()));
    assert!(get(1).unwrap().ends_with(":1"));
    assert!(get(2).unwrap().ends_with(":2"));
    assert!(get(0).is_none());
    assert!(storage::server_profile(&db, 1, |_| None).is_none());
    assert!(storage::server_profile(&db, 1, |_| Some(b"\nmissing".to_vec())).is_none());
}

#[test]
fn xray_switch_uses_selected_reality_profile_after_refresh() {
    check_reality_switch(|n| {
        format!(
            "vless://00000000-0000-4000-8000-{n:012}@node{n}.invalid:443?security=reality&type=tcp&encryption=none&pbk={}&sni=host{n}.invalid&sid={n:02}&fp=chrome&flow=xtls-rprx-vision#Same",
            "A".repeat(43)
        )
    });
}

#[test]
fn xray_switch_uses_selected_json_outbound_after_refresh() {
    check_reality_switch(|n| {
        serde_json::json!({"remarks":"Same","outbounds":[{
            "protocol":"vless",
            "settings":{"vnext":[{"address":format!("node{n}.invalid"),"port":443,
                "users":[{"id":format!("00000000-0000-4000-8000-{n:012}")}]}]},
            "streamSettings":{"network":"tcp","security":"reality","realitySettings":{
                "publicKey":"A".repeat(43),"serverName":format!("host{n}.invalid"),
                "shortId":format!("{n:02}")
            }}
        }]})
        .to_string()
    });
}

fn check_reality_switch(profile: impl Fn(u8) -> String) {
    use happrs::{
        engine::config::ValidatedConfig,
        session::{Effect, Session},
    };
    let mut db = memory();
    let list = |a, b, extra: bool| {
        let mut rows = vec![profile(a), profile(b)];
        if extra {
            rows.insert(1, node(3));
        }
        if rows[0].starts_with('{') {
            if extra {
                rows[1] = serde_json::to_string(&rows[1]).unwrap();
            }
            format!("[{}]", rows.join(","))
        } else {
            rows.join("\n")
        }
    };
    let first = run(&mut db, add(), &list(1, 2, false)).unwrap();
    let nodes = &first.groups[0].nodes;
    let ids = [nodes[0].id, nodes[1].id];
    let refreshed = run(
        &mut db,
        Request::Refresh(first.groups[0].id),
        &list(2, 1, true),
    )
    .unwrap();
    assert_eq!(refreshed.groups[0].nodes[0].id, ids[1]);
    for (id, n) in [(ids[0], 1), (ids[1], 2), (ids[0], 1)] {
        let link = storage::server_profile(&db, id, |v| Some(v.to_owned())).unwrap();
        let Effect::Launch(a) = Session::default().start(Some(id), 10808, 10809).unwrap() else {
            unreachable!()
        };
        let json = ValidatedConfig::parse(a, &link)
            .unwrap()
            .xray_json()
            .unwrap();
        let cfg: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let out = &cfg["outbounds"][0];
        assert_eq!(out["settings"]["address"], format!("node{n}.invalid"));
        assert_eq!(
            out["settings"]["id"],
            format!("00000000-0000-4000-8000-{n:012}")
        );
        let reality = &out["streamSettings"]["realitySettings"];
        assert_eq!(reality["serverName"], format!("host{n}.invalid"));
        assert_eq!(reality["shortId"], format!("{n:02}"));
    }
}

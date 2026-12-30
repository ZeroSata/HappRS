use happrs::{
    edit::{self, Change, Target},
    routing::{Action, Editor, Kind, Profile, Rule, for_node},
    storage,
    subscriptions::{Request, update},
};
use rusqlite::Connection;
use std::sync::atomic::AtomicBool;

const NODE: &str = "socks://example.invalid:8000";
const JSON: &str = r#"{"type":"socks","server":"some.invalid","server_port":80,"name":"A"}"#;
fn protect(data: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Ok(data.iter().map(|b| b ^ 0xff).collect())
}
fn db() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    storage::load(&mut db, false).unwrap();
    db
}
fn add(name: &str, remote: bool) -> Request {
    Request::Add {
        name: name.into(),
        input: if remote {
            format!("https://example.invalid/{name}")
        } else {
            NODE.into()
        },
        remote,
    }
}
fn import(db: &mut Connection, req: Request, text: &str) -> happrs::domain::Catalog {
    update(db, req, &AtomicBool::new(false), protect, |_| {
        Ok((text.into(), Default::default()))
    })
    .unwrap()
}
fn draft(db: &Connection, id: i64, fallback: Action) -> Editor {
    let mut e = Editor::open(db, id, protect).unwrap();
    e.profiles.items.push(Profile {
        name: "Work".into(),
        rules: vec![Rule {
            kind: Kind::Domain,
            value: "private.invalid".into(),
            action: Action::Block,
        }],
        fallback,
    });
    e.profiles.active = Some(0);
    e
}
fn active(db: &Connection, node: i64) -> Result<Option<Action>, String> {
    let tx = db.unchecked_transaction().unwrap();
    Ok(for_node(&tx, node, protect)?.map(|p| p.fallback))
}

#[test]
fn v4_upgrade_preserves_nodes_and_starts_without_policy() {
    let mut db = db();
    let c = import(&mut db, add("old", true), NODE);
    let g = &c.groups[0];
    db.execute_batch("DROP TABLE route_sets; PRAGMA user_version=4")
        .unwrap();
    let upgraded = storage::load_with(&mut db, false, protect).unwrap();
    let node = upgraded.groups[0].nodes[0].id;
    assert_eq!(node, g.nodes[0].id);
    assert!(active(&db, node).unwrap().is_none());
    draft(&db, g.id, Action::Block)
        .save(&mut db, protect)
        .unwrap();
    storage::load_with(&mut db, false, protect).unwrap();
    assert!(active(&db, node).unwrap() == Some(Action::Block));
}

#[test]
fn same_name_distinct_subscriptions_refresh_and_concurrent_save() {
    let mut db = db();
    let a = &import(&mut db, add("one", true), NODE).groups[0];
    let b = import(&mut db, add("two", true), NODE)
        .groups
        .into_iter()
        .find(|g| g.id != a.id)
        .unwrap();
    let mut stale = draft(&db, a.id, Action::Block);
    draft(&db, a.id, Action::Direct)
        .save(&mut db, protect)
        .unwrap();
    assert!(stale.save(&mut db, protect).is_err());
    assert!(active(&db, b.nodes[0].id).unwrap().is_none());
    draft(&db, b.id, Action::Proxy)
        .save(&mut db, protect)
        .unwrap();
    let mut old = Editor::open(&db, a.id, protect).unwrap();
    let c = import(
        &mut db,
        Request::Refresh(a.id),
        "socks://changed.invalid:1234",
    );
    assert!(old.save(&mut db, protect).is_err());
    let new = c.groups.iter().find(|g| g.id == a.id).unwrap().nodes[0].id;
    assert!(active(&db, new).unwrap() == Some(Action::Direct));
    assert!(active(&db, b.nodes[0].id).unwrap() == Some(Action::Proxy));
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT payload FROM route_sets WHERE source=?",
            [a.id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("private.invalid"));
    db.execute(
        "UPDATE route_sets SET payload=? WHERE source=?",
        rusqlite::params![bytes, b.id],
    )
    .unwrap();
    assert!(active(&db, b.nodes[0].id).is_err());
    db.execute("UPDATE route_sets SET payload=x'00'", [])
        .unwrap();
    assert!(active(&db, new).is_err());
}

#[test]
fn clear_refill_delete_only_local() {
    let mut db = db();
    let g = &import(&mut db, add("local", false), "").groups[0];
    let mut target = Target {
        source: g.id,
        node: None,
        revision: g.revision,
    };
    draft(&db, g.id, Action::Block)
        .save(&mut db, protect)
        .unwrap();
    let c = edit::apply(&mut db, false, target, Change::ClearLocal, protect).unwrap();
    assert!(c.groups[0].nodes.is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM secrets", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let req = || Request::Refill {
        source: g.id,
        input: NODE.into(),
    };
    let c = import(&mut db, req(), "");
    assert!(active(&db, c.groups[0].nodes[0].id).unwrap() == Some(Action::Block));
    assert!(
        update(
            &mut db,
            req(),
            &AtomicBool::new(false),
            protect,
            |_| unreachable!()
        )
        .is_err()
    );
    target.revision = c.groups[0].revision;
    edit::apply(&mut db, false, target, Change::Delete, protect).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM route_sets", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let remote = &import(&mut db, add("remote", true), NODE).groups[0];
    assert!(
        edit::apply(
            &mut db,
            false,
            Target {
                source: remote.id,
                node: None,
                revision: remote.revision
            },
            Change::ClearLocal,
            protect
        )
        .is_err()
    );
}
#[test]
fn json_change_requires_explicit_deactivation() {
    let mut db = db();
    let id = import(&mut db, add("remote", true), NODE).groups[0].id;
    draft(&db, id, Action::Block)
        .save(&mut db, protect)
        .unwrap();
    let node = import(&mut db, Request::Refresh(id), JSON).groups[0].nodes[0].id;
    assert!(active(&db, node).is_err());
    let mut editor = Editor::open(&db, id, protect).unwrap();
    assert!(editor.locked());
    assert!(editor.save(&mut db, protect).is_err());
    editor.profiles.active = None;
    editor.save(&mut db, protect).unwrap();
    assert!(active(&db, node).unwrap().is_none());
    assert!(
        draft(&db, id, Action::Direct)
            .save(&mut db, protect)
            .is_err()
    );
}
#[test]
fn validate_rules_and_selection() {
    let mut db = db();
    let id = import(&mut db, add("one", true), NODE).groups[0].id;
    let mut e = draft(&db, id, Action::Proxy);
    for (kind, value, ok) in [
        (Kind::Domain, "regexp:.*", false),
        (Kind::Domain, "https://a.org", false),
        (Kind::Domain, "a..org", false),
        (Kind::Ip, "geoip:private", false),
        (Kind::GeoIp, "private", true),
        (Kind::GeoSite, "category-ads-all", true),
        (Kind::GeoSite, "ext:file.dat:test", false),
        (Kind::GeoIp, "../other", false),
        (Kind::GeoIp, "", false),
        (Kind::Ip, "192.0.2.1/24", false),
        (Kind::Ip, "::1/129", false),
        (Kind::Ip, "2001:db8::/32", true),
        (Kind::Ip, "192.0.2.1", true),
        (Kind::Process, "../app.exe", false),
        (Kind::Process, "App.EXE", true),
    ] {
        e.profiles.items[0].rules[0] = Rule {
            kind,
            value: value.into(),
            action: Action::Direct,
        };
        assert_eq!(e.profiles.validate().is_ok(), ok);
    }
    e.profiles.items.push(Profile {
        name: "work".into(),
        rules: vec![],
        fallback: Action::Block,
    });
    assert!(e.profiles.validate().is_err());
    e.profiles.items[1].name = "Other".into();
    e.profiles.active = Some(2);
    assert!(e.profiles.validate().is_err());
    e.profiles.active = Some(1);
    e.profiles.remove(0);
    assert_eq!(e.profiles.active, Some(0));
    e.profiles.remove(0);
    assert_eq!(e.profiles.active, None);
}

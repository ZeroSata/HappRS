//! P63 and P65 use private snapshots. The GUI receives synthetic data only.
mod categories;
use super::*;
use happrs::routing::{self, Action, Editor, Kind, Profile, Profiles, Rule};
use rusqlite::{Connection, OpenFlags};

pub(crate) fn activate(db: &mut Connection, source: i64, rules: Vec<Rule>, fallback: Action) {
    let mut editor = Editor::open(db, source, platform::protect).unwrap();
    editor.profiles = Profiles {
        assets: None,
        active: Some(0),
        items: vec![Profile {
            name: "P63".into(),
            rules,
            fallback,
        }],
    };
    editor.save(db, platform::protect).unwrap();
}

fn editor_check() {
    let dir = std::path::PathBuf::from(std::env::var_os("HAPPRS_EDITOR").unwrap()).join("HappRS");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("catalog.db");
    let mut db = Connection::open(&path).unwrap();
    storage::load_with(&mut db, true, platform::protect).unwrap();
    activate(&mut db, 1, vec![], Action::Proxy);
    activate(&mut db, 2, vec![], Action::Block);
    activate(&mut db, 1, vec![], Action::Direct);
    drop(db);
    let mut db = Connection::open(path).unwrap();
    let tx = db.transaction().unwrap();
    for (node, expected) in [(11, Action::Direct), (21, Action::Block)] {
        let p = routing::for_node(&tx, node, platform::protect)
            .unwrap()
            .unwrap();
        assert!(p.name == "P63" && p.fallback == expected);
    }
    println!("Independent profiles after reopen: OK");
}

pub(crate) fn request(tun: bool, ip: IpAddr, blocked: bool) -> bool {
    https(
        tun,
        Some(("example.com", ip)),
        "https://example.com/",
        "Example Domain",
        blocked,
    )
}

pub(crate) fn https(
    tun: bool,
    resolve: Option<(&str, IpAddr)>,
    url: &str,
    marker: &str,
    blocked: bool,
) -> bool {
    let mut cmd = system("curl.exe");
    cmd.args([
        "-q",
        "--silent",
        "--max-time",
        "15",
        "--max-filesize",
        "16384",
    ]);
    if tun {
        cmd.args(["--noproxy", "*"]);
        if let Some((host, ip)) = resolve {
            cmd.args(["--resolve", &format!("{host}:443:{ip}")]);
        }
    } else {
        cmd.args(["--proxy", "http://127.0.0.1:10809", "--noproxy", ""]);
    }
    let out = cmd
        .args(["--write-out", "\n%{http_code}", url])
        .output()
        .unwrap();
    let body = String::from_utf8_lossy(&out.stdout);
    if blocked {
        println!("Block: curl exit {:?}", out.status.code());
        matches!(out.status.code(), Some(35 | 52 | 56)) && body.trim() == "000"
    } else {
        let ok = out.status.success() && body.ends_with("200") && body.contains(marker);
        if !ok {
            println!(
                "HTTPS failed: curl {:?}, HTTP 200={}, marker={}",
                out.status.code(),
                body.ends_with("200"),
                body.contains(marker)
            );
        }
        ok
    }
}

pub(crate) fn snapshot() -> (Connection, i64, i64) {
    super::super::lab::require_guest();
    let path = platform::database(false).unwrap();
    assert!(!path.exists());
    let original = Connection::open_with_flags(
        std::env::var_os("HAPPRS_SOURCE").unwrap(),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    original
        .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
        .unwrap();
    drop(original);
    let mut db = Connection::open(path).unwrap();
    storage::load_with(&mut db, false, platform::protect).unwrap();
    let (id, _) = selected();
    let source: i64 = db
        .query_row("SELECT source FROM nodes WHERE id=?", [id], |r| r.get(0))
        .unwrap();
    let (source, id) = if Editor::open(&db, source, platform::protect)
        .unwrap()
        .locked()
    {
        use happrs::subscriptions::{Request, update};
        let record =
            storage::server_profile(&db, id, |v| platform::protect(v, false).ok()).unwrap();
        let local = update(
            &mut db,
            Request::Add {
                name: "P63 local".into(),
                remote: false,
                input: record.to_string(),
            },
            &std::sync::atomic::AtomicBool::new(false),
            platform::protect,
            |_| unreachable!("Local import must not download"),
        )
        .unwrap();
        let group = local
            .groups
            .iter()
            .find(|g| !g.remote && g.name == "P63 local")
            .unwrap();
        assert_eq!(group.nodes.len(), 1);
        let node = group.nodes[0].id;
        let imported =
            storage::server_profile(&db, node, |v| platform::protect(v, false).ok()).unwrap();
        assert!(
            record == imported,
            "Local import changed the selected outbound"
        );
        assert!(
            Editor::open(&db, source, platform::protect)
                .unwrap()
                .locked()
        );
        println!("8bit JSON locked, testing identical local outbound");
        (group.id, node)
    } else {
        (source, id)
    };
    (db, source, id)
}

#[test]
#[ignore = "HappRS-P3 only, live 8bit routing and guest WinINet/TUN"]
fn p63_guest() {
    let (mut db, source, id) = snapshot();
    editor_check();
    let net = Network::read().unwrap();
    let proxy = wininet::Windows.read().unwrap();
    assert_eq!(proxy.flags & 2, 0);
    let ip = ("example.com", 443)
        .to_socket_addrs()
        .unwrap()
        .find(|a| a.is_ipv4())
        .unwrap()
        .ip();
    assert!(curl(ip), "Direct control failed");
    use Action::{Block, Direct, Proxy};
    let domain = |action| Rule {
        kind: Kind::Domain,
        value: "example.com".into(),
        action,
    };
    let mut ok = true;
    for tun in [false, true] {
        let mut cases = vec![
            (
                "Proxy first",
                vec![domain(Proxy), domain(Direct)],
                Block,
                Proxy,
            ),
            (
                "Direct first",
                vec![domain(Direct), domain(Proxy)],
                Block,
                Direct,
            ),
            ("Block", vec![domain(Block)], Direct, Block),
            ("Fallback", vec![], Direct, Direct),
        ];
        if tun {
            cases.push((
                "Process",
                vec![Rule {
                    kind: Kind::Process,
                    value: "curl.exe".into(),
                    action: Direct,
                }],
                Proxy,
                Direct,
            ));
        }
        for (label, rules, fallback, expected) in cases {
            activate(&mut db, source, rules, fallback);
            let Effect::Launch(a) = Session::default().start(Some(id), 10808, 10809).unwrap()
            else {
                panic!()
            };
            let mut engine = Xray::new(Options {
                enabled: tun,
                dual: false,
                ..Default::default()
            });
            engine.launch(a).unwrap();
            while engine.poll().unwrap() != Health::Connected {
                thread::sleep(Duration::from_millis(100));
            }
            thread::sleep(Duration::from_secs(1));
            if !tun {
                engine.lease.as_ref().unwrap().verify(10809).unwrap();
            }
            let mut passed = if expected == Block {
                request(tun, ip, true) && request(tun, ip, true)
            } else {
                probe(&engine, label, expected == Direct, || {
                    request(tun, ip, false)
                })
            };
            if label == "Process" {
                passed &= probe(&engine, "Other process", false, || app(ip));
            }
            assert_eq!(engine.poll(), Ok(Health::Connected));
            engine.stop().unwrap();
            assert!(wininet::Windows.read().unwrap() == proxy);
            assert!((0..50).any(|_| {
                thread::sleep(Duration::from_millis(100));
                Network::read().is_ok_and(|n| n == net)
            }));
            assert!(curl(ip), "Direct control after stop failed");
            println!("TUN={tun} {label}: {passed}, restored");
            ok &= passed;
        }
    }
    assert!(ok);
    println!("P63 passed: 9 sessions, routes/DNS/WinINet restored");
}

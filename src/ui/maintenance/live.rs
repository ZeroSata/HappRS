//! P71 drives production maintenance handlers against a disposable guest snapshot.
use super::*;
use crate::{
    platform::{self, desktop, proxy::Backend, tun::Network, wininet::Windows},
    xray::live::{curl, routes, system},
};
use happrs::{routing, storage};
use std::{
    io::Write,
    net::ToSocketAddrs,
    thread,
    time::{Duration, Instant},
};

fn wait(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(30), "P71 timeout");
        thread::sleep(Duration::from_millis(100));
    }
}

fn pid() -> Option<u32> {
    let out = system("tasklist.exe")
        .args(["/fi", "IMAGENAME eq xray.exe", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let rows = String::from_utf8_lossy(&out.stdout);
    let mut ids = rows
        .lines()
        .filter(|l| l.to_ascii_lowercase().starts_with("\"xray.exe\""))
        .map(|l| {
            l.split(',')
                .nth(1)
                .unwrap()
                .trim_matches('"')
                .parse()
                .unwrap()
        });
    let id = ids.next();
    assert!(ids.next().is_none());
    id
}

struct Startup;
impl Drop for Startup {
    fn drop(&mut self) {
        let _ = desktop::set_startup(false);
    }
}

fn reset(app: &mut Client, action: Action) {
    assert!(!desktop::startup().unwrap());
    let guard = Startup;
    desktop::set_startup(true).unwrap();
    assert!(desktop::startup().unwrap());
    app.options.startup = Some(true);
    app.maintenance.confirm = Some(action);
    app.maintenance.acknowledged = action == ERASE;
    app.execute_maintenance(Request::run);
    assert!(app.maintenance.task.is_some());
    let ctx = Context::default();
    wait(|| !app.poll_reset(&ctx));
    assert_eq!(app.options.startup, Some(false));
    assert!(!desktop::startup().unwrap());
    drop(guard);
}

#[test]
#[ignore = "HappRS-P3 only, temporary Run value, live 8bit WinINet/TUN"]
fn p71_guest() {
    let (mut db, source, id) = routes::snapshot();
    assert!(pid().is_none());
    let net = Network::read().unwrap();
    let proxy = Windows.read().unwrap();
    assert_eq!(proxy.flags & 2, 0);
    let ip = ("example.com", 443)
        .to_socket_addrs()
        .unwrap()
        .find(|a| a.is_ipv4())
        .unwrap()
        .ip();
    assert!(curl(ip));
    routes::activate(&mut db, source, vec![], routing::Action::Proxy);
    let load =
        |db: &mut rusqlite::Connection| storage::load_with(db, false, platform::protect).unwrap();
    let mut data = load(&mut db);
    data.selected = Some(id);
    data.expanded = true;
    storage::save(&mut db, &data).unwrap();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.enable_xray();
    app.labels.insert(id, flags::Label::parse("8bit", None));
    reset(&mut app, SETTINGS);
    let saved = load(&mut db);
    assert!(!saved.expanded && saved.selected == Some(id));
    assert_eq!(saved.groups.len(), app.data.groups.len());
    {
        let tx = db.transaction().unwrap();
        let profile = routing::for_node(&tx, id, platform::protect)
            .unwrap()
            .unwrap();
        assert!(profile.name == "P63" && profile.fallback == routing::Action::Proxy);
    }
    println!("Run on/off, reset, selection and profile OK");
    let restored = || {
        assert!(pid().is_none());
        assert!(Windows.read().unwrap() == proxy);
        wait(|| Network::read().is_ok_and(|n| n == net));
    };
    let poll = |app: &mut Client| {
        let w = app.worker.as_mut().unwrap();
        w.poll(&mut app.session_state);
        assert_eq!(w.error(), None);
        app.session_state.phase()
    };
    let mut report = String::from("8bit / Run on-off / settings reset + profile OK\n");
    for tun in [false, true] {
        app.options.tun.enabled = tun;
        if tun {
            app.options.tun.exclude = "192.0.2.0/24".into();
        }
        let mut server = app.displayed().unwrap();
        let mut previous = None;
        for restart in [false, true] {
            assert_eq!(server.id, id);
            app.toggle(Some(&server));
            wait(|| matches!(poll(&mut app), Phase::Connected(a, _) if a.server == id));
            let current = pid().unwrap();
            assert_ne!(previous, Some(current));
            previous = Some(current);
            report.push_str(&format!(
                "TUN={tun} restart={restart} PID={current} HTTPS + proxy bytes OK\n"
            ));
            let active = Windows.read().unwrap();
            if tun {
                assert!(active == proxy && Network::read().unwrap() != net);
            } else {
                assert!(active.flags == 3 && active.server == "127.0.0.1:10809");
            }
            assert!(app.unavailable(ERASE).is_some());
            thread::sleep(Duration::from_secs(1));
            assert!(matches!(poll(&mut app), Phase::Connected(..)));
            let bytes = || {
                app.worker
                    .as_ref()
                    .unwrap()
                    .traffic()
                    .total
                    .proxy
                    .unwrap_or_default()
            };
            let before = bytes();
            if !routes::request(tun, ip, false) {
                println!("Checking independent HTTPS control");
                assert!(routes::https(
                    tun,
                    None,
                    "https://1.1.1.1/cdn-cgi/trace",
                    "h=1.1.1.1",
                    false
                ));
                report.push_str("Independent HTTPS control used\n");
            }
            wait(|| {
                let after = bytes();
                after.up > before.up && after.down > before.down
            });
            assert!(matches!(poll(&mut app), Phase::Connected(..)));
            println!("TUN={tun} restart={restart} PID={current} HTTPS + proxy bytes OK");
            if !restart {
                app.maintenance.confirm = Some(Restart);
                app.execute_maintenance(Request::run);
                assert_eq!(app.pending_switch, Some(id));
            } else if tun {
                app.maintenance.confirm = Some(Tunnel);
                app.execute_maintenance(Request::run);
                assert!(app.maintenance.recovering);
            } else {
                app.toggle(None);
            }
            wait(|| poll(&mut app) == Phase::Idle);
            restored();
            if !restart {
                server = app.take_switch(false).unwrap();
            }
        }
        app.poll_tunnel_reset();
        assert!(!app.options.tun.enabled && app.options.tun.exclude.is_empty());
        assert!(curl(ip));
        println!("TUN={tun} routes/DNS/WinINet restored, direct HTTPS OK");
    }
    reset(&mut app, ERASE);
    drop(db);
    let mut db = rusqlite::Connection::open(platform::database(false).unwrap()).unwrap();
    let empty = load(&mut db);
    assert!(empty.groups.is_empty() && empty.selected.is_none());
    for table in ["nodes", "sources", "secrets", "route_sets"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    restored();
    assert!(!desktop::startup().unwrap());
    report.push_str("Routes, DNS, WinINet restored / direct HTTPS OK\nTUN reset / Run off / disposable catalog empty");
    let result = std::path::PathBuf::from(std::env::var_os("HAPPRS_P71_RESULT").unwrap());
    std::fs::File::create_new(result)
        .unwrap()
        .write_all(report.as_bytes())
        .unwrap();
    println!("P71 passed: TUN reset, Run off, disposable catalog empty");
}

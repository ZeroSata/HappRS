//! Explicit Hyper-V test. No credentials, response bodies or addresses in output.
mod recovery;
pub(crate) mod routes;
use super::*;
use crate::platform::{proxy::Backend, tun::Network};
use happrs::{
    engine::tun::Options,
    session::{Effect, Session},
};
use std::{
    net::{IpAddr, ToSocketAddrs},
    process::Command,
    thread,
};

fn selected() -> (i64, Option<i64>) {
    let mut db = rusqlite::Connection::open_with_flags(
        platform::database(false).unwrap(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let catalog = storage::load_with(&mut db, false, platform::protect).unwrap();
    let id = catalog.selected.expect("Select an 8bit server first");
    let group = catalog
        .groups
        .iter()
        .find(|g| g.remote && g.nodes.iter().any(|n| n.id == id))
        .expect("Select a subscription node");
    let is_8bit = |s: &str| {
        s.to_ascii_lowercase()
            .replace([' ', '-'], "")
            .contains("8bit")
    };
    assert!(
        is_8bit(&group.name) || group.details.title.as_deref().is_some_and(is_8bit),
        "Selected source is not marked 8bit"
    );
    assert!(
        group
            .details
            .expires
            .is_some_and(|end| end > crate::schedule::now()),
        "Subscription expired or expiry unknown"
    );
    assert!(
        group.details.unlimited
            || group
                .details
                .used
                .zip(group.details.limit)
                .is_none_or(|(used, limit)| limit == 0 || used < limit),
        "Quota exhausted"
    );
    println!("8bit: selected, not expired, quota OK");
    let alternative = group
        .nodes
        .iter()
        .find(|n| {
            n.id != id
                && n.description == "VLESS / TCP / REALITY"
                && (n.name.contains("Финляндия") || n.name.contains("Finland"))
        })
        .map(|n| n.id);
    (id, alternative)
}
pub(crate) fn system(name: &str) -> Command {
    Command::new(
        Path::new(&std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join(name),
    )
}
fn ipv6() -> Option<IpAddr> {
    let out=system(r"WindowsPowerShell\v1.0\powershell.exe").args(["-NoProfile","-NonInteractive","-Command","Resolve-DnsName example.com -Type AAAA -DnsOnly | Select-Object -ExpandProperty IPAddress"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .find(|a| a.is_ipv6() && !a.is_loopback() && !a.is_unspecified())
}
pub(crate) fn curl(ip: IpAddr) -> bool {
    let addr = if ip.is_ipv6() {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    let result = system("curl.exe")
        .args([
            "-q",
            "--noproxy",
            "*",
            "--silent",
            "--max-time",
            "20",
            "--max-filesize",
            "16384",
            "--resolve",
            &format!("example.com:443:{addr}"),
            "--write-out",
            "\\n%{time_connect} %{time_appconnect} %{http_code}",
            "https://example.com/",
        ])
        .output()
        .unwrap();
    if !result.status.success() {
        let out = String::from_utf8_lossy(&result.stdout);
        let timings = out
            .lines()
            .last()
            .unwrap_or("")
            .split_whitespace()
            .take(2)
            .filter_map(|s| s.parse::<f64>().ok())
            .collect::<Vec<_>>();
        println!(
            "curl exit {:?}, TCP/TLS seconds {timings:?}",
            result.status.code()
        );
        return false;
    }
    let body = String::from_utf8_lossy(&result.stdout);
    body.ends_with("200") && body.contains("Example Domain")
}
fn app(ip: IpAddr) -> bool {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let c = reqwest::Client::builder()
                .no_proxy()
                .resolve("example.com", (ip, 443).into())
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap();
            let Ok(mut r) = c.get("https://example.com/").send().await else {
                return false;
            };
            if r.status() != 200 {
                return false;
            }
            let mut body = Vec::new();
            loop {
                match r.chunk().await {
                    Ok(Some(chunk)) if body.len() + chunk.len() <= 16384 => {
                        body.extend_from_slice(&chunk)
                    }
                    Ok(None) => return String::from_utf8_lossy(&body).contains("Example Domain"),
                    _ => return false,
                }
            }
        })
}
fn probe(engine: &Xray, label: &str, direct: bool, request: impl FnOnce() -> bool) -> bool {
    let before = engine.counters();
    let ok = request();
    thread::sleep(Duration::from_millis(450));
    let after = engine.counters();
    let delta = |old: Option<Bytes>, new: Option<Bytes>| {
        let a = old.unwrap_or_default();
        let b = new.unwrap_or_default();
        (b.up.saturating_sub(a.up), b.down.saturating_sub(a.down))
    };
    let p = delta(before.proxy, after.proxy);
    let d = delta(before.direct, after.direct);
    println!("{label}: response verified={ok}, proxy={p:?} direct={d:?}");
    let (up, down) = if direct { d } else { p };
    ok && up > 0 && down > 0 && (direct || d == (0, 0))
}
fn wait_resume(engine: &mut Xray) -> bool {
    println!("READY FOR SLEEP. Press Enter AFTER resume (180 s timeout).");
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(
            std::io::stdin()
                .read_line(&mut String::new())
                .is_ok_and(|n| n > 0),
        );
    });
    let start = Instant::now();
    loop {
        assert_eq!(engine.poll(), Ok(Health::Connected));
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(yes) => return yes,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if start.elapsed() < Duration::from_secs(180) => {}
            _ => return false,
        }
    }
}
#[test]
#[ignore = "HappRS-P3 only: uses selected 8bit subscription, changes guest routes and DNS"]
fn p61_guest() {
    super::lab::require_guest();
    assert!(std::env::var("HAPPRS_LIVE_TUN").as_deref() == Ok("8bit"));
    let (mut id, alternative) = selected();
    let proxy = wininet::Windows.read().unwrap();
    assert_eq!(proxy.flags & 2, 0);
    let v4 = ("example.com", 443)
        .to_socket_addrs()
        .unwrap()
        .find(|a| a.is_ipv4())
        .unwrap()
        .ip();
    let v6 = ipv6();
    println!(
        "AAAA available={}, baseline HTTPS={}",
        v6.is_some(),
        curl(v4)
    );
    let mut results = [false; 7];
    for (excluded, alternate) in [(true, false), (false, false), (false, true)] {
        if alternate {
            if results[0] {
                continue;
            }
            let Some(other) = alternative else { continue };
            println!("Retrying with a Finland node from the same 8bit group");
            id = other;
        }
        let Effect::Launch(a) = Session::default().start(Some(id), 10808, 10809).unwrap() else {
            panic!()
        };
        let mut engine = Xray::new(Options {
            enabled: true,
            dual: excluded,
            processes: if excluded {
                "curl.exe".into()
            } else {
                String::new()
            },
            ..Default::default()
        });
        engine.launch(a).unwrap();
        let before = engine.tunnel.as_ref().unwrap().baseline();
        while engine.poll().unwrap() != Health::Connected {
            thread::sleep(Duration::from_millis(100))
        }
        thread::sleep(Duration::from_secs(2));
        println!("TUN ready: dual={excluded}, curl excluded={excluded}");
        if excluded {
            results[1] = probe(&engine, "curl IPv4", true, || curl(v4));
            results[2] = probe(&engine, "app IPv4", false, || app(v4));
            results[3] = v6.is_some_and(|ip| probe(&engine, "app IPv6", false, || app(ip)));
            if wait_resume(&mut engine) {
                engine.checked = None;
                assert_eq!(engine.poll(), Ok(Health::Connected));
                results[4] = probe(&engine, "resumed app", false, || app(v4));
                results[5] = probe(&engine, "resumed curl", true, || curl(v4));
                results[6] = v6.is_some_and(|ip| probe(&engine, "resumed IPv6", false, || app(ip)));
            }
        } else {
            results[0] = probe(&engine, "curl IPv4", false, || curl(v4));
            if !results[0] {
                probe(&engine, "app IPv4 diagnostic", false, || app(v4));
                results[0] = probe(&engine, "curl IPv4 retry", false, || curl(v4));
            }
        }
        let start = Instant::now();
        engine.stop().unwrap();
        println!("Adapter removed in {:.1}s", start.elapsed().as_secs_f32());
        assert!(wininet::Windows.read().unwrap() == proxy);
        assert!(
            (0..50).any(|_| {
                thread::sleep(Duration::from_millis(100));
                Network::read().is_ok_and(|n| n == before)
            }),
            "Baseline routes or DNS differ"
        );
        println!("Routes, DNS and WinINet restored");
    }
    let restored = curl(v4);
    println!("Final direct HTTPS={restored}");
    assert!(restored);
    assert!(results.iter().all(|ok| *ok), "Probe results: {results:?}");
}

//! P65. Literal IP for GeoIP, hostname (TLS SNI in TUN) for GeoSite.
//! No address, trace body or DNS response is printed.
use super::*;
use Action::{Block, Direct, Proxy};

struct Target {
    kind: Kind,
    category: &'static str,
    miss: &'static str,
    example: Option<IpAddr>,
    url: &'static str,
    marker: &'static str,
}
impl Target {
    fn request(&self, tun: bool, blocked: bool) -> bool {
        https(tun, self.example, self.url, self.marker, blocked)
    }

    fn rule(&self, action: Action, miss: bool) -> Rule {
        Rule {
            kind: self.kind,
            value: if miss { self.miss } else { self.category }.into(),
            action,
        }
    }

    fn verify(&self, engine: &Xray, tun: bool, expected: Action) -> bool {
        if expected == Block {
            self.request(tun, true) && self.request(tun, true)
        } else {
            probe(engine, self.category, expected == Direct, || {
                self.request(tun, false)
            })
        }
    }
}

fn targets() -> [Target; 2] {
    let literal = [
        Target {
            kind: Kind::GeoIp,
            category: "cloudflare",
            miss: "private",
            example: None,
            url: "https://1.1.1.1/cdn-cgi/trace",
            marker: "h=1.1.1.1",
        },
        Target {
            kind: Kind::GeoIp,
            category: "google",
            miss: "private",
            example: None,
            url: "https://8.8.8.8/resolve?name=example.com&type=A",
            marker: "example.com.",
        },
    ]
    .into_iter()
    .find(|t| t.request(true, false))
    .expect("No direct IP control");
    let site = Target {
        kind: Kind::GeoSite,
        category: "test",
        miss: "google",
        example: Some(
            ("example.com", 443)
                .to_socket_addrs()
                .unwrap()
                .find(|a| a.is_ipv4())
                .unwrap()
                .ip(),
        ),
        url: "https://example.com/",
        marker: "Example Domain",
    };
    assert!(site.request(true, false), "No direct domain control");
    println!(
        "Direct controls OK: GeoIP={} GeoSite={}",
        literal.category, site.category
    );
    [literal, site]
}

#[test]
#[ignore = "HappRS-P3 only, real 8bit categories via guest WinINet and TUN"]
fn p65_guest() {
    let (mut db, source, id) = snapshot();
    let net = Network::read().unwrap();
    let proxy = wininet::Windows.read().unwrap();
    assert_eq!(proxy.flags & 2, 0);
    let [ip, site] = targets();
    let exe = std::env::current_exe().unwrap();
    let mut results = Vec::new();
    for tun in [false, true] {
        let mode = if tun { "TUN" } else { "WinINet" };
        for (case, ip_action, site_action, fallback, miss) in [
            ("P/D", Proxy, Direct, Block, false),
            ("D/P", Direct, Proxy, Block, false),
            ("B/B", Block, Block, Direct, false),
            ("miss", Block, Block, Direct, true),
        ] {
            let mut editor = Editor::open(&db, source, platform::protect).unwrap();
            editor.profiles = Profiles {
                assets: None,
                active: Some(0),
                items: vec![Profile {
                    name: "P65".into(),
                    fallback,
                    rules: vec![ip.rule(ip_action, miss), site.rule(site_action, miss)],
                }],
            };
            crate::xray::geo::prepare(&mut editor.profiles, exe.parent()).unwrap();
            editor.save(&mut db, platform::protect).unwrap();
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
            let left = ip.verify(&engine, tun, if miss { fallback } else { ip_action });
            let right = site.verify(&engine, tun, if miss { fallback } else { site_action });
            assert_eq!(engine.poll(), Ok(Health::Connected));
            engine.stop().unwrap();
            assert!(wininet::Windows.read().unwrap() == proxy);
            assert!((0..50).any(|_| {
                thread::sleep(Duration::from_millis(100));
                Network::read().is_ok_and(|n| n == net)
            }));
            assert!(
                ip.request(true, false) && site.request(true, false),
                "Direct control after stop failed"
            );
            println!("{mode} {case} IP={left} Site={right} restored");
            results.push((mode, case, left, right));
        }
    }
    for (mode, case, left, right) in &results {
        println!("{mode} {case} IP={left} Site={right}");
    }
    assert!(results.iter().all(|r| r.2 && r.3));
    println!(
        "P65 OK: {}, test; 8 sessions; DNS/routes/WinINet restored",
        ip.category
    );
}

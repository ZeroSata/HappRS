//! P62: explicit, interactive Hyper-V acceptance only.
use super::*;
use crate::platform::{proxy::Settings, tun::Tunnel};
use std::net::{Ipv4Addr, UdpSocket};

fn guest() {
    crate::xray::lab::require_guest();
    assert!(std::env::var("HAPPRS_RECOVERY_CHECK").as_deref() == Ok("P62"));
}
fn restored(network: &Network, proxy: &Settings, seconds: u64) -> bool {
    let start = Instant::now();
    loop {
        if Network::read().is_ok_and(|v| &v == network)
            && wininet::Windows.read().is_ok_and(|v| &v == proxy)
        {
            println!(
                "Routes, DNS, WinINet match baseline in {:.1}s",
                start.elapsed().as_secs_f32()
            );
            return true;
        }
        if start.elapsed() >= Duration::from_secs(seconds) {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
}
#[test]
#[ignore = "P62 guest before UAC"]
fn no_admin() {
    guest();
    let before = Network::read().unwrap();
    let proxy = wininet::Windows.read().unwrap();
    let dll = std::env::current_exe()
        .unwrap()
        .with_file_name("wintun.dll");
    let plan = Options {
        enabled: true,
        ..Default::default()
    }
    .plan()
    .unwrap()
    .unwrap();
    let denied = matches!(
        Tunnel::open(&dll, verified_hash(&dll, WINTUN).unwrap(), plan),
        Err(Error::TunAdmin)
    );
    assert!(denied && restored(&before, &proxy, 5));
    println!("TunAdmin confirmed without side effects");
}
fn start_tunnel(id: i64, exclude: String) -> Xray {
    let Effect::Launch(a) = Session::default().start(Some(id), 10808, 10809).unwrap() else {
        panic!()
    };
    let mut engine = Xray::new(Options {
        enabled: true,
        exclude,
        ..Default::default()
    });
    engine.launch(a).unwrap();
    while engine.poll().unwrap() != Health::Connected {
        thread::sleep(Duration::from_millis(100))
    }
    thread::sleep(Duration::from_secs(2));
    engine
}
fn address() -> Ipv4Addr {
    ("example.com", 443)
        .to_socket_addrs()
        .unwrap()
        .find_map(|s| match s.ip() {
            IpAddr::V4(v) if !v.is_loopback() && !v.is_private() && !v.is_unspecified() => Some(v),
            _ => None,
        })
        .expect("Need public A record")
}
fn subnet(ip: Ipv4Addr) -> String {
    let [a, b, c, _] = ip.octets();
    format!("{a}.{b}.{c}.0/24")
}
#[test]
fn subnet_uses_network_address() {
    assert_eq!(subnet(Ipv4Addr::new(192, 0, 2, 193)), "192.0.2.0/24");
}
// One ordinary DNS A query to the configured resolver, without logging DNS data.
fn dns(tcp: bool) -> std::io::Result<bool> {
    let query =
        b"\x43\x52\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";
    let dest = std::net::SocketAddr::from(([1, 1, 1, 1], 53));
    let timeout = Duration::from_secs(8);
    let mut buf = [0u8; 4096];
    let n = if tcp {
        let mut s = TcpStream::connect_timeout(&dest, timeout)?;
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        s.write_all(&(query.len() as u16).to_be_bytes())?;
        s.write_all(query)?;
        let mut size = [0; 2];
        s.read_exact(&mut size)?;
        let n = u16::from_be_bytes(size) as usize;
        if n > buf.len() {
            return Ok(false);
        }
        s.read_exact(&mut buf[..n])?;
        n
    } else {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        s.set_read_timeout(Some(timeout))?;
        s.connect(dest)?;
        s.send(query)?;
        s.recv(&mut buf)?
    };
    Ok(n > query.len()
        && buf[..2] == query[..2]
        && buf[2] & 0x82 == 0x80
        && buf[3] & 15 == 0
        && buf[4..6] == [0, 1]
        && buf[6..8] != [0, 0]
        && buf[12..query.len()] == query[12..])
}
#[test]
#[ignore = "P62 guest only with temporary IPv6 unbinding"]
fn ipv4_only() {
    guest();
    assert!(std::env::var("HAPPRS_IPV4_ONLY").as_deref() == Ok("Ethernet"));
    let (id, _) = selected();
    let ip = address();
    let before = Network::read().unwrap();
    let proxy = wininet::Windows.read().unwrap();
    let mut engine = start_tunnel(id, String::new());
    let control = probe(&engine, "IPv4 control", false, || app(ip.into()));
    engine.stop().unwrap();
    assert!(restored(&before, &proxy, 60));
    let mut engine = start_tunnel(id, format!("{},1.1.1.0/24", subnet(ip)));
    let bypass = probe(&engine, "IPv4 /24", true, || app(ip.into()));
    let query = |tcp| {
        dns(tcp).unwrap_or_else(|e| {
            println!("DNS I/O: {:?}, OS {:?}", e.kind(), e.raw_os_error());
            false
        })
    };
    let udp = probe(&engine, "DNS UDP/53", false, || query(false));
    let tcp = probe(&engine, "DNS TCP/53", false, || query(true));
    let system_lookup = probe(&engine, "Windows resolver", false, || {
        system(r"WindowsPowerShell\v1.0\powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "if (!(Resolve-DnsName example.org -Type A -DnsOnly -NoHostsFile -QuickTimeout -ErrorAction Stop | Where-Object Type -eq A)) { exit 1 }"])
            .output().is_ok_and(|o|o.status.success())
    });
    engine.stop().unwrap();
    assert!(restored(&before, &proxy, 60));
    println!("IPv4 control={control} subnet={bypass} DNS UDP={udp} TCP={tcp}");
    assert!(control && bypass && udp && tcp && system_lookup);
}

fn core_pid(parent: u32) -> Option<u32> {
    let command = format!(
        "Get-CimInstance Win32_Process -Filter \"Name='xray.exe' AND ParentProcessId={parent}\" | Select-Object -ExpandProperty ProcessId"
    );
    let out = system(r"WindowsPowerShell\v1.0\powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}
fn crash(id: i64, before: &Network, proxy: &Settings) -> bool {
    let ip = address();
    let plan = Options {
        enabled: true,
        ..Default::default()
    }
    .plan()
    .unwrap()
    .unwrap();
    let exe = std::env::current_exe()
        .unwrap()
        .with_file_name("happrs.exe");
    println!("GUI: select Xray TUN IPv4, then connect the selected 8bit server.");
    let mut client = Command::new(exe)
        .args(["--xray", "--wgpu"])
        .spawn()
        .unwrap();
    let start = Instant::now();
    let pid = loop {
        if client.try_wait().unwrap().is_some() {
            println!("GUI exited before connection");
            return false;
        }
        if start.elapsed() > Duration::from_secs(300) {
            println!("GUI timed out. Close it manually.");
            return false;
        }
        if Network::read().is_ok_and(|n| n.active_tunnel(&plan))
            && let Some(pid) = core_pid(client.id())
            && wininet::owns(pid, [10808, 10809]).unwrap_or(false)
        {
            break pid;
        }
        thread::sleep(Duration::from_millis(500));
    };
    let active = app(ip.into());
    println!("TUN active, HTTPS={active}. Terminating only our GUI.");
    client.kill().unwrap();
    client.wait().unwrap();
    let matched = restored(before, proxy, 120);
    let exited = core_pid(client.id()).is_none()
        && system("tasklist.exe")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .is_ok_and(|o| {
                o.status.success()
                    && !String::from_utf8_lossy(&o.stdout)
                        .to_ascii_lowercase()
                        .contains("xray.exe")
            });
    let free = [10808, 10809]
        .into_iter()
        .all(|p| TcpListener::bind(("127.0.0.1", p)).is_ok());
    let online = curl(ip.into());
    println!("After crash: baseline={matched} core gone={exited} ports free={free} HTTPS={online}");
    if !(matched && exited && free && online) {
        return false;
    }
    let mut engine = start_tunnel(id, String::new());
    let again = probe(&engine, "reconnect", false, || app(ip.into()));
    engine.stop().unwrap();
    restored(before, proxy, 60) && again && active
}
#[test]
#[ignore = "Interactive P62 guest only. Changes Ethernet binding and terminates its own GUI."]
fn matrix() {
    guest();
    let (id, _) = selected();
    let before = Network::read().unwrap();
    let proxy = wininet::Windows.read().unwrap();
    assert_eq!(proxy.flags & 2, 0);
    assert!(curl(address().into()));
    let status = system(r"WindowsPowerShell\v1.0\powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("../../../tools/lab/P62Binding.ps1"),
        ])
        .env("HAPPRS_TEST_IMAGE", std::env::current_exe().unwrap())
        .status()
        .unwrap();
    assert!(
        restored(&before, &proxy, 60),
        "Check guest network before proceeding"
    );
    let recovery = crash(id, &before, &proxy);
    println!(
        "P62: IPv4/subnet/DNS={} crash/reconnect={recovery}",
        status.success()
    );
    assert!(status.success() && recovery);
}

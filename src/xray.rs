// Windows adapter for the real core.
pub(crate) mod geo;
use crate::platform::{self, proxy::Lease, wininet};
use happrs::engine::traffic::{Bytes, Counters};
use happrs::{
    engine::{Engine, EngineError as Error, Health, config::ValidatedConfig, isolated},
    session::{Attempt, Ports},
    storage,
};
use process_wrap::std::{ChildWrapper, CommandWrap};
use std::{
    fs::File,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use windows::Security::Cryptography::{Core::HashAlgorithmProvider, CryptographicBuffer};

const SHA256: &str = "ae822a90c80378365c4656b6606b3f226d36aa7cd4c1255c37fb8f031fcab3eb";
const WINTUN: &str = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";
fn verified(file: &Path) -> Option<File> {
    verified_hash(file, SHA256)
}
fn verified_hash(file: &Path, expected: &str) -> Option<File> {
    let (image, digest) = hashed(file, u64::MAX)?;
    digest.eq_ignore_ascii_case(expected).then_some(image)
}
fn hashed(file: &Path, limit: u64) -> Option<(File, String)> {
    // FILE_SHARE_READ denies replacement/writes through process creation.
    let mut image = File::options().read(true).share_mode(1).open(file).ok()?;
    if !(1..=limit).contains(&image.metadata().ok()?.len()) {
        return None;
    }
    let hash = HashAlgorithmProvider::OpenAlgorithm(&"SHA256".into())
        .ok()?
        .CreateHash()
        .ok()?;
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = image.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hash.Append(&CryptographicBuffer::CreateFromByteArray(&buf[..n]).ok()?)
            .ok()?;
    }
    let digest = CryptographicBuffer::EncodeToHexString(&hash.GetValueAndReset().ok()?).ok()?;
    Some((image, String::from_utf16(&digest).ok()?))
}
struct Core {
    _assets: Option<geo::Bundle>,
    child: Box<dyn ChildWrapper>,
    ports: Ports,
    metrics: u16,
    started: Instant,
}
impl Core {
    #[cfg(test)]
    fn spawn(path: &Path, config: ValidatedConfig) -> Result<Self, Error> {
        Self::start(path, config, None, None)
    }
    fn start(
        path: &Path,
        config: ValidatedConfig,
        tun: Option<&happrs::engine::tun::Plan>,
        assets: Option<geo::Bundle>,
    ) -> Result<Self, Error> {
        let _verified = verified(path).ok_or(Error::Integrity)?;
        let ports = config.attempt().ports;
        for addr in [ports.socks, ports.http] {
            let _probe = TcpListener::bind(addr).map_err(|_| Error::Occupied)?;
        }
        let metrics = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Error::Occupied)?;
        let port = metrics.local_addr().map_err(|_| Error::Occupied)?.port();
        let bytes = config.for_session(port, tun).map_err(Error::Config)?;
        let mut command = CommandWrap::with_new(path, |cmd| {
            if let Some(bundle) = &assets {
                bundle.configure(cmd);
            }
            cmd.args(["run", "-config", "stdin:", "-format", "json"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        });
        isolated(&mut command);
        drop(metrics);
        let mut child = command.spawn().map_err(|_| Error::Spawn)?;
        child
            .stdin()
            .take()
            .ok_or(Error::Spawn)?
            .write_all(&bytes)
            .map_err(|_| Error::Exited)?;
        Ok(Self {
            _assets: assets,
            child,
            ports,
            metrics: port,
            started: Instant::now(),
        })
    }
    fn alive(&mut self) -> Result<(), Error> {
        if self.child.try_wait().map_err(|_| Error::Exited)?.is_some() {
            return Err(Error::Exited);
        }
        Ok(())
    }
    fn owns(&self) -> Result<bool, Error> {
        wininet::owns(
            self.child.id(),
            [self.ports.socks.port(), self.ports.http.port()],
        )
    }
    fn sample(&self) -> Option<Counters> {
        if !wininet::owns(self.child.id(), [self.metrics]).ok()? {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], self.metrics));
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(100)).ok()?;
        stream
            .set_write_timeout(Some(Duration::from_millis(50)))
            .ok()?;
        // HTTP/1.0 requests a close-delimited response without chunk framing.
        stream
            .write_all(b"GET /debug/vars HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .ok()?;
        let mut response = Vec::new();
        let mut buf = [0; 4096];
        loop {
            stream
                .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
                .ok()?;
            let n = stream.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            if response.len() + n > 128 * 1024 {
                return None;
            }
            response.extend_from_slice(&buf[..n]);
        }
        parse_metrics(&response)
    }
    fn ready(&mut self) -> Result<bool, Error> {
        self.alive()?;
        if self.started.elapsed() > Duration::from_secs(12) {
            return Err(Error::Timeout);
        }
        if !self.owns()? {
            return Ok(false);
        }
        let timeout = Duration::from_millis(300);
        let exchange = |addr, request: &[u8], expected: &[u8]| -> std::io::Result<bool> {
            let mut socket = TcpStream::connect_timeout(&addr, timeout)?;
            socket.set_read_timeout(Some(timeout))?;
            socket.set_write_timeout(Some(timeout))?;
            socket.write_all(request)?;
            let mut reply = vec![0; expected.len()];
            socket.read_exact(&mut reply)?;
            Ok(reply == expected)
        };
        // Neither handshake designates an upstream destination.
        let socks = exchange(self.ports.socks.into(), &[5, 1, 0], &[5, 0]);
        let http = exchange(
            self.ports.http.into(),
            b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n",
            b"HTTP/",
        );
        Ok(socks.unwrap_or(false) && http.unwrap_or(false))
    }
    fn terminate(&mut self) -> Result<(), Error> {
        if self.child.try_wait().map_err(|_| Error::Cleanup)?.is_none() {
            self.child.start_kill().map_err(|_| Error::Cleanup)?;
            let start = Instant::now();
            while self.child.try_wait().map_err(|_| Error::Cleanup)?.is_none() {
                if start.elapsed() > Duration::from_secs(3) {
                    return Err(Error::Cleanup);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    }
}
fn parse_metrics(response: &[u8]) -> Option<Counters> {
    let (headers, body) = std::str::from_utf8(response).ok()?.split_once("\r\n\r\n")?;
    if headers.split_whitespace().nth(1)? != "200" {
        return None;
    }
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let read = |tag: &str| {
        let v = &json["stats"]["outbound"][tag];
        Some(Bytes {
            down: v["downlink"].as_u64()?,
            up: v["uplink"].as_u64()?,
        })
    };
    Some(Counters {
        proxy: read("proxy"),
        direct: read("direct"),
    })
}
#[derive(Default)]
pub struct Xray {
    options: happrs::engine::tun::Options,
    tunnel: Option<platform::tun::Tunnel>,
    lease: Option<Lease>,
    core: Option<Core>,
    state: Option<Health>,
    checked: Option<Instant>,
}
impl Xray {
    pub fn new(options: happrs::engine::tun::Options) -> Self {
        let mut engine = Self::default();
        engine.options = options;
        engine
    }
}
impl Engine for Xray {
    fn counters(&self) -> Counters {
        self.core
            .as_ref()
            .and_then(Core::sample)
            .unwrap_or_default()
    }
    fn launch(&mut self, attempt: Attempt) -> Result<(), Error> {
        if self.lease.is_some() || self.core.is_some() {
            return Err(Error::Busy);
        }
        self.lease = Some(Lease::open()?);
        self.lease.as_ref().ok_or(Error::Journal)?.recover()?;
        let db = rusqlite::Connection::open_with_flags(
            platform::database(false).map_err(|_| Error::Profile)?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|_| Error::Profile)?;
        let db = db.unchecked_transaction().map_err(|_| Error::Profile)?;
        let input = storage::server_profile(&db, attempt.server, |blob| {
            platform::protect(blob, false).ok()
        })
        .ok_or(Error::Profile)?;
        let route = happrs::routing::resolve(&db, attempt.server, platform::protect)
            .map_err(|_| Error::Routing)?;
        db.commit().map_err(|_| Error::Profile)?;
        let assets = route
            .as_ref()
            .and_then(|r| r.assets.as_ref())
            .map(geo::open)
            .transpose()
            .map_err(|_| Error::Routing)?;
        let config = ValidatedConfig::parse(attempt, &input)
            .map_err(Error::Config)?
            .with_routing(route.map(|r| r.profile));
        let path = std::env::current_exe()
            .map_err(|_| Error::Spawn)?
            .with_file_name("xray.exe");
        if let Some(plan) = self.options.plan()? {
            let dll = path.with_file_name("wintun.dll");
            let file = verified_hash(&dll, WINTUN).ok_or(Error::TunDriver)?;
            self.tunnel = Some(platform::tun::Tunnel::open(&dll, file, plan)?);
        }
        self.core = Some(Core::start(
            &path,
            config,
            self.tunnel.as_ref().map(|t| &t.plan),
            assets,
        )?);
        self.state = Some(Health::Starting);
        Ok(())
    }
    fn poll(&mut self) -> Result<Health, Error> {
        let core = self.core.as_mut().ok_or(Error::Exited)?;
        let lease = self.lease.as_ref().ok_or(Error::Journal)?;
        core.alive()?;
        let state = match self.state.ok_or(Error::Exited)? {
            Health::Starting if core.ready()? => Health::Ready,
            Health::Starting => Health::Starting,
            Health::Ready => {
                if !core.owns()? {
                    return Err(Error::Protocol);
                }
                if let Some(tun) = &self.tunnel {
                    if !tun.ready()? {
                        if core.started.elapsed() > Duration::from_secs(15) {
                            return Err(Error::TunNetwork);
                        }
                        return Ok(Health::Ready);
                    }
                } else {
                    lease.apply(core.ports.http.port())?;
                }
                core.alive()?;
                self.checked = Some(Instant::now());
                Health::Connected
            }
            Health::Connected => {
                if self
                    .checked
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
                {
                    if !core.owns()? {
                        return Err(Error::Protocol);
                    }
                    if let Some(tun) = &self.tunnel {
                        if !tun.ready()? {
                            return Err(Error::TunNetwork);
                        }
                    } else {
                        lease.verify(core.ports.http.port())?;
                    }
                    self.checked = Some(Instant::now());
                }
                Health::Connected
            }
        };
        self.state = Some(state);
        Ok(state)
    }
    fn stop(&mut self) -> Result<(), Error> {
        if self.tunnel.is_none()
            && let Some(lease) = &self.lease
        {
            lease.recover().map_err(|_| Error::Journal)?;
        }
        if let Some(core) = &mut self.core {
            core.terminate()?;
        }
        self.core = None;
        if let Some(tun) = &mut self.tunnel {
            tun.release()?
        }
        self.tunnel = None;
        self.lease = None;
        self.state = None;
        Ok(())
    }
}
impl Drop for Xray {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use happrs::session::{Effect, Session};
    #[test]
    fn rejects_wrong_binary() {
        assert!(verified(&std::env::current_exe().unwrap()).is_none());
    }
    #[test]
    fn stats_keep_directions_and_missing_tags_separate() {
        let stats=parse_metrics(b"HTTP/1.0 200 OK\r\n\r\n{\"stats\":{\"outbound\":{\"proxy\":{\"uplink\":12,\"downlink\":20},\"direct\":{\"downlink\":1,\"uplink\":0}}}}").unwrap();
        assert_eq!(stats.proxy, Some(Bytes { up: 12, down: 20 }));
        assert_eq!(stats.direct, Some(Bytes { up: 0, down: 1 }));
        assert!(parse_metrics(b"HTTP/1.0 403 Forbidden\r\n\r\n{}").is_none());
        assert!(
            parse_metrics(b"HTTP/1.0 200 OK\r\n\r\n{}")
                .unwrap()
                .proxy
                .is_none()
        );
    }
    #[test]
    #[ignore = "requires the pinned Xray binary, loopback only"]
    fn real_core_local_only() {
        let path = std::env::current_dir()
            .unwrap()
            .join("target/vm-lab/p34-core/xray.exe");
        let port = || TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let sockets = [port(), port()];
        let [a, b] = sockets.each_ref().map(|s| s.local_addr().unwrap().port());
        let Effect::Launch(attempt) = Session::default().start(Some(1), a, b).unwrap() else {
            panic!()
        };
        let link = format!(
            "vless://{:08}-{:04}-{:04}-{:04}-{:012}@127.0.0.1:1?security=reality&sni=test.invalid&pbk={}",
            1,
            2,
            3,
            4,
            5,
            "A".repeat(43)
        );
        let config = || ValidatedConfig::parse(attempt, &link).unwrap();
        assert!(matches!(Core::spawn(&path, config()), Err(Error::Occupied)));
        drop(sockets);
        let mut core = Core::spawn(&path, config()).unwrap();
        while !core.ready().unwrap() {
            std::thread::sleep(Duration::from_millis(50))
        }
        assert!(core.owns().unwrap());
        let counts = core.sample().expect("local counters");
        assert_eq!(counts.proxy, Some(Bytes::default()));
        assert_eq!(counts.direct, None);
        core.terminate().unwrap();
        assert_eq!(core.alive(), Err(Error::Exited));
        core.terminate().unwrap();
    }
}
#[cfg(test)]
pub(crate) mod live;
#[cfg(test)]
mod lab {
    use super::*;
    use crate::platform::proxy::Backend;
    use happrs::session::{Effect, Session};

    pub(super) fn require_guest() {
        // Fail closed on the host even when the ignored test is selected.
        let system = std::env::var_os("SystemRoot").unwrap();
        let info = std::process::Command::new(Path::new(&system).join("System32/reg.exe"))
            .args([
                "query",
                r"HKLM\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters",
                "/v",
                "VirtualMachineName",
            ])
            .output()
            .unwrap();
        assert!(
            info.status.success()
                && String::from_utf8_lossy(&info.stdout)
                    .split_whitespace()
                    .last()
                    == Some("HappRS-P3")
        );
        assert!(std::env::var("HAPPRS_GUEST_CHECK").as_deref() == Ok("HappRS-P3"));
    }
    #[test]
    #[ignore = "HappRS-P3 only, temporarily creates a Wintun adapter, routes and DNS"]
    fn p60_guest() {
        require_guest();
        use platform::tun::{Network, Tunnel};
        let path = std::env::current_exe().unwrap().with_file_name("xray.exe");
        let dll = path.with_file_name("wintun.dll");
        let options = happrs::engine::tun::Options {
            enabled: true,
            processes: "synthetic.exe".into(),
            exclude: "192.0.2.0/24".into(),
            ..Default::default()
        };
        let open = || {
            Tunnel::open(
                &dll,
                verified_hash(&dll, WINTUN).unwrap(),
                options.plan().unwrap().unwrap(),
            )
        };
        let before = Network::read().unwrap();
        let proxy = wininet::Windows.read().unwrap();
        let Effect::Launch(a) = Session::default().start(Some(1), 10808, 10809).unwrap() else {
            panic!()
        };
        let link = format!(
            "vless://11111111-2222-4333-8444-555555555555@127.0.0.1:1?security=reality&sni=test.invalid&pbk={}",
            "A".repeat(43)
        );
        for crash in [false, true] {
            let mut engine = Xray::new(options.clone());
            engine.lease = Some(Lease::open().unwrap());
            engine.tunnel = Some(open().unwrap());
            assert!(matches!(open(), Err(Error::TunBusy)));
            println!("Adapter created, conflict rejected");
            engine.core = Some(
                Core::start(
                    &path,
                    ValidatedConfig::parse(a, &link).unwrap(),
                    engine.tunnel.as_ref().map(|t| &t.plan),
                    None,
                )
                .unwrap(),
            );
            engine.state = Some(Health::Starting);
            while engine.poll().unwrap() != Health::Connected {
                std::thread::sleep(Duration::from_millis(100))
            }
            println!("Ready: routes and DNS verified. Simulated crash: {crash}");
            assert!(wininet::Windows.read().unwrap() == proxy);
            if crash {
                engine.core.as_mut().unwrap().terminate().unwrap();
                assert_eq!(engine.poll(), Err(Error::Exited));
            }
            engine.stop().unwrap();
            engine.stop().unwrap();
            assert!(wininet::Windows.read().unwrap() == proxy);
            assert!(
                (0..40).any(|_| {
                    std::thread::sleep(Duration::from_millis(100));
                    Network::read().is_ok_and(|n| n == before)
                }),
                "Routes or DNS changed"
            );
            println!("Baseline restored");
        }
    }

    #[test]
    #[ignore = "interactive Hyper-V guest only, temporarily changes the guest LAN proxy"]
    fn p34_guest() {
        require_guest();
        let path = std::env::current_exe().unwrap().with_file_name("xray.exe");
        let Effect::Launch(a) = Session::default().start(Some(1), 10808, 10809).unwrap() else {
            panic!()
        };
        let link = format!(
            "vless://{:08}-{:04}-{:04}-{:04}-{:012}@127.0.0.1:1?security=reality&sni=test.invalid&pbk={}",
            1,
            2,
            3,
            4,
            5,
            "A".repeat(43)
        );
        let lease = Lease::open().unwrap();
        lease.recover().unwrap();
        let before = wininet::Windows.read().unwrap();
        assert_eq!(
            before.flags & 2,
            0,
            "guest must start with manual proxy disabled"
        );
        assert!(matches!(Lease::open(), Err(Error::Busy)));
        let occupied = TcpListener::bind(a.ports.http).unwrap();
        assert!(matches!(
            Core::spawn(&path, ValidatedConfig::parse(a, &link).unwrap()),
            Err(Error::Occupied)
        ));
        drop(occupied);
        assert!(wininet::Windows.read().unwrap() == before);
        let mut engine = Xray {
            tunnel: None,
            options: Default::default(),
            lease: Some(lease),
            core: Some(Core::spawn(&path, ValidatedConfig::parse(a, &link).unwrap()).unwrap()),
            state: Some(Health::Starting),
            checked: None,
        };
        while engine.poll().unwrap() == Health::Starting {
            std::thread::sleep(Duration::from_millis(40))
        }
        assert_eq!(engine.poll().unwrap(), Health::Connected);
        engine.core.as_mut().unwrap().terminate().unwrap();
        assert_eq!(engine.poll(), Err(Error::Exited));
        engine.stop().unwrap();
        assert!(wininet::Windows.read().unwrap() == before);
        // Re-open with a pending journal as after an abrupt process exit.
        let mut core = Core::spawn(&path, ValidatedConfig::parse(a, &link).unwrap()).unwrap();
        while !core.ready().unwrap() {
            std::thread::sleep(Duration::from_millis(40))
        }
        let pending = Lease::open().unwrap().apply(10809);
        let recovered = Lease::open().unwrap().recover();
        core.terminate().unwrap();
        assert!(recovered.unwrap() && wininet::Windows.read().unwrap() == before);
        pending.unwrap();
        assert!(TcpListener::bind(a.ports.http).is_ok());
        assert!(TcpListener::bind(a.ports.socks).is_ok());
        platform::proxy::guest_proxy_matrix();
        assert!(wininet::Windows.read().unwrap() == before);
    }
}

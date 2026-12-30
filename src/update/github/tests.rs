use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{Arc, atomic::AtomicUsize},
    thread,
};

const ZIP: &[u8] = b"PK-test-release";
struct Fixture {
    source: Source,
    listener: TcpListener,
    info: Value,
    json: Vec<u8>,
    sig: Vec<u8>,
    zip: Vec<u8>,
}

fn ok(data: &[u8]) -> Vec<u8> {
    let mut reply = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        data.len()
    )
    .into_bytes();
    reply.extend(data);
    reply
}
impl Fixture {
    fn new(version: &str) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!(
            "http://{}/repos/demo/app/releases",
            listener.local_addr().unwrap()
        );
        let mut seed = zeroize::Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *seed).unwrap();
        let signer = SigningKey::from_bytes(&seed);
        let source = Source {
            base,
            key: signer.verifying_key(),
        };
        let name = format!("HappRS-{version}-windows-x64-123abcd.zip");
        let id = current_release_id().unwrap();
        let json = serde_json::to_vec(&json!({
            "format":1, "product":"HappRS","version":version,"platform":"windows",
            "architecture":"x64","channel":"stable","package":name,"size":ZIP.len(),
            "release_id":if version == CURRENT {id.max(1)} else {id+1},
            "database_schema":crate::storage::SCHEMA,"sha256":format!("{:x}",Sha256::digest(ZIP))
        }))
        .unwrap();
        let sig = signer.sign(&json).to_bytes().to_vec();
        let asset = |id: u64, name: &str, size: usize| json!({"id":id,"name":name,"size":size,"state":"uploaded","browser_download_url":"https://ignored.invalid/"});
        let info = json!({"tag_name":format!("v{version}"),"draft":false,"prerelease":false,
          "assets":[asset(3,&name,ZIP.len()),asset(2,SIGNATURE,sig.len()),asset(1,JSON,json.len())]});
        Self {
            source,
            listener,
            info,
            json,
            sig,
            zip: ok(ZIP),
        }
    }

    fn serve(self, limit: usize) -> (Source, Arc<AtomicUsize>, thread::JoinHandle<()>) {
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let latest = ok(&serde_json::to_vec(&self.info).unwrap());
        let worker = thread::spawn(move || {
            for (endpoint, response) in [
                ("latest", latest),
                ("assets/1", ok(&self.json)),
                ("assets/2", ok(&self.sig)),
                ("assets/3", self.zip),
            ]
            .into_iter()
            .take(limit)
            {
                let (mut socket, _) = self.listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
                assert_eq!(
                    lines.next().unwrap(),
                    format!("GET /repos/demo/app/releases/{endpoint} HTTP/1.1")
                );
                let headers = lines
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .to_lowercase();
                assert!(headers.contains("user-agent: happrs/"));
                assert!(!headers.contains("authorization:"));
                if endpoint != "latest" {
                    assert!(headers.contains("accept: application/octet-stream"));
                }
                calls.fetch_add(1, Ordering::SeqCst);
                socket.write_all(&response).unwrap();
                if response.ends_with(b"\r\n\r\nPK-") {
                    // Simulate a stalled asset until the client cancels.
                    let mut byte = [0];
                    let _ = std::io::Read::read(&mut socket, &mut byte);
                }
            }
        });
        (self.source, count, worker)
    }
}

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("happrs-update-{}", getrandom::u64().unwrap()))
}

#[test]
fn signed_offer_requires_explicit_download_and_rechecks_cache() {
    let (source, calls, worker) = Fixture::new("99.0.0").serve(4);
    let offer = source.check(&Progress::default()).unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let root = temp();
    let progress = Progress::default();
    let saved = offer.download(&root, &progress).unwrap();
    worker.join().unwrap();
    assert_eq!(progress.received(), ZIP.len() as u64);
    assert_eq!(fs::read(saved.join(offer.release.package())).unwrap(), ZIP);
    assert_eq!(fs::read(saved.join(JSON)).unwrap(), offer.bytes);
    assert_eq!(fs::read(saved.join(SIGNATURE)).unwrap(), offer.signature);
    assert_eq!(offer.download(&root, &Progress::default()).unwrap(), saved);
    drop(offer.open_download(&saved).unwrap());
    let path = saved.join(offer.release.package());
    fs::write(&path, [0; ZIP.len()]).unwrap();
    assert_eq!(offer.open_download(&saved).unwrap_err(), Error::Digest);
    fs::write(path, ZIP).unwrap();
    fs::write(saved.join(SIGNATURE), [0; 64]).unwrap();
    assert_eq!(offer.open_download(&saved).unwrap_err(), Error::Signature);
    assert_eq!(
        offer.download(&root, &Progress::default()),
        Err(Error::Signature.into())
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_or_oversized_download_leaves_no_bundle() {
    for (response, expected) in [
        (ok(&[0; ZIP.len()]), Error::Digest),
        (
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nPK-test-release-extra".to_vec(),
            Error::Size,
        ),
        (
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nshort".to_vec(),
            Error::Size,
        ),
    ] {
        let mut f = Fixture::new("99.0.0");
        f.zip = response;
        let (source, _, worker) = f.serve(4);
        let offer = source.check(&Progress::default()).unwrap().unwrap();
        let root = temp();
        assert_eq!(
            offer.download(&root, &Progress::default()),
            Err(expected.into())
        );
        worker.join().unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[test]
fn repository_and_redirects_are_restricted() {
    assert_eq!(
        repository("Demo/app-1.0").unwrap(),
        "https://api.github.com/repos/Demo/app-1.0/releases"
    );
    for name in [
        "",
        "a",
        "a/b/c",
        "test/..",
        "a/%2f",
        "demo/repo?x",
        "https://github.com/demo/app",
    ] {
        assert_eq!(repository(name), Err(Failure::Repository));
    }
    assert!(http::allowed(
        &"https://release-assets.githubusercontent.com/path?token=x"
            .parse()
            .unwrap()
    ));
    for url in [
        "http://objects.githubusercontent.com/",
        "https://objects.githubusercontent.com.evil.invalid/",
        "https://127.0.0.1/",
        "https://user@release-assets.githubusercontent.com/",
    ] {
        assert!(!http::allowed(&url.parse().unwrap()));
    }
}

#[test]
fn rejects_bad_metadata_or_signatures_before_zip() {
    for case in 0..6 {
        let mut f = Fixture::new("99.0.0");
        let (limit, expected) = match case {
            0 => {
                f.sig[0] ^= 1;
                (3, Error::Signature.into())
            }
            1 => {
                f.info["tag_name"] = json!("v0.1.0");
                (3, Error::WrongTag.into())
            }
            2 => {
                f.info["assets"][0]["size"] = json!(12);
                (3, Failure::Metadata)
            }
            3 => {
                f.info["prerelease"] = json!(true);
                (1, Failure::Metadata)
            }
            4 => {
                f.info["assets"][0]["name"] = json!(JSON);
                (1, Failure::Metadata)
            }
            _ => {
                f.info["assets"][2]["size"] = json!(MAX_JSON + 1);
                (1, Failure::Metadata)
            }
        };
        let (source, _, worker) = f.serve(limit);
        assert_eq!(source.check(&Progress::default()).err(), Some(expected));
        worker.join().unwrap();
    }
}

#[test]
fn current_version_and_cancelled_requests_do_not_download() {
    let (source, _, worker) = Fixture::new(CURRENT).serve(3);
    assert!(source.check(&Progress::default()).unwrap().is_none());
    worker.join().unwrap();
    let (source, _, worker) = Fixture::new("99.0.0").serve(3);
    let offer = source.check(&Progress::default()).unwrap().unwrap();
    worker.join().unwrap();
    let progress = Progress::default();
    progress.cancel();
    let root = temp();
    assert_eq!(offer.download(&root, &progress), Err(Failure::Cancelled));
    assert!(!root.exists());
}

#[test]
fn cancel_during_an_incomplete_response_discards_staging() {
    let mut f = Fixture::new("99.0.0");
    f.zip = ok(ZIP);
    f.zip.truncate(f.zip.len() - ZIP.len() + 3);
    let (source, _, worker) = f.serve(4);
    let offer = source.check(&Progress::default()).unwrap().unwrap();
    let progress = Progress::default();
    let root = temp();
    thread::scope(|s| {
        let handle = s.spawn(|| offer.download(&root, &progress));
        let start = std::time::Instant::now();
        while progress.received() != 3 {
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(10));
        }
        progress.cancel();
        assert_eq!(handle.join().unwrap(), Err(Failure::Cancelled));
    });
    worker.join().unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn refuses_external_redirect_or_http_error_before_creating_files() {
    for (response, expected) in [
        (
            "302 Found\r\nLocation: https://untrusted.invalid/asset",
            Failure::Redirect,
        ),
        ("429 Too Many Requests", Failure::RateLimit),
        ("404 Not Found", Failure::NotFound),
    ] {
        let mut f = Fixture::new("99.0.0");
        f.zip = format!("HTTP/1.1 {response}\r\nContent-Length: 0\r\n\r\n").into_bytes();
        let (source, _, worker) = f.serve(4);
        let offer = source.check(&Progress::default()).unwrap().unwrap();
        let root = temp();
        assert_eq!(offer.download(&root, &Progress::default()), Err(expected));
        worker.join().unwrap();
        assert!(!root.exists());
    }
}

use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn local(response: Vec<u8>, stall: bool, cancel: bool) -> Response {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let target = "/PRIVATE%2Fsub?a=1+2&b=%23TEST&a=%2B%3D";
    let link = format!(
        "happ://add/https://{}{target}",
        listener.local_addr().unwrap()
    );
    let address = crate::subscriptions::browser_subscription(&link).unwrap();
    // Only the loopback fixture uses plain HTTP.
    let address = address.replacen("https://", "http://", 1);
    let stop = AtomicBool::new(false);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = builder()
        .no_proxy()
        .timeout(Duration::from_millis(if stall && !cancel {
            250
        } else {
            3000
        }))
        .build()
        .unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&socket);
            let mut input = String::new();
            while !input.ends_with("\r\n\r\n") {
                assert!(std::io::BufRead::read_line(&mut reader, &mut input).unwrap() > 0);
            }
            assert_eq!(
                input.lines().next().unwrap(),
                format!("GET {target} HTTP/1.1")
            );
            let request = input.to_lowercase();
            assert!(request.contains(&format!("user-agent: {}", AGENT.to_lowercase())));
            assert!(!request.contains("hwid"));
            let _ = socket.write_all(&response);
            if cancel {
                stop.store(true, Ordering::Release)
            }
            if stall {
                let _ = socket.read(&mut [0]);
            }
        });
        rt.block_on(receive(client, &address, &stop))
    })
}
fn response(text: &str) -> Response {
    local(
        format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{text}").into_bytes(),
        false,
        false,
    )
}
#[test]
fn status_errors_are_private() {
    let mut messages = std::collections::HashSet::new();
    for code in [204, 206, 302, 401, 403, 404, 429, 500, 503] {
        let error = local(
            format!("HTTP/1.1 {code} PRIVATE\r\nContent-Length: 0\r\n\r\n").into_bytes(),
            false,
            false,
        )
        .unwrap_err();
        assert_eq!(error, DownloadError::Status(code));
        let text = format!("{error:?} {error}");
        assert!(!text.contains("PRIVATE") && !text.contains("127.0.0.1"));
        assert!(messages.insert(text));
    }
}
#[test]
fn forbidden_uses_only_fixed_header_categories() {
    use DownloadError::*;
    for (headers, expected) in [
        ("Content-Type: Text/HTML; charset=PRIVATE", ForbiddenHtml),
        (
            "Content-Type: text/html\r\nWWW-Authenticate: Bearer realm=\"PRIVATE\"",
            ForbiddenAuth,
        ),
        ("Content-Type: application/json", Status(403)),
    ] {
        let error = local(
            format!("HTTP/1.1 403 PRIVATE\r\n{headers}\r\nContent-Length: 9999999\r\n\r\nPRIVATE")
                .into_bytes(),
            false,
            false,
        )
        .unwrap_err();
        assert_eq!(error, expected);
        assert!(error.to_string().contains("403"));
        assert!(!format!("{error:?} {error}").contains("PRIVATE"));
    }
}
#[test]
fn response_validation() {
    use DownloadError::*;
    for (body, expected) in [
        ("Content-Type: text/html; charset=utf-8\r\n\r\ntext", Html),
        ("\r\n\u{feff} <!DOCTYPE html>", Html),
        ("Content-Type: image/png\r\n\r\ntext", Invalid),
        ("\r\n  ", Empty),
        ("Content-Length: 2097153\r\n\r\n", Size),
        ("Content-Length: 90\r\n\r\nincomplete", Network),
    ] {
        assert_eq!(response(body).unwrap_err(), expected)
    }
    assert_eq!(
        response(&format!("\r\n{}", "a".repeat(LIMIT + 1))).unwrap_err(),
        Size
    );
    assert_eq!(
        local(b"HTTP/1.1 200 OK\r\n\r\n\xff".to_vec(), false, false).unwrap_err(),
        Invalid
    );
}
#[test]
fn timeout_and_inflight_cancel() {
    assert_eq!(
        local(vec![], true, false).unwrap_err(),
        DownloadError::Timeout
    );
    assert_eq!(
        local(
            b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\nstart".to_vec(),
            true,
            true
        )
        .unwrap_err(),
        DownloadError::Cancelled
    );
}
#[test]
fn headers_are_parsed() {
    let (body, meta) = response(concat!(
        "profile-update-interval: 3\r\nsubscription-userinfo: upload=1; download=2\r\n",
        "profile-title: base64:SGk=\r\nannounce: base64:SGk=\r\n",
        "support-url: https://support.invalid/\r\nprofile-web-page-url: https://web.invalid/\r\n",
        "announce-url: https://news.invalid/\r\n\r\ntext"
    ))
    .unwrap();
    assert_eq!(meta.title.as_deref(), Some("Hi"));
    assert!(meta.web_url.is_some() && meta.support_url.is_some() && meta.announce_url.is_some());
    assert_eq!(body, "text");
    assert_eq!(
        (meta.used, meta.hours, meta.notice.as_deref()),
        (Some(3), Some(3), Some("Hi"))
    );
}
#[test]
fn resolver_failure_is_private() {
    struct Offline;
    impl reqwest::dns::Resolve for Offline {
        fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
            Box::pin(async { Err("PRIVATE".into()) })
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = builder().no_proxy().dns_resolver(Offline).build().unwrap();
    let address = format!("https://{}.invalid/PRIVATE", "local");
    let err = rt
        .block_on(receive(client, &address, &AtomicBool::new(false)))
        .unwrap_err();
    assert_eq!(err, DownloadError::Dns);
    assert!(!format!("{err:?} {err}").contains("PRIVATE"));
}
#[test]
fn non_tls_peer_is_not_accepted() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = format!("https://{}/PRIVATE", listener.local_addr().unwrap());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = builder()
        .no_proxy()
        .https_only(true)
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let peer = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut bytes = [0; 4096];
        assert!(socket.read(&mut bytes).unwrap() > 0);
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\nPRIVATE").unwrap();
        let _ = socket.read(&mut bytes);
    });
    let err = rt
        .block_on(receive(client, &address, &AtomicBool::new(false)))
        .unwrap_err();
    peer.join().unwrap();
    assert_eq!(err, DownloadError::Tls);
}

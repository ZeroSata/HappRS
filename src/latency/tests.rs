use super::*;
use happrs::storage;
use std::{future::pending, net::TcpListener};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn endpoints_exclude_credentials_and_labels() {
    for (record, expected) in [
        ("socks://user:PRIVATE@[::1]:8080#LABEL", "::1"),
        (
            r#"{"settings":{"vnext":[{"address":"vless.invalid","port":8080}]}}"#,
            "vless.invalid",
        ),
        (
            r#"{"settings":{"servers":[{"address":"trojan.invalid","password":"PRIVATE","port":"8080"}]}}"#,
            "trojan.invalid",
        ),
        (
            r#"{"server":"ss.invalid","server_port":8080}"#,
            "ss.invalid",
        ),
        (r#"{"add":"vmess.invalid","port":"8080"}"#, "vmess.invalid"),
        (
            r#"{"settings":{"address":"flat.invalid","port":8080}}"#,
            "flat.invalid",
        ),
    ] {
        assert_eq!(import::endpoint(record), Some((expected.into(), 8080)));
    }
    for bad in [
        "missing",
        "socks://local:0",
        r#"{"settings":{"vnext":[]}}"#,
        r#"{"address":"example.invalid","port":65536}"#,
    ] {
        assert!(import::endpoint(bad).is_none());
    }
}

#[test]
fn scope_preserves_record_index_and_revision() {
    let mut db = Connection::open_in_memory().unwrap();
    let data = storage::load(&mut db, true).unwrap();
    assert_eq!(snapshot(&data, Scope::All).len(), 2);
    let one = snapshot(&data, Scope::Node(12));
    assert_eq!(one[0].nodes, [(1, 12, true)]);
    let group = snapshot(&data, Scope::Group(1));
    assert_eq!(group[0].nodes.len(), 2);
    assert!(snapshot(&data, Scope::Node(0)).is_empty());
}

#[cfg(windows)]
#[test]
fn protected_payload_requires_matching_revision() {
    let mut db = Connection::open_in_memory().unwrap();
    let data = storage::load(&mut db, true).unwrap();
    let source = &snapshot(&data, Scope::Group(1))[0];
    let body = "\nsocks://127.0.0.1:1\nsocks://127.0.0.1:2";
    let sealed = platform::protect(body.as_bytes(), true).unwrap();
    db.execute(
        "INSERT OR REPLACE INTO secrets(source,payload) VALUES(1,?)",
        [sealed],
    )
    .unwrap();
    assert_eq!(payload(&db, source).unwrap().as_str(), body);
    db.execute("UPDATE sources SET revision=revision+1 WHERE id=1", [])
        .unwrap();
    assert!(payload(&db, source).is_none());
}

#[test]
fn loopback_batch_reports_each_node_and_skips_quic() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let count = LIMIT * 2 + 3;
    let mut body = String::new();
    for _ in 0..count - 1 {
        body.push_str(&format!("\nsocks://{addr}"));
    }
    body.push_str("\nINVALID");
    let source = Source {
        id: 1,
        revision: 0,
        count,
        nodes: (0..count).map(|i| (i, i as i64, i != 0)).collect(),
    };
    let (tx, rx) = mpsc::channel();
    runtime()
        .block_on(run(vec![source], tx, |_| {
            Some(Zeroizing::new(body.clone()))
        }))
        .unwrap();
    let results: HashMap<_, _> = rx.into_iter().collect();
    assert_eq!(results.len(), count);
    assert_eq!(results[&0], Reading::NoTcp);
    assert_eq!(results[&(count as i64 - 1)], Reading::NoProfile);
    assert_eq!(
        results
            .values()
            .filter(|v| matches!(v, Reading::Ms(1..)))
            .count(),
        count - 2
    );
}

#[test]
fn timeout_refusal_and_cancellation_are_distinct() {
    runtime().block_on(async {
        let stalled = pending::<std::io::Result<()>>();
        assert_eq!(
            measure(stalled, Duration::from_millis(5)).await,
            Reading::Timeout
        );
        let refused = async { Err::<(), _>(std::io::ErrorKind::ConnectionRefused.into()) };
        assert_eq!(measure(refused, DEADLINE).await, Reading::Unreachable);
        let (stop, rx) = mpsc::channel();
        let work = async {
            drop(stop);
            pending().await
        };
        assert_eq!(
            timeout(Duration::from_secs(1), until_cancelled(work, rx))
                .await
                .unwrap(),
            Err(())
        );
    });
}

#[test]
fn rank_changes_only_after_completion_and_stale_results_are_discarded() {
    let mut state = Latency::default();
    state.results.insert(1, Reading::Ms(200));
    let (tx, rx) = mpsc::channel();
    let (stop, cancelled) = mpsc::channel();
    let (finish, wait) = mpsc::channel();
    state.batch = Some(Batch {
        worker: std::thread::spawn(move || wait.recv().map_err(|_| ())),
        _stop: stop,
        rx,
        total: 1,
        fresh: HashMap::new(),
    });
    tx.send((1, Reading::Ms(10))).unwrap();
    assert_eq!(state.poll(), None);
    assert_eq!(state.reading(1), Some(Reading::Ms(10)));
    assert_eq!(state.rank(1), 200);
    finish.send(()).unwrap();
    while state.progress().is_some() {
        if let Some(result) = state.poll() {
            assert_eq!(result, Ok((1, 0)));
        }
        std::thread::yield_now();
    }
    assert_eq!(state.rank(1), 10);
    assert!(cancelled.recv().is_err());
    state.invalidate();
    assert_eq!(state.reading(1), None);
    assert!(tx.send((1, Reading::Ms(5))).is_err());
}

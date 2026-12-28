use base64::prelude::*;
use happrs::{
    domain::Counts,
    import::{ImportError, Protocol, Security, Transport, parse},
};
use serde_json::json;

fn synthetic_id() -> String {
    format!("{:08}-{:04}-{:04}-{:04}-{:012}", 1, 2, 3, 4, 5)
}
fn socks() -> String {
    format!("socks5://{}.invalid:1080#🇳🇱 Амстердам 🎮", "local")
}
#[test]
fn alphabets_padding_bom_and_metadata() {
    let plain = format!(
        "\u{feff}#profile-title: Демо 🌐\r\n#announce: base64:{}\r\n{}\n",
        BASE64_STANDARD.encode("Привет 🚀"),
        socks()
    );
    for codec in [
        BASE64_STANDARD,
        BASE64_STANDARD_NO_PAD,
        BASE64_URL_SAFE,
        BASE64_URL_SAFE_NO_PAD,
    ] {
        let mut encoded = codec.encode(&plain);
        encoded.insert_str(12, "\r\n");
        let p = parse(&format!("\u{feff}{encoded}"), Default::default()).unwrap();
        assert_eq!(p.records[0].name, "🇳🇱 Амстердам 🎮");
        assert_eq!(p.metadata.title.as_deref(), Some("Демо 🌐"));
        assert_eq!(p.metadata.notice.as_deref(), Some("Привет 🚀"));
    }
}
#[test]
fn six_protocols_and_partial_import() {
    let vm = json!({"add":"example.invalid","port":"443","id":synthetic_id(),"ps":"Казань","net":"grpc","tls":"tls"});
    let ss = BASE64_URL_SAFE_NO_PAD.encode(format!("aes-256-gcm:{}", "synthetic"));
    let list = format!(
        "vless://{}@test.invalid:443?security=tls&type=xhttp#A\nvmess://{}\r\nunknown://test\nss://{ss}@local.invalid:22\nbroken\n{}\nhy2://demo@local.invalid:8443\ntrojan://demo@local.invalid:443?type=ws\n{}#repeat",
        synthetic_id(),
        BASE64_STANDARD.encode(vm.to_string()),
        socks(),
        socks()
    );
    let p = parse(&list, Default::default()).unwrap();
    assert_eq!(
        p.counts,
        Counts {
            imported: 6,
            damaged: 1,
            unsupported: 1,
            duplicates: 1
        }
    );
    assert_eq!(p.records[0].profile.transport, Transport::Xhttp);
    assert_eq!(p.records[1].profile.transport, Transport::Grpc);
    assert_eq!(p.records[1].name, "Казань");
    assert_eq!(p.records[2].profile.protocol, Protocol::Shadowsocks);
    assert_eq!(p.records[4].profile.security, Security::Tls);
    assert_eq!(p.records[5].profile.transport, Transport::WebSocket);
}
#[test]
fn structured_json_and_array() {
    let config = json!({"remarks":"Город","outbounds":[
        {"protocol":"vless","settings":{"vnext":[{"address":"test.invalid","port":443,"users":[{"id":synthetic_id()}]}]},"streamSettings":{"network":"ws","security":"tls"}},
        {"protocol":"freedom"}],"routing":{"ignored":true}});
    let parsed = parse(
        &serde_json::to_string_pretty(&config).unwrap(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        parsed.records[0].profile.description(),
        "VLESS / WebSocket / TLS"
    );
    assert_eq!(parsed.records[0].name, "Город");
    assert!(!parsed.records[0].key.contains("routing"));
    let mixed = json!([config,{"type":"socks","server":"::1","server_port":80},{"type":"trojan","port":0},{"protocol":"future"},socks()]);
    let p = parse(&mixed.to_string(), Default::default()).unwrap();
    assert_eq!(
        (p.counts.imported, p.counts.damaged, p.counts.unsupported),
        (3, 1, 1)
    );
}
#[test]
fn metadata_priority_and_private_links() {
    let mut headers = happrs::domain::Metadata::default();
    happrs::import::apply_metadata(&mut headers, "PROFILE-TITLE", "base64:SGk=");
    let body = format!(
        "#profile-title: ignored\n#profile-update-interval: 8\n#subscription-userinfo: upload=1; download=2; total=0; expire=1900000000\n#announce-url: file:///bad\n#support-url: https://example.invalid/PRIVATE\n#profile-web-page-url: https://web.invalid/\n#command: ignore\n{}",
        socks()
    );
    let m = parse(&body, headers).unwrap().metadata;
    assert_eq!(m.title.as_deref(), Some("Hi"));
    assert_eq!(
        (m.hours, m.used, m.expires),
        (Some(8), Some(3), Some(1900000000))
    );
    assert!(
        !m.unlimited
            && m.limit == Some(0)
            && m.announce_url.is_none()
            && m.support_url.is_some()
            && m.web_url.is_some()
    );
    assert!(!format!("{m:?}").contains("PRIVATE"));
}
#[test]
fn invalid_inputs_are_private_and_bounded() {
    for s in [
        "",
        "\u{feff}  ",
        "[{",
        "vless://PRIVATE@bad:0",
        "<html>\n",
        "ss://PRIVATE",
        "socks://bad:0",
        "vmess://PRIVATE",
        "trojan://host.invalid:1",
        "hysteria2://host.invalid:80",
        "socks://bad..invalid:44",
    ] {
        let e = parse(s, Default::default()).err().unwrap();
        assert!(!format!("{e} {e:?}").contains("PRIVATE"));
    }
    let html = BASE64_STANDARD.encode(format!("<html>\n{}\n</html>", socks()));
    assert_eq!(
        parse(&html, Default::default()).err(),
        Some(ImportError::Html)
    );
    let many = (1..=5001)
        .map(|p| format!("socks://local.invalid:{p}\n"))
        .collect::<String>();
    assert_eq!(
        parse(&many, Default::default()).err(),
        Some(ImportError::TooMany)
    );
    assert_eq!(
        parse(&"x".repeat(happrs::import::LIMIT + 1), Default::default()).err(),
        Some(ImportError::Size)
    );
}
#[test]
fn explicit_unlimited_and_absent_quota_are_distinct() {
    use happrs::import::usage;
    for hint in ["∞", "unlimited"] {
        assert!(usage(&format!("total={hint}")).unlimited);
    }
    let unknown = usage("expire=0");
    assert!(!unknown.unlimited && unknown.limit.is_none() && unknown.expires.is_none());
    assert_eq!(
        usage(&format!("upload={}; download=1", u64::MAX)).used,
        None
    );
}
#[test]
fn vmess_type_is_not_a_protocol_and_legacy_ss_is_accepted() {
    let raw =
        json!({"add":"example.invalid","type":"none","net":"ws","id":synthetic_id(),"port":"443"});
    let ss = BASE64_STANDARD.encode(format!("aes-256-gcm:{}@local.invalid:22", "demo"));
    let p = parse(
        &format!("{raw}\nss://{ss}\nsocks://[::1]:80#Тест"),
        Default::default(),
    )
    .unwrap();
    assert_eq!(p.counts.imported, 3);
    assert_eq!(p.records[0].profile.protocol, Protocol::Vmess);
    assert_eq!(p.records[1].profile.protocol, Protocol::Shadowsocks);
}
#[test]
fn unknown_transport_is_skipped_without_losing_valid_nodes() {
    let list = format!(
        "{}\nsocks5://example.invalid:1080?type=future\n{}",
        socks(),
        socks().replace("1080", "1081")
    );
    let p = parse(&list, Default::default()).unwrap();
    assert_eq!(p.counts.imported, 2);
    assert_eq!(p.counts.unsupported, 1);
}

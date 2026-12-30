use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use std::fs;

fn key() -> SigningKey {
    let mut seed = zeroize::Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *seed).unwrap();
    SigningKey::from_bytes(&seed)
}

fn fixture() -> Value {
    json!({
        "format": 1, "product":"HappRS", "version":"99.0.0", "release_id": 100,
        "platform":"windows", "architecture":"x64", "channel":"stable",
        "package":"HappRS-99.0.0-windows-x64-abcdef0.zip",
        "size":3, "sha256":format!("{:x}", Sha256::digest(b"abc")), "database_schema":crate::storage::SCHEMA
    })
}

fn signed(value: &Value) -> Result<Release, Error> {
    let signer = key();
    let data = serde_json::to_vec(value).unwrap();
    authenticate(
        &data,
        &signer.sign(&data).to_bytes(),
        &signer.verifying_key(),
    )
}

#[test]
fn original_bytes_and_signer_are_required_before_parsing() {
    let signer = key();
    let public = signer.verifying_key();
    let mut json = serde_json::to_vec(&fixture()).unwrap();
    let sig = signer.sign(&json).to_bytes();
    assert!(authenticate(&json, &sig, &public).is_ok());
    assert_eq!(
        authenticate(&json, &sig, &key().verifying_key()).unwrap_err(),
        Error::Signature
    );
    assert_eq!(
        authenticate(&json, &sig[..63], &public).unwrap_err(),
        Error::Signature
    );
    json.push(b' ');
    assert_eq!(
        authenticate(&json, &sig, &public).unwrap_err(),
        Error::Signature
    );
    assert_eq!(
        authenticate(b"{", &sig, &public).unwrap_err(),
        Error::Signature
    );
    assert_eq!(
        authenticate(&vec![0; MAX_JSON as usize + 1], &sig, &public).unwrap_err(),
        Error::Size
    );
    if option_env!("HAPPRS_UPDATE_PUBLIC_KEY").is_none() {
        assert_eq!(
            Release::from_bytes(&json, &sig).unwrap_err(),
            Error::NoTrustedKey
        );
    }
}

#[test]
fn signed_but_invalid_fields_are_rejected() {
    for (field, invalid) in [
        ("format", json!(2)),
        ("product", json!("Other")),
        ("platform", json!("macos")),
        ("architecture", json!("arm64")),
        ("channel", json!("beta")),
        ("release_id", json!(0)),
        ("database_schema", json!(-1)),
        ("unexpected", json!(true)),
        ("size", json!(0)),
        ("size", json!(MAX_ZIP + 1)),
        ("sha256", json!("bad")),
        ("sha256", json!("z".repeat(64))),
        ("package", json!("../x.zip")),
        ("package", json!(r"HappRS-99.0.0-windows-x64-..\x.zip")),
        ("package", json!("HappRS-98.0.0-windows-x64-abcdef0.zip")),
    ] {
        let mut m = fixture();
        m[field] = invalid;
        assert!(signed(&m).is_err(), "{field}");
    }
    for version in ["1.0", "1.0.0-rc.1", "1.0.0+build"] {
        let mut m = fixture();
        m["version"] = json!(version);
        m["package"] = json!(format!("HappRS-{version}-windows-x64-abcdef0.zip"));
        assert!(signed(&m).is_err());
    }
    let signer = key();
    let duplicate = fixture().to_string().replacen('{', "{\"format\":1,", 1);
    let bytes = duplicate.as_bytes();
    assert_eq!(
        authenticate(
            bytes,
            &signer.sign(bytes).to_bytes(),
            &signer.verifying_key()
        )
        .unwrap_err(),
        Error::Manifest
    );
}

#[test]
fn tag_and_both_version_floors_are_enforced() {
    let mut m = fixture();
    m["release_id"] = json!(current_release_id().unwrap() + 100);
    let r = signed(&m).unwrap();
    assert_eq!(r.require_update("v99.0.0", 0), Ok(()));
    assert_eq!(r.require_update("latest", 0), Err(Error::WrongTag));
    assert_eq!(
        r.require_update("v99.0.0", r.release_id()),
        Err(Error::NotNewer)
    );
    m["database_schema"] = json!(crate::storage::SCHEMA - 1);
    assert_eq!(
        signed(&m).unwrap().require_update("v99.0.0", 0),
        Err(Error::OlderSchema)
    );
    m["database_schema"] = json!(crate::storage::SCHEMA);
    for version in ["0.0.1", CURRENT] {
        m["version"] = json!(version);
        m["package"] = json!(format!("HappRS-{version}-windows-x64-abcdef0.zip"));
        assert_eq!(
            signed(&m)
                .unwrap()
                .require_update(&format!("v{version}"), 0),
            Err(Error::NotNewer)
        );
    }
}

#[test]
fn package_is_bound_to_signed_name_length_and_digest() {
    let dir = std::env::temp_dir().join(format!("happrs-test-{}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join(format!("HappRS-{CURRENT}-windows-x64-abcdef0.zip"));
    fs::write(&file, b"abc").unwrap();
    let data = prepare(&file, 1).unwrap();
    let signer = key();
    let release = authenticate(
        &data,
        &signer.sign(&data).to_bytes(),
        &signer.verifying_key(),
    )
    .unwrap();
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    crate::storage::load(&mut db, false).unwrap();
    assert_eq!(
        release.database_schema(),
        db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap()
    );
    assert_eq!(release.size(), 3);
    let mut bytes = Vec::new();
    release
        .open_package(&dir)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"abc");
    fs::write(&file, b"abd").unwrap();
    assert_eq!(release.open_package(&dir).unwrap_err(), Error::Digest);
    fs::write(&file, b"abcd").unwrap();
    assert_eq!(release.open_package(&dir).unwrap_err(), Error::Size);
    fs::remove_file(file).unwrap();
    assert_eq!(release.open_package(&dir).unwrap_err(), Error::Io);
    fs::remove_dir(dir).unwrap();
}

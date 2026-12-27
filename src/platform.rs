use happrs::diagnostics::Failure;
use std::path::PathBuf;
pub fn database(demo: bool) -> Result<PathBuf, Failure> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Failure::Storage)?;
    let dir = base.join("HappRS");
    std::fs::create_dir_all(&dir).map_err(|_| Failure::Storage)?;
    Ok(dir.join(if demo { "demo.db" } else { "catalog.db" }))
}

#[cfg(windows)]
pub fn protect(bytes: &[u8], seal: bool) -> Result<Vec<u8>, String> {
    use windows::{
        Security::Cryptography::{
            CryptographicBuffer as Buffer, DataProtection::DataProtectionProvider as Provider,
        },
        core::{Array, HSTRING},
    };
    let run = || -> windows::core::Result<Vec<u8>> {
        let input = Buffer::CreateFromByteArray(bytes)?;
        let output = if seal {
            Provider::CreateOverloadExplicit(&HSTRING::from("LOCAL=user"))?
                .ProtectAsync(&input)?
                .join()?
        } else {
            Provider::new()?.UnprotectAsync(&input)?.join()?
        };
        let mut data = Array::new();
        Buffer::CopyToByteArray(&output, &mut data)?;
        Ok(data.to_vec())
    };
    run().map_err(|_| "Windows не смогла обработать защищённые данные".into())
}
#[cfg(not(windows))]
pub fn protect(_: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Err("Хранилище недоступно".into())
}
#[test]
#[cfg(windows)]
fn user_protection() {
    let bytes = b"TEST_SECRET_ONLY";
    let sealed = protect(bytes, true).unwrap();
    assert!(!sealed.windows(bytes.len()).any(|x| x == bytes));
    assert_eq!(protect(&sealed, false).unwrap(), bytes);
}

#[test]
#[cfg(windows)]
fn encrypted_import_and_refresh() {
    use happrs::{
        storage,
        subscriptions::{Request, update},
    };
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    storage::load(&mut db, false).unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let source = "https://example.invalid/TEST_SECRET";
    let line = format!(
        "vless://00000000-0000-0000-0000-000000000001@example.invalid:443?security=reality&sni=test.invalid&pbk={}#first",
        "A".repeat(43)
    );
    let request = Request::Add {
        name: "test".into(),
        input: source.into(),
        remote: true,
    };
    let c = update(&mut db, request, &stop, protect, |_| {
        Ok((line.clone(), Default::default()))
    })
    .unwrap();
    let blob: Vec<u8> = db
        .query_row("SELECT payload FROM secrets", [], |r| r.get(0))
        .unwrap();
    assert!(!String::from_utf8_lossy(&blob).contains("TEST_SECRET"));
    let renamed = update(
        &mut db,
        Request::Refresh(c.groups[0].id),
        &stop,
        protect,
        |url| {
            assert_eq!(url, source);
            Ok((line.replace("#first", "#second"), Default::default()))
        },
    )
    .unwrap();
    assert_eq!(c.groups[0].nodes[0].id, renamed.groups[0].nodes[0].id);
    assert_eq!(renamed.groups[0].nodes[0].name, "second");
}

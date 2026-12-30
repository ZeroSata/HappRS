#[cfg(windows)]
pub mod desktop;
#[cfg(windows)]
pub mod links;
#[cfg(windows)]
pub mod proxy;
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod tun;
#[cfg(windows)]
#[allow(unsafe_code)] // WinINet and TCP owner APIs.
pub mod wininet;
use happrs::diagnostics::Failure;
use std::path::PathBuf;
#[cfg(all(windows, feature = "portable"))]
pub fn startup_error(error: Failure) {
    notice(error.to_string(), true);
}
#[cfg(all(windows, feature = "portable"))]
pub fn updated() {
    notice(
        "Обновление установлено. Закройте это сообщение и откройте happrs.exe снова.".into(),
        false,
    );
}
#[cfg(all(windows, feature = "portable"))]
#[allow(unsafe_code)]
fn notice(message: String, error: bool) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW},
        core::{HSTRING, w},
    };
    let text = HSTRING::from(message);
    let icon = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    // SAFETY: caption and error text live for the entire synchronous call.
    unsafe {
        let _ = MessageBoxW(None, &text, w!("HappRS"), MB_OK | icon);
    }
}
pub fn data_dir() -> Result<PathBuf, Failure> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Failure::Storage)?;
    let dir = base.join("HappRS");
    std::fs::create_dir_all(&dir).map_err(|_| Failure::Storage)?;
    Ok(dir)
}
pub fn database(demo: bool) -> Result<PathBuf, Failure> {
    Ok(data_dir()?.join(if demo { "demo.db" } else { "catalog.db" }))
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

#[test]
#[cfg(windows)]
fn encrypted_remove_then_refresh() {
    use happrs::{
        edit::{self, Change, Target},
        storage,
        subscriptions::{Request, update},
    };
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    storage::load(&mut db, false).unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let source = "https://example.invalid/list";
    let line = format!(
        "vless://00000000-0000-0000-0000-000000000001@example.invalid:443?security=reality&sni=test.invalid&pbk={}#first",
        "A".repeat(43)
    );
    let list = format!("{line}\n\n{}", line.replace(":443", ":444"));
    let request = Request::Add {
        name: "test".into(),
        input: source.into(),
        remote: true,
    };
    let c = update(&mut db, request, &stop, protect, |_| {
        Ok((list.clone(), Default::default()))
    })
    .unwrap();
    let g = &c.groups[0];
    let t = Target {
        source: g.id,
        node: Some(g.nodes[0].id),
        revision: g.revision,
    };
    assert!(
        edit::apply(&mut db, false, t, Change::Delete, |_, _| Err(
            "locked".into()
        ))
        .is_err()
    );
    let edited = edit::apply(&mut db, false, t, Change::Delete, protect).unwrap();
    assert_eq!(edited.groups[0].nodes.len(), 1);
    let refreshed = update(&mut db, Request::Refresh(t.source), &stop, protect, |_| {
        Ok((list, Default::default()))
    })
    .unwrap();
    assert_ne!(refreshed.groups[0].nodes[0].id, g.nodes[0].id);
    assert_eq!(refreshed.groups[0].nodes[1].id, g.nodes[1].id);
}
#[test]
#[cfg(windows)]
fn encrypted_provider_labels_and_links() {
    use happrs::{
        storage,
        subscriptions::{Request, update},
    };
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    storage::load(&mut db, false).unwrap();
    let marker = "SYNTHETIC_DISPLAY";
    let input = format!(
        "#profile-title: {marker}\n#announce: {marker}\n#support-url: https://example.invalid/{marker}\nsocks://local.invalid:80#{marker}"
    );
    let req = Request::Add {
        name: String::new(),
        input,
        remote: false,
    };
    update(&mut db, req, &Default::default(), protect, |_| {
        panic!("local import")
    })
    .unwrap();
    let (a,b,source,node):(Vec<u8>,Vec<u8>,String,String)=db.query_row(
        "SELECT provider,payload,sources.name,nodes.name FROM sources JOIN secrets ON secrets.source=sources.id JOIN nodes ON nodes.source=sources.id",[],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
    assert!(source.is_empty() && node.is_empty());
    assert!(
        [a, b]
            .iter()
            .all(|blob| !String::from_utf8_lossy(blob).contains(marker))
    );
    let c = storage::load_with(&mut db, false, protect).unwrap();
    let group = &c.groups[0];
    assert_eq!(group.name, marker);
    assert_eq!(group.nodes[0].name, marker);
    assert_eq!(group.details.notice.as_deref(), Some(marker));
    use happrs::routing::{Action, Editor, Profile, for_node};
    let mut editor = Editor::open(&db, group.id, protect).unwrap();
    editor.profiles.items.push(Profile {
        name: marker.into(),
        rules: vec![],
        fallback: Action::Block,
    });
    editor.profiles.active = Some(0);
    editor.save(&mut db, protect).unwrap();
    let cipher: Vec<u8> = db
        .query_row("SELECT payload FROM route_sets", [], |row| row.get(0))
        .unwrap();
    assert!(!String::from_utf8_lossy(&cipher).contains(marker));
    let tx = db.transaction().unwrap();
    let profile = for_node(&tx, group.nodes[0].id, protect).unwrap().unwrap();
    assert_eq!(profile.name, marker);
    assert!(profile.fallback == Action::Block);
    assert!(
        group
            .details
            .support_url
            .as_ref()
            .unwrap()
            .ends_with(marker)
    );
}

//! A route_sets transaction publishes the two content hashes, never a mutable "latest" path.
use super::integrity::hashed;
use super::*;
use happrs::routing::{Kind, Profiles};
use std::fs::File;
use std::{collections::BTreeSet, fs, io::Seek, path::PathBuf, process::Command};

const LIMIT: u64 = 256 * 1024 * 1024;
const FILES: [&str; 2] = ["geoip.dat", "geosite.dat"];
const IO: &str = "Не удалось подготовить каталог баз";
type Pair = [String; 2];

pub(super) struct Bundle {
    dir: PathBuf,
    files: [File; 2],
}
impl Bundle {
    pub(super) fn configure(&self, cmd: &mut Command) {
        cmd.env("XRAY_LOCATION_ASSET", &self.dir);
    }

    fn load(dir: PathBuf, pair: &Pair) -> Result<Self, String> {
        let read = |i: usize| {
            hashed(&dir.join(FILES[i]), LIMIT)
                .filter(|(_, digest)| digest == &pair[i])
                .map(|(f, _)| f)
                .ok_or_else(|| format!("{} — файл отсутствует или изменён", FILES[i]))
        };
        let files = [read(0)?, read(1)?];
        Ok(Self { dir, files })
    }
}

fn cache() -> Result<PathBuf, String> {
    Ok(platform::data_dir().map_err(|_| IO)?.join("geo"))
}
fn location(root: &Path, pair: &Pair) -> PathBuf {
    // Short directory name for Windows. Both full hashes are always checked.
    root.join(format!("{}-{}", &pair[0][..32], &pair[1][..32]))
}
pub(super) fn open(pair: &Pair) -> Result<Bundle, String> {
    Bundle::load(location(&cache()?, pair), pair)
}

mod dat;

fn check(core: &Path, bundle: &mut Bundle, profiles: &Profiles) -> Result<(), String> {
    let _image = verified(core).map_err(|_| "Не удалось проверить xray.exe")?;
    for (i, kind, key, prefix) in [
        (0, Kind::GeoIp, "ip", "geoip"),
        (1, Kind::GeoSite, "domain", "geosite"),
    ] {
        let fail = || format!("{} — проверьте формат базы и коды в правилах", FILES[i]);
        let mut bytes = vec![];
        let file = &mut bundle.files[i];
        file.rewind()
            .and_then(|_| file.read_to_end(&mut bytes))
            .map_err(|_| fail())?;
        let first = dat::first_code(&bytes, kind).ok_or_else(fail)?.to_owned();
        drop(bytes);
        let codes: BTreeSet<_> = profiles
            .geo_rules()
            .filter(|r| r.kind == kind)
            .map(|r| r.value.as_str())
            .chain([first.as_str()])
            .map(|v| format!("{prefix}:{v}"))
            .collect();
        let config = serde_json::json!({
            "outbounds":[{"protocol":"freedom","tag":"direct"}],
            "routing":{"rules":[{(key):codes,"outboundTag":"direct"}]}
        });
        let mut cmd = CommandWrap::with_new(core, |c| {
            bundle.configure(c);
            c.args(["run", "-test", "-config", "stdin:", "-format", "json"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        });
        isolated(&mut cmd);
        let mut child = cmd.spawn().map_err(|_| fail())?;
        let mut input = child.stdin().take().ok_or_else(fail)?;
        serde_json::to_writer(&mut input, &config).map_err(|_| fail())?;
        drop(input);
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().map_err(|_| fail())? {
                if !status.success() {
                    return Err(fail());
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(30) {
                return Err(format!("{} — превышено время проверки", FILES[i]));
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    Ok(())
}

fn install(root: &Path, source: &Path, core: &Path, profiles: &Profiles) -> Result<Pair, String> {
    fs::create_dir_all(root).map_err(|_| IO)?;
    let read = |name| {
        hashed(&source.join(name), LIMIT)
            .ok_or_else(|| format!("{name} — нужен доступный непустой файл до 256 МиБ"))
    };
    let (a, ip) = read(FILES[0])?;
    let (b, site) = read(FILES[1])?;
    let pair = [ip, site];
    let dir = location(root, &pair);
    if dir.exists() {
        check(core, &mut Bundle::load(dir, &pair)?, profiles)?;
        return Ok(pair);
    }
    let tmp = root.join(format!(
        ".stage-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&tmp).map_err(|_| IO)?;
    let result = (|| {
        for (mut input, name) in [a, b].into_iter().zip(FILES) {
            let mut copy = || -> std::io::Result<()> {
                input.rewind()?;
                let mut out = File::create_new(tmp.join(name))?;
                std::io::copy(&mut input, &mut out)?;
                out.sync_all()
            };
            copy().map_err(|_| format!("{name} — ошибка копирования"))?;
        }
        check(core, &mut Bundle::load(tmp.clone(), &pair)?, profiles)?;
        fs::rename(&tmp, &dir).map_err(|_| IO)?;
        Ok(pair)
    })();
    if result.is_err() {
        for name in FILES {
            let _ = fs::remove_file(tmp.join(name));
        }
        let _ = fs::remove_dir(tmp);
    }
    result
}

pub(crate) fn prepare(profiles: &mut Profiles, source: Option<&Path>) -> Result<(), String> {
    profiles.validate()?;
    let core = std::env::current_exe()
        .map_err(|_| IO)?
        .with_file_name("xray.exe");
    if let Some(source) = source {
        if !source.is_absolute() {
            return Err("Укажите полный путь к папке с базами".into());
        }
        profiles.assets = Some(install(&cache()?, source, &core, profiles)?);
    } else if profiles.geo_rules().next().is_some() {
        let pair = profiles
            .assets
            .as_ref()
            .ok_or("Выберите папку с geoip.dat и geosite.dat")?;
        check(&core, &mut open(pair)?, profiles)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use happrs::routing::{Action, Editor, Rule, resolve};
    use rusqlite::Connection;

    fn plain(bytes: &[u8], _: bool) -> Result<Vec<u8>, String> {
        Ok(bytes.to_vec())
    }

    fn example(e: &mut Editor) {
        let mut profile = happrs::routing::Profile {
            name: "Geo".into(),
            fallback: Action::Block,
            rules: vec![],
        };
        for (kind, value) in [(Kind::GeoIp, "private"), (Kind::GeoSite, "google")] {
            profile.rules.push(Rule {
                kind,
                value: value.into(),
                action: Action::Direct,
            });
        }
        e.profiles.active = Some(0);
        e.profiles.items.push(profile);
    }

    #[test]
    #[ignore = "HappRS-P3 only, synthetic catalog and offline DAT files"]
    fn p64_guest() {
        super::super::lab::require_guest();
        let path = platform::database(false).unwrap();
        assert!(!path.exists());
        let mut db = Connection::open(path).unwrap();
        storage::load_with(&mut db, true, platform::protect).unwrap();
        let mut e = Editor::open(&db, 1, platform::protect).unwrap();
        example(&mut e);
        prepare(&mut e.profiles, std::env::current_exe().unwrap().parent()).unwrap();
        e.save(&mut db, platform::protect).unwrap();
        let tx = db.transaction().unwrap();
        let pair = resolve(&tx, 11, platform::protect)
            .unwrap()
            .unwrap()
            .assets
            .unwrap();
        open(&pair).unwrap();
    }

    #[test]
    #[ignore = "local verified Xray and archived geoip.dat/geosite.dat, no network"]
    fn geo_update() {
        let lab = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/vm-lab");
        let core = lab.join("p34-core/xray.exe");
        let source = lab.join("p64-assets");
        let cache = lab.join(format!("geo-test-{}", std::process::id()));
        fs::create_dir(&cache).unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        storage::load_with(&mut db, true, plain).unwrap();
        let mut e = Editor::open(&db, 1, plain).unwrap();
        example(&mut e);
        let old = install(&cache, &source, &core, &e.profiles).unwrap();
        e.profiles.assets = Some(old.clone());
        e.save(&mut db, plain).unwrap();
        let old_dir = location(&cache, &old);
        let mut live = Bundle::load(old_dir.clone(), &old).unwrap();
        let update = cache.join("incoming");
        fs::create_dir(&update).unwrap();
        for name in FILES {
            fs::copy(source.join(name), update.join(name)).unwrap();
        }
        e.profiles.items[0].fallback = Action::Proxy;
        for name in FILES {
            let path = update.join(name);
            let len = fs::metadata(&path).unwrap().len();
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(len - 1)
                .unwrap();
            assert!(
                install(&cache, &update, &core, &e.profiles)
                    .unwrap_err()
                    .contains(name)
            );
            fs::copy(source.join(name), path).unwrap();
        }
        e.profiles.items[0].rules[1].value = "p64-no-such-tag".into();
        assert!(
            install(&cache, &update, &core, &e.profiles)
                .unwrap_err()
                .contains(FILES[1])
        );
        let read = |db: &Connection| {
            let tx = db.unchecked_transaction().unwrap();
            resolve(&tx, 11, plain).unwrap().unwrap()
        };
        let persisted = read(&db);
        assert!(persisted.profile.fallback == Action::Block);
        assert_eq!(persisted.assets.as_ref(), Some(&old));
        e.profiles.items[0].rules[1].value = "google".into();
        // Reorder whole entries to model a different, valid edition.
        let path = update.join(FILES[1]);
        let mut bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..2], &[10, 17]);
        bytes.rotate_left(19);
        fs::write(&path, bytes).unwrap();
        let new = install(&cache, &update, &core, &e.profiles).unwrap();
        assert_ne!(old, new);
        e.profiles.assets = Some(new.clone());
        e.save(&mut db, plain).unwrap();
        let persisted = read(&db);
        assert!(persisted.profile.fallback == Action::Proxy);
        assert_eq!(persisted.assets.as_ref(), Some(&new));
        check(&core, &mut live, &e.profiles).unwrap();
        drop(live);
        for dir in [old_dir, location(&cache, &new), update] {
            for name in FILES {
                fs::remove_file(dir.join(name)).unwrap();
            }
            fs::remove_dir(dir).unwrap();
        }
        fs::remove_dir(cache).unwrap();
    }
}

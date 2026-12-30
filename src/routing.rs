//! User-owned policy. Imported JSON never supplies executable routing fragments.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Proxy,
    Direct,
    Block,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Domain,
    Ip,
    Process,
    GeoIp,
    GeoSite,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub kind: Kind,
    pub value: String,
    pub action: Action,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub rules: Vec<Rule>,
    pub fallback: Action,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profiles {
    pub active: Option<usize>,
    pub items: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<[String; 2]>,
}
pub struct Editor {
    source: i64,
    catalog_revision: i64,
    revision: i64,
    locked: bool,
    pub profiles: Profiles,
}
const DB: &str = "Не удалось прочитать или сохранить маршрутизацию";
const STALE: &str = "Подписка или профили изменились. Откройте редактор заново";
const LOCK: &str = "Для JSON-подписки ручная маршрутизация недоступна";
type Protect = fn(&[u8], bool) -> Result<Vec<u8>, String>;

fn network(value: &str) -> bool {
    let Some((address, prefix)) = value.split_once('/') else {
        return value.parse::<IpAddr>().is_ok();
    };
    let (Ok(address), Ok(prefix)) = (address.parse::<IpAddr>(), prefix.parse::<u32>()) else {
        return false;
    };
    let (bits, width) = match address {
        IpAddr::V4(a) => (u32::from(a) as u128, 32),
        IpAddr::V6(a) => (u128::from(a), 128),
    };
    prefix <= width
        && bits.trailing_zeros() >= width - prefix
        && value == format!("{address}/{prefix}")
}
impl Rule {
    pub(crate) fn matcher(&self) -> Option<(&'static str, String)> {
        let v = self.value.as_str();
        match self.kind {
            Kind::Domain
                if !v.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                    && v.len() <= 253
                    && v.split('.').all(|s| {
                        (1..=63).contains(&s.len())
                            && !s.starts_with('-')
                            && !s.ends_with('-')
                            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    }) =>
            {
                Some(("domain", format!("domain:{}", v.to_ascii_lowercase())))
            }
            Kind::Ip if network(v) => Some(("ip", v.into())),
            Kind::GeoIp | Kind::GeoSite
                if (1..=128).contains(&v.len())
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) =>
            {
                if self.kind == Kind::GeoIp {
                    Some(("ip", format!("geoip:{v}")))
                } else {
                    Some(("domain", format!("geosite:{v}")))
                }
            }
            Kind::Process => {
                let name = v.to_lowercase();
                let stem = name.strip_suffix(".exe").unwrap_or(&name);
                (stem.len() <= 255
                    && stem.trim_matches([' ', '.']) == stem
                    && !stem.is_empty()
                    && stem
                        .chars()
                        .all(|c| c.is_alphanumeric() || " ._-".contains(c)))
                .then(|| ("process", stem.into()))
            }
            _ => None,
        }
    }
}
impl Profiles {
    pub fn geo_rules(&self) -> impl Iterator<Item = &Rule> {
        self.items
            .iter()
            .flat_map(|p| &p.rules)
            .filter(|r| matches!(r.kind, Kind::GeoIp | Kind::GeoSite))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.assets.as_ref().is_some_and(|pair| {
            pair.iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            return Err("Повреждена версия баз маршрутизации".into());
        }
        if self.items.len() > 32 || self.active.is_some_and(|i| i >= self.items.len()) {
            return Err("Проверьте выбор профиля. Максимум 32 профиля".into());
        }
        let mut names = std::collections::HashSet::new();
        for (i, p) in self.items.iter().enumerate() {
            if p.name.trim() != p.name
                || p.name.is_empty()
                || p.name.chars().count() > 64
                || p.name.chars().any(char::is_control)
                || !names.insert(p.name.to_lowercase())
            {
                return Err(format!(
                    "Профиль №{} — нужно уникальное имя до 64 символов без пробелов по краям",
                    i + 1
                ));
            }
            if p.rules.len() > 128 {
                return Err("Максимум 128 правил на профиль".into());
            }
            if let Some(j) = p.rules.iter().position(|r| r.matcher().is_none()) {
                return Err(format!(
                    "Профиль №{}, правило №{} — проверьте значение",
                    i + 1,
                    j + 1
                ));
            }
        }
        Ok(())
    }
    pub fn remove(&mut self, index: usize) {
        self.items.remove(index);
        self.active = self
            .active
            .filter(|&i| i != index)
            .map(|i| if i > index { i - 1 } else { i });
    }
}
impl Editor {
    pub fn source(&self) -> i64 {
        self.source
    }
    pub fn locked(&self) -> bool {
        self.locked
    }
    pub fn open(db: &Connection, source: i64, protect: Protect) -> Result<Self, String> {
        let (catalog_revision, remote, revision, blob): (i64, bool, i64, Option<Vec<u8>>) = db
            .query_row(
                "SELECT s.revision,s.remote,coalesce(r.revision,0),r.payload
             FROM sources s LEFT JOIN route_sets r ON s.id=r.source WHERE s.id=?",
                [source],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(|_| DB)?;
        let profiles = if let Some(blob) = blob {
            let plain = Zeroizing::new(protect(&blob, false).map_err(|_| DB)?);
            let (owner, data): (i64, Profiles) = serde_json::from_slice(&plain).map_err(|_| DB)?;
            if owner != source {
                return Err(DB.into());
            }
            data.validate()?;
            data
        } else {
            Profiles::default()
        };
        let locked = if remote {
            let payload: Vec<u8> = db
                .query_row(
                    "SELECT payload FROM secrets WHERE source=?",
                    [source],
                    |r| r.get(0),
                )
                .map_err(|_| DB)?;
            let plain = Zeroizing::new(protect(&payload, false).map_err(|_| DB)?);
            let body = std::str::from_utf8(&plain).map_err(|_| DB)?;
            body.lines().skip(1).all(|s| s.starts_with('{'))
        } else {
            false
        };
        Ok(Self {
            source,
            catalog_revision,
            revision,
            locked,
            profiles,
        })
    }
    pub fn save(&mut self, db: &mut Connection, protect: Protect) -> Result<(), String> {
        let tx = db.transaction().map_err(|_| DB)?;
        let old = Self::open(&tx, self.source, protect)?;
        if old.catalog_revision != self.catalog_revision || old.revision != self.revision {
            return Err(STALE.into());
        }
        if old.locked {
            // After a format change the user can explicitly turn the old policy off.
            if old.profiles.active.is_none() || self.profiles.active.is_some() {
                return Err(LOCK.into());
            }
            self.profiles.items = old.profiles.items;
        }
        self.profiles.validate()?;
        if !old.locked
            && self.profiles.assets.is_none()
            && self.profiles.geo_rules().next().is_some()
        {
            return Err("Сначала проверьте GeoIP и GeoSite".into());
        }
        let plain =
            Zeroizing::new(serde_json::to_vec(&(self.source, &self.profiles)).map_err(|_| DB)?);
        let payload = protect(&plain, true).map_err(|_| DB)?;
        tx.execute(
            "INSERT INTO route_sets(source,revision,payload) VALUES(?,1,?)
            ON CONFLICT(source) DO UPDATE SET revision=revision+1,payload=excluded.payload",
            params![self.source, payload],
        )
        .map_err(|_| DB)?;
        tx.commit().map_err(|_| DB)?;
        self.revision += 1;
        Ok(())
    }
}
/// Use the same read transaction as the selected server credentials.
pub fn for_node(
    db: &rusqlite::Transaction<'_>,
    node: i64,
    protect: Protect,
) -> Result<Option<Profile>, String> {
    Ok(resolve(db, node, protect)?.map(|r| r.profile))
}

pub struct Resolved {
    pub profile: Profile,
    pub assets: Option<[String; 2]>,
}

pub fn resolve(
    db: &rusqlite::Transaction<'_>,
    node: i64,
    protect: Protect,
) -> Result<Option<Resolved>, String> {
    let source = db
        .query_row(
            "SELECT n.source FROM nodes n JOIN route_sets r ON n.source=r.source WHERE n.id=?",
            [node],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| DB)?;
    let Some(source) = source else {
        return Ok(None);
    };
    let mut editor = Editor::open(db, source, protect)?;
    let Some(i) = editor.profiles.active else {
        return Ok(None);
    };
    if editor.locked {
        return Err(LOCK.into());
    }
    let profile = editor.profiles.items.swap_remove(i);
    let assets = if profile
        .rules
        .iter()
        .any(|r| matches!(r.kind, Kind::GeoIp | Kind::GeoSite))
    {
        Some(
            editor
                .profiles
                .assets
                .ok_or("Отсутствуют базы маршрутизации")?,
        )
    } else {
        None
    };
    Ok(Some(Resolved { profile, assets }))
}

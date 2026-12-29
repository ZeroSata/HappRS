//! Only scalar preferences. Addresses and profile text stay in protected storage.
use happrs::domain::Catalog;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub open: bool,
    pub hours: u32,
    pub provider: bool,
    pub timeout: u32,
    pub alphabet: bool,
    pub notify: bool,
    pub reject_duplicates: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            open: false,
            hours: 0,
            provider: false,
            timeout: 15,
            alphabet: false,
            notify: true,
            reject_duplicates: false,
        }
    }
}
#[derive(Default)]
pub struct Schedule {
    pub groups: BTreeMap<i64, Policy>,
    pending: BTreeSet<i64>,
    last: BTreeMap<i64, i64>,
    pub auto_connect: bool,
}
pub fn now() -> i64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs() as i64
}
impl Schedule {
    pub fn load(db: &Connection) -> rusqlite::Result<Self> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS refresh_policy(
            source INTEGER PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,
            on_open INTEGER NOT NULL,hours INTEGER NOT NULL,provider_interval INTEGER NOT NULL,
            timeout INTEGER NOT NULL,alphabet INTEGER NOT NULL,notify INTEGER NOT NULL,reject_duplicates INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS launch_policy(id INTEGER PRIMARY KEY CHECK(id=1), auto_connect INTEGER NOT NULL);")?;
        let mut schedule = Self {
            auto_connect: db.query_row(
                "SELECT EXISTS(SELECT 1 FROM launch_policy WHERE auto_connect=1)",
                [],
                |r| r.get(0),
            )?,
            ..Default::default()
        };
        let mut stmt=db.prepare("SELECT s.id,s.updated,p.on_open,p.hours,p.provider_interval,p.timeout,p.alphabet,p.notify,p.reject_duplicates FROM sources s LEFT JOIN refresh_policy p ON p.source=s.id WHERE s.remote=1")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            schedule
                .last
                .insert(id, row.get::<_, Option<i64>>(1)?.unwrap_or(0));
            if let Some(open) = row.get::<_, Option<bool>>(2)? {
                if open {
                    schedule.pending.insert(id);
                }
                schedule.groups.insert(
                    id,
                    Policy {
                        open,
                        hours: row.get::<_, u32>(3)?.min(720),
                        provider: row.get(4)?,
                        timeout: row.get::<_, u32>(5)?.clamp(5, 60),
                        alphabet: row.get(6)?,
                        notify: row.get(7)?,
                        reject_duplicates: row.get(8)?,
                    },
                );
            }
        }
        Ok(schedule)
    }
    pub fn save(&self, db: &Connection) -> rusqlite::Result<()> {
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO launch_policy VALUES(1,?)",
            [self.auto_connect],
        )?;
        for (id, p) in &self.groups {
            tx.execute("INSERT OR REPLACE INTO refresh_policy SELECT id,?,?,?,?,?,?,? FROM sources WHERE id=? AND remote=1",params![p.open,p.hours,p.provider,p.timeout,p.alphabet,p.notify,p.reject_duplicates,id])?;
        }
        tx.commit()
    }
    pub fn policy(&self, id: i64) -> Policy {
        self.groups.get(&id).copied().unwrap_or_default()
    }
    pub fn track_new(&mut self, data: &Catalog) {
        for group in data.groups.iter().filter(|g| g.remote) {
            self.last.entry(group.id).or_insert_with(now);
        }
    }
    pub fn attempted(&mut self, id: i64, at: i64) {
        self.pending.remove(&id);
        self.last.insert(id, at);
    }
    pub fn due(&self, data: &Catalog, at: i64) -> Option<i64> {
        data.groups.iter().filter(|g| g.remote).find_map(|g| {
            let p = self.policy(g.id);
            let hours = if p.provider {
                g.details.hours.unwrap_or(p.hours)
            } else {
                p.hours
            };
            let last = self.last.get(&g.id).copied().unwrap_or(0);
            ((p.open && self.pending.contains(&g.id))
                || (hours > 0 && at.saturating_sub(last) >= i64::from(hours) * 3600))
                .then_some(g.id)
        })
    }
}
#[test]
fn p5_schedule_coalesces_wake_and_keeps_groups_independent() {
    let mut db = Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    db.execute("UPDATE sources SET remote=1", []).unwrap();
    for g in &mut data.groups {
        g.remote = true;
    }
    let id = data.groups[0].id;
    let mut schedule = Schedule::load(&db).unwrap();
    assert_eq!(schedule.due(&data, now()), None);
    schedule.groups.insert(
        id,
        Policy {
            open: true,
            hours: 2,
            timeout: 25,
            ..Default::default()
        },
    );
    schedule.save(&db).unwrap();
    let mut s = Schedule::load(&db).unwrap();
    assert_eq!(s.policy(data.groups[1].id), Policy::default());
    assert_eq!(s.due(&data, 10), Some(id));
    s.attempted(id, 10);
    assert_eq!(s.due(&data, 7209), None);
    assert_eq!(s.due(&data, 99000), Some(id));
    s.attempted(id, 99000);
    assert_eq!(s.due(&data, 99001), None);
    data.groups[0].details.hours = Some(1);
    s.groups.get_mut(&id).unwrap().provider = true;
    assert_eq!(s.due(&data, 102600), Some(id));
}

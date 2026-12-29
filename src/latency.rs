//! Direct TCP checks for catalog records. The UI only receives node IDs and timings.
use crate::platform;
use happrs::{domain::Catalog, import};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    collections::HashMap,
    future::Future,
    sync::mpsc::{self, Receiver, Sender},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use tokio::{net::TcpStream, task::JoinSet, time::timeout};
use zeroize::Zeroizing;

const LIMIT: usize = 8;
const DEADLINE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub enum Scope {
    All,
    Group(i64),
    Node(i64),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reading {
    Ms(u64),
    Timeout,
    Unreachable,
    NoTcp,
    NoProfile,
}

struct Source {
    id: i64,
    revision: i64,
    count: usize,
    // Position in the protected payload, independent of display order.
    nodes: Vec<(usize, i64, bool)>,
}

fn snapshot(data: &Catalog, scope: Scope) -> Vec<Source> {
    data.groups
        .iter()
        .filter_map(|g| {
            if matches!(scope, Scope::Group(id) if id != g.id) {
                return None;
            }
            let nodes: Vec<_> = g
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| !matches!(scope, Scope::Node(id) if id != n.id))
                .map(|(i, n)| {
                    (
                        i,
                        n.id,
                        !n.description.contains(" / QUIC")
                            && !n.description.starts_with("Hysteria2"),
                    )
                })
                .collect();
            (!nodes.is_empty()).then_some(Source {
                id: g.id,
                revision: g.revision,
                count: g.nodes.len(),
                nodes,
            })
        })
        .collect()
}

fn payload(db: &Connection, source: &Source) -> Option<Zeroizing<String>> {
    let blob: Vec<u8> = db
        .query_row(
            "SELECT payload FROM secrets JOIN sources ON source=id WHERE id=? AND revision=?",
            params![source.id, source.revision],
            |r| r.get(0),
        )
        .ok()?;
    let bytes = platform::protect(&blob, false).ok()?;
    String::from_utf8(bytes).ok().map(Zeroizing::new)
}

async fn measure<T>(
    connect: impl Future<Output = std::io::Result<T>>,
    deadline: Duration,
) -> Reading {
    let start = Instant::now();
    match timeout(deadline, connect).await {
        Ok(Ok(_)) => Reading::Ms((start.elapsed().as_millis() as u64).max(1)),
        Ok(Err(e)) if e.kind() != std::io::ErrorKind::TimedOut => Reading::Unreachable,
        _ => Reading::Timeout,
    }
}

type Sample = (i64, Reading);
async fn send_next(tasks: &mut JoinSet<Sample>, tx: &Sender<Sample>) -> Result<(), ()> {
    let sample = tasks.join_next().await.ok_or(())?.map_err(|_| ())?;
    tx.send(sample).map_err(|_| ())
}

async fn run(
    sources: Vec<Source>,
    tx: Sender<Sample>,
    load: impl Fn(&Source) -> Option<Zeroizing<String>>,
) -> Result<(), ()> {
    let mut tasks = JoinSet::new();
    for source in sources {
        let text = load(&source);
        let records = text
            .as_deref()
            .and_then(|s| s.split_once('\n'))
            .map(|(_, body)| {
                body.lines()
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|rows| rows.len() == source.count);
        for (index, id, tcp) in source.nodes {
            if !tcp {
                tx.send((id, Reading::NoTcp)).map_err(|_| ())?;
                continue;
            }
            let Some((host, port)) = records
                .as_ref()
                .and_then(|rows| import::endpoint(rows[index].trim()))
            else {
                tx.send((id, Reading::NoProfile)).map_err(|_| ())?;
                continue;
            };
            if tasks.len() == LIMIT {
                send_next(&mut tasks, &tx).await?;
            }
            tasks.spawn(async move {
                let connect = TcpStream::connect((host.as_str(), port));
                (id, measure(connect, DEADLINE).await)
            });
        }
    }
    while !tasks.is_empty() {
        send_next(&mut tasks, &tx).await?;
    }
    Ok(())
}

struct Batch {
    worker: JoinHandle<Result<(), ()>>,
    _stop: Sender<()>,
    rx: Receiver<Sample>,
    total: usize,
    fresh: HashMap<i64, Reading>,
}

pub struct Latency {
    results: HashMap<i64, Reading>,
    batch: Option<Batch>,
    pub sorted: bool,
}

impl Default for Latency {
    fn default() -> Self {
        Self {
            results: HashMap::new(),
            batch: None,
            sorted: true,
        }
    }
}

async fn until_cancelled(
    work: impl Future<Output = Result<(), ()>>,
    cancelled: Receiver<()>,
) -> Result<(), ()> {
    let mut work = std::pin::pin!(work);
    while cancelled.try_recv() == Err(mpsc::TryRecvError::Empty) {
        if let Ok(result) = timeout(Duration::from_millis(40), &mut work).await {
            return result;
        }
    }
    Err(())
}

impl Latency {
    pub fn has_results(&self) -> bool {
        !self.results.is_empty()
    }

    #[cfg(test)]
    pub fn with_results(samples: &[(i64, Reading)]) -> Self {
        Self {
            results: samples.iter().copied().collect(),
            ..Self::default()
        }
    }

    pub fn start(&mut self, data: &Catalog, scope: Scope) -> Result<(), &'static str> {
        if self.batch.is_some() {
            return Err("Проверка уже идёт");
        }
        let sources = snapshot(data, scope);
        let total = sources.iter().map(|s| s.nodes.len()).sum();
        if total == 0 {
            return Err("Нет серверов для проверки");
        }
        let (tx, rx) = mpsc::channel();
        let (stop, cancelled) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .spawn(move || {
                let db = Connection::open_with_flags(
                    platform::database(false).map_err(|_| ())?,
                    OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(|_| ())?;
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| ())?;
                let work = run(sources, tx, |s| payload(&db, s));
                let result = runtime.block_on(until_cancelled(work, cancelled));
                runtime.shutdown_background();
                result
            })
            .map_err(|_| "Не удалось запустить проверку TCP")?;
        self.batch = Some(Batch {
            worker,
            _stop: stop,
            rx,
            total,
            fresh: HashMap::new(),
        });
        Ok(())
    }
    pub fn cancel(&mut self) {
        // Disconnect both channels. The next batch has its own receiver.
        self.batch = None;
    }
    pub fn invalidate(&mut self) {
        self.cancel();
        self.results.clear();
    }
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.batch.as_ref().map(|b| (b.fresh.len(), b.total))
    }
    pub fn reading(&self, id: i64) -> Option<Reading> {
        self.batch
            .as_ref()
            .and_then(|b| b.fresh.get(&id))
            .or_else(|| self.results.get(&id))
            .copied()
    }
    pub fn rank(&self, id: i64) -> u64 {
        match self.results.get(&id) {
            Some(Reading::Ms(ms)) => *ms,
            _ => u64::MAX,
        }
    }
    pub fn poll(&mut self) -> Option<Result<(usize, usize), &'static str>> {
        let batch = self.batch.as_mut()?;
        let done = batch.worker.is_finished();
        batch.fresh.extend(batch.rx.try_iter());
        if !done {
            return None;
        }
        let batch = self.batch.take()?;
        if !matches!(batch.worker.join(), Ok(Ok(()))) || batch.fresh.len() != batch.total {
            return Some(Err("Ошибка проверки TCP. Повторите попытку."));
        }
        let failed = batch
            .fresh
            .values()
            .filter(|v| !matches!(v, Reading::Ms(_)))
            .count();
        self.results.extend(batch.fresh);
        Some(Ok((batch.total, failed)))
    }
}

#[cfg(test)]
mod tests;

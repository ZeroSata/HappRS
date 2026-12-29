//! Browser activation. The short-lived handler never opens the catalog or changes proxy settings.
use super::protect;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io,
    process::Command,
    sync::mpsc::{self, Receiver, SyncSender},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    runtime::{Builder, Runtime},
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

const LIMIT: usize = 32768;
const WAIT: Duration = Duration::from_secs(3);
type Link = Zeroizing<String>;

fn name() -> io::Result<String> {
    let mut hash = DefaultHasher::new();
    super::database(false)
        .map_err(io::Error::other)?
        .hash(&mut hash);
    Ok(format!(r"\\.\pipe\HappRS-links-{:x}", hash.finish()))
}

fn runtime() -> io::Result<Runtime> {
    Builder::new_current_thread().enable_all().build()
}

pub fn deliver(link: Link) -> io::Result<()> {
    if link.len() > LIMIT
        || !link
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("happ://"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = name()?;
    let sealed = protect(link.as_bytes(), true).map_err(io::Error::other)?;
    runtime()?.block_on(async {
        let mut started = false;
        for _ in 0..150 {
            match ClientOptions::new().open(&path) {
                Ok(pipe) => return timeout(WAIT, send(pipe, &sealed)).await?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if !started {
                        use std::os::windows::process::CommandExt;
                        let mut cmd = Command::new(std::env::current_exe()?);
                        cmd.args(["--listen-links", "--xray"]);
                        if cfg!(feature = "vm-renderer") {
                            cmd.arg("--wgpu");
                        }
                        // CREATE_NO_WINDOW. Never forward the URL to the long-lived GUI's argv.
                        cmd.creation_flags(0x08000000).spawn()?;
                        started = true;
                    }
                }
                Err(e) if e.raw_os_error() == Some(231) => {} // ERROR_PIPE_BUSY
                Err(e) => return Err(e),
            }
            sleep(Duration::from_millis(80)).await;
        }
        Err(io::ErrorKind::TimedOut.into())
    })
}

async fn send(mut pipe: NamedPipeClient, bytes: &[u8]) -> io::Result<()> {
    pipe.write_u32(bytes.len() as u32).await?;
    pipe.write_all(bytes).await?;
    if pipe.read_u8().await? != 1 {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

async fn receive(pipe: &mut NamedPipeServer, tx: &SyncSender<Link>) -> io::Result<()> {
    let n = pipe.read_u32().await? as usize;
    if n == 0 || n > LIMIT * 2 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; n];
    pipe.read_exact(&mut bytes).await?;
    let data = Zeroizing::new(protect(&bytes, false).map_err(io::Error::other)?);
    let raw = std::str::from_utf8(&data).map_err(io::Error::other)?;
    if raw.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let accepted = raw.eq_ignore_ascii_case("happ://show")
        || tx.try_send(Zeroizing::new(raw.to_owned())).is_ok();
    pipe.write_u8(accepted.into()).await?;
    // Let the client read the acknowledgement before disconnect discards it.
    let _ = pipe.read_u8().await;
    Ok(())
}

fn bind(path: &str) -> io::Result<NamedPipeServer> {
    ServerOptions::new()
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .create(path)
}

pub fn existing() -> io::Result<bool> {
    let path = name()?;
    runtime()?.block_on(async {
        for _ in 0..40 {
            match ClientOptions::new().open(&path) {
                Ok(pipe) => {
                    let bytes = protect(b"happ://show", true).map_err(io::Error::other)?;
                    timeout(WAIT, send(pipe, &bytes)).await??;
                    return Ok(true);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(e) if e.raw_os_error() == Some(231) => sleep(Duration::from_millis(50)).await,
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    })
}

pub struct Instance {
    rx: Receiver<Link>,
    context: Arc<OnceLock<eframe::egui::Context>>,
}
use std::sync::{Arc, OnceLock};
impl Instance {
    pub fn attach(self, ctx: eframe::egui::Context) -> Receiver<Link> {
        let _ = self.context.set(ctx);
        self.rx
    }
    pub fn claim() -> io::Result<Self> {
        // Bind before opening the catalog. A second process can forward commands
        // even while the first is still initializing the graphics backend.
        let context = Arc::new(OnceLock::new());
        let gui = context.clone();
        let rt = runtime()?;
        let mut pipe = {
            let _guard = rt.enter();
            bind(&name()?)?
        };
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new().spawn(move || {
            rt.block_on(async {
                while pipe.connect().await.is_ok() {
                    if matches!(timeout(WAIT, receive(&mut pipe, &tx)).await, Ok(Ok(())))
                        && let Some(ctx) = gui.get()
                    {
                        super::desktop::show(ctx);
                    }
                    let _ = pipe.disconnect();
                }
            });
        })?;
        Ok(Self { rx, context })
    }
}

#[test]
fn protected_pipe_reusable_after_invalid_message() {
    let path = format!(r"\\.\pipe\HappRS-test-{}", std::process::id());
    let (tx, rx) = mpsc::sync_channel(1);
    let rt = runtime().unwrap();
    let mut server = {
        let _guard = rt.enter();
        bind(&path).unwrap()
    };
    let peer = std::thread::spawn(move || {
        rt.block_on(async {
            for _ in 0..3 {
                timeout(WAIT, server.connect()).await.unwrap().unwrap();
                let _ = timeout(WAIT, receive(&mut server, &tx)).await.unwrap();
                server.disconnect().unwrap();
            }
        })
    });
    let sample = "happ://add/https://example.invalid/TEST";
    let bytes = protect(sample.as_bytes(), true).unwrap();
    runtime().unwrap().block_on(async {
        for i in 0..3 {
            let pipe = timeout(WAIT, async {
                loop {
                    if let Ok(p) = ClientOptions::new().open(&path) {
                        break p;
                    }
                    sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let data = if i == 0 { &b"bad"[..] } else { &bytes };
            assert_eq!(
                timeout(WAIT, send(pipe, data)).await.unwrap().is_ok(),
                i != 0
            );
            if i != 0 {
                assert_eq!(rx.try_recv().unwrap().as_str(), sample);
            }
        }
    });
    peer.join().unwrap();
}

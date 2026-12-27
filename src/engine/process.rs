use super::{Engine, EngineError as Error, Health, mock::Scenario};
use crate::session::Attempt;
use process_wrap::std::{ChildWrapper, CommandWrap, KillOnDrop};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::Stdio,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

fn isolated(command: &mut CommandWrap) {
    #[cfg(windows)]
    {
        use process_wrap::std::{CreationFlags, JobObject};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        command
            .wrap(CreationFlags(CREATE_NO_WINDOW.0))
            .wrap(JobObject);
    }
    #[cfg(unix)]
    command.wrap(process_wrap::std::ProcessGroup::leader());
    command.wrap(KillOnDrop);
}

struct Running {
    child: Box<dyn ChildWrapper>,
    replies: Receiver<u8>,
    reader: thread::JoinHandle<()>,
    health: Health,
    started: Instant,
}

/// The only adapter in this build speaks the autonomous mock protocol.
pub struct ProcessEngine {
    binary: PathBuf,
    scenario: Scenario,
    timeout: Duration,
    running: Option<Running>,
}
impl ProcessEngine {
    pub fn simulation(binary: PathBuf, scenario: Scenario, timeout: Duration) -> Self {
        Self {
            binary,
            scenario,
            timeout,
            running: None,
        }
    }
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }
}
impl Engine for ProcessEngine {
    fn launch(&mut self, attempt: Attempt) -> Result<(), Error> {
        if self.running.is_some() {
            return Err(Error::Busy);
        }
        let _config = super::config::ValidatedConfig::synthetic(attempt).map_err(Error::Config)?;
        if !self.binary.is_absolute() {
            return Err(Error::Spawn);
        }
        let mut command = CommandWrap::with_new(&self.binary, |cmd| {
            cmd.args(["--demo", "--mock-core"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
        });
        isolated(&mut command);
        let mut child = command.spawn().map_err(|_| Error::Spawn)?;
        let mut stdout = child.stdout().take().ok_or(Error::Spawn)?;
        let (tx, replies) = mpsc::channel();
        let reader = thread::Builder::new()
            .name("engine-status".into())
            .spawn(move || {
                // Bound input even if a different binary is supplied by a test.
                for _ in 0..3 {
                    let mut byte = [0];
                    if stdout.read_exact(&mut byte).is_err() || tx.send(byte[0]).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| Error::Spawn)?;
        let mut header = *b"HRS10";
        header[4] = self.scenario.code();
        child
            .stdin()
            .as_mut()
            .ok_or(Error::Spawn)?
            .write_all(&header)
            .map_err(|_| Error::Exited)?;
        self.running = Some(Running {
            child,
            replies,
            reader,
            started: Instant::now(),
            health: Health::Starting,
        });
        Ok(())
    }
    fn poll(&mut self) -> Result<Health, Error> {
        let r = self.running.as_mut().ok_or(Error::Exited)?;
        if r.child.try_wait().map_err(|_| Error::Exited)?.is_some() {
            return Err(Error::Exited);
        }
        if r.health != Health::Connected && r.started.elapsed() >= self.timeout {
            return Err(Error::Timeout);
        }
        r.health = match (r.health, r.replies.try_recv()) {
            (Health::Starting, Ok(b'R')) => Health::Ready,
            (Health::Ready, Ok(b'C')) => Health::Connected,
            (state, Err(TryRecvError::Empty)) => state,
            (_, Err(TryRecvError::Disconnected)) => return Err(Error::Exited),
            _ => return Err(Error::Protocol),
        };
        Ok(r.health)
    }
    fn stop(&mut self) -> Result<(), Error> {
        let Some(r) = self.running.as_mut() else {
            return Ok(());
        };
        drop(r.child.stdin().take());
        let began = Instant::now();
        let mut forced = false;
        loop {
            if r.child.try_wait().map_err(|_| Error::Cleanup)?.is_some() {
                break;
            }
            if !forced && began.elapsed() >= Duration::from_millis(350) {
                r.child.start_kill().map_err(|_| Error::Cleanup)?;
                forced = true;
            }
            if began.elapsed() >= Duration::from_secs(3) {
                return Err(Error::Cleanup);
            }
            thread::sleep(Duration::from_millis(10));
        }
        if let Some(done) = self.running.take() {
            // Close the job before waiting for EOF on inherited pipe handles.
            drop(done.child);
            let _ = done.reader.join();
        }
        Ok(())
    }
}
impl Drop for ProcessEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

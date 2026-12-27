//! Synthetic child protocol. No network, proxy, files or user configuration.
use std::{
    io::{self, Read, Write},
    thread::sleep,
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default)]
pub enum Scenario {
    #[default]
    Normal,
    Stall,
    Crash,
    BadReply,
}
impl Scenario {
    pub(super) fn code(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Stall => 1,
            Self::Crash => 2,
            Self::BadReply => 3,
        }
    }
}

pub fn child() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut start = [0; 5];
    input.read_exact(&mut start)?;
    if &start[..4] != b"HRS1" {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut output = io::stdout().lock();
    match start[4] {
        0 | 2 => {
            sleep(Duration::from_millis(450));
            output.write_all(b"R")?;
            output.flush()?;
            sleep(Duration::from_millis(450));
            output.write_all(b"C")?;
            output.flush()?;
            if start[4] == 2 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        1 => sleep(Duration::from_secs(8)),
        3 => {
            output.write_all(b"?")?;
            output.flush()?;
        }
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    // EOF is our graceful shutdown signal, including when the parent goes away.
    let _ = input.read(&mut [0])?;
    Ok(())
}

//! Pure session transitions. The caller serializes effects and reports their
//! completion with the same attempt ID. Nothing here accesses the OS.
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    pub socks: SocketAddrV4,
    pub http: SocketAddrV4,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    Busy,
    InvalidPorts,
    NoSelection,
    Exhausted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub id: u64,
    pub server: i64,
    pub ports: Ports,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Starting(Attempt),
    ApplyingProxy(Attempt),
    Connected(Attempt, Instant),
    Stopping(Attempt),
    NeedsRecovery(Attempt),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    InputsReady,
    ProxyApplied,
    Stop,
    Failed,
    Cleaned,
    CleanupFailed,
    Retry,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Launch(Attempt),
    SaveAndApply(Attempt),
    RestoreAndStop(Attempt),
}
#[derive(Default)]
pub struct Session {
    phase: Phase,
    last_id: u64,
}
impl Session {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        match self.phase {
            Phase::Connected(_, start) => Some(now.saturating_duration_since(start)),
            _ => None,
        }
    }
    pub fn start(
        &mut self,
        server: Option<i64>,
        socks: u16,
        http: u16,
    ) -> Result<Effect, StartError> {
        if self.phase != Phase::Idle {
            return Err(StartError::Busy);
        }
        let server = server.ok_or(StartError::NoSelection)?;
        if socks == 0 || http == 0 || socks == http {
            return Err(StartError::InvalidPorts);
        }
        self.last_id = self.last_id.checked_add(1).ok_or(StartError::Exhausted)?;
        let local = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        let attempt = Attempt {
            id: self.last_id,
            server,
            ports: Ports {
                socks: local(socks),
                http: local(http),
            },
        };
        self.phase = Phase::Starting(attempt);
        Ok(Effect::Launch(attempt))
    }
    pub fn handle(&mut self, id: u64, event: Event, now: Instant) -> Option<Effect> {
        use Phase::*;
        let attempt = match self.phase {
            Idle => return None,
            Starting(a) | ApplyingProxy(a) | Connected(a, _) | Stopping(a) | NeedsRecovery(a) => a,
        };
        if id != attempt.id {
            return None;
        }
        let (phase, effect) = match (self.phase, event) {
            (Starting(_), Event::InputsReady) => {
                (ApplyingProxy(attempt), Some(Effect::SaveAndApply(attempt)))
            }
            (ApplyingProxy(_), Event::ProxyApplied) => (Connected(attempt, now), None),
            (Starting(_) | ApplyingProxy(_) | Connected(_, _), Event::Stop | Event::Failed)
            | (NeedsRecovery(_), Event::Retry) => {
                (Stopping(attempt), Some(Effect::RestoreAndStop(attempt)))
            }
            (Stopping(_), Event::Cleaned) => (Idle, None),
            (Stopping(_), Event::CleanupFailed) => (NeedsRecovery(attempt), None),
            _ => return None,
        };
        self.phase = phase;
        effect
    }
}

/// A missing registry value is distinct from an empty value. Compare each
/// setting independently before returning a proposed write or deletion.
#[derive(Debug, PartialEq, Eq)]
pub enum Restore<T> {
    Keep,
    Write(T),
    Remove,
}
pub fn restoration<T: Eq>(
    original: Option<T>,
    applied: Option<&T>,
    current: Option<&T>,
) -> Restore<T> {
    if applied != current || original.as_ref() == current {
        return Restore::Keep;
    }
    original.map_or(Restore::Remove, Restore::Write)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn begin(session: &mut Session) -> Attempt {
        let Effect::Launch(a) = session.start(Some(42), 10808, 10809).unwrap() else {
            panic!("expected launch")
        };
        assert!(a.ports.http.ip().is_loopback() && a.ports.socks.ip().is_loopback());
        a
    }
    #[test]
    fn invalid_inputs_never_launch() {
        let mut s = Session::default();
        for (a, b) in [(0, 1), (1, 0), (2, 2)] {
            assert_eq!(s.start(Some(1), a, b), Err(StartError::InvalidPorts));
        }
        assert_eq!(s.start(None, 1, 2), Err(StartError::NoSelection));
        assert_eq!(s.phase(), Phase::Idle);
    }
    #[test]
    fn cancel_and_late_events() {
        let mut s = Session::default();
        let t = Instant::now();
        let a = begin(&mut s);
        assert_eq!(s.start(Some(7), 1, 2), Err(StartError::Busy));
        assert_eq!(
            s.handle(a.id, Event::Stop, t),
            Some(Effect::RestoreAndStop(a))
        );
        assert_eq!(s.handle(a.id, Event::Stop, t), None);
        s.handle(a.id, Event::Cleaned, t);
        let b = begin(&mut s);
        assert_eq!(s.handle(a.id, Event::InputsReady, t), None);
        assert_eq!(s.phase(), Phase::Starting(b));
        assert_eq!(
            s.handle(b.id, Event::Failed, t),
            Some(Effect::RestoreAndStop(b))
        );
    }
    #[test]
    fn ready_then_recovery() {
        let mut s = Session::default();
        let t = Instant::now();
        let a = begin(&mut s);
        s.handle(a.id, Event::ProxyApplied, t);
        assert_eq!(s.elapsed(t), None);
        assert_eq!(
            s.handle(a.id, Event::InputsReady, t),
            Some(Effect::SaveAndApply(a))
        );
        s.handle(a.id, Event::ProxyApplied, t);
        assert_eq!(
            s.elapsed(t + Duration::from_secs(2)),
            Some(Duration::from_secs(2))
        );
        s.handle(a.id, Event::Failed, t);
        s.handle(a.id, Event::CleanupFailed, t);
        assert_eq!(s.phase(), Phase::NeedsRecovery(a));
        assert_eq!(s.start(Some(7), 1, 2), Err(StartError::Busy));
        assert_eq!(
            s.handle(a.id, Event::Retry, t),
            Some(Effect::RestoreAndStop(a))
        );
        s.handle(a.id, Event::Cleaned, t);
        assert_eq!(s.phase(), Phase::Idle);
    }
    #[test]
    fn respect_external_changes() {
        assert_eq!(restoration(Some(1), Some(&2), Some(&3)), Restore::Keep);
        assert_eq!(restoration(Some(1), Some(&2), None), Restore::Keep);
        assert_eq!(restoration(None, Some(&2), Some(&2)), Restore::Remove);
        assert_eq!(restoration(Some(1), Some(&2), Some(&2)), Restore::Write(1));
        assert_eq!(restoration(Some(1), None, None), Restore::Write(1));
    }
}

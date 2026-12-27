use happrs::{
    engine::{Engine, EngineError, Health, ProcessEngine, Simulation, mock::Scenario},
    session::{Attempt, Phase, Session},
};
use std::time::{Duration, Instant};

fn core(s: Scenario) -> ProcessEngine {
    ProcessEngine::simulation(
        env!("CARGO_BIN_EXE_happrs").into(),
        s,
        Duration::from_secs(4),
    )
}
fn wait(sim: &mut Simulation, session: &mut Session, ready: impl Fn(Phase) -> bool) {
    let end = Instant::now() + Duration::from_secs(7);
    loop {
        sim.poll(session);
        if ready(session.phase()) {
            return;
        }
        assert!(
            Instant::now() < end,
            "{:?} {:?}",
            session.phase(),
            sim.error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn simulation_tracks_one_server_and_its_timer() {
    let mut sim = Simulation::default();
    let mut session = Session::default();
    sim.start(&mut session, 11, core(Scenario::Normal)).unwrap();
    assert!(matches!(session.phase(), Phase::Starting(_)));
    assert_eq!(
        sim.start(&mut session, 21, core(Scenario::Normal)),
        Err(EngineError::Busy)
    );
    wait(&mut sim, &mut session, |p| {
        matches!(p, Phase::ApplyingProxy(_))
    });
    assert_eq!(session.elapsed(Instant::now()), None);
    wait(&mut sim, &mut session, |p| {
        matches!(p, Phase::Connected(..))
    });
    let Phase::Connected(a, at) = session.phase() else {
        unreachable!()
    };
    assert_eq!(a.server, 11);
    let elapsed = Duration::from_secs(61);
    assert_eq!(session.elapsed(at + elapsed), Some(elapsed));
    sim.stop(&mut session);
    sim.stop(&mut session);
    assert!(matches!(session.phase(), Phase::Stopping(_)));
    wait(&mut sim, &mut session, |p| p == Phase::Idle);
    assert!(!sim.busy());
    assert_eq!(sim.error(), None);
    assert_eq!(session.elapsed(Instant::now()), None);
}
#[test]
fn cancel_then_crash_then_restart() {
    let mut sim = Simulation::default();
    let mut session = Session::default();
    sim.start(&mut session, 11, core(Scenario::Stall)).unwrap();
    sim.stop(&mut session);
    wait(&mut sim, &mut session, |p| p == Phase::Idle);
    assert_eq!(sim.error(), None);
    sim.start(&mut session, 11, core(Scenario::Crash)).unwrap();
    wait(&mut sim, &mut session, |p| p == Phase::Idle);
    assert_eq!(sim.error(), Some(EngineError::Exited));
    sim.start(&mut session, 21, core(Scenario::Normal)).unwrap();
    assert_eq!(sim.error(), None);
    sim.stop(&mut session);
    wait(&mut sim, &mut session, |p| p == Phase::Idle);
}

struct RetryOnce(bool);
impl Engine for RetryOnce {
    fn launch(&mut self, _: Attempt) -> Result<(), EngineError> {
        Ok(())
    }
    fn poll(&mut self) -> Result<Health, EngineError> {
        Err(EngineError::Timeout)
    }
    fn stop(&mut self) -> Result<(), EngineError> {
        if std::mem::replace(&mut self.0, true) {
            Ok(())
        } else {
            Err(EngineError::Cleanup)
        }
    }
}
#[test]
fn failed_cleanup_blocks_start_until_explicit_retry() {
    let mut sim = Simulation::default();
    let mut session = Session::default();
    sim.start(&mut session, 11, RetryOnce(false)).unwrap();
    wait(&mut sim, &mut session, |p| {
        matches!(p, Phase::NeedsRecovery(_))
    });
    assert_eq!(sim.error(), Some(EngineError::Cleanup));
    assert_eq!(
        sim.start(&mut session, 21, RetryOnce(true)),
        Err(EngineError::Busy)
    );
    sim.stop(&mut session);
    wait(&mut sim, &mut session, |p| p == Phase::Idle);
    assert_eq!(sim.error(), None);
}

#[test]
fn standalone_simulation_flag_is_rejected_before_catalog_access() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_happrs"))
        .env_remove("LOCALAPPDATA")
        .arg("--simulate")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(5));
}

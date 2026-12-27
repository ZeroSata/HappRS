use happrs::{
    engine::{Engine, EngineError, Health, ProcessEngine, mock::Scenario},
    session::{Attempt, Effect, Session},
};
use std::time::{Duration, Instant};

fn attempt() -> Attempt {
    let Effect::Launch(a) = Session::default().start(Some(1), 10808, 10809).unwrap() else {
        unreachable!()
    };
    a
}

fn run(scenario: Scenario, timeout: Duration) -> ProcessEngine {
    let mut engine =
        ProcessEngine::simulation(env!("CARGO_BIN_EXE_happrs").into(), scenario, timeout);
    engine.launch(attempt()).unwrap();
    assert!(engine.pid().is_some());
    engine
}

fn until(engine: &mut ProcessEngine, target: Result<Health, EngineError>) {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        let state = engine.poll();
        if state == target {
            return;
        }
        assert!(
            state.is_ok() && Instant::now() < end,
            "expected {target:?}, got {state:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn handshake_and_restart() {
    let mut core = run(Scenario::Normal, Duration::from_secs(5));
    assert_eq!(core.launch(attempt()), Err(EngineError::Busy));
    until(&mut core, Ok(Health::Ready));
    until(&mut core, Ok(Health::Connected));
    core.stop().unwrap();
    assert_eq!(core.pid(), None);
    core.stop().unwrap();
    core.launch(attempt()).unwrap();
    core.stop().unwrap();
}
#[test]
fn stalled_child_is_reaped() {
    let mut core = run(Scenario::Stall, Duration::from_millis(100));
    let now = Instant::now();
    until(&mut core, Err(EngineError::Timeout));
    core.stop().unwrap();
    assert!(now.elapsed() < Duration::from_secs(5));
    assert_eq!(core.pid(), None);
}
#[test]
fn abnormal_exit_and_invalid_response() {
    for (scenario, error) in [
        (Scenario::Crash, EngineError::Exited),
        (Scenario::BadReply, EngineError::Protocol),
    ] {
        let mut core = run(scenario, Duration::from_secs(5));
        until(&mut core, Err(error));
        core.stop().unwrap();
        assert_eq!(core.pid(), None);
    }
}
#[test]
fn invalid_executable_does_not_start() {
    let mut core =
        ProcessEngine::simulation("relative.exe".into(), Scenario::Normal, Duration::ZERO);
    assert_eq!(core.launch(attempt()), Err(EngineError::Spawn));
    assert_eq!(core.pid(), None);
}

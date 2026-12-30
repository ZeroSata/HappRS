use super::*;
use happrs::engine::{Engine, EngineError, Health};
use std::time::{Duration, Instant};

fn fixture() -> Catalog {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups[0].nodes[0].description = "VLESS / TCP / REALITY".into();
    data.selected = Some(11);
    data.expanded = true;
    data
}

fn until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn reset_requires_confirmation_and_only_updates_ui_on_success() {
    let mut data = fixture();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    let ctx = Context::default();
    app.options.tun.enabled = true;
    app.options.startup = Some(true);
    app.schedule.auto_connect = true;
    app.query = "synthetic".into();
    app.maintenance.confirm = Some(ERASE);
    app.execute_maintenance(|_| panic!("missing acknowledgement"));
    assert!(app.maintenance.task.is_none());
    app.maintenance.acknowledged = true;
    app.execute_maintenance(|_| Err("storage"));
    until(|| !app.poll_reset(&ctx));
    assert!(app.data.expanded && app.schedule.auto_connect && app.options.tun.enabled);
    assert_eq!(app.data.selected, Some(11));
    assert_eq!(app.message, "storage");

    app.maintenance.confirm = Some(SETTINGS);
    app.execute_maintenance(|_| Ok(()));
    until(|| !app.poll_reset(&ctx));
    assert!(!app.options.tun.enabled && !app.expanded && !app.schedule.auto_connect);
    assert_eq!(app.options.startup, Some(false));
    assert_eq!(app.data.selected, Some(11));
    assert_eq!(app.data.groups.len(), 2);

    app.maintenance.confirm = Some(ERASE);
    app.maintenance.acknowledged = true;
    app.execute_maintenance(|_| Ok(()));
    until(|| !app.poll_reset(&ctx));
    assert!(app.data.groups.is_empty() && app.data.selected.is_none());
    assert!(app.labels.is_empty() && app.query.is_empty() && !app.maintenance.active());
}

#[test]
fn confirmation_shows_consequences_and_escape_cancels() {
    let mut data = fixture();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    app.page = 1;
    app.maintenance.confirm = Some(ERASE);
    let mut frame = |escape: bool| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(740., 470.))),
            ..Default::default()
        };
        if escape {
            input.events.push(Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        output.shapes
    };
    frame(false);
    let shapes = frame(false);
    for marker in ["Групп — 2", "Отмена", "Удалить данные HappRS", "Я понимаю"]
    {
        let visible = shapes.iter().any(|s| match &s.shape {
            Shape::Text(t) => {
                t.galley.text().contains(marker)
                    && s.clip_rect.contains(t.pos + vec2(2., 2.))
                    && t.pos.y < 470.
            }
            _ => false,
        });
        assert!(visible, "{marker}");
    }
    frame(true);
    assert!(!app.maintenance.active() && app.data.groups.len() == 2);
}

#[derive(Default)]
struct FakeEngine {
    ready: bool,
    fail_once: bool,
}
impl Engine for FakeEngine {
    fn launch(&mut self, _: happrs::session::Attempt) -> Result<(), EngineError> {
        Ok(())
    }
    fn poll(&mut self) -> Result<Health, EngineError> {
        Ok(if std::mem::replace(&mut self.ready, true) {
            Health::Connected
        } else {
            Health::Ready
        })
    }
    fn stop(&mut self) -> Result<(), EngineError> {
        if std::mem::take(&mut self.fail_once) {
            Err(EngineError::TunRecovery)
        } else {
            Ok(())
        }
    }
}
#[test]
fn restart_waits_for_stop_and_tunnel_recovery_can_retry() {
    let mut data = fixture();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.worker = Some(SessionWorker::default());
    app.real = true;
    app.labels.insert(11, flags::Label::parse("Test", None));
    let poll = |client: &mut Client| {
        client
            .worker
            .as_mut()
            .unwrap()
            .poll(&mut client.session_state);
        client.session_state.phase()
    };
    for fail_once in [false, true] {
        app.options.tun.enabled = true;
        app.worker
            .as_mut()
            .unwrap()
            .start(
                &mut app.session_state,
                11,
                FakeEngine {
                    ready: false,
                    fail_once,
                },
            )
            .unwrap();
        until(|| matches!(poll(&mut app), Phase::Connected(..)));
        assert!(app.unavailable(ERASE).is_some() && app.unavailable(SETTINGS).is_some());
        app.maintenance.confirm = Some(Restart);
        app.execute_maintenance(|_| panic!());
        assert_eq!(app.pending_switch, Some(11));
        assert!(app.take_switch(false).is_none());
        if fail_once {
            until(|| matches!(poll(&mut app), Phase::NeedsRecovery(_)));
            assert!(app.take_switch(false).is_none());
            assert!(app.pending_switch.is_none());
            app.maintenance.confirm = Some(Tunnel);
            app.execute_maintenance(|_| panic!());
            assert!(app.options.tun.enabled);
            until(|| poll(&mut app) == Phase::Idle);
            app.poll_tunnel_reset();
            assert!(!app.options.tun.enabled && !app.maintenance.active());
        } else {
            until(|| poll(&mut app) == Phase::Idle);
            assert_eq!(app.take_switch(false).unwrap().id, 11);
        }
    }
}

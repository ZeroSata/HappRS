use super::*;
#[test]
fn catalog_at_four_scales() {
    for scale in [1., 1.25, 1.5, 2.] {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        let mut data = happrs::storage::load(&mut db, true).unwrap();
        let mut job = Job::default();
        let mut client = Client::new(&mut data, true, &mut job);
        let ctx = Context::default();
        theme::install(&ctx);
        let frame = |app: &mut Client, events| {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1002., 726.))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
            assert_eq!(output.pixels_per_point, scale);
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos, t.galley.size())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for expanded in [false, true] {
            client.expanded = expanded;
            ctx.clear_animations();
            let _ = frame(&mut client, vec![]);
            let labels = frame(&mut client, vec![]);
            let rows: Vec<_> = labels
                .iter()
                .filter(|(s, p, _)| p.x < 530. && s == "Хельсинки")
                .collect();
            assert_eq!(rows.len(), 2, "{labels:?}");
            let (_, p, size) = labels
                .iter()
                .find(|(s, _, _)| s.starts_with("Амстердам"))
                .unwrap();
            assert!(p.x + size.x < if expanded { 583. } else { 535. });
            let pos = rows[1].1 + vec2(4., 6.);
            for pressed in [true, false] {
                frame(
                    &mut client,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(client.data.selected, Some(21));
            client.query = "[zz]".into();
            assert!(
                frame(&mut client, vec![])
                    .iter()
                    .any(|(s, _, _)| s == "Очистить поиск")
            );
            client.query.clear();
            assert_eq!(client.data.selected, Some(21));
        }
    }
}

fn draw_frame(
    ctx: &Context,
    client: &mut Client,
    size: Vec2,
    scale: f32,
) -> Vec<epaint::ClippedShape> {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(scale);
    let mut output = ctx.run_ui(input, |ui| client.draw(ui));
    output.textures_delta.clear();
    output.shapes
}
#[test]
fn minimum_window_virtualizes_large_catalogs() {
    for count in [100, 1000, 5000] {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        let mut data = happrs::storage::load(&mut db, true).unwrap();
        data.groups.truncate(1);
        data.groups[0].nodes = (0..count)
            .map(|id| happrs::domain::Node {
                id,
                name: format!("🇫🇮 Сервер {id} 🎮"),
                description: "VLESS / TCP / REALITY".into(),
                region: None,
            })
            .collect();
        let mut job = Job::default();
        let mut client = Client::new(&mut data, true, &mut job);
        let ctx = Context::default();
        theme::install(&ctx);
        for scale in [1., 1.25, 1.5, 2.] {
            for expanded in [false, true] {
                client.expanded = expanded;
                ctx.clear_animations();
                let frame = draw_frame(&ctx, &mut client, vec2(740., 470.), scale);
                let drawn=frame.iter().filter(|s|matches!(&s.shape,Shape::Text(t) if t.galley.text().starts_with("Сервер ")&&t.galley.text().contains("🎮"))).count();
                assert!((1..=8).contains(&drawn));
                assert!(frame.len() < 210);
            }
        }
        #[cfg(windows)]
        ctx.fonts_mut(|f| assert!(f.has_glyphs(&semibold(14.), "Ёжик · 123 ∞ 🎮 ⚡")));
    }
}
#[test]
fn session_snapshot_survives_removal() {
    use happrs::session::{Effect, Event};
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    let mut job = Job::default();
    let mut client = Client::new(&mut data, true, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    let Effect::Launch(a) = client.session_state.start(Some(11), 1, 2).unwrap() else {
        panic!()
    };
    let now = std::time::Instant::now();
    for event in [Event::InputsReady, Event::ProxyApplied] {
        client.session_state.handle(a.id, event, now);
    }
    draw_frame(&ctx, &mut client, vec2(740., 470.), 1.);
    client.data.selected = Some(21);
    client.data.groups.remove(0);
    client.labels.clear();
    draw_frame(&ctx, &mut client, vec2(740., 470.), 1.);
    assert_eq!(client.active_server.as_ref().unwrap().group, "Север");
    for event in [Event::Stop, Event::Cleaned] {
        client.session_state.handle(a.id, event, now);
    }
    draw_frame(&ctx, &mut client, vec2(740., 470.), 1.);
    assert!(client.active_server.is_none());
    assert_eq!(client.data.selected, Some(21));
}

#[test]
fn failed_draft_can_be_corrected_in_small_window() {
    let mut job = Job::failed_import();
    let mut data = Catalog::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.add = true;
    app.submitting = true;
    app.remote = false;
    app.input = "TEST_SECRET\ninvalid".into();
    app.name = "Group".into();
    let ctx = Context::default();
    theme::install(&ctx);
    for scale in [1., 1.25, 1.5, 2.] {
        let size = vec2(740., 470.);
        draw_frame(&ctx, &mut app, size, scale);
        let shapes = draw_frame(&ctx, &mut app, size, scale);
        assert!(app.add && !app.submitting);
        assert_eq!(app.input, "TEST_SECRET\ninvalid");
        assert!(app.form_error.contains('2'));
        assert!(
            !shapes.iter().any(
                |s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("TEST_SECRET"))
            )
        );
        assert!(
            shapes.iter().any(
                |s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Отмена"&&t.pos.y<450.)
            )
        );
    }
    app.dismiss(&ctx);
    assert!(app.input.is_empty());
}

#[test]
fn explicit_demo_and_close_wait_for_worker() {
    use happrs::{
        engine::{Engine, EngineError, Health},
        session::Attempt,
    };
    use std::time::{Duration, Instant};
    struct Waiting;
    impl Engine for Waiting {
        fn launch(&mut self, _: Attempt) -> Result<(), EngineError> {
            Ok(())
        }
        fn poll(&mut self) -> Result<Health, EngineError> {
            Ok(Health::Starting)
        }
        fn stop(&mut self) -> Result<(), EngineError> {
            Ok(())
        }
    }
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.enable_simulation();
    assert!(app.simulation.is_none());
    drop(app);
    let mut app = Client::new(&mut data, true, &mut job);
    assert!(app.simulation.is_none());
    app.enable_simulation();
    let ctx = Context::default();
    theme::install(&ctx);
    let size = vec2(740., 470.);
    draw_frame(&ctx, &mut app, size, 1.);
    let shapes = draw_frame(&ctx, &mut app, size, 1.);
    assert!(
        shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="ИМИТАЦИЯ · БЕЗ СЕТИ"))
    );
    app.simulation
        .as_mut()
        .unwrap()
        .start(&mut app.session_state, 11, Waiting)
        .unwrap();
    let frame = |app: &mut Client, close: bool| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        if close {
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .events
                .push(ViewportEvent::Close);
        }
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        output.viewport_output[&ViewportId::ROOT].commands.clone()
    };
    assert!(
        frame(&mut app, true)
            .iter()
            .any(|c| matches!(c, ViewportCommand::CancelClose))
    );
    let end = Instant::now() + Duration::from_secs(3);
    while !frame(&mut app, false)
        .iter()
        .any(|c| matches!(c, ViewportCommand::Close))
    {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.session_state.phase(), Phase::Idle);
}

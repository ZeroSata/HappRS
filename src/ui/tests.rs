use super::*;
#[test]
fn browser_link_preserves_draft_and_requires_confirmation() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, false).unwrap();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    let ctx = Context::default();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.listen(rx);
    app.add = true;
    app.input = "draft".into();
    app.reveal = true;
    tx.send(zeroize::Zeroizing::new(
        "happ://add/https://example.invalid/TEST".into(),
    ))
    .unwrap();
    app.poll_link();
    assert_eq!(app.input, "draft");
    app.dismiss(&ctx);
    app.poll_link();
    assert!(app.add && app.remote && app.from_browser && !app.reveal);
    assert_eq!(app.input, "https://example.invalid/TEST");
    assert!(!app.job.busy() && app.data.groups.is_empty());
    app.dismiss(&ctx);
    tx.send(zeroize::Zeroizing::new("happ://crypt5/TEST".into()))
        .unwrap();
    app.poll_link();
    assert!(app.add && app.input.is_empty() && app.form_error.contains("зашифрованная"));
    assert!(!app.form_error.contains("TEST") && !app.job.busy());
}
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
fn latency_sorts_visible_rows_without_changing_selection_or_payload_order() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups.truncate(1);
    data.selected = Some(11);
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.latency = Latency::with_results(&[(11, Reading::Timeout), (12, Reading::Ms(42))]);
    let ctx = Context::default();
    theme::install(&ctx);
    for scale in [1., 1.25, 1.5, 2.] {
        for size in [vec2(740., 470.), vec2(1002., 726.)] {
            for sorted in [true, false] {
                app.latency.sorted = sorted;
                let frame = draw_frame(&ctx, &mut app, size, scale);
                let y = |needle: &str| {
                    frame
                        .iter()
                        .find_map(|s| match &s.shape {
                            Shape::Text(t) if t.galley.text() == needle => Some(t.pos.y),
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {needle}"))
                };
                assert_eq!(y("42 мс") < y("Таймаут"), sorted);
                assert!(y("TCP · Таймаут") < size.y);
                assert_eq!(app.data.selected, Some(11));
                assert_eq!(app.data.groups[0].nodes[0].id, 11);
            }
        }
    }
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
fn click_switches_only_after_the_previous_session_ends() {
    use happrs::engine::{Engine, EngineError, Health};
    use std::time::{Duration, Instant};
    #[derive(Default)]
    struct Demo {
        ready: bool,
        fail_stop: bool,
    }
    impl Engine for Demo {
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
            if std::mem::take(&mut self.fail_stop) {
                Err(EngineError::Cleanup)
            } else {
                Ok(())
            }
        }
    }
    fn wait(app: &mut Client, until: impl Fn(Phase) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !until(app.session_state.phase()) {
            assert!(Instant::now() < deadline, "{:?}", app.session_state.phase());
            app.worker.as_mut().unwrap().poll(&mut app.session_state);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    app.enable_simulation();
    let ctx = Context::default();
    theme::install(&ctx);
    let size = vec2(1002., 726.);
    app.choose_server(11);
    assert_eq!(app.session_state.phase(), Phase::Idle);
    app.worker
        .as_mut()
        .unwrap()
        .start(&mut app.session_state, 11, Demo::default())
        .unwrap();
    wait(&mut app, |p| matches!(p, Phase::Connected(..)));
    let before = app.session_state.phase();
    app.choose_server(11);
    assert_eq!(app.session_state.phase(), before);
    draw_frame(&ctx, &mut app, size, 1.);
    let shapes = draw_frame(&ctx, &mut app, size, 1.);
    let pos = shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().starts_with("Токио") => {
                Some(t.pos + vec2(5., 6.))
            }
            _ => None,
        })
        .unwrap();
    for pressed in [true, false] {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.draw(ui));
    }
    assert_eq!(app.data.selected, Some(23));
    assert!(matches!(app.session_state.phase(), Phase::Stopping(a) if a.server == 11));
    assert!(app.take_switch(false).is_none());
    wait(&mut app, |p| p == Phase::Idle);
    let next = app.take_switch(false).unwrap();
    assert_eq!(next.id, 23);
    assert!(app.take_switch(false).is_none());
    app.worker
        .as_mut()
        .unwrap()
        .start(
            &mut app.session_state,
            next.id,
            Demo {
                fail_stop: true,
                ..Default::default()
            },
        )
        .unwrap();
    wait(&mut app, |p| matches!(p, Phase::Connected(..)));
    draw_frame(&ctx, &mut app, size, 1.);
    assert_eq!(app.active_server.as_ref().unwrap().id, 23);
    assert!(matches!((before, app.session_state.phase()),
        (Phase::Connected(a, old), Phase::Connected(b, new)) if a.id != b.id && new > old));

    app.choose_server(11);
    app.choose_server(21);
    assert_eq!(app.pending_switch, Some(21));
    wait(&mut app, |p| matches!(p, Phase::NeedsRecovery(_)));
    assert!(app.take_switch(false).is_none());
    assert!(app.pending_switch.is_none());
}

#[test]
fn failed_draft_can_be_corrected_in_small_window() {
    let mut job = Job::failed_import("Ошибка строки 2");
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
    assert!(app.worker.is_none());
    drop(app);
    let mut app = Client::new(&mut data, true, &mut job);
    assert!(app.worker.is_none());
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
    app.worker
        .as_mut()
        .unwrap()
        .start(&mut app.session_state, 11, Waiting)
        .unwrap();
    assert_eq!(
        app.worker
            .as_mut()
            .unwrap()
            .start(&mut app.session_state, 11, Waiting),
        Err(EngineError::Busy)
    );
    app.pending_switch = Some(23);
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
    assert!(app.pending_switch.is_none());
}
#[test]
fn subscription_fields_and_catalog_only_mode() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups[0].remote = true;
    data.groups[0].details.title = Some("Моя подписка".into());
    data.selected = Some(11);
    let mut job = Job::default();
    let mut client = Client::new(&mut data, false, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    for scale in [1., 1.25, 1.5, 2.] {
        let shapes = draw_frame(&ctx, &mut client, vec2(1002., 726.), scale);
        for expected in [
            "Моя подписка",
            "Осталось 8,5 ГБ",
            "Осталось 30 дн.",
            "Только каталог · подключение недоступно",
            "Безлимитный трафик",
        ] {
            assert!(
                shapes
                    .iter()
                    .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==expected)),
                "{expected}"
            );
        }
    }
    assert!(client.worker.is_none());
}

#[test]
fn p43_diagnostics_keep_secrets_out_of_view_and_file() {
    const SECRET: &str = "https://fake.invalid/SECRET_TOKEN password=SECRET_PW hwid=SECRET_DEVICE vless://SECRET_KEY";
    let mut job = Job::failed_import(SECRET);
    let mut data = Catalog::default();
    let mut app = Client::new(&mut data, false, &mut job);
    app.input = SECRET.into();
    app.name = SECRET.into();
    app.page = 3;
    let ctx = Context::default();
    theme::install(&ctx);
    assert_eq!(
        app.job.poll(app.data, &mut app.journal),
        Some(Err(SECRET.into()))
    );
    app.errors_only = true;
    for scale in [1., 1.25, 1.5, 2.] {
        let shapes = draw_frame(&ctx, &mut app, vec2(740., 470.), scale);
        let visible = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect::<String>();
        assert!(visible.contains("Импорт") && visible.contains("Просмотреть отчёт"));
        assert!(!visible.contains("Сохранить отчёт"));
        assert!(!visible.contains("SECRET") && !visible.contains("fake.invalid"));
    }
    let size = vec2(740., 470.);
    let frame = draw_frame(&ctx, &mut app, size, 1.);
    let pos = frame
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "Просмотреть отчёт" => {
                Some(Rect::from_min_size(t.pos, t.galley.size()).center())
            }
            _ => None,
        })
        .unwrap();
    for pressed in [true, false] {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.draw(ui));
    }
    let shown = app.report.as_ref().unwrap().text().to_owned();
    app.journal.push(Record::Recovery);
    for scale in [1., 1.25, 1.5, 2.] {
        let frame = draw_frame(&ctx, &mut app, size, scale);
        assert!(
            frame
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == shown))
        );
        assert!(
            frame.iter().any(
                |s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Сохранить отчёт")
            )
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let preview = app.report.as_ref().unwrap();
    let path = dir.path().join(preview.save(dir.path()).unwrap());
    let report = std::fs::read_to_string(path).unwrap();
    assert_eq!(report, shown);
    assert!(!report.contains("Очистка не завершена"));
    assert_eq!(report.lines().count(), 2);
    assert!(report.contains("Импорт") && !report.contains("запущен"));
    assert!(!report.contains("SECRET") && !report.contains("fake.invalid"));
}
#[test]
fn p43_error_categories_and_actions() {
    use happrs::{engine::EngineError as E, subscriptions::DownloadError as D};
    let mut journal = Journal::default();
    for (event, kind, action) in [
        (Record::Download(D::Dns), "Сеть", "Проверьте"),
        (Record::Download(D::ForbiddenHtml), "Загрузка", "403"),
        (Record::Engine(E::Occupied), "Порты", "Освободите"),
        (Record::Engine(E::Spawn), "Ядро", "Проверьте"),
        (Record::Engine(E::Journal), "Восстановление", "Повторите"),
        (Record::Recovery, "Восстановление", "Нажмите"),
        (
            Record::Tcp {
                failed: 1,
                total: 2,
            },
            "TCP",
            "1 из 2",
        ),
    ] {
        journal.push(event);
        let (_, category, error, msg) = journal.rows(true).next().unwrap();
        assert_eq!(category, kind);
        assert!(error && msg.contains(action));
    }
    for _ in 0..201 {
        journal.push(Record::Idle);
    }
    assert_eq!(journal.rows(false).count(), 200);
    assert_eq!(journal.rows(true).count(), 0);
}

#[test]
fn p44_clean_subscription_restart_refresh_and_active_removal() {
    use happrs::{
        session::{Effect, Event as Step},
        storage,
        subscriptions::{DownloadError, update},
    };
    use std::{sync::atomic::AtomicBool, time::Instant};
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    assert!(storage::load(&mut db, false).unwrap().groups.is_empty());
    let fixture = |req, body: Result<&str, DownloadError>, db: &mut rusqlite::Connection| {
        update(
            db,
            req,
            &AtomicBool::new(false),
            |bytes, _| Ok(bytes.to_vec()),
            |_| {
                body.as_ref()
                    .map(|text| (text.to_string(), Default::default()))
                    .map_err(|e| e.to_string())
            },
        )
    };
    let first = "socks://first.invalid:1234#Alpha";
    let second = "socks://second.invalid:1234#Beta";
    let mut data = fixture(
        Request::Add {
            name: "Fixture".into(),
            input: "https://fixture.invalid/list".into(),
            remote: true,
        },
        Ok(&format!("{first}\n{second}")),
        &mut db,
    )
    .unwrap();
    let source = data.groups[0].id;
    let id = data.groups[0].nodes[1].id;
    let mut job = Job::default();
    let ctx = Context::default();
    theme::install(&ctx);
    let frame = |app: &mut Client| draw_frame(&ctx, app, vec2(1002., 726.), 1.);
    {
        let mut app = Client::new(&mut data, false, &mut job);
        app.choose_server(id);
        app.query = "alpha".into();
        frame(&mut app);
        let shapes = frame(&mut app);
        assert!(
            shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("Alpha")))
        );
        assert_eq!(app.data.groups[0].matching("alpha").len(), 1);
        app.query.clear();
        frame(&mut app);
        storage::save(&mut db, app.data).unwrap();
    }
    let mut loaded = storage::load(&mut db, false).unwrap();
    assert_eq!(loaded.selected, Some(id));
    let mut app = Client::new(&mut loaded, false, &mut job);
    let Effect::Launch(a) = app.session_state.start(Some(id), 10808, 10809).unwrap() else {
        panic!()
    };
    for event in [Step::InputsReady, Step::ProxyApplied] {
        app.session_state.handle(a.id, event, Instant::now());
    }
    frame(&mut app);
    let refresh = |body, db: &mut rusqlite::Connection| fixture(Request::Refresh(source), body, db);
    let reordered = format!("{second}\n{first}");
    *app.job = Job::completed(Ok(refresh(Ok(&reordered), &mut db).unwrap()));
    frame(&mut app);
    assert_eq!(app.data.selected, Some(id));
    assert_eq!(app.data.groups[0].nodes[0].id, id);
    assert!(refresh(Err(DownloadError::Timeout), &mut db).is_err());
    let kept = storage::load(&mut db, false).unwrap();
    assert_eq!(kept.selected, Some(id));
    assert_eq!(kept.groups[0].nodes.len(), 2);
    *app.job = Job::completed(Ok(refresh(Ok(first), &mut db).unwrap()));
    frame(&mut app);
    assert!(app.message.contains("Сервер удалён"));
    assert!(matches!(app.session_state.phase(), Phase::Connected(..)));
    assert_eq!(app.active_server.as_ref().unwrap().id, id);
    assert_eq!(app.data.selected, None);
    for event in [Step::Stop, Step::Cleaned] {
        app.session_state.handle(a.id, event, Instant::now());
    }
    frame(&mut app);
    assert!(app.active_server.is_none() && app.data.selected.is_none());
}
#[test]
fn p5_link_confirmation_and_settings() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups[0].remote = true;
    let mut job = Job::default();
    let mut app = Client::new(&mut data, false, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    app.listen(rx);
    app.page = 1;
    let frame = |app: &mut Client| draw_frame(&ctx, app, vec2(740., 470.), 1.);
    frame(&mut app);
    let settings = frame(&mut app);
    assert!(
        settings
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Подписки"))
    );
    let tall = |app: &mut Client| draw_frame(&ctx, app, vec2(740., 960.), 1.);
    tall(&mut app);
    assert!(
        tall(&mut app)
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Маршрутизация"))
    );
    tx.send(zeroize::Zeroizing::new("happ://show".to_owned()))
        .unwrap();
    frame(&mut app);
    assert!(!app.add && !app.options.confirm);
    tx.send(zeroize::Zeroizing::new("happ://connect".to_owned()))
        .unwrap();
    frame(&mut app);
    assert!(
        app.options.confirm && !app.options.connect && app.session_state.phase() == Phase::Idle
    );
    app.options.confirm = false;
    tx.send(zeroize::Zeroizing::new(
        "happ://connect?server=1".to_owned(),
    ))
    .unwrap();
    frame(&mut app);
    assert!(
        app.add
            && !app.form_error.is_empty()
            && !app.job.busy()
            && app.session_state.phase() == Phase::Idle
    );
}

#[test]
fn p5_duplicates_cancellation_and_late_reply_preserve_winner() {
    use happrs::{storage, subscriptions::update_checked};
    use std::sync::atomic::{AtomicBool, Ordering};
    let uri = format!("file:p5-{}?mode=memory&cache=shared", std::process::id());
    let mut db = rusqlite::Connection::open(&uri).unwrap();
    storage::load(&mut db, false).unwrap();
    let stop = AtomicBool::new(false);
    let identity = |bytes: &[u8], _: bool| Ok(bytes.to_vec());
    let node = |n| format!("socks://fixture.invalid:{n}#Server {n}");
    let add = Request::Add {
        name: "".into(),
        input: "https://fixture.invalid/list".into(),
        remote: true,
    };
    let imported = update_checked(
        &mut db,
        add,
        &stop,
        identity,
        |_| Ok((node(1), Default::default())),
        true,
    )
    .unwrap();
    let id = imported.groups[0].id;
    let refresh = || Request::Refresh(id);
    assert!(
        update_checked(
            &mut db,
            refresh(),
            &stop,
            identity,
            |_| Ok((format!("{}\n{}", node(2), node(2)), Default::default())),
            true
        )
        .is_err()
    );
    assert!(
        update_checked(
            &mut db,
            refresh(),
            &stop,
            identity,
            |_| {
                stop.store(true, Ordering::Release);
                Ok((node(3), Default::default()))
            },
            false
        )
        .is_err()
    );
    stop.store(false, Ordering::Release);
    assert_eq!(
        storage::load_with(&mut db, false, identity).unwrap().groups[0].revision,
        0
    );
    let mut other = rusqlite::Connection::open(&uri).unwrap();
    let stale = update_checked(
        &mut db,
        refresh(),
        &stop,
        identity,
        |_| {
            update_checked(
                &mut other,
                refresh(),
                &stop,
                identity,
                |_| Ok((node(4), Default::default())),
                false,
            )?;
            Ok((node(5), Default::default()))
        },
        false,
    );
    assert!(stale.is_err());
    assert_eq!(
        storage::load_with(&mut db, false, identity).unwrap().groups[0].nodes[0].name,
        "Server 4"
    );
}

#[test]
fn keyboard_open_close_and_return_to_navigation() {
    let mut job = Job::default();
    let mut data = Catalog::default();
    let mut app = Client::new(&mut data, true, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    let size = vec2(560., 360.);
    let press = |app: &mut Client, key, modifiers| {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: [true, false]
                    .map(|pressed| Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .to_vec(),
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        output.textures_delta.clear();
        draw_frame(&ctx, app, size, 1.);
        draw_frame(&ctx, app, size, 1.);
    };
    draw_frame(&ctx, &mut app, size, 1.);
    press(&mut app, Key::Tab, Modifiers::NONE);
    let add = Id::unique(("nav", 1));
    let focused = || ctx.memory(|m| m.focused());
    assert_eq!(focused(), Some(add));
    app.remote = false;
    press(&mut app, Key::Enter, Modifiers::NONE);
    assert!(app.add);
    assert_eq!(focused(), Some(Id::unique(("draft", false))));
    press(&mut app, Key::Tab, Modifiers::NONE);
    assert_ne!(focused(), Some(Id::unique(("draft", false))));
    press(&mut app, Key::Escape, Modifiers::NONE);
    assert!(!app.add);
    assert_eq!(focused(), Some(add));
    press(&mut app, Key::Tab, Modifiers::NONE);
    assert_eq!(focused(), Some(Id::unique(("nav", 2))));
    press(&mut app, Key::Tab, Modifiers::NONE);
    assert_eq!(focused(), Some(Id::unique(("nav", 3))));
    press(&mut app, Key::Space, Modifiers::NONE);
    assert_eq!(app.page, 1);
    press(&mut app, Key::Tab, Modifiers::SHIFT);
    assert_eq!(focused(), Some(Id::unique(("nav", 2))));
}

#[test]
fn compact_layout_keeps_primary_controls_visible_at_four_scales() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups[0].name = "Длинное название группы с несколькими словами".into();
    data.selected = Some(11);
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    app.expanded = true;
    app.enable_simulation();
    let ctx = Context::default();
    theme::install(&ctx);
    let size = vec2(560., 360.);
    for scale in [1., 1.25, 1.5, 2.] {
        for (page, expected) in [
            (0, "Тест пинга"),
            (1, "Настройки"),
            (2, "Статистика"),
            (3, "Просмотреть отчёт"),
            (4, "Версии этой сборки"),
        ] {
            app.page = page;
            draw_frame(&ctx, &mut app, size, scale);
            let shapes = draw_frame(&ctx, &mut app, size, scale);
            let control = shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == expected => {
                        Some((Rect::from_min_size(t.pos, t.galley.size()), s.clip_rect))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {expected} at {scale}"));
            assert!(
                Rect::from_min_size(Pos2::ZERO, size).contains_rect(control.0),
                "{expected} {scale} {control:?}"
            );
            assert!(
                control.1.expand(1.).contains_rect(control.0),
                "{expected} {scale} {control:?}"
            );
        }
        app.add = true;
        draw_frame(&ctx, &mut app, size, scale);
        let dialog = draw_frame(&ctx, &mut app, size, scale);
        for expected in ["Добавить конфигурацию", "Отмена", "Добавить"]
        {
            assert!(
                dialog
                    .iter()
                    .any(|shape| matches!(&shape.shape, Shape::Text(t)
                if t.galley.text() == expected
                && shape.clip_rect.intersect(Rect::from_min_size(Pos2::ZERO, size))
                    .expand(1.).contains_rect(Rect::from_min_size(t.pos, t.galley.size())))),
                "dialog: {expected} at {scale}"
            );
        }
        app.dismiss(&ctx);
        draw_frame(&ctx, &mut app, size, scale);
    }
    assert!(app.expanded);
}

#[test]
fn accent_and_report_palette_has_readable_contrast() {
    fn luminance(color: Color32) -> f64 {
        let linear = |value: u8| {
            let value = f64::from(value) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }
    for (foreground, background, minimum) in [
        (Color32::WHITE, theme::PRIMARY, 4.5),
        (Color32::from_gray(242), theme::PRIMARY, 4.5),
        (MUTED, Color32::from_gray(53), 4.5),
        (Color32::LIGHT_RED, Color32::from_gray(38), 4.5),
        (
            Color32::from_rgb(255, 154, 135),
            Color32::from_gray(25),
            4.5,
        ),
        (ACCENT, Color32::from_gray(69), 3.),
    ] {
        let light = luminance(foreground);
        let dark = luminance(background);
        let ratio = (light.max(dark) + 0.05) / (light.min(dark) + 0.05);
        assert!(ratio >= minimum, "{foreground:?} {background:?} {ratio}");
    }
}

#[test]
fn keyboard_reaches_server_rows_below_the_viewport() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    let mut data = happrs::storage::load(&mut db, true).unwrap();
    data.groups.truncate(1);
    let group = &mut data.groups[0];
    group.details = Default::default();
    group.nodes = (1..=16)
        .map(|id| happrs::domain::Node {
            id,
            name: format!("Сервер {id:02}"),
            description: "VLESS / TCP / REALITY".into(),
            region: None,
        })
        .collect();
    data.selected = None;
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    let ctx = Context::default();
    theme::install(&ctx);
    let size = vec2(560., 360.);
    let send = |app: &mut Client, events| {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        output.textures_delta.clear();
        draw_frame(&ctx, app, size, 1.);
    };
    draw_frame(&ctx, &mut app, size, 1.);
    let frame = draw_frame(&ctx, &mut app, size, 1.);
    let pos = frame
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "Сервер 01" => Some(t.pos + vec2(4., 7.)),
            _ => None,
        })
        .unwrap();
    for pressed in [true, false] {
        send(
            &mut app,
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
    assert_eq!(app.data.selected, Some(1));
    let press = |app: &mut Client, key| {
        send(
            app,
            [true, false]
                .map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                })
                .to_vec(),
        )
    };
    for i in 1..16 {
        press(&mut app, Key::ArrowDown);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "focus lost on row {}",
            i + 1
        );
    }
    press(&mut app, Key::Enter);
    assert_eq!(app.data.selected, Some(16));
    press(&mut app, Key::ArrowUp);
    press(&mut app, Key::Space);
    assert_eq!(app.data.selected, Some(15));
}

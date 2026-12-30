use super::*;

fn frame(ctx: &Context, app: &mut Client, scale: f32, events: Vec<Event>) -> Vec<(String, Rect)> {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(740., 470.))),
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
            Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                Some((t.galley.text().to_owned(), r.intersect(s.clip_rect)))
            }
            _ => None,
        })
        .collect()
}

fn click(ctx: &Context, app: &mut Client, pos: Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            1.,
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
}

#[test]
fn versions_and_licenses_fit_minimum_window() {
    for scale in [1., 1.25, 1.5, 2.] {
        let mut data = Catalog::default();
        let mut job = Job::default();
        let mut app = Client::new(&mut data, true, &mut job);
        app.page = 4;
        app.expanded = true;
        let ctx = Context::default();
        theme::install(&ctx);
        frame(&ctx, &mut app, scale, vec![]);
        let rows = frame(&ctx, &mut app, scale, vec![]);
        for text in [
            "HappRS",
            env!("CARGO_PKG_VERSION"),
            "26.12.22",
            "0.14.1",
            "Xray  ›",
            "Wintun  ›",
            "Lucide  ›",
            "Circle Flags  ›",
        ] {
            assert!(
                rows.iter()
                    .any(|(s, r)| s.starts_with(text) && r.height() >= 14. && r.width() > 10.),
                "{text} at {scale}: {rows:?}"
            );
        }
    }
}

#[test]
fn settings_opens_about_and_all_licenses_return() {
    let mut data = Catalog::default();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    app.page = 1;
    let ctx = Context::default();
    theme::install(&ctx);
    let find = |app: &mut Client, prefix: &str| {
        frame(&ctx, app, 1., vec![]);
        frame(&ctx, app, 1., vec![])
            .into_iter()
            .find(|(s, r)| s.starts_with(prefix) && r.is_positive())
            .unwrap_or_else(|| panic!("Missing {prefix}"))
            .1
            .center()
    };
    let pos = find(&mut app, "О программе  ›");
    click(&ctx, &mut app, pos);
    assert_eq!(app.page, 4);
    for (i, license) in LICENSES.iter().enumerate() {
        let pos = find(&mut app, &format!("{}  ›", license.name));
        click(&ctx, &mut app, pos);
        assert_eq!(app.license.unwrap().name, license.name);
        let rows = frame(&ctx, &mut app, 1., vec![]);
        assert!(
            rows.iter()
                .any(|(s, r)| s == license.text && r.is_positive())
        );
        if i % 2 == 0 {
            let back = find(&mut app, "‹  Назад");
            click(&ctx, &mut app, back);
        } else {
            frame(
                &ctx,
                &mut app,
                1.,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert!(app.license.is_none());
    }
}

#[cfg(windows)]
#[test]
fn separate_results_refresh_and_clear_on_exit() {
    use crate::xray::integrity::Problem;
    let mut data = Catalog::default();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    app.page = 4;
    app.expanded = true;
    let ctx = Context::default();
    theme::install(&ctx);
    frame(&ctx, &mut app, 1., vec![]);
    assert!(!matches!(app.component_check, Check::Idle));
    app.component_check = Check::Done([Ok(()), Err(Problem::Missing)]);
    let rows = frame(&ctx, &mut app, 1., vec![]);
    let rect = |rows: &[(String, Rect)], name: &str| {
        rows.iter()
            .find(|(s, r)| s == name && r.is_positive())
            .unwrap_or_else(|| panic!("missing {name}"))
            .1
    };
    assert!(rect(&rows, "Проверен").intersects(Rect::from_x_y_ranges(
        0.0..=740.0,
        rect(&rows, "Xray").y_range()
    )));
    assert!(rect(&rows, "Файл не найден").center().y > rect(&rows, "Проверен").center().y);
    app.component_check = Check::Done([Err(Problem::Mismatch), Err(Problem::Unreadable)]);
    let rows = frame(&ctx, &mut app, 1., vec![]);
    assert!(rect(&rows, "SHA-256 не совпадает").left() > rect(&rows, "Xray").right());
    assert!(rect(&rows, "Ошибка проверки").left() > rect(&rows, "Wintun").right());
    click(&ctx, &mut app, rect(&rows, "Проверить SHA-256").center());
    assert!(matches!(app.component_check, Check::Running(_)));
    let start = std::time::Instant::now();
    while matches!(app.component_check, Check::Running(_)) {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
        frame(&ctx, &mut app, 1., vec![]);
    }
    assert!(matches!(app.component_check, Check::Done(_)));
    app.page = 0;
    frame(&ctx, &mut app, 1., vec![]);
    assert!(matches!(app.component_check, Check::Idle));
}

#[test]
fn updates_without_repository_stay_offline() {
    let mut data = Catalog::default();
    let mut job = Job::default();
    let mut app = Client::new(&mut data, true, &mut job);
    app.page = 4;
    app.expanded = true;
    let ctx = Context::default();
    theme::install(&ctx);
    if option_env!("HAPPRS_GITHUB_REPOSITORY")
        .unwrap_or("")
        .is_empty()
    {
        frame(&ctx, &mut app, 1., vec![]);
        let rows = frame(&ctx, &mut app, 1., vec![]);
        let pos = rows
            .iter()
            .find(|(s, r)| s == "Проверить обновления" && r.is_positive())
            .unwrap()
            .1
            .center();
        assert!(
            rows.iter()
                .any(|(s, r)| s.contains("Репозиторий GitHub не задан") && r.is_positive())
        );
        click(&ctx, &mut app, pos);
        assert!(!app.updates.busy());
    }
}

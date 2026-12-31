#![deny(unsafe_code)]
#![cfg_attr(
    all(windows, feature = "portable", not(test)),
    windows_subsystem = "windows"
)]
mod install;
mod jobs;
mod latency;
mod logbook;
mod maintenance;
mod platform;
mod schedule;
mod ui;
#[cfg(windows)]
mod xray;
use happrs::diagnostics::{self, Failure};
use happrs::storage;
use std::process::ExitCode;

fn launch() -> Result<(), Failure> {
    #[cfg(windows)]
    if install::dispatch()? {
        return Ok(());
    }
    #[cfg(windows)]
    let trial_path = install::trial_database()?;
    #[cfg(not(windows))]
    let trial_path: Option<std::path::PathBuf> = None;
    let trial = trial_path.is_some();
    #[cfg(windows)]
    if std::env::args_os().skip(1).any(|s| s == "--open-url") {
        let mut args = std::env::args_os().skip(1);
        if args.next().is_none_or(|a| a != "--open-url") || args.len() != 1 {
            return Err(Failure::Mode);
        }
        let link = args
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or(Failure::Mode)?;
        return platform::links::deliver(zeroize::Zeroizing::new(link)).map_err(|_| Failure::Link);
    }
    let force_dx12 = std::env::args_os().skip(1).any(|arg| arg == "--wgpu");
    let portable = cfg!(all(windows, feature = "portable"))
        && (trial || std::env::args_os().skip(1).all(|arg| arg == "--wgpu"));
    let renderers: &[eframe::Renderer] = if force_dx12 {
        #[cfg(feature = "vm-renderer")]
        {
            &[eframe::Renderer::Wgpu]
        }
        #[cfg(not(feature = "vm-renderer"))]
        return Err(Failure::Renderer);
    } else {
        &[
            eframe::Renderer::Glow,
            #[cfg(all(windows, feature = "portable"))]
            eframe::Renderer::Wgpu,
        ]
    };
    let demo = std::env::args_os().any(|a| a == "--demo");
    let simulate = std::env::args_os().any(|a| a == "--simulate");
    let real = portable || std::env::args_os().any(|a| a == "--xray");
    let listen = (portable && !trial) || std::env::args_os().any(|a| a == "--listen-links");
    if (listen && (!cfg!(windows) || demo))
        || (real && (demo || simulate || !cfg!(windows)))
        || (simulate && !demo)
        || std::env::args_os().any(|a| a == "--mock-core")
    {
        return Err(Failure::Mode);
    }
    #[cfg(windows)]
    let mut instance = if listen {
        match platform::links::Instance::claim() {
            Ok(instance) => Some(instance),
            Err(_) if platform::links::existing().map_err(|_| Failure::Link)? => return Ok(()),
            Err(_) => return Err(Failure::Link),
        }
    } else {
        None
    };
    let guard = if !demo && !trial {
        Some(install::guard()?)
    } else {
        None
    };
    #[cfg(windows)]
    if !demo
        && !trial
        && platform::database(false)?
            .with_file_name("proxy.db")
            .try_exists()
            .map_err(|_| Failure::Recovery)?
    {
        match platform::proxy::Lease::open() {
            Ok(lease) => {
                lease.recover().map_err(|_| Failure::Recovery)?;
            }
            Err(happrs::engine::EngineError::Busy) if !real => {}
            Err(_) => return Err(Failure::Recovery),
        }
    }
    let database = match &trial_path {
        Some(path) => path.clone(),
        None => platform::database(demo)?,
    };
    let mut db = rusqlite::Connection::open(database).map_err(|_| Failure::Storage)?;
    let mut catalog =
        storage::load_with(&mut db, demo, platform::protect).map_err(|_| Failure::Storage)?;
    let mut schedule = Some(if demo {
        Default::default()
    } else {
        schedule::Schedule::load(&db).map_err(|_| Failure::Storage)?
    });
    let mut job = jobs::Job::default();
    let mut request = None;
    let mut trial_frames = 0;
    let mut window = Err(Failure::Window);
    for &renderer in renderers {
        let options = eframe::NativeOptions {
            renderer,
            viewport: eframe::egui::ViewportBuilder::default()
                .with_icon(ui::icons::logo())
                .with_inner_size([1002., 726.])
                .with_min_inner_size([560., 360.]),
            ..Default::default()
        };
        let worker = &mut job;
        let state = &mut catalog;
        let pending = &mut request;
        let frames = &mut trial_frames;
        let startup_schedule = &mut schedule;
        #[cfg(windows)]
        let startup_instance = &mut instance;
        window = eframe::run_native(
            concat!("HappRS ", env!("CARGO_PKG_VERSION")),
            options,
            Box::new(move |cc| {
                let schedule = startup_schedule.take().expect("first app creation");
                ui::theme::install(&cc.egui_ctx);
                let mut app = ui::Client::new(state, demo, worker);
                if trial {
                    app.trial_frames = Some(frames);
                } else if portable {
                    app.install = Some(pending);
                }
                #[cfg(windows)]
                if let Some(instance) = startup_instance.take() {
                    app.listen(instance.attach(cc.egui_ctx.clone()));
                    app.desktop(cc.egui_ctx.clone(), portable && schedule.auto_connect);
                }
                app.schedule = schedule;
                if simulate {
                    app.enable_simulation();
                }
                #[cfg(windows)]
                if real && !trial {
                    app.enable_xray();
                }
                Ok(Box::new(app))
            }),
        )
        .map_err(|_| Failure::Window);
        // Only retry graphics startup, before the client can start a session.
        if window.is_ok() || schedule.is_none() {
            break;
        }
    }
    window?;
    drop(job);
    if let Some(path) = trial_path {
        drop(db);
        if trial_frames == 3 {
            std::fs::File::create_new(path.with_file_name("ready"))
                .and_then(|file| file.sync_all())
                .map_err(|_| Failure::UpdateTrial)?;
            return Ok(());
        }
        return Err(Failure::UpdateTrial);
    }
    storage::save(&mut db, &catalog).map_err(|_| Failure::Storage)?;
    drop(db);
    if let Some(request) = request {
        request.apply(guard.ok_or(Failure::Update)?)?;
    }
    Ok(())
}
fn main() -> ExitCode {
    // Offline preflight only. No UI, catalog access, extraction or Xray launch.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|s| s == "--verify-update") {
        let (Some(dir), Some(tag), None) = (args.next(), args.next(), args.next()) else {
            return ExitCode::from(5);
        };
        let Some(tag) = tag.to_str() else {
            return ExitCode::from(5);
        };
        let dir = std::path::Path::new(&dir);
        return match happrs::update::Release::from_dir(dir).and_then(|release| {
            release.require_update(tag, 0)?;
            release.open_package(dir)
        }) {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Update rejected: {error:?}");
                ExitCode::from(8)
            }
        };
    }
    if std::env::args_os().skip(1).eq(["--demo", "--mock-core"]) {
        return if happrs::engine::mock::child().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let result = diagnostics::run(&mut std::io::stderr(), launch);
    #[cfg(all(windows, feature = "portable"))]
    if let Err(failure) = result
        && !std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--trial-happrs-update")
    {
        platform::startup_error(failure);
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Window) => ExitCode::from(2),
        Err(Failure::Storage) => ExitCode::from(3),
        Err(Failure::Renderer) => ExitCode::from(4),
        Err(Failure::Recovery) => ExitCode::from(6),
        Err(Failure::Mode) => ExitCode::from(5),
        Err(Failure::Link) => ExitCode::from(7),
        Err(Failure::Update | Failure::UpdateTrial | Failure::Restore) => ExitCode::from(9),
    }
}

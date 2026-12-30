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
    let portable = cfg!(all(windows, feature = "portable")) && std::env::args_os().len() == 1;
    let renderer = if portable || std::env::args_os().any(|a| a == "--wgpu") {
        #[cfg(feature = "vm-renderer")]
        {
            eframe::Renderer::Wgpu
        }
        #[cfg(not(feature = "vm-renderer"))]
        return Err(Failure::Renderer);
    } else {
        eframe::Renderer::Glow
    };
    let options = eframe::NativeOptions {
        renderer,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(ui::icons::logo())
            .with_inner_size([1002., 726.])
            .with_min_inner_size([740., 470.]),
        ..Default::default()
    };
    let demo = std::env::args_os().any(|a| a == "--demo");
    let simulate = std::env::args_os().any(|a| a == "--simulate");
    let real = portable || std::env::args_os().any(|a| a == "--xray");
    let listen = portable || std::env::args_os().any(|a| a == "--listen-links");
    if (listen && (!cfg!(windows) || demo))
        || (real && (demo || simulate || !cfg!(windows)))
        || (simulate && !demo)
        || std::env::args_os().any(|a| a == "--mock-core")
    {
        return Err(Failure::Mode);
    }
    #[cfg(windows)]
    let instance = if listen {
        match platform::links::Instance::claim() {
            Ok(instance) => Some(instance),
            Err(_) if platform::links::existing().map_err(|_| Failure::Link)? => return Ok(()),
            Err(_) => return Err(Failure::Link),
        }
    } else {
        None
    };
    #[cfg(windows)]
    if !demo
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
    let guard = if !demo { Some(install::guard()?) } else { None };
    let mut db =
        rusqlite::Connection::open(platform::database(demo)?).map_err(|_| Failure::Storage)?;
    let mut catalog =
        storage::load_with(&mut db, demo, platform::protect).map_err(|_| Failure::Storage)?;
    let schedule = if demo {
        Default::default()
    } else {
        schedule::Schedule::load(&db).map_err(|_| Failure::Storage)?
    };
    let mut job = jobs::Job::default();
    let worker = &mut job;
    let state = &mut catalog;
    let mut request = None;
    let pending = &mut request;
    eframe::run_native(
        concat!("HappRS ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(move |cc| {
            ui::theme::install(&cc.egui_ctx);
            let mut app = ui::Client::new(state, demo, worker);
            if portable {
                app.install = Some(pending);
            }
            #[cfg(windows)]
            if let Some(instance) = instance {
                app.listen(instance.attach(cc.egui_ctx.clone()));
                app.desktop(cc.egui_ctx.clone(), portable && schedule.auto_connect);
            }
            app.schedule = schedule;
            if simulate {
                app.enable_simulation();
            }
            #[cfg(windows)]
            if real {
                app.enable_xray();
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|_| Failure::Window)?;
    drop(job);
    storage::save(&mut db, &catalog).map_err(|_| Failure::Storage)?;
    if let Some(request) = request {
        request.apply(&db, guard.ok_or(Failure::Update)?)?;
        #[cfg(all(windows, feature = "portable"))]
        platform::updated();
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
    if let Err(failure) = result {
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
        Err(Failure::Update | Failure::Restore) => ExitCode::from(9),
    }
}

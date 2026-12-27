#![forbid(unsafe_code)]
mod jobs;
mod platform;
mod ui;
use happrs::diagnostics::{self, Failure};
use happrs::storage;
use std::process::ExitCode;

fn launch() -> Result<(), Failure> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(ui::icons::logo())
            .with_inner_size([1002., 726.])
            .with_min_inner_size([740., 470.]),
        ..Default::default()
    };
    let demo = std::env::args_os().any(|a| a == "--demo");
    let mut db =
        rusqlite::Connection::open(platform::database(demo)?).map_err(|_| Failure::Storage)?;
    let mut catalog =
        storage::load_with(&mut db, demo, platform::protect).map_err(|_| Failure::Storage)?;
    let mut job = jobs::Job::default();
    let worker = &mut job;
    let state = &mut catalog;
    eframe::run_native(
        concat!("HappRS ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(move |cc| {
            ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(ui::Client::new(state, demo, worker)))
        }),
    )
    .map_err(|_| Failure::Window)?;
    drop(job);
    storage::save(&mut db, &catalog).map_err(|_| Failure::Storage)
}
fn main() -> ExitCode {
    if std::env::args_os().skip(1).eq(["--demo", "--mock-core"]) {
        return if happrs::engine::mock::child().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    match diagnostics::run(&mut std::io::stderr(), launch) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

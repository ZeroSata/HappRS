#![forbid(unsafe_code)]
mod platform;
mod ui;
use happrs::diagnostics::{self, Failure};
use happrs::storage;
use std::process::ExitCode;

fn launch() -> Result<(), Failure> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1002., 726.])
            .with_min_inner_size([740., 470.]),
        ..Default::default()
    };
    let demo = std::env::args_os().any(|a| a == "--demo");
    let mut db =
        rusqlite::Connection::open(platform::database(demo)?).map_err(|_| Failure::Storage)?;
    let mut catalog = storage::load(&mut db, demo).map_err(|_| Failure::Storage)?;
    let state = &mut catalog;
    eframe::run_native(
        concat!("HappRS ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(move |_| Ok(Box::new(ui::Client::new(state, demo)))),
    )
    .map_err(|_| Failure::Window)?;
    storage::save(&mut db, &catalog).map_err(|_| Failure::Storage)
}
fn main() -> ExitCode {
    match diagnostics::run(&mut std::io::stderr(), launch) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

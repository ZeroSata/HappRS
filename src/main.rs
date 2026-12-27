#![forbid(unsafe_code)]
mod ui;
use happrs::diagnostics::{self, Failure};
use std::process::ExitCode;

fn launch() -> Result<(), Failure> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1002., 726.])
            .with_min_inner_size([740., 470.]),
        ..Default::default()
    };
    eframe::run_native(
        concat!("HappRS ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(|_| Ok(Box::<ui::Client>::default())),
    )
    .map_err(|_| Failure::Window)
}
fn main() -> ExitCode {
    match diagnostics::run(&mut std::io::stderr(), launch) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

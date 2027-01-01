// Release builds have no console window; debug builds keep one for logging.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod elevation;
mod exit;
mod http;
mod icons;
mod manager;
mod package;
mod priority;
mod processes;
mod store;
mod update;

fn main() {
    exit::when_window_closes();
    if let Err(error) = windows_reactor::App::run_component::<manager::Manager>(()) {
        // The runtime-missing case has already shown its own dialog.
        eprintln!("process-priority-manager: {error}");
        exit::now(1);
    }
    exit::now(0);
}

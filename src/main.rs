#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]

#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod settings;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::launch();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Random Utils is a Windows desktop app. Build and run it on Windows.");
}

#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
#[path = "../desktop.rs"]
mod desktop;
#[cfg(any(test, windows))]
#[path = "../interactions.rs"]
mod interactions;
#[cfg(windows)]
fn main() {
    if let Err(e) = desktop::run() {
        desktop::alert(&e.to_string())
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("The desktop build targets Windows x64.")
}

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod platform;

#[cfg(windows)]
mod app;
#[cfg(windows)]
use app::{APP_NAME, Command};
#[cfg(windows)]
use snownote::{attachments, storage};
#[cfg(windows)]
mod design;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod markdown;
#[cfg(windows)]
mod markdown_preview;
#[cfg(windows)]
mod tray_menu;
#[cfg(windows)]
mod view;

#[cfg(target_os = "macos")]
use snownote::docking;

fn main() {
    #[cfg(windows)]
    app::run();
    #[cfg(target_os = "macos")]
    platform::macos::run();
}

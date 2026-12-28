#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod platform;

mod app;
use app::{APP_NAME, Command};
use snownote::{attachments, storage};
mod design;
mod icons;
mod markdown;
mod markdown_preview;
#[cfg(windows)]
mod tray_menu;
mod view;

#[cfg(target_os = "macos")]
use snownote::docking;

fn main() {
    app::run();
}

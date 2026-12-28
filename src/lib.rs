//! Shared note data, file operations, the plain-text rich document model and
//! desktop geometry.
pub mod attachments;
pub mod docking;
pub mod richtext;
pub mod storage;

#[cfg(windows)]
#[path = "platform/windows/files.rs"]
mod platform_files;
#[cfg(target_os = "macos")]
#[path = "platform/macos/files.rs"]
mod platform_files;

impl gpui::Global for storage::Accent {}

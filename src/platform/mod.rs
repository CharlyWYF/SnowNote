#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

#[cfg(target_os = "macos")]
pub(crate) mod macos;

#[cfg(target_os = "macos")]
pub(crate) use macos::*;

pub(crate) fn reveal_file_location(
    path: &std::path::Path,
    pending_file: bool,
) -> std::io::Result<()> {
    let path = std::path::absolute(path)?;
    if !pending_file && path.is_file() {
        reveal_in_file_manager(&path, true)
    } else {
        let folder = path
            .parent()
            .filter(|folder| folder.is_dir())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "找不到便签所在文件夹")
            })?;
        reveal_in_file_manager(folder, false)
    }
}

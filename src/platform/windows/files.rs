use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
pub(crate) fn move_file(source: &Path, target: &Path) -> io::Result<()> {
    if source == target {
        return Ok(());
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    // MoveFileW never replaces another file at the destination.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileW(source.as_ptr(), target.as_ptr())
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA")).join("Snownote")
}

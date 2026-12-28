use std::{
    env,
    ffi::CString,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub fn home() -> PathBuf {
    env::home_dir()
        .expect("macOS home directory")
        .join("Library/Application Support/SnowNote")
}

pub(crate) fn move_file(source: &Path, target: &Path) -> io::Result<()> {
    if source == target {
        return Ok(());
    }
    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    // Keep the no-overwrite guarantee of MoveFileW, even if another
    // process creates the destination concurrently. Both strings live through the call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

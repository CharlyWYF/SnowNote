use std::{
    io::{self, Write},
    path::Path,
};
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    filled_temp_file(path, bytes)?
        .persist(path)
        .map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    filled_temp_file(path, bytes)?
        .persist_noclobber(path)
        .map_err(|e| e.error)?;
    Ok(())
}

fn filled_temp_file(path: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    Ok(f)
}

use crate::richtext::Document;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub use crate::richtext::IMAGE_EXTENSIONS;
const DIRECTORY: &str = "SnowNote-images";

pub enum ImageInput {
    File(PathBuf),
    Bytes(Vec<u8>),
}

pub fn is_image_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    }) && path.is_file()
}

fn format_extension(header: &[u8]) -> io::Result<&'static str> {
    use image::ImageFormat::*;
    match image::guess_format(header) {
        Ok(Png) => Ok("png"),
        Ok(Jpeg) => Ok("jpg"),
        Ok(Gif) => Ok("gif"),
        Ok(WebP) => Ok("webp"),
        Ok(Bmp) => Ok("bmp"),
        _ => Err(io::Error::other("支持 PNG、JPEG、GIF、WebP 和 BMP 图片。")),
    }
}

fn note_directory(note: &Path) -> &Path {
    note.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Store the images next to the note and return their relative source paths.
pub fn insert(note: &Path, images: Vec<ImageInput>) -> io::Result<Vec<String>> {
    let folder = note_directory(note).join(DIRECTORY);
    fs::create_dir_all(&folder)?;
    let mut staged = Vec::new();

    for input in images {
        let mut reader: Box<dyn Read> = match input {
            ImageInput::File(path) => Box::new(File::open(path)?),
            ImageInput::Bytes(bytes) => Box::new(io::Cursor::new(bytes)),
        };
        let mut header = Vec::with_capacity(32);
        reader.by_ref().take(32).read_to_end(&mut header)?;
        let ext = format_extension(&header)?;
        let mut file = tempfile::Builder::new()
            .prefix("image-")
            .rand_bytes(12)
            .suffix(&format!(".{ext}"))
            .tempfile_in(&folder)?;
        file.write_all(&header)?;
        io::copy(&mut reader, &mut file)?;
        staged.push(file);
    }

    let sources = staged
        .iter()
        .map(|file| {
            let name = file
                .path()
                .file_name()
                .expect("attachment filename")
                .to_string_lossy();
            format!("{DIRECTORY}/{name}")
        })
        .collect::<Vec<_>>();
    for file in staged {
        file.keep()?;
    }
    Ok(sources)
}

pub fn copy_for_export(source: &Path, destination: &Path, text: &str) -> io::Result<()> {
    let from = note_directory(source);
    let to = note_directory(destination);
    if from == to
        || fs::canonicalize(from).is_ok_and(|from| fs::canonicalize(to).is_ok_and(|to| to == from))
    {
        return Ok(());
    }
    let mut paths = HashSet::new();
    for (_, _, url) in Document::parse(text).image_blocks() {
        if let Some(name) = url
            .strip_prefix(DIRECTORY)
            .and_then(|rest| rest.strip_prefix('/'))
            && name.starts_with("image-")
            && !name.contains(['/', '\\'])
        {
            paths.insert(url.to_owned());
        }
    }
    if paths.is_empty() {
        return Ok(());
    }
    let target_folder = to.join(DIRECTORY);
    fs::create_dir_all(&target_folder)?;
    for path in paths {
        let source = from.join(&path);
        let target = to.join(&path);
        if target.exists() {
            if !same_contents(&source, &target)? {
                return Err(io::Error::other(format!(
                    "图片附件已存在且内容不同：{}",
                    target.display()
                )));
            }
            continue;
        }
        let mut file = tempfile::NamedTempFile::new_in(&target_folder)?;
        io::copy(&mut File::open(source)?, &mut file)?;
        file.persist_noclobber(target)?;
    }
    Ok(())
}

fn same_contents(left: &Path, right: &Path) -> io::Result<bool> {
    let (mut left, mut right) = (File::open(left)?, File::open(right)?);
    if left.metadata()?.len() != right.metadata()?.len() {
        return Ok(false);
    }
    let mut left_buffer = [0; 8192];
    let mut right_buffer = [0; 8192];
    loop {
        let count = left.read(&mut left_buffer)?;
        if count == 0 {
            return Ok(true);
        }
        right.read_exact(&mut right_buffer[..count])?;
        if left_buffer[..count] != right_buffer[..count] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    #[test]
    fn inserted_image_is_available_after_export_to_another_folder() -> io::Result<()> {
        let from = tempfile::tempdir()?;
        let to = tempfile::tempdir()?;
        let original = from.path().join("便签.txt");
        let exported = to.path().join("便签副本.txt");
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&[255, 255, 255, 255], 1, 1, ExtendedColorType::Rgba8)
            .map_err(io::Error::other)?;
        let sources = insert(&original, vec![ImageInput::Bytes(png.clone())])?;
        let text = format!("![图片]({})\n", sources[0]);
        copy_for_export(&original, &exported, &text)?;
        copy_for_export(&original, &exported, &text)?;
        assert_eq!(fs::read(to.path().join(&sources[0]))?, png);
        Ok(())
    }
}

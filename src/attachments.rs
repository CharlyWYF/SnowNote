use markdown::{ParseOptions, mdast::Node, to_mdast};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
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

pub fn insert(note: &Path, images: Vec<ImageInput>) -> io::Result<String> {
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

    let links = staged
        .iter()
        .map(|file| {
            let name = file
                .path()
                .file_name()
                .expect("attachment filename")
                .to_string_lossy();
            format!("![图片]({DIRECTORY}/{name})")
        })
        .collect::<Vec<_>>();
    for file in staged {
        file.keep()?;
    }
    Ok(links.join("\n\n"))
}

pub fn copy_for_export(source: &Path, destination: &Path, text: &str) -> io::Result<()> {
    let from = note_directory(source);
    let to = note_directory(destination);
    if from == to
        || fs::canonicalize(from).is_ok_and(|from| fs::canonicalize(to).is_ok_and(|to| to == from))
    {
        return Ok(());
    }
    let Ok(tree) = to_mdast(text, &ParseOptions::gfm()) else {
        return Ok(());
    };
    fn collect<'a>(node: &'a Node, paths: &mut HashSet<&'a str>) {
        if let Node::Image(image) = node
            && let Some(name) = image
                .url
                .strip_prefix(DIRECTORY)
                .and_then(|rest| rest.strip_prefix('/'))
            && name.starts_with("image-")
            && !name.contains(['/', '\\'])
        {
            paths.insert(&image.url);
        }
        if let Some(children) = node.children() {
            for child in children {
                collect(child, paths);
            }
        }
    }
    let mut paths = HashSet::new();
    collect(&tree, &mut paths);
    if paths.is_empty() {
        return Ok(());
    }
    let target_folder = to.join(DIRECTORY);
    fs::create_dir_all(&target_folder)?;
    for path in paths {
        let source = from.join(path);
        let target = to.join(path);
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
        let markdown = insert(&original, vec![ImageInput::Bytes(png.clone())])?;
        copy_for_export(&original, &exported, &markdown)?;
        copy_for_export(&original, &exported, &markdown)?;
        let relative = markdown
            .split_once('(')
            .unwrap()
            .1
            .strip_suffix(')')
            .unwrap();
        assert_eq!(fs::read(to.path().join(relative))?, png);
        Ok(())
    }
}

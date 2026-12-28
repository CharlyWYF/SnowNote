mod files;
pub use crate::platform_files::home;
use crate::platform_files::move_file;
pub use files::write;
use files::write_new;

use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u64,
    pub path: PathBuf,
    pub title: String,
    pub visible: bool,
    pub pin: bool,
    pub edge: i32,
    pub rect: Option<[i32; 4]>,
    pub paper: PaperColor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity_percent: Option<u8>,
    pub auto_name: bool,
    pub pending_file: bool,
}

impl Note {
    pub const MIN_OPACITY_PERCENT: u8 = 20;

    pub fn opacity_percent(&self) -> u8 {
        self.opacity_percent
            .unwrap_or(100)
            .clamp(Self::MIN_OPACITY_PERCENT, 100)
    }
}

const UNTITLED: &str = "未命名便签";

fn invalid_filename_char(ch: char) -> bool {
    ch.is_control() || "<>:\"/\\|?*".contains(ch)
}

fn reserved_filename(stem: &str) -> bool {
    let first = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Whether two paths name the same file, following symlinks and normalising
/// `..` segments when both paths exist.
pub fn same_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

pub fn first_line_stem(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let without_hashes = line.trim_start_matches('#');
    let line = if without_hashes.starts_with(' ') {
        without_hashes.trim_start()
    } else {
        line
    };
    let stem: String = line
        .chars()
        .take(64)
        .map(|ch| if invalid_filename_char(ch) { ' ' } else { ch })
        .collect();
    let stem = stem.trim_matches(|ch: char| ch.is_whitespace() || ch == '.');
    if stem.is_empty() {
        UNTITLED.into()
    } else if reserved_filename(stem) {
        format!("_{stem}")
    } else {
        stem.into()
    }
}

fn manual_stem(value: &str) -> io::Result<&str> {
    let value = value.trim();
    let stem = value
        .rsplit_once('.')
        .filter(|(_, suffix)| suffix.eq_ignore_ascii_case("txt"))
        .map_or(value, |(stem, _)| stem);
    if stem.is_empty()
        || stem.ends_with(['.', ' '])
        || stem.chars().any(invalid_filename_char)
        || reserved_filename(stem)
        || stem.encode_utf16().count() > 128
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "请输入有效的文件名",
        ));
    }
    Ok(stem)
}

fn available_name(mut action: impl FnMut(usize) -> io::Result<PathBuf>) -> io::Result<PathBuf> {
    for number in 1..=1000 {
        match action(number) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "同名便签太多，请更换文件名",
    ))
}

impl Note {
    pub fn file_stem(&self) -> String {
        self.path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| UNTITLED.into())
    }

    pub fn rename_target(&self, name: &str) -> io::Result<PathBuf> {
        let stem = manual_stem(name)?;
        Ok(self.path.with_file_name(format!("{stem}.txt")))
    }

    pub fn rename(&mut self, target: PathBuf) -> io::Result<()> {
        if self.pending_file {
            if target.try_exists()? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "同名 TXT 已存在",
                ));
            }
        } else {
            move_file(&self.path, &target)?;
        }
        self.path = target;
        self.auto_name = false;
        Ok(())
    }

    pub fn save_text(&mut self, text: &str, encoded: &[u8]) -> io::Result<()> {
        let first_line = text.lines().next().unwrap_or_default().to_owned();
        self.save_text_with_name(text, &first_line, encoded)
    }

    /// Save the note, using `name_hint` (the first plain-text block, with
    /// formatting markers already removed) for automatic naming. Keeping the
    /// hint separate means a note that starts with a list item or an image is
    /// named after its visible text rather than after the file markers.
    pub fn save_text_with_name(
        &mut self,
        text: &str,
        name_hint: &str,
        encoded: &[u8],
    ) -> io::Result<()> {
        if self.pending_file && text.trim().is_empty() {
            return Ok(());
        }

        // A note that contains only images still deserves a readable name.
        let hint = if name_hint.trim().is_empty() {
            "未命名便签"
        } else {
            name_hint
        };
        let use_first_line =
            self.auto_name && (!name_hint.trim().is_empty() || !text.trim().is_empty());
        if self.pending_file || use_first_line {
            if use_first_line {
                let stem = first_line_stem(hint);
                if !self.pending_file {
                    write(&self.path, encoded)?;
                }
                self.path = available_name(|number| {
                    let name = if number == 1 {
                        format!("{stem}.txt")
                    } else {
                        format!("{stem} ({number}).txt")
                    };
                    let target = self.path.with_file_name(name);
                    if self.pending_file {
                        write_new(&target, encoded)?;
                    } else {
                        move_file(&self.path, &target)?;
                    }
                    Ok(target)
                })?;
            } else {
                write_new(&self.path, encoded)?;
            }
            self.pending_file = false;
            return Ok(());
        }

        write(&self.path, encoded)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperColor {
    #[default]
    Charcoal,
    Slate,
    Denim,
    Teal,
    Moss,
    Olive,
    Sand,
    Terracotta,
    Rose,
    Plum,
    White,
    LightGray,
    PaleYellow,
    MistBlue,
    PaleGreen,
    Ivory,
    PalePeach,
    DustyPink,
    Lavender,
    MistTeal,
}

impl PaperColor {
    pub const FOREGROUND: u32 = 0xf3f2f0;
    pub const MUTED_FOREGROUND: u32 = 0xb8bec6;
    pub const DARK_COUNT: usize = 10;
    pub const PALETTE: [(Self, &'static str, u32); 20] = [
        (Self::Charcoal, "炭灰", 0x191a1d),
        (Self::Slate, "岩灰", 0x303741),
        (Self::Denim, "深蓝", 0x25364b),
        (Self::Teal, "灰青", 0x243b3b),
        (Self::Moss, "苔绿", 0x303c32),
        (Self::Olive, "橄榄", 0x383b2c),
        (Self::Sand, "暖沙", 0x40392e),
        (Self::Terracotta, "陶棕", 0x42332e),
        (Self::Rose, "灰玫瑰", 0x40313a),
        (Self::Plum, "雾紫", 0x393249),
        (Self::White, "纯白", 0xffffff),
        (Self::LightGray, "浅灰", 0xe7e9ec),
        (Self::PaleYellow, "淡黄", 0xf6edc9),
        (Self::MistBlue, "雾蓝", 0xdce8f3),
        (Self::PaleGreen, "浅绿", 0xdfeadb),
        (Self::Ivory, "米白", 0xf0ebe2),
        (Self::PalePeach, "浅桃", 0xf4e4d8),
        (Self::DustyPink, "浅玫瑰", 0xf0dfe7),
        (Self::Lavender, "浅灰紫", 0xe8e1f1),
        (Self::MistTeal, "浅灰青", 0xd8eae8),
    ];

    pub fn rgb(self) -> u32 {
        Self::PALETTE[self as usize].2
    }

    pub fn is_light(self) -> bool {
        self as usize >= Self::DARK_COUNT
    }

    pub fn foreground(self) -> u32 {
        if self.is_light() {
            0x252831
        } else {
            Self::FOREGROUND
        }
    }

    pub fn muted(self) -> u32 {
        if self.is_light() {
            0x515963
        } else {
            Self::MUTED_FOREGROUND
        }
    }

    pub fn accent_color(self, color: u32) -> u32 {
        if !self.is_light() {
            return color;
        }
        fn luminance(color: u32) -> f32 {
            let linear = |shift: u32| {
                let v = ((color >> shift) & 255) as f32 / 255.;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
        }
        // Yellow and amber lose their bright character when darkened to 3:1.
        let contrast = if color == Accent::Yellow.rgb() {
            2.15
        } else if color == Accent::Amber.rgb() {
            2.45
        } else {
            3.
        };
        let limit = (luminance(self.rgb()) + 0.05) / contrast - 0.05;
        if luminance(color) <= limit {
            return color;
        }

        // Scale all three channels together to keep the hue close to the palette.
        let shade = |scale: u32| {
            let channel = |shift: u32| (((color >> shift) & 255) * scale / 255) << shift;
            channel(16) | channel(8) | channel(0)
        };
        let (mut low, mut high) = (0, 255);
        while high - low > 1 {
            let mid = (low + high) / 2;
            if luminance(shade(mid)) <= limit {
                low = mid;
            } else {
                high = mid;
            }
        }
        shade(low)
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub notes: Vec<Note>,
    pub accent: Accent,
}

#[derive(Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Yellow,
    Amber,
    Orange,
    Red,
    Pink,
    Purple,
    Blue,
    Cyan,
    Mint,
    Green,
}

impl Accent {
    pub const PALETTE: [(Self, &'static str, u32); 10] = [
        (Self::Yellow, "黄色", 0xffd54f),
        (Self::Amber, "琥珀色", 0xffb74d),
        (Self::Orange, "橙色", 0xff975e),
        (Self::Red, "红色", 0xff8181),
        (Self::Pink, "粉色", 0xff91ba),
        (Self::Purple, "紫色", 0xc59aff),
        (Self::Blue, "蓝色", 0x82b4ff),
        (Self::Cyan, "青色", 0x65d9ee),
        (Self::Mint, "薄荷色", 0x69e2ca),
        (Self::Green, "绿色", 0xa3dd7a),
    ];

    pub fn rgb(self) -> u32 {
        Self::PALETTE[self as usize].2
    }
}

impl Book {
    pub fn load() -> io::Result<Self> {
        Self::load_in(&home())
    }
    fn load_in(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        match fs::read(dir.join("notes.json")) {
            Ok(v) => Ok(serde_json::from_slice(&v)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn save(&self) -> io::Result<()> {
        self.save_in(&home())
    }
    fn save_in(&self, dir: &Path) -> io::Result<()> {
        write(&dir.join("notes.json"), &serde_json::to_vec_pretty(self)?)
    }
    pub fn create(&mut self, path: Option<PathBuf>) -> io::Result<u64> {
        self.create_in(path, &home())
    }
    fn create_in(&mut self, path: Option<PathBuf>, dir: &Path) -> io::Result<u64> {
        if let Some(ref p) = path {
            let canonical = fs::canonicalize(p).ok();
            if let Some(n) = self.notes.iter().find(|n| {
                !n.pending_file
                    && (n.path == *p
                        || canonical.as_ref().is_some_and(|path| {
                            fs::canonicalize(&n.path).is_ok_and(|existing| existing == *path)
                        }))
            }) {
                return Ok(n.id);
            }
        }
        let mut id = self.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        while dir.join(format!("{id}.txt")).exists() {
            id += 1
        }
        let pending_file = path.is_none();
        let path = path.unwrap_or_else(|| dir.join(format!("{id}.txt")));
        self.notes.push(Note {
            id,
            path,
            pending_file,
            auto_name: pending_file,
            ..Default::default()
        });
        Ok(id)
    }
}
#[derive(Default)]
pub struct Format {
    bom: bool,
    crlf: bool,
}
impl Format {
    pub fn read(p: &Path) -> io::Result<(Self, String)> {
        let s = fs::read_to_string(p)?;
        if s.contains('\0') {
            return Err(io::Error::other("只支持 UTF-8 文本"));
        }
        Ok((
            Self {
                bom: s.starts_with('\u{feff}'),
                crlf: s.contains("\r\n"),
            },
            s.strip_prefix('\u{feff}')
                .unwrap_or(&s)
                .replace("\r\n", "\n"),
        ))
    }
    pub fn encode(&self, s: &str) -> String {
        let mut out = String::new();
        if self.bom {
            out.push('\u{feff}')
        }
        if self.crlf {
            out.push_str(&s.replace("\r\n", "\n").replace('\n', "\r\n"))
        } else {
            out.push_str(s)
        }
        out
    }
}
#[cfg(test)]
mod tests;
#[cfg(target_os = "macos")]
pub use crate::platform_files::set_smoke_directory;

use super::*;
pub fn clipboard_has_image() -> bool {
    use windows_sys::Win32::System::{DataExchange::IsClipboardFormatAvailable, Ole::CF_BITMAP};
    unsafe { IsClipboardFormatAvailable(CF_BITMAP.into()) != 0 }
}

pub fn open_image(path: &std::path::Path) -> std::io::Result<()> {
    open_with_shell(path).map_err(|_| std::io::Error::other("Windows 无法用默认应用打开此图片。"))
}

fn open_with_shell(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(std::io::Error::other("资源管理器无法打开此位置"));
    }
    Ok(())
}

pub(crate) fn reveal_in_file_manager(
    path: &std::path::Path,
    select_file: bool,
) -> std::io::Result<()> {
    if !select_file {
        return open_with_shell(path);
    }
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // GPUI initializes OLE on the UI thread, which invokes this shell action.
    unsafe {
        let item = ILCreateFromPathW(path.as_ptr());
        if item.is_null() {
            return Err(std::io::Error::other("资源管理器找不到此文件"));
        }
        let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
        ILFree(item);
        if result < 0 {
            return Err(std::io::Error::other(format!(
                "资源管理器无法定位文件 ({result:#x})"
            )));
        }
    }
    Ok(())
}

pub fn copy_image_to_clipboard(
    WindowRef(owner): WindowRef,
    path: &std::path::Path,
) -> std::io::Result<()> {
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::{bmp::BmpEncoder, png::PngEncoder},
    };
    use windows_sys::Win32::System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_DIB,
    };
    let image = image::open(path).map_err(std::io::Error::other)?;
    let (width, height) = (image.width(), image.height());
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            image.to_rgba8().as_raw(),
            width,
            height,
            ExtendedColorType::Rgba8,
        )
        .map_err(std::io::Error::other)?;
    let mut bmp = Vec::new();
    BmpEncoder::new(&mut bmp)
        .encode(
            image.to_rgb8().as_raw(),
            width,
            height,
            ExtendedColorType::Rgb8,
        )
        .map_err(std::io::Error::other)?;
    // PNG retains transparency. The DIB copy also pastes into older Windows applications.
    unsafe {
        let png_format = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let formats = [(png_format, png.as_slice()), (CF_DIB.into(), &bmp[14..])];
        let mut data = Vec::new();
        let result = (|| {
            for (format, bytes) in formats {
                if format == 0 {
                    continue;
                }
                let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                data.push((format, handle));
                let memory = GlobalLock(handle);
                if memory.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
                GlobalUnlock(handle);
            }
            if OpenClipboard(owner as _) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let result = if EmptyClipboard() == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                let before = data.len();
                data.retain(|(format, handle)| SetClipboardData(*format, *handle).is_null());
                if data.len() < before {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            };
            CloseClipboard();
            result
        })();
        for (_, handle) in data {
            GlobalFree(handle);
        }
        result
    }
}

pub fn clipboard_image_files() -> Vec<std::path::PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Ole::CF_HDROP,
    };
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Vec::new();
        }
        let handle = GetClipboardData(CF_HDROP.into()) as HDROP;
        let paths = if handle.is_null() {
            Vec::new()
        } else {
            let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0);
            (0..count)
                .filter_map(|index| {
                    let len = DragQueryFileW(handle, index, null_mut(), 0);
                    let mut path = vec![0; len as usize + 1];
                    let length = DragQueryFileW(handle, index, path.as_mut_ptr(), len + 1);
                    (length > 0)
                        .then(|| PathBuf::from(OsString::from_wide(&path[..length as usize])))
                })
                .collect()
        };
        CloseClipboard();
        paths
            .into_iter()
            .filter(|path| crate::attachments::is_image_file(path))
            .collect()
    }
}

pub fn clipboard_bitmap() -> std::io::Result<Option<Vec<u8>>> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Ole::CF_BITMAP,
    };
    let bitmap = unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Ok(None);
        }
        let handle = GetClipboardData(CF_BITMAP.into()) as HBITMAP;
        let result = if handle.is_null() {
            Ok(None)
        } else {
            read_clipboard_bitmap(handle).map(Some)
        };
        CloseClipboard();
        result?
    };
    let Some((width, height, mut pixels)) = bitmap else {
        return Ok(None);
    };
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .map_err(std::io::Error::other)?;
    Ok(Some(png))
}

fn read_clipboard_bitmap(handle: HBITMAP) -> std::io::Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut bitmap: BITMAP = zeroed();
        if GetObjectW(
            handle as _,
            size_of::<BITMAP>() as i32,
            (&mut bitmap as *mut BITMAP).cast(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > 40_000_000 {
            return Err(std::io::Error::other("剪贴板图片的尺寸不受支持。"));
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let lines = GetDIBits(
            dc,
            handle,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        if lines != height {
            return Err(std::io::Error::other("无法读取剪贴板图片。"));
        }
        Ok((width as u32, height as u32, pixels))
    }
}

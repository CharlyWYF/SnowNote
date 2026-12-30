use super::WindowRef;
use objc2_app_kit::{NSPasteboard, NSWorkspace};
use objc2_foundation::{NSData, NSString, NSURL, ns_string};
use std::{
    io,
    path::{Path, PathBuf},
};

pub fn clipboard_has_image() -> bool {
    let pb = NSPasteboard::generalPasteboard();
    pb.types().is_some_and(|ts| {
        ts.iter().any(|t| {
            matches!(
                t.to_string().as_str(),
                "public.png" | "public.jpeg" | "public.tiff"
            )
        })
    })
}

pub fn clipboard_image_files() -> Vec<PathBuf> {
    NSPasteboard::generalPasteboard()
        .stringForType(ns_string!("public.file-url"))
        .and_then(|s| NSURL::URLWithString(&s))
        .filter(|u| u.isFileURL())
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string()))
        .filter(|p| crate::attachments::is_image_file(p))
        .into_iter()
        .collect()
}

pub fn clipboard_bitmap() -> io::Result<Option<Vec<u8>>> {
    let pb = NSPasteboard::generalPasteboard();
    Ok([ns_string!("public.png"), ns_string!("public.jpeg")]
        .into_iter()
        .find_map(|t| pb.dataForType(t))
        .map(|data| data.to_vec()))
}

pub fn copy_image_to_clipboard(_: WindowRef, path: &Path) -> io::Result<()> {
    let img = image::open(path).map_err(io::Error::other)?;
    let mut png = io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(io::Error::other)?;
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    if pb.setData_forType(
        Some(&NSData::with_bytes(png.get_ref())),
        ns_string!("public.png"),
    ) {
        Ok(())
    } else {
        Err(io::Error::other("无法写入剪贴板"))
    }
}

pub fn open_image(path: &Path) -> io::Result<()> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    if NSWorkspace::sharedWorkspace().openURL(&url) {
        Ok(())
    } else {
        Err(io::Error::other("无法打开图片"))
    }
}

pub(crate) fn reveal_in_file_manager(path: &Path, select_file: bool) -> io::Result<()> {
    let workspace = NSWorkspace::sharedWorkspace();
    let location = NSString::from_str(&path.to_string_lossy());
    let opened = if select_file {
        workspace.selectFile_inFileViewerRootedAtPath(Some(&location), ns_string!(""))
    } else {
        workspace.openURL(&NSURL::fileURLWithPath(&location))
    };
    if opened {
        Ok(())
    } else {
        Err(io::Error::other("Finder 无法打开此位置"))
    }
}

// macOS commonly supplies screenshots as TIFF, which SnowNote stores as PNG.
pub fn clipboard_tiff_as_png() -> Option<Vec<u8>> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    let data = NSPasteboard::generalPasteboard().dataForType(ns_string!("public.tiff"))?;
    let rep = NSBitmapImageRep::imageRepWithData(&data)?;
    // An empty property dictionary requests default PNG encoding.
    unsafe {
        rep.representationUsingType_properties(
            NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    }
    .map(|v| v.to_vec())
}

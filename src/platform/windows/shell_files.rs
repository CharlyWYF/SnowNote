use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, WAIT_OBJECT_0},
    Storage::FileSystem::SYNCHRONIZE,
    System::{
        DataExchange::COPYDATASTRUCT,
        Registry::{
            HKEY_CURRENT_USER, REG_NONE, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
        },
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            WaitForSingleObject,
        },
    },
    UI::{
        Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
        WindowsAndMessaging::{
            AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
            SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA, WM_ENDSESSION,
        },
    },
};

const OPEN_TXT: usize = 0x534e5458;
const MAX_PATH_UNITS: usize = 32_767;

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn is_txt(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
}

pub fn close_for_upgrade(target: &Path) -> io::Result<()> {
    let target = match target.canonicalize() {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    unsafe {
        let tray = FindWindowW(wide("STATIC").as_ptr(), wide("SnowNote.Tray").as_ptr());
        if tray.is_null() {
            return Ok(());
        }
        let mut pid = 0;
        GetWindowThreadProcessId(tray, &mut pid);
        if pid == 0 {
            return Ok(());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let mut image = vec![0; MAX_PATH_UNITS];
            let mut length = image.len() as u32;
            if QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut length) == 0 {
                return Err(io::Error::last_os_error());
            }
            let image = PathBuf::from(OsString::from_wide(&image[..length as usize]));
            if image.canonicalize()? != target {
                return Ok(());
            }
            // Use SnowNote's normal quit path so pending edits are saved.
            if PostMessageW(tray, WM_ENDSESSION, 1, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            if WaitForSingleObject(process, 12_000) != WAIT_OBJECT_0 {
                return Err(io::Error::other(
                    "SnowNote did not finish saving and exiting",
                ));
            }
            Ok(())
        })();
        CloseHandle(process);
        result
    }
}

pub fn register() -> io::Result<()> {
    let exe = env::current_exe()?;
    let name = exe
        .file_name()
        .ok_or_else(|| io::Error::other("找不到 SnowNote 程序文件名"))?;
    let mut command = OsString::from("\"");
    command.push(&exe);
    command.push("\" \"%1\"");
    let command = wide(command);
    let mut application = OsString::from(r"Software\Classes\Applications\");
    application.push(name);
    let mut open = application.clone();
    open.push(r"\shell\open\command");
    let mut types = application.clone();
    types.push(r"\SupportedTypes");
    let mut changed = false;
    changed |= write_value(&application, "FriendlyAppName", REG_SZ, &wide("SnowNote"))?;
    changed |= write_value(&open, "", REG_SZ, &command)?;
    changed |= write_value(&types, ".txt", REG_SZ, &[0])?;
    changed |= write_value(
        r"Software\Classes\SnowNote.Text",
        "",
        REG_SZ,
        &wide("SnowNote 文本便签"),
    )?;
    changed |= write_value(
        r"Software\Classes\SnowNote.Text\shell\open\command",
        "",
        REG_SZ,
        &command,
    )?;
    changed |= write_value(
        r"Software\Classes\.txt\OpenWithProgids",
        "SnowNote.Text",
        REG_NONE,
        &[],
    )?;
    if changed {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null());
        }
    }
    Ok(())
}

fn write_value(key: impl AsRef<OsStr>, name: &str, kind: u32, value: &[u16]) -> io::Result<bool> {
    let key = wide(key);
    let name = wide(name);
    let bytes = std::mem::size_of_val(value) as u32;
    if kind == REG_SZ {
        let mut existing = vec![0u16; value.len()];
        let mut existing_bytes = bytes;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                existing.as_mut_ptr().cast(),
                &mut existing_bytes,
            )
        };
        if result == ERROR_SUCCESS && existing_bytes == bytes && existing == value {
            return Ok(false);
        }
    }
    if kind == REG_NONE {
        let mut size = 0;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                0,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        if result == ERROR_SUCCESS && size == 0 {
            return Ok(false);
        }
    }
    let data = if value.is_empty() {
        null()
    } else {
        value.as_ptr().cast()
    };
    let result = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            kind,
            data,
            bytes,
        )
    };
    if result == ERROR_SUCCESS {
        Ok(true)
    } else {
        Err(io::Error::from_raw_os_error(result as i32))
    }
}

pub fn forward(paths: &[PathBuf]) -> bool {
    let class = wide("STATIC");
    let title = wide("SnowNote.Tray");
    // The first process can hold the mutex before its tray window is ready.
    for _ in 0..30 {
        let tray = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
        if !tray.is_null() {
            let mut process = 0;
            unsafe {
                GetWindowThreadProcessId(tray, &mut process);
                if process != 0 {
                    AllowSetForegroundWindow(process);
                }
            }
            return paths.iter().all(|path| {
                let mut encoded: Vec<u16> = path.as_os_str().encode_wide().collect();
                if encoded.is_empty() || encoded.len() > MAX_PATH_UNITS {
                    return false;
                }
                let packet = COPYDATASTRUCT {
                    dwData: OPEN_TXT,
                    cbData: std::mem::size_of_val(encoded.as_slice()) as u32,
                    lpData: encoded.as_mut_ptr().cast(),
                };
                let mut accepted = 0;
                let sent = unsafe {
                    SendMessageTimeoutW(
                        tray,
                        WM_COPYDATA,
                        0,
                        (&packet as *const COPYDATASTRUCT) as isize,
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        2_000,
                        &mut accepted,
                    )
                };
                sent != 0 && accepted != 0
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// The sender's buffer is valid only for the duration of WM_COPYDATA.
pub unsafe fn received(data: isize) -> Option<PathBuf> {
    let packet = unsafe { (data as *const COPYDATASTRUCT).as_ref()? };
    let bytes = packet.cbData as usize;
    if packet.dwData != OPEN_TXT
        || bytes == 0
        || bytes % 2 != 0
        || bytes / 2 > MAX_PATH_UNITS
        || packet.lpData.is_null()
    {
        return None;
    }
    let path = unsafe { std::slice::from_raw_parts(packet.lpData.cast::<u16>(), bytes / 2) };
    if path.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(path));
    (path.is_absolute() && is_txt(&path)).then_some(path)
}

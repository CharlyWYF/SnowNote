use super::*;
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSImage, NSMenuItem};
use objc2_foundation::NSObject;
use std::fs::File;

pub fn testing() -> bool {
    std::env::args_os().len() == 2 && std::env::args_os().nth(1).is_some_and(|s| s == "--smoke")
}

pub struct Session {
    _lock: File,
    _temp: Option<tempfile::TempDir>,
}
impl Session {
    pub fn testing(&self) -> bool {
        self._temp.is_some()
    }
}

pub fn error(message: impl ToString) {
    let message = message.to_string();
    eprintln!("SnowNote: {message}");
    if !testing() {
        rfd::MessageDialog::new()
            .set_title("SnowNote")
            .set_description(message)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

pub fn start() -> Option<(Vec<PathBuf>, Session)> {
    let mut paths = Vec::new();
    let result = (|| -> std::io::Result<_> {
        let temp = if testing() {
            let dir = tempfile::tempdir()?;
            crate::storage::set_smoke_directory(dir.path());
            Some(dir)
        } else {
            for arg in std::env::args_os().skip(1) {
                let path = std::path::absolute(arg)?;
                if !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
                {
                    return Err(std::io::Error::other("仅支持打开 TXT 文件"));
                }
                paths.push(path);
            }
            None
        };
        let home = crate::storage::home();
        std::fs::create_dir_all(&home)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join(".snownote.lock"))?;
        lock.try_lock().map_err(|_| {
            std::io::Error::other("无法锁定数据目录。若 SnowNote 已在运行，请从菜单栏打开便签。")
        })?;
        Ok(Session {
            _lock: lock,
            _temp: temp,
        })
    })();
    match result {
        Ok(session) => Some((paths, session)),
        Err(e) => {
            error(e);
            None
        }
    }
}

actions!(snownote, [NewNote, OpenNote, QuitNotes]);
pub fn configure(cx: &mut App) {
    let mtm = MainThreadMarker::new().unwrap();
    NSApplication::sharedApplication(mtm)
        .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("cmd-o", OpenNote, None),
        KeyBinding::new("cmd-q", QuitNotes, None),
    ]);
    cx.on_action(|_: &NewNote, _| send(Command::New));
    cx.on_action(|_: &OpenNote, _| send(Command::Open));
    cx.on_action(|_: &QuitNotes, _| send(Command::Quit));
    if !testing() {
        watch(cx);
    }
}

// AppKit holds weak action targets. Keep a single target alive with the status item.
define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct SnowNoteMenuTarget;
    impl SnowNoteMenuTarget {
        #[unsafe(method(snowNoteAction:))]
        fn action(&self,sender:&NSMenuItem){
            let cmd=match sender.tag(){
                -1=>Command::New,
                -2=>Command::Open,
                -3=>Command::RevealNotes,
                -4=>Command::Quit,
                0..=9=>Command::Accent(crate::storage::Accent::PALETTE[sender.tag() as usize].0),
                tag if tag>=10=>Command::Show((tag-10) as u64),
                _=>return,
            };
            send(cmd);
        }
    }
);

pub struct TrayRef {
    item: Retained<NSStatusItem>,
    target: Retained<SnowNoteMenuTarget>,
}

pub fn tray(tx: async_channel::Sender<Command>) -> Option<TrayRef> {
    BUS.with_borrow_mut(|bus| *bus = Some(tx));
    let mtm = MainThreadMarker::new()?;
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.);
    let button = item.button(mtm)?;
    let data =
        objc2_foundation::NSData::with_bytes(include_bytes!("../../../assets/status-macos.svg"));
    let icon = NSImage::initWithData(NSImage::alloc(), &data)?;
    icon.setSize(NSSize::new(18., 18.));
    icon.setTemplate(true);
    icon.setAccessibilityDescription(Some(ns_string!("SnowNote")));
    button.setImage(Some(&icon));
    // NSObject's designated initializer has no arguments.
    let target = unsafe { msg_send![SnowNoteMenuTarget::alloc(mtm), init] };
    Some(TrayRef { item, target })
}

pub fn update_menu(tray: &TrayRef, book: &crate::storage::Book) {
    let mtm = MainThreadMarker::new().unwrap();
    let menu = NSMenu::new(mtm);
    let add = |menu: &NSMenu, title: &str, tag: isize| {
        // snowNoteAction: accepts the NSMenuItem sender on the main thread.
        unsafe {
            let entry = menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(sel!(snowNoteAction:)),
                ns_string!(""),
            );
            entry.setTag(tag);
            entry.setTarget(Some(&tray.target));
        }
    };
    add(&menu, "新建便签", -1);
    add(&menu, "打开 TXT…", -2);
    add(&menu, "显示全部便签", -3);
    let colors = NSMenu::new(mtm);
    for (i, (accent, name, _)) in crate::storage::Accent::PALETTE.iter().enumerate() {
        add(
            &colors,
            &format!("{}{}", if book.accent == *accent { "✓ " } else { "" }, name),
            i as isize,
        );
    }
    let color = NSMenuItem::new(mtm);
    color.setTitle(ns_string!("强调色"));
    color.setSubmenu(Some(&colors));
    menu.addItem(&color);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    for n in book.notes.iter().filter(|n| n.visible) {
        let title = if n.title.is_empty() {
            format!("未命名便签 {}", n.id)
        } else {
            n.title.clone()
        };
        if let Some(tag) = isize::try_from(n.id).ok().and_then(|v| v.checked_add(10)) {
            add(&menu, &title, tag);
        }
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add(&menu, "退出 SnowNote", -4);
    tray.item.setMenu(Some(&menu));
}

impl TrayRef {
    pub(crate) fn smoke_new(&self) {
        let menu = self.item.menu(MainThreadMarker::new().unwrap()).unwrap();
        assert!(self.item.isVisible());
        menu.performActionForItemAtIndex(0);
    }
}

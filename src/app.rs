#[cfg(target_os = "macos")]
mod smoke;
#[cfg(windows)]
use crate::tray_menu::{self, TrayMenu};
use crate::{attachments, icons, platform, storage, theme, view};
use gpui::*;
use gpui_component::{Root, Theme, ThemeMode};
#[cfg(windows)]
use platform::shell_files;
use platform::{error, send};
use std::{collections::HashMap, time::Duration};
use storage::{Accent, Book, Format, PaperColor};
use view::Panel;

pub(crate) const APP_NAME: &str = "SnowNote";

#[derive(Clone)]
pub(crate) enum Command {
    New,
    Open,
    OpenPath(std::path::PathBuf),
    PickImages(u64),
    PickedImages(u64, Vec<std::path::PathBuf>),
    OpenImage(std::path::PathBuf),
    SaveImage(std::path::PathBuf),
    SavedImage,
    Focus(u64),
    Show(u64),
    Restore(u64),
    Close(u64),
    Quit,
    SaveAs(u64),
    RevealFileLocation(u64),
    Picked(Option<u64>, Option<std::path::PathBuf>),
    Hover(u64),
    Changed(u64),
    PointerEntered(u64),
    PointerLeft(u64),
    #[cfg(windows)]
    Blur(u64),
    #[cfg(windows)]
    TrayMenu(i32, i32),
    RevealNotes,
    RevealFinished,
    Dragged(u64, [i32; 4]),
    Resized(u64, [i32; 4]),
    Layout(u64),
    Accent(Accent),
    Menu,
}
struct Live {
    window: WindowHandle<Root>,
    view: Entity<Panel>,
}
struct AppState {
    picking: bool,
    book: Book,
    live: HashMap<u64, Live>,
    tray: platform::TrayRef,
    #[cfg(windows)]
    tray_menu: Option<WindowHandle<tray_menu::TrayMenu>>,
    reveal: Option<Task<()>>,
}

impl AppState {
    fn open_note(&mut self, path: Option<std::path::PathBuf>, from_shell: bool, cx: &mut App) {
        if let Some(path) = &path
            && let Err(e) = Format::read(path)
        {
            error(format!("{}\n{e}", path.display()));
            return;
        }
        match self.book.create(path) {
            Ok(id) => {
                let already_open = self.live.contains_key(&id);
                self.show(id, from_shell, cx);
                if from_shell
                    && !already_open
                    && let Some(live) = self.live.get(&id)
                {
                    live.view
                        .update(cx, |panel, _| panel.focus_after_layout = true);
                }
            }
            Err(e) => error(e),
        }
    }

    #[cfg(windows)]
    fn open_tray_menu(&mut self, x: i32, y: i32, cx: &mut App) {
        if let Some(previous) = self.tray_menu.take() {
            let _ = previous.update(cx, |_, window, _| window.remove_window());
        }
        let notes = self
            .book
            .notes
            .iter()
            .filter(|note| self.live.contains_key(&note.id))
            .map(|note| {
                (
                    note.id,
                    if note.title.is_empty() {
                        format!("未命名便签 {}", note.id)
                    } else {
                        note.title.clone()
                    },
                )
            })
            .collect();
        let accent = self.book.accent;
        let [left, top, width, height] =
            platform::tray_menu_bounds(x, y, TrayMenu::WIDTH, TrayMenu::MAIN_HEIGHT);
        let display_id = cx
            .displays()
            .get(platform::monitor_index(x, y))
            .map(|d| d.id());
        // Show at creation so GPUI applies the bounds immediately and does not
        // keep an `initial_placement` that could later recenter the popup.
        match cx.open_window(
            WindowOptions {
                kind: WindowKind::PopUp,
                window_background: WindowBackgroundAppearance::Transparent,
                titlebar: None,
                show: true,
                focus: false,
                display_id,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_min_size: Some(size(px(1.), px(1.))),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(left), px(top)),
                    size: size(px(width), px(height)),
                })),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| TrayMenu::new(notes, accent, window, cx)),
        ) {
            Ok(menu) => {
                self.tray_menu = Some(menu);
                cx.spawn(async move |cx| {
                    let Ok(Ok((window_ref, submenu_height))) = cx.update(|cx| {
                        menu.update(cx, |menu, window, _| {
                            menu.focus(window);
                            (platform::window_ref(window), menu.max_submenu_height())
                        })
                    }) else {
                        return;
                    };
                    if let Some(columns) = platform::show_tray_menu(
                        window_ref,
                        x,
                        y,
                        TrayMenu::WIDTH,
                        TrayMenu::MAIN_HEIGHT,
                        submenu_height,
                    ) {
                        let _ = cx.update(|cx| {
                            menu.update(cx, |menu, _, cx| menu.set_columns(columns, cx))
                        });
                    }
                })
                .detach();
            }
            Err(err) => error(err),
        }
    }

    fn persist(&self) {
        #[cfg(target_os = "macos")]
        platform::update_menu(&self.tray, &self.book);
        if let Err(e) = self.book.save() {
            error(e)
        }
    }
    fn show(&mut self, id: u64, restoring: bool, cx: &mut App) {
        if let Some(l) = self.live.get(&id) {
            #[cfg(target_os = "macos")]
            cx.activate(true);
            let _ = l.window.update(cx, |_, w, cx| {
                l.view.update(cx, |v, cx| {
                    v.unfold(false, cx);
                    cx.notify()
                });
                w.activate_window();
            });
            return;
        }
        let Some(n) = self.book.notes.iter_mut().find(|n| n.id == id) else {
            return;
        };
        let content = if n.pending_file {
            Ok((Format::default(), String::new()))
        } else {
            Format::read(&n.path)
        };
        let (fmt, text) = match content {
            Ok(x) => x,
            Err(e) => {
                error(format!("{}\n{e}", n.path.display()));
                return;
            }
        };
        n.visible = true;
        n.title = view::title(&text);
        let note = n.clone();
        let mut entity = None;
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(view::DEFAULT_NOTE_SIDE), px(view::DEFAULT_NOTE_SIDE)),
                cx,
            ))),
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            focus: false,
            show: false,
            #[cfg(target_os = "macos")]
            is_movable: false,
            #[cfg(target_os = "macos")]
            is_resizable: false,
            window_min_size: Some(size(px(1.), px(1.))),
            ..Default::default()
        };
        let result = cx.open_window(opts, |w, cx| {
            let panel = cx.new(|cx| Panel::new(note, text, fmt, restoring, w, cx));
            #[cfg(target_os = "macos")]
            w.observe(&panel, cx, |_, window, _| {
                window.refresh();
                platform::redraw(window);
            })
            .detach();
            entity = Some(panel.clone());
            cx.new(|cx| Root::new(panel, w, cx))
        });
        match result {
            Ok(window) => {
                self.live.insert(
                    id,
                    Live {
                        window,
                        view: entity.unwrap(),
                    },
                );
                send(Command::Layout(id));
                #[cfg(target_os = "macos")]
                if !restoring && !platform::testing() {
                    send(Command::Focus(id));
                }
            }
            Err(e) => {
                n.visible = false;
                error(e)
            }
        }
    }
    fn sync(&mut self, id: u64, cx: &mut App) {
        if let Some(l) = self.live.get(&id) {
            let n = l.view.read(cx).note.clone();
            if let Some(dst) = self.book.notes.iter_mut().find(|x| x.id == id) {
                *dst = n
            }
        }
    }
    fn close(&mut self, id: u64, quit: bool, cx: &mut App) -> bool {
        if let Some(l) = self.live.get(&id) {
            if !l.view.update(cx, |v, cx| {
                v.commit_rename(true, cx);
                v.flush(cx)
            }) {
                return false;
            }
            let pending_file = l.view.read(cx).note.pending_file;
            self.sync(id, cx);
            if !quit {
                if pending_file {
                    self.book.notes.retain(|note| note.id != id);
                } else if let Some(n) = self.book.notes.iter_mut().find(|x| x.id == id) {
                    n.visible = false
                }
            }
            let l = self.live.remove(&id).unwrap();
            #[cfg(target_os = "macos")]
            platform::unbind(l.view.read(cx).win);
            let _ = l.window.update(cx, |_, w, _| w.remove_window());
        }
        true
    }
    fn handle(&mut self, c: Command, cx: &mut App) {
        match c {
            Command::RevealFileLocation(id) => {
                let Some(live) = self.live.get(&id) else {
                    return;
                };
                let Some((path, pending_file)) = live.view.update(cx, |panel, cx| {
                    panel
                        .flush(cx)
                        .then(|| (panel.note.path.clone(), panel.note.pending_file))
                }) else {
                    return;
                };
                self.sync(id, cx);
                cx.spawn(async move |_| {
                    if let Err(err) = platform::reveal_file_location(&path, pending_file) {
                        error(format!("无法打开便签文件位置。\n{err}"));
                    }
                })
                .detach();
            }
            Command::OpenImage(path) => {
                cx.spawn(async move |_| {
                    if let Err(err) = platform::open_image(&path) {
                        error(err);
                    }
                })
                .detach();
                return;
            }
            Command::SaveImage(path) => {
                if self.picking {
                    return;
                }
                self.picking = true;
                cx.spawn(async move |_| {
                    let filename = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("图片");
                    let mut dialog = rfd::AsyncFileDialog::new().set_file_name(filename);
                    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
                        dialog = dialog.add_filter("图片", &[ext]);
                    }
                    if let Some(destination) = dialog.save_file().await {
                        let result = std::fs::read(&path)
                            .and_then(|bytes| storage::write(destination.path(), &bytes));
                        if let Err(err) = result {
                            error(format!("无法另存图片。\n{err}"));
                        }
                    }
                    send(Command::SavedImage);
                })
                .detach();
                return;
            }
            Command::SavedImage => {
                self.picking = false;
                return;
            }
            Command::PickImages(id) => {
                if self.picking {
                    return;
                }
                self.picking = true;
                cx.spawn(async move |_| {
                    let files = rfd::AsyncFileDialog::new()
                        .add_filter("图片", &attachments::IMAGE_EXTENSIONS)
                        .pick_files()
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|file| file.path().to_owned())
                        .collect();
                    send(Command::PickedImages(id, files));
                })
                .detach();
                return;
            }
            Command::PickedImages(id, files) => {
                self.picking = false;
                if !files.is_empty()
                    && let Some(live) = self.live.get(&id)
                {
                    let _ = live.window.update(cx, |_, window, cx| {
                        live.view.update(cx, |panel, cx| {
                            panel.insert_images(
                                files
                                    .into_iter()
                                    .map(attachments::ImageInput::File)
                                    .collect(),
                                window,
                                cx,
                            );
                        });
                        window.activate_window();
                    });
                }
                return;
            }
            Command::Open | Command::SaveAs(_) => {
                if self.picking {
                    return;
                }
                self.picking = true;
                let target = if let Command::SaveAs(id) = c {
                    Some(id)
                } else {
                    None
                };
                // A synchronous shell dialog pumps messages while GPUI still holds
                // the App update borrow. Let rfd run its own STA instead.
                cx.spawn(async move |_| {
                    let dialog = rfd::AsyncFileDialog::new().add_filter("文本", &["txt"]);
                    let file = if target.is_some() {
                        dialog.set_file_name("便签.txt").save_file().await
                    } else {
                        dialog.set_directory(storage::home()).pick_file().await
                    };
                    send(Command::Picked(target, file.map(|f| f.path().to_owned())));
                })
                .detach();
                return;
            }
            Command::Picked(_, None) => {
                self.picking = false;
                return;
            }
            Command::New => self.open_note(None, false, cx),
            Command::Picked(None, Some(path)) => {
                self.picking = false;
                self.open_note(Some(path), false, cx);
            }
            Command::OpenPath(path) => self.open_note(Some(path), true, cx),
            Command::Focus(id) => {
                #[cfg(target_os = "macos")]
                cx.activate(true);
                if let Some(live) = self.live.get(&id) {
                    let _ = live
                        .window
                        .update(cx, |_, window, _| window.activate_window());
                }
                return;
            }
            Command::Show(id) => self.show(id, false, cx),
            Command::Restore(id) => self.show(id, true, cx),
            Command::Close(id) => {
                self.close(id, false, cx);
            }
            Command::Quit => {
                let ids: Vec<_> = self.live.keys().copied().collect();
                for &id in &ids {
                    if !self.live[&id].view.update(cx, |v, cx| {
                        v.commit_rename(true, cx);
                        v.flush(cx)
                    }) {
                        return;
                    }
                    self.sync(id, cx)
                }
                if let Err(e) = self.book.save() {
                    error(e);
                    return;
                }
                #[cfg(target_os = "macos")]
                if platform::testing() {
                    smoke::verify_quit();
                }
                for id in ids {
                    self.close(id, true, cx);
                }
                #[cfg(windows)]
                platform::shutdown(self.tray);
                cx.quit();
                return;
            }
            Command::Picked(Some(id), Some(path)) => {
                self.picking = false;
                let Some(l) = self.live.get(&id) else { return };
                let open_conflict = self.book.notes.iter().any(|n| {
                    n.id != id
                        && !n.pending_file
                        && self.live.contains_key(&n.id)
                        && storage::same_file(&n.path, &path)
                });
                if open_conflict {
                    error("该文件正在另一张便签中打开，请先关闭那张便签再另存");
                    return;
                }
                // A closed note may still point at this path from an earlier
                // save. The user chose to overwrite that file with this note,
                // so retire the stale association once the save has actually
                // succeeded. Never mutate the index first: a failed Save As
                // must leave the old associations intact.
                let retired: Vec<u64> = self
                    .book
                    .notes
                    .iter()
                    .filter(|n| {
                        n.id != id
                            && !n.pending_file
                            && !self.live.contains_key(&n.id)
                            && storage::same_file(&n.path, &path)
                    })
                    .map(|n| n.id)
                    .collect();
                let saved = l.view.update(cx, |v, cx| v.export_to(path, cx));
                if let Err(e) = saved {
                    error(format!("另存为失败。\n{e}"));
                    return;
                }
                self.sync(id, cx);
                self.book
                    .notes
                    .retain(|n| n.id == id || !retired.contains(&n.id));
            }
            Command::Menu => (),
            #[cfg(windows)]
            Command::TrayMenu(x, y) => {
                self.open_tray_menu(x, y, cx);
                return;
            }
            Command::RevealNotes => {
                #[cfg(windows)]
                if let Some(menu) = self.tray_menu.take() {
                    let _ = menu.update(cx, |_, window, _| window.remove_window());
                }
                for live in self.live.values() {
                    live.view.update(cx, |panel, cx| {
                        platform::set_tray_reveal(panel.win, true, false);
                        if panel.folded {
                            panel.unfold(false, cx);
                        }
                    });
                }
                if let Some((_, live)) = self.live.iter().max_by_key(|(id, _)| *id) {
                    let _ = live
                        .window
                        .update(cx, |_, window, _| window.activate_window());
                    self.reveal = Some(cx.spawn(async move |_| {
                        Timer::after(Duration::from_secs(4)).await;
                        send(Command::RevealFinished);
                    }));
                }
                return;
            }
            Command::RevealFinished => {
                self.reveal = None;
                for live in self.live.values() {
                    live.view.update(cx, |panel, cx| {
                        if panel.note.edge != 0 && platform::pointer_is_outside(panel.win) {
                            panel.fold(cx);
                        }
                        platform::set_tray_reveal(panel.win, false, panel.note.pin || panel.folded);
                    });
                }
                return;
            }
            Command::Accent(color) => {
                self.book.accent = color;
                cx.set_global(color);
                let paper = self
                    .live
                    .values()
                    .next()
                    .map(|live| live.view.read(cx).note.paper)
                    .unwrap_or_else(|| {
                        if Theme::global(cx).is_dark() {
                            PaperColor::Charcoal
                        } else {
                            PaperColor::White
                        }
                    });
                theme::sync(paper, cx);
                for live in self.live.values() {
                    live.view.update(cx, |panel, cx| panel.refresh_theme(cx));
                }
                cx.refresh_windows();
            }
            Command::Hover(id) => {
                if let Some(l) = self.live.get(&id) {
                    l.view.update(cx, |v, cx| {
                        if v.folded {
                            v.unfold(true, cx)
                        }
                    });
                }
                return;
            }
            Command::PointerEntered(id) => {
                if let Some(l) = self.live.get(&id) {
                    l.view.update(cx, |v, cx| {
                        if !v.folded && !platform::pointer_is_outside(v.win) {
                            v.fade_to(true, cx);
                        }
                    });
                }
                return;
            }
            Command::PointerLeft(id) => {
                if let Some(l) = self.live.get(&id) {
                    l.view.update(cx, |v, cx| {
                        if !v.folded && platform::pointer_is_outside(v.win) {
                            v.fade_to(false, cx);
                            if self.reveal.is_none()
                                && snownote::docking::Edge::from_saved(v.note.edge).is_some_and(
                                    |edge| platform::pointer_is_outside_dock(v.win, edge),
                                )
                            {
                                v.fold(cx);
                            }
                        }
                    });
                }
                return;
            }
            #[cfg(windows)]
            Command::Blur(id) => {
                if let Some(l) = self.live.get(&id) {
                    let _ = l.window.update(cx, |_, window, cx| {
                        l.view.update(cx, |v, cx| v.blur(window, cx));
                    });
                }
                return;
            }
            Command::Changed(id) => self.sync(id, cx),
            Command::Dragged(id, bounds) => {
                let Some(l) = self.live.get(&id) else { return };
                l.view.update(cx, |v, cx| {
                    if v.folded {
                        return;
                    }
                    platform::snap_after_drag(&mut v.note, bounds);
                    if v.note.edge != 0 {
                        v.fold(cx);
                    } else {
                        v.layout(cx);
                    }
                });
                self.sync(id, cx);
            }
            Command::Resized(id, bounds) => {
                let Some(l) = self.live.get(&id) else { return };
                l.view.update(cx, |v, cx| {
                    if !v.folded {
                        v.note.rect = Some(bounds);
                        if self.reveal.is_none()
                            && snownote::docking::Edge::from_saved(v.note.edge)
                                .is_some_and(|edge| platform::pointer_is_outside_dock(v.win, edge))
                        {
                            v.fold(cx);
                        } else {
                            v.layout(cx);
                        }
                    }
                });
                self.sync(id, cx);
            }
            Command::Layout(id) => {
                let Some(l) = self.live.get(&id) else { return };
                l.view.update(cx, |v, cx| v.layout(cx));
                self.sync(id, cx);
            }
        }
        self.persist()
    }
}
// GPUI on Windows quits when its last HWND is destroyed. Keep a tiny host
// without any note data so all editor windows can be released.
#[cfg(windows)]
struct TrayHost;
#[cfg(windows)]
impl Render for TrayHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
#[cfg(windows)]
fn windows_paths() -> Option<Vec<std::path::PathBuf>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--register-txt" {
        if shell_files::register().is_err() {
            std::process::exit(1);
        }
        return None;
    }
    if args.len() == 2 && args[0] == "--close-for-upgrade" {
        if shell_files::close_for_upgrade(std::path::Path::new(&args[1])).is_err() {
            std::process::exit(1);
        }
        return None;
    }
    let paths = match args
        .into_iter()
        .map(std::path::absolute)
        .collect::<std::io::Result<Vec<_>>>()
    {
        Ok(paths) => paths,
        Err(e) => {
            error(e);
            return None;
        }
    };
    if let Some(path) = paths.iter().find(|path| !shell_files::is_txt(path)) {
        error(format!(
            "只能通过打开方式打开 TXT 文件。\n{}",
            path.display()
        ));
        return None;
    }
    match platform::single_instance() {
        Ok(true) => {}
        Ok(false) => {
            if paths.is_empty() {
                error("SnowNote 已在运行，请从系统托盘打开便签。");
            } else if !shell_files::forward(&paths) {
                error("无法把 TXT 文件交给正在运行的 SnowNote。");
            }
            return None;
        }
        Err(e) => {
            error(format!("无法创建会话锁。\n{e}"));
            return None;
        }
    }
    if let Err(e) = shell_files::register() {
        error(format!("无法注册 TXT 打开方式。\n{e}"));
    }
    Some(paths)
}

pub(crate) fn run() {
    #[cfg(windows)]
    let Some(paths) = windows_paths() else {
        return;
    };
    #[cfg(target_os = "macos")]
    let Some((paths, session)) = platform::start() else {
        return;
    };
    Application::new()
        .with_assets(icons::ToolbarIcons)
        .run(move |cx| {
            gpui_component::init(cx);
            #[cfg(target_os = "macos")]
            platform::configure(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::global_mut(cx).background = transparent_black();
            Theme::global_mut(cx).foreground = rgb(PaperColor::FOREGROUND).into();
            Theme::global_mut(cx).muted_foreground = rgb(PaperColor::MUTED_FOREGROUND).into();
            #[cfg(windows)]
            if let Err(e) = cx.open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    kind: WindowKind::PopUp,
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(2.), px(2.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TrayHost),
            ) {
                error(e);
                cx.quit();
                return;
            }
            let book = match Book::load() {
                Ok(b) => b,
                Err(e) => {
                    error(e);
                    cx.quit();
                    return;
                }
            };
            cx.set_global(book.accent);
            theme::sync(PaperColor::Charcoal, cx);
            let (tx, rx) = async_channel::unbounded();
            let Some(tray) = platform::tray(tx) else {
                error("系统托盘初始化失败");
                cx.quit();
                return;
            };
            let state = AppState {
                picking: false,
                book,
                live: HashMap::new(),
                tray,
                #[cfg(windows)]
                tray_menu: None,
                reveal: None,
            };
            if paths.is_empty() && !state.book.notes.iter().any(|note| note.visible) {
                send(Command::New)
            } else {
                for n in &state.book.notes {
                    if n.visible {
                        send(Command::Restore(n.id))
                    }
                }
            }
            for path in paths {
                send(Command::OpenPath(path));
            }
            send(Command::Menu);
            #[cfg(target_os = "macos")]
            let state = {
                let shared = std::rc::Rc::new(std::cell::RefCell::new(state));
                if session.testing() {
                    smoke::run(shared.clone(), cx);
                }
                let quit = shared.clone();
                cx.on_app_quit(move |cx| {
                    if let Ok(mut state) = quit.try_borrow_mut() {
                        for id in state.live.keys().copied().collect::<Vec<_>>() {
                            state.live[&id].view.update(cx, |v, cx| {
                                v.commit_rename(true, cx);
                                v.flush(cx);
                            });
                            state.sync(id, cx);
                        }
                        state.persist();
                    }
                    async {}
                })
                .detach();
                shared
            };
            #[cfg(windows)]
            let mut state = state;
            cx.spawn(async move |cx| {
                #[cfg(target_os = "macos")]
                let _session = session;
                while let Ok(c) = rx.recv().await {
                    if cx
                        .update(|cx| {
                            #[cfg(target_os = "macos")]
                            let mut state = state.borrow_mut();
                            state.handle(c, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        })
}

//! Real GPUI windows, real autosave timer, isolated data directory.
use super::*;
use std::{cell::RefCell, rc::Rc};

const FIRST: &str = "# 雪花 ❄️\n\n**Markdown**\n- [ ] 测试";
const SECOND: &str = "第二张便签\n独立内容";

pub(super) fn run(state: Rc<RefCell<AppState>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        Timer::after(Duration::from_millis(450)).await;
        state.borrow().tray.smoke_new();
        Timer::after(Duration::from_millis(400)).await;
        cx.update(|cx| {
            let state = state.borrow();
            assert_eq!(state.live.len(), 2);
            for (id, text) in [(1, FIRST), (2, SECOND)] {
                let live = &state.live[&id];
                live.window
                    .update(cx, |_, w, cx| {
                        platform::check_input_route(w);
                        live.view
                            .update(cx, |panel, cx| panel.smoke_edit(text, w, cx));
                    })
                    .unwrap();
            }
        })
        .unwrap();
        Timer::after(Duration::from_millis(1000)).await;
        let saved = Book::load().unwrap();
        assert_eq!(saved.notes.len(), 2);
        for (n, text) in saved.notes.iter().zip([FIRST, SECOND]) {
            assert!(n.visible && !n.pending_file);
            assert!(n.path.starts_with(storage::home()));
            assert_eq!(std::fs::read_to_string(&n.path).unwrap(), text);
        }
        println!("Two GPUI editors autosaved distinct UTF-8 files");
        cx.update(|cx| {
            let state = state.borrow();
            for live in state.live.values() {
                live.window
                    .update(cx, |_, w, cx| {
                        live.view.update(cx, |panel, cx| panel.blur(w, cx))
                    })
                    .unwrap();
            }
        })
        .unwrap();
        Timer::after(Duration::from_millis(450)).await;
        cx.update(|cx| {
            let state = state.borrow();
            assert!(state.live[&1].view.read(cx).smoke_preview(FIRST, cx));
            assert!(state.live[&2].view.read(cx).smoke_preview(SECOND, cx));
        })
        .unwrap();
        println!("Markdown previews rendered after blur");
        send(Command::Close(2));
        Timer::after(Duration::from_millis(250)).await;
        assert!(!Book::load().unwrap().notes[1].visible);
        send(Command::Restore(2));
        Timer::after(Duration::from_millis(350)).await;
        cx.update(|cx| {
            assert!(
                state.borrow().live[&2]
                    .view
                    .read(cx)
                    .smoke_preview(SECOND, cx)
            );
        })
        .unwrap();
        println!("Closed and restored second note");
        for edge in [-1, 1, 2] {
            for folded in [true, false] {
                cx.update(|cx| {
                    state.borrow().live[&1].view.update(cx, |p, cx| {
                        p.note.edge = edge;
                        if folded {
                            p.fold(cx)
                        } else {
                            p.unfold(false, cx)
                        }
                    });
                })
                .unwrap();
                // Sample the native window, not just the destination rectangle.
                Timer::after(Duration::from_millis(65)).await;
                let mid = cx
                    .update(|cx| {
                        let state = state.borrow();
                        let p = state.live[&1].view.read(cx);
                        let [_, _, width, height] = platform::rect(p.win);
                        if edge == 2 { height } else { width }
                    })
                    .unwrap();
                if platform::animations_enabled() {
                    assert!((17..350).contains(&mid), "no intermediate frame: {mid}");
                } else {
                    assert_eq!(mid, if folded { 16 } else { 350 });
                }
                println!("edge={edge} folded={folded} intermediate extent={mid}");
                Timer::after(Duration::from_millis(395)).await;
                cx.update(|cx| {
                    let state = state.borrow();
                    let live = &state.live[&1];
                    live.window
                        .update(cx, |_, w, cx| {
                            let p = live.view.read(cx);
                            let [_, _, width, height] = platform::rect(p.win);
                            assert_eq!(
                                w.viewport_size(),
                                size(px(width as f32), px(height as f32))
                            );
                            assert_eq!(p.folded, folded);
                            if !folded {
                                platform::check_input_route(w);
                            }
                            assert_eq!(
                                (width, height),
                                match (edge, folded) {
                                    (_, false) => (350, 350),
                                    (2, true) => (168, 16),
                                    _ => (16, 144),
                                }
                            );
                        })
                        .unwrap();
                })
                .unwrap();
            }
        }
        println!("All three edges matched GPUI viewport sizes");
        let export = storage::home().join("export/副本.txt");
        std::fs::create_dir(export.parent().unwrap()).unwrap();
        let image = storage::home().join("图片.png");
        image::RgbaImage::new(4, 4).save(&image).unwrap();
        send(Command::PickedImages(2, vec![image]));
        Timer::after(Duration::from_millis(200)).await;
        send(Command::Picked(Some(2), Some(export.clone())));
        Timer::after(Duration::from_millis(300)).await;
        let text = std::fs::read_to_string(&export).unwrap();
        assert!(text.contains(SECOND) && text.contains("![图片]"));
        let relative = text.split_once("](").unwrap().1.split(')').next().unwrap();
        assert!(export.parent().unwrap().join(relative).is_file());
        assert_eq!(
            std::fs::read_to_string(&saved.notes[1].path).unwrap(),
            SECOND
        );
        println!("Attachment insertion and export preserved the original file");
        cx.update(|cx| {
            let state = state.borrow();
            let live = &state.live[&1];
            live.window
                .update(cx, |_, w, cx| {
                    live.view
                        .update(cx, |p, cx| p.smoke_edit("退出前保存", w, cx))
                })
                .unwrap();
        })
        .unwrap();
        Timer::after(Duration::from_millis(60)).await;
        send(Command::Close(1));
        Timer::after(Duration::from_millis(200)).await;
        let book = Book::load().unwrap();
        assert!(!book.notes[0].visible);
        assert_eq!(
            std::fs::read_to_string(&book.notes[0].path).unwrap(),
            "退出前保存"
        );
        println!("Close flushed pending changes before the debounce interval");
        cx.update(|cx| {
            let state = state.borrow();
            let live = &state.live[&2];
            live.window
                .update(cx, |_, w, cx| {
                    live.view
                        .update(cx, |p, cx| p.smoke_edit("最终修改", w, cx))
                })
                .unwrap();
        })
        .unwrap();
        Timer::after(Duration::from_millis(60)).await;
        send(Command::Quit);
    })
    .detach();
}

pub(super) fn verify_quit() {
    let book = Book::load().unwrap();
    assert!(book.notes[1].visible);
    assert_eq!(
        std::fs::read_to_string(&book.notes[1].path).unwrap(),
        "最终修改"
    );
    println!("Quit flushed pending edits and retained the open window");
    println!("SMOKE PASS");
}

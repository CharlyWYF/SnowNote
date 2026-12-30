//! Real GPUI windows, real autosave timer, isolated data directory.
use super::*;
use std::{cell::RefCell, rc::Rc};

const FIRST: &str = "# 雪花 ❄️\n\n**Markdown**\n- [ ] 测试";
const SECOND: &str = "第二张便签\n独立内容";
const FIRST_SAVED: &str = "# 雪花 ❄️\n\n**Markdown**\n\n- [ ] 测试\n";
const SECOND_SAVED: &str = "第二张便签\n\n独立内容\n";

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
        for (n, text) in saved.notes.iter().zip([FIRST_SAVED, SECOND_SAVED]) {
            assert!(n.visible && !n.pending_file);
            assert!(n.path.starts_with(storage::home()));
            assert_eq!(std::fs::read_to_string(&n.path).unwrap(), text);
        }
        println!("Two GPUI editors autosaved distinct UTF-8 files");
        let move_pointer = |x, y| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                ..Default::default()
            })
        };
        let click = |x, y| {
            let position = point(px(x), px(y));
            [
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
            ]
        };
        let send_mouse = |cx: &mut AsyncApp, events| {
            let send_events = cx
                .update(|cx| {
                    let state = state.borrow();
                    state.live[&2]
                        .window
                        .update(cx, |_, window, _| {
                            platform::smoke_mouse_events(window, events)
                        })
                        .unwrap()
                })
                .unwrap();
            send_events();
        };
        send_mouse(cx, vec![move_pointer(200., 100.)]);
        Timer::after(Duration::from_millis(120)).await;
        for (step, (events, wait_ms, expected_open)) in [
            (vec![move_pointer(17., 17.)], 200, true),
            (vec![move_pointer(24., 55.)], 220, true),
            (vec![move_pointer(156., 61.)], 160, true),
            (vec![move_pointer(200., 100.)], 220, false),
            (click(17., 17.).into(), 200, true),
            (vec![move_pointer(200., 100.)], 220, true),
            (click(200., 100.).into(), 200, false),
        ]
        .into_iter()
        .enumerate()
        {
            send_mouse(cx, events);
            Timer::after(Duration::from_millis(wait_ms)).await;
            cx.update(|cx| {
                let state = state.borrow();
                let panel = state.live[&2].view.read(cx);
                assert_eq!(
                    panel.smoke_file_menu_open(),
                    expected_open,
                    "file menu smoke step {step}",
                );
                if step == 0 {
                    assert!(panel.smoke_icon_hovered("menu"));
                }
                if step == 2 {
                    assert!(panel.smoke_icon_hovered("location"));
                }
            })
            .unwrap();
        }
        println!("File menu handled hover, click and backdrop dismissal");
        send_mouse(cx, vec![move_pointer(44., 17.)]);
        Timer::after(Duration::from_millis(120)).await;
        cx.update(|cx| {
            assert!(
                state.borrow().live[&2]
                    .view
                    .read(cx)
                    .smoke_icon_hovered("palette")
            );
        })
        .unwrap();
        for (x, y, expected) in [
            (44., 17., PaperColor::Charcoal),
            (77., 54., PaperColor::White),
            (150., 54., PaperColor::Charcoal),
            (81., 90., PaperColor::Slate),
            (110., 190., PaperColor::Slate),
        ] {
            send_mouse(cx, click(x, y).into());
            Timer::after(Duration::from_millis(180)).await;
            cx.update(|cx| {
                let state = state.borrow();
                let panel = state.live[&2].view.read(cx);
                assert!(panel.color_picker_open, "palette closed at {x}, {y}");
                assert_eq!(panel.note.paper, expected, "palette click at {x}, {y}");
                if y == 190. {
                    let opacity = panel.note.opacity_percent();
                    assert!(opacity > storage::Note::MIN_OPACITY_PERCENT && opacity < 100);
                }
            })
            .unwrap();
        }
        send_mouse(cx, click(305., 215.).into());
        Timer::after(Duration::from_millis(180)).await;
        cx.update(|cx| {
            assert!(!state.borrow().live[&2].view.read(cx).color_picker_open);
        })
        .unwrap();
        println!("Palette switched theme and swatch, changed opacity, and closed");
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
            assert_eq!(state.live[&1].view.read(cx).smoke_text(cx), FIRST_SAVED);
            assert_eq!(state.live[&2].view.read(cx).smoke_text(cx), SECOND_SAVED);
        })
        .unwrap();
        println!("WYSIWYG documents survived blur and saved equal normalized text");
        send(Command::Close(2));
        Timer::after(Duration::from_millis(250)).await;
        assert!(!Book::load().unwrap().notes[1].visible);
        send(Command::Restore(2));
        Timer::after(Duration::from_millis(350)).await;
        cx.update(|cx| {
            assert_eq!(
                state.borrow().live[&2].view.read(cx).smoke_text(cx),
                SECOND_SAVED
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
        let typed = "# 标题\n\n- 项目\n\n- 第二项\n\n**加粗**\n";
        cx.update(|cx| {
            let state = state.borrow();
            let live = &state.live[&1];
            live.window
                .update(cx, |_, w, cx| {
                    live.view.update(cx, |panel, cx| {
                        panel.smoke_edit("", w, cx);
                        panel.smoke_type("# 标题", w, cx);
                        panel.smoke_key("enter", false, false, w, cx);
                        panel.smoke_type("- 项目", w, cx);
                        panel.smoke_key("enter", false, false, w, cx);
                        panel.smoke_type("第二项", w, cx);
                        panel.smoke_key("enter", false, false, w, cx);
                        panel.smoke_key("enter", false, false, w, cx);
                        panel.smoke_type("加粗", w, cx);
                        panel.smoke_key("left", true, false, w, cx);
                        panel.smoke_key("left", true, false, w, cx);
                        panel.smoke_key("b", false, true, w, cx);
                        assert_eq!(panel.smoke_text(cx), typed);
                        panel.smoke_key("z", false, true, w, cx);
                        assert_eq!(
                            panel.smoke_text(cx),
                            "# 标题\n\n- 项目\n\n- 第二项\n\n加粗\n"
                        );
                        panel.smoke_key("z", true, true, w, cx);
                        assert_eq!(panel.smoke_text(cx), typed);
                    });
                })
                .unwrap();
        })
        .unwrap();
        Timer::after(Duration::from_millis(1000)).await;
        let book = Book::load().unwrap();
        assert_eq!(std::fs::read_to_string(&book.notes[0].path).unwrap(), typed);
        println!("Simulated typing, prefixes, list Enter, selection and bold autosaved");
        let export = storage::home().join("export/副本.txt");
        std::fs::create_dir(export.parent().unwrap()).unwrap();
        let image = storage::home().join("图片.png");
        image::RgbaImage::new(4, 4).save(&image).unwrap();
        send(Command::PickedImages(2, vec![image]));
        Timer::after(Duration::from_millis(200)).await;
        send(Command::Picked(Some(2), Some(export.clone())));
        Timer::after(Duration::from_millis(300)).await;
        let text = std::fs::read_to_string(&export).unwrap();
        assert!(text.contains("第二张便签") && text.contains("独立内容"));
        assert!(text.contains("![图片]"));
        let relative = text.split_once("](").unwrap().1.split(')').next().unwrap();
        assert!(export.parent().unwrap().join(relative).is_file());
        assert_eq!(
            std::fs::read_to_string(&saved.notes[1].path).unwrap(),
            SECOND_SAVED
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
            "退出前保存\n"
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
        "最终修改\n"
    );
    println!("Quit flushed pending edits and retained the open window");
    println!("SMOKE PASS");
}

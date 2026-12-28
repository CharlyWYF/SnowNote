use super::*;
use tempfile::tempdir;

#[test]
fn legacy_book_round_trip() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("notes.json");
    fs::write(
        &path,
        r#"{"notes":[{"id":42,"path":"便签.txt","edge":-1,"rect":[-600,40,300,240],"pin":true}],"accent":"blue"}"#,
    )?;
    let book = Book::load_in(dir.path())?;
    assert_eq!(book.notes[0].opacity_percent(), 100);
    book.save_in(dir.path())?;
    let book = Book::load_in(dir.path())?;
    let note = &book.notes[0];
    assert_eq!(
        (note.id, note.edge, note.rect),
        (42, -1, Some([-600, 40, 300, 240]))
    );
    assert!(note.pin && book.accent == Accent::Blue);
    assert_eq!(note.path, Path::new("便签.txt"));
    Ok(())
}

#[test]
fn malformed_index_is_not_silently_replaced() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("notes.json");
    fs::write(&path, "{")?;
    assert!(Book::load_in(dir.path()).is_err());
    assert_eq!(fs::read_to_string(path)?, "{");
    Ok(())
}

#[test]
fn empty_notes_wait_for_content_and_avoid_existing_names() -> io::Result<()> {
    let dir = tempdir()?;
    let mut book = Book::load_in(dir.path())?;
    let existing = dir.path().join("标题.txt");
    fs::write(&existing, "原文")?;
    let id = book.create_in(None, dir.path())?;
    let note = &mut book.notes[0];
    note.save_text(" ", b" ")?;
    assert!(!note.path.exists());
    let text = "# 标题\n正文";
    note.save_text(text, text.as_bytes())?;
    assert_eq!(note.path, dir.path().join("标题 (2).txt"));
    assert_eq!(fs::read_to_string(&existing)?, "原文");
    assert_eq!(fs::read_to_string(&note.path)?, text);
    let path = note.path.clone();
    assert_eq!(book.create_in(Some(path), dir.path())?, id);
    Ok(())
}

#[test]
fn rename_never_clobbers_a_file() -> io::Result<()> {
    let dir = tempdir()?;
    let source = dir.path().join("源.txt");
    let target = dir.path().join("目标.txt");
    fs::write(&source, "A")?;
    fs::write(&target, "B")?;
    let mut note = Note {
        path: source.clone(),
        ..Default::default()
    };
    assert_eq!(
        note.rename(target.clone()).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(note.path, source);
    assert_eq!(fs::read_to_string(target)?, "B");
    note.rename(note.rename_target("新名字.txt")?)?;
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(note.path)?, "A");
    Ok(())
}

#[test]
fn portable_filenames() {
    assert_eq!(first_line_stem("## CON"), "_CON");
    assert_eq!(first_line_stem("❄/雪"), "❄ 雪");
    for invalid in ["COM1", "../bad", "a:b", "NUL.txt", ""] {
        assert!(manual_stem(invalid).is_err());
    }
}

#[test]
fn same_file_follows_canonical_paths() -> io::Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("note.txt");
    fs::write(&file, "x")?;
    fs::create_dir(dir.path().join("sub"))?;
    let roundabout = dir.path().join("sub").join("..").join("note.txt");
    assert!(same_file(&file, &file));
    assert!(same_file(&file, &roundabout));
    assert!(!same_file(&file, &dir.path().join("other.txt")));
    Ok(())
}

#[test]
fn auto_names_from_the_plain_text_hint_not_file_markers() -> io::Result<()> {
    let dir = tempdir()?;
    let mut book = Book::load_in(dir.path())?;
    let id = book.create_in(None, dir.path())?;
    let note = &mut book.notes[0];
    let text = "- 项目\n\n- [ ] 任务\n";
    note.save_text_with_name(text, "项目", text.as_bytes())?;
    assert_eq!(note.id, id);
    assert_eq!(note.path, dir.path().join("项目.txt"));
    assert_eq!(fs::read_to_string(&note.path)?, text);

    let second_id = book.create_in(None, dir.path())?;
    let note = book
        .notes
        .iter_mut()
        .find(|note| note.id == second_id)
        .unwrap();
    let image_only = "![图片](SnowNote-images/a.png)\n";
    note.save_text_with_name(image_only, "", image_only.as_bytes())?;
    assert_eq!(note.path, dir.path().join("未命名便签.txt"));
    assert_eq!(fs::read_to_string(&note.path)?, image_only);
    Ok(())
}

#[test]
fn bom_and_line_endings_survive_edits() -> io::Result<()> {
    let dir = tempdir()?;
    let p = dir.path().join("便签.txt");
    for original in ["\u{feff}笔记\r\n下一行", "笔记\n下一行"] {
        write(&p, original.as_bytes())?;
        let (format, text) = Format::read(&p)?;
        assert_eq!(text, "笔记\n下一行");
        assert_eq!(format.encode(&text), original);
    }
    fs::write(&p, b"a\0b")?;
    assert!(Format::read(&p).is_err());
    Ok(())
}

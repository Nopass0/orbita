//! Exercise user selection and byte-buffer services independently. No
//! Android instructions are executed on the host.
use super::*;
use crate::dex::ByteOp;
use ByteOp::*;
use Value::{Int, Platform as S, This};

fn checked() -> (Program, State) {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/opentext/OpenText.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    assert!(!pkg.requests_installed_packages() && !pkg.uses_preferences());
    let p = pkg.program.unwrap();
    let state =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    (p, state)
}

#[test]
fn opentext_screen_needs_a_foreground_gesture_openable_and_a_concrete_text_grant() {
    use Navigation::{AddCategory, InitAction, PutFlag, SetType};
    let (p, mut s) = checked();
    let mut b = Budget::new(&s).unwrap();
    let intent = b.allocate_intent().unwrap();
    assert_eq!(
        s.navigate(&p, InitAction, &[intent, S(content::OPEN_DOCUMENT)], &mut b),
        Ok(None)
    );
    let start = |s: &mut State, b: &mut Budget| s.start_for_result(&p, b, intent, Int(1));
    b.gesture = true;
    assert!(start(&mut s, &mut b).is_err());
    // Test each prerequisite separately, including the transition from a
    // background state into a foreground control's gesture.
    s.created = true;
    for mime in [
        "*/*",
        "image/*",
        "application/pdf",
        APK_MIME,
        "text/unknown",
    ] {
        assert!(s.navigate(&p, SetType, &[intent, S(mime)], &mut b).is_err());
    }
    s.navigate(&p, SetType, &[intent, S("text/*")], &mut b)
        .unwrap();
    assert!(start(&mut s, &mut b).is_err());
    assert!(
        s.navigate(&p, AddCategory, &[intent, S("anything")], &mut b)
            .is_err()
    );
    s.navigate(&p, AddCategory, &[intent, S(content::OPENABLE)], &mut b)
        .unwrap();
    assert!(
        s.navigate(
            &p,
            PutFlag,
            &[intent, S("android.intent.extra.ALLOW_MULTIPLE"), Int(1)],
            &mut b
        )
        .is_err()
    );
    assert!(s.media.is_none() && b.gesture);
    s.created = false;
    assert!(start(&mut s, &mut b).is_err());
    s.created = true;
    b.gesture = false;
    assert!(start(&mut s, &mut b).is_err());
    b.gesture = true;
    start(&mut s, &mut b).unwrap();
    assert!(!b.gesture);
    assert!(start(&mut s, &mut b).is_err());
    let request = s.media.take().unwrap();
    assert_eq!((request.mime(), request.code), ("text/*", 1));
    for mime in [APK_MIME, "text/*", "image/png", "application/pdf"] {
        assert!(
            request
                .confirmed(mime, b"ok".to_vec(), Some("Note.txt"))
                .is_err()
        );
    }
    for bytes in [&b""[..], b"a\0b", b"\xff"] {
        assert!(
            request
                .confirmed("text/plain", bytes.to_vec(), Some("Note.txt"))
                .is_err()
        );
    }
    for name in ["../Note.txt", "/home/user/file.txt", "tmp/Note.txt"] {
        assert!(
            request
                .confirmed("text/plain", b"ok".to_vec(), Some(name))
                .is_err()
        );
    }
    assert!(
        request
            .confirmed("text/plain", b"ok".to_vec(), Some("Note.txt"))
            .is_ok()
    );
}

#[cfg(feature = "storage")]
#[test]
fn opentext_screen_splits_multibyte_text_across_reads_then_revokes_the_grant() {
    use crate::dex::{DropOp, Encoding};
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        1024,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let path = "/home/user/Документы/Note.txt";
    let text = "Orbita — привет";
    fs.create_dir_all("/home/user/Документы").unwrap();
    fs.create_file_path(path, text.as_bytes()).unwrap();
    let selected = fs.file_version(path).unwrap();
    assert_eq!(selected.len(), 23);
    assert!(core::str::from_utf8(&selected[..8]).is_err());
    let (p, mut s) = checked();
    let request = content::MediaRequest {
        mime: "text/*",
        code: 1,
        recipient: None,
    };
    let mut b = Budget::new(&s).unwrap();
    b.transfer = Some(
        request
            .confirmed("text/plain", selected.to_vec(), Some("Note.txt"))
            .unwrap(),
    );
    b.selected = true;
    let uri = s
        .navigate(&p, Navigation::ReadData, &[Value::Selection], &mut b)
        .unwrap()
        .unwrap();
    assert!(
        s.drop_call(&p, DropOp::Open, &[Value::Resolver, S(path)], &mut b)
            .is_err()
    );
    let stream = s
        .drop_call(&p, DropOp::Open, &[Value::Resolver, uri], &mut b)
        .unwrap()
        .unwrap();
    let block = b.new_bytes(Int(8)).unwrap();
    let out = b.new_buffer().unwrap();
    let mut frame = Frame::new(
        &p,
        s.screen.activity_result.unwrap(),
        &[This, Int(1), Int(-1), Value::Selection],
    )
    .unwrap();
    let api = |s: &mut State, b: &mut Budget, f: &mut Frame, op, args: &[Value]| {
        s.byte_call(&p, op, args, b, f)
    };
    api(&mut s, &mut b, &mut frame, BufferInit, &[out]).unwrap();
    for expected in [8, 8, 7, -1] {
        let count = s
            .drop_call(&p, DropOp::ReadBlock, &[stream, block], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(count, Int(expected));
        if expected >= 0 {
            api(
                &mut s,
                &mut b,
                &mut frame,
                BufferWrite,
                &[out, block, Int(0), count],
            )
            .unwrap();
        }
    }
    s.drop_call(&p, DropOp::Close, &[stream], &mut b).unwrap();
    assert!(s.drop_call(&p, DropOp::Read, &[stream], &mut b).is_err());
    let bytes = api(&mut s, &mut b, &mut frame, BufferArray, &[out])
        .unwrap()
        .unwrap();
    let string = b.new_string().unwrap();
    frame.put(0, string);
    api(
        &mut s,
        &mut b,
        &mut frame,
        Decode(Encoding::Charset),
        &[string, bytes, Value::Utf8],
    )
    .unwrap();
    assert_eq!(frame.get(0).unwrap().string_ref(&p, &s).unwrap(), text);
    assert!(!s.preferences.dirty && s.preferences.files.is_empty());
    assert_eq!(fs.file_version(path).unwrap().as_slice(), text.as_bytes());
    drop(b);
    let mut later = Budget::new(&s).unwrap();
    assert!(
        s.drop_call(&p, DropOp::Open, &[Value::Resolver, uri], &mut later)
            .is_err()
    );
    assert!(
        s.drop_call(&p, DropOp::ReadBlock, &[stream, block], &mut later)
            .is_err()
    );
    assert!(api(&mut s, &mut later, &mut frame, BufferArray, &[out]).is_err());
}

#[test]
fn opentext_screen_byte_stream_has_snapshot_semantics_and_rejects_bad_ranges() {
    let (p, mut s) = checked();
    let mut b = Budget::new(&s).unwrap();
    let mut frame = Frame::new(&p, s.screen.init, &[This]).unwrap();
    let mut api = |b: &mut Budget, op, args: &[Value]| s.byte_call(&p, op, args, b, &mut frame);
    let out = b.new_buffer().unwrap();
    assert!(api(&mut b, BufferSize, &[out]).is_err());
    assert!(api(&mut b, BufferInit, &[out, Int(-1)]).is_err());
    assert_eq!(
        api(&mut b, BufferInit, &[out, Int(16_385)]),
        Err(Error::Budget)
    );
    assert_eq!(api(&mut b, BufferInit, &[out, Int(0)]), Ok(None));
    assert!(api(&mut b, BufferInit, &[out]).is_err());
    let bytes = b.new_bytes(Int(4)).unwrap();
    b.put_byte(bytes, Int(1), Int(65)).unwrap();
    b.put_byte(bytes, Int(2), Int(66)).unwrap();
    for bad in [
        &[bytes, out][..],
        &[out, Int(2)],
        &[out, bytes, Int(-1), Int(1)],
        &[out, bytes, Int(3), Int(2)],
        &[out, bytes, Int(5), Int(0)],
        &[out, bytes, Int(0), Int(-1)],
        &[out, bytes, Int(0)],
        &[Value::Buffer(255), bytes],
    ] {
        assert!(api(&mut b, BufferWrite, bad).is_err());
    }
    assert_eq!(api(&mut b, BufferSize, &[out]), Ok(Some(Int(0))));
    api(&mut b, BufferWrite, &[out, bytes, Int(1), Int(2)]).unwrap();
    api(&mut b, BufferClose, &[out]).unwrap();
    api(&mut b, BufferWriteByte, &[out, Int(0x143)]).unwrap();
    b.put_byte(bytes, Int(1), Int(12)).unwrap();
    let snapshot = api(&mut b, BufferArray, &[out]).unwrap().unwrap();
    assert_eq!(b.get_byte(snapshot, Int(0)), Ok(Int(65)));
    assert_eq!(b.get_byte(snapshot, Int(1)), Ok(Int(66)));
    assert_eq!(b.get_byte(snapshot, Int(2)), Ok(Int(67)));
    b.put_byte(snapshot, Int(0), Int(31)).unwrap();
    let other = api(&mut b, BufferArray, &[out]).unwrap().unwrap();
    assert_eq!(b.get_byte(other, Int(0)), Ok(Int(65)));
    api(&mut b, BufferReset, &[out]).unwrap();
    assert_eq!(api(&mut b, BufferSize, &[out]), Ok(Some(Int(0))));
    assert_eq!(b.get_byte(snapshot, Int(0)), Ok(Int(31)));
    let cap = b.new_bytes(Int(16384)).unwrap();
    api(&mut b, BufferWrite, &[out, cap]).unwrap();
    assert_eq!(
        api(&mut b, BufferWriteByte, &[out, Int(0)]),
        Err(Error::Budget)
    );
    assert_eq!(api(&mut b, BufferWrite, &[out, bytes]), Err(Error::Budget));
    assert_eq!(api(&mut b, BufferSize, &[out]), Ok(Some(Int(16384))));
    b.text_bytes = 0;
    assert_eq!(api(&mut b, BufferArray, &[out]), Err(Error::Budget));
    assert_eq!(api(&mut b, BufferSize, &[out]), Ok(Some(Int(16384))));
    for _ in 1..16 {
        b.new_buffer().unwrap();
    }
    assert_eq!(b.new_buffer(), Err(Error::Budget));
}

//! Calls the Orbita services directly. No APK instruction runs on the host.
use super::*;
use Value::{Int, Platform as S};

const APK: &[u8] = include_bytes!("../../../tests/logbook/Logbook.apk");

fn session(prefs: Preferences) -> Activity {
    let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let state = State::initial_state(&p, Intent::new(p.entry), prefs, None, None).unwrap();
    Activity {
        program: p,
        state,
        history: Vec::new(),
        closed: false,
        views: Vec::new(),
        title: String::new(),
    }
}

fn log(app: &mut Activity, args: &[Value]) -> Result<Value> {
    let mut budget = Budget::new(&app.state)?;
    app.state.debug_message(&app.program, args, &mut budget)
}

#[test]
fn logbook_debug_messages_are_bounded_transactional_and_never_coerce_null_messages() {
    let mut app = session(Preferences::default());
    assert!(app.state.preferences.debug.is_none());
    assert!(log(&mut app, &[Int(0), Int(0)]).is_err());
    assert!(app.state.preferences.debug.is_none());
    assert_eq!(log(&mut app, &[Int(0), S("first")]), Ok(Int(1)));
    assert_eq!(log(&mut app, &[S(""), S("second")]), Ok(Int(1)));
    for args in [
        &[Int(0), Int(0)][..],
        &[S("tag"), Value::Application],
        &[Value::This, S("tag")],
        &[S("tag")],
        &[S("tag"), S("message"), Int(0)],
    ] {
        assert!(log(&mut app, args).is_err());
    }
    assert_eq!(
        app.debug_messages().collect::<Vec<_>>(),
        vec![(None, "first"), (Some(""), "second")]
    );
    let mut draft = app.state.clone();
    let shared = |state: &State| {
        Arc::ptr_eq(
            app.state.preferences.debug.as_ref().unwrap(),
            state.preferences.debug.as_ref().unwrap(),
        )
    };
    assert!(shared(&draft));
    let mut b = Budget::new(&draft).unwrap();
    assert!(
        draft
            .debug_message(&app.program, &[S("test"), Int(0)], &mut b)
            .is_err()
    );
    assert!(shared(&draft));
    draft
        .debug_message(&app.program, &[S("test"), S("rollback")], &mut b)
        .unwrap();
    assert!(!shared(&draft));
    b.text_bytes = 0;
    assert_eq!(
        draft.debug_message(&app.program, &[S("test"), S("no")], &mut b),
        Err(Error::Budget)
    );
    drop(draft);
    assert_eq!(app.debug_messages().len(), 2);
    for n in 0..18 {
        assert_eq!(log(&mut app, &[S("entry"), Value::Number(n)]), Ok(Int(1)));
    }
    assert_eq!(app.debug_messages().len(), 16);
    assert_eq!(app.debug_messages().next(), Some((Some("entry"), "2")));
    assert_eq!(app.debug_messages().last(), Some((Some("entry"), "17")));
    app.state.inputs.push(Arc::from("x".repeat(4093)));
    app.state.inputs.push(Arc::from("x".repeat(4094)));
    assert_eq!(log(&mut app, &[Int(0), Value::Input(0)]), Ok(Int(1)));
    assert_eq!(app.debug_messages().len(), 1);
    assert_eq!(log(&mut app, &[Int(0), Value::Input(1)]), Err(Error::Limit));
    assert_eq!(app.debug_messages().next().unwrap().1.len(), 4093);
    assert!(!app.needs_save());
    assert_eq!(session(Preferences::default()).debug_messages().len(), 0);
}

#[cfg(feature = "storage")]
#[test]
fn logbook_persists_the_boolean_but_never_the_private_debug_message() {
    use crate::{dex::Access, storage};
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        8192,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    let mut a = session(storage::preferences(&fs, &pkg).unwrap());
    assert_eq!(
        log(&mut a, &[S("private-tag"), S("private-message")]),
        Ok(Int(1))
    );
    let revision = fs.revision();
    storage::save_preferences(&mut fs, &mut a).unwrap();
    assert_eq!(fs.revision(), revision);
    let mut b = Budget::new(&a.state).unwrap();
    let mut call = |op, args: &[Value]| a.state.preference(&a.program, op, args, &mut b);
    let store = call(Access::DefaultStore, &[Value::Application])
        .unwrap()
        .unwrap();
    let editor = call(Access::Edit, &[store]).unwrap().unwrap();
    assert!(call(Access::PutFlag, &[editor, S("written"), Int(2)]).is_err());
    assert_eq!(
        call(Access::PutFlag, &[editor, S("written"), Int(0)]),
        Ok(Some(editor))
    );
    let query = [store, S("written"), Int(1)];
    assert_eq!(call(Access::Flag, &query), Ok(Some(Int(1))));
    assert_eq!(call(Access::Apply, &[editor]), Ok(None));
    assert_eq!(call(Access::Flag, &query), Ok(Some(Int(0))));
    storage::save_preferences(&mut fs, &mut a).unwrap();
    let raw = fs
        .read_file_path("/home/user/Android/.storage/dev.orbita.logbook.prs")
        .unwrap();
    assert!(raw.ends_with(b"\x07written\x01\x00"));
    assert!(!raw.windows(8).any(|w| w == b"private-"));
    assert_eq!(a.debug_messages().len(), 1);
    let fresh = session(storage::preferences(&fs, &pkg).unwrap());
    assert_eq!(fresh.debug_messages().len(), 0);
    assert_eq!(
        fresh
            .state
            .preferences
            .data
            .get(&("dev.orbita.logbook_preferences".into(), "written".into())),
        Some(&Scalar::Flag(false))
    );
}

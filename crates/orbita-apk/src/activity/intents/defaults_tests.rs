//! Direct service calls on a reviewed package. No APK code runs in these tests.
use super::*;
use crate::dex::Access::*;
use Value::{Application, BaseContext, Int as N, Platform as S, This};

const APK: &[u8] = include_bytes!("../../../tests/defaults/Defaults.apk");
const NAME: &str = "dev.orbita.defaults_preferences";

fn reviewed() -> crate::Package {
    let package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    package
}

fn initial(p: &Program, prefs: Preferences) -> State {
    State::initial_state(p, Intent::new(p.entry), prefs, None, None).unwrap()
}

#[test]
fn default_preferences_are_named_private_and_never_manufacture_a_context() {
    let mut p = reviewed().program.unwrap();
    let mut state = initial(&p, Preferences::default());
    let mut b = Budget::new(&state).unwrap();
    for op in [DefaultStore, DefaultName] {
        for arg in [
            N(0),
            N(1),
            S(NAME),
            Value::Private(0),
            Value::Store(0),
            Value::ArchiveUri,
        ] {
            assert!(state.preference(&p, op, &[arg], &mut b).is_err());
        }
        assert!(state.preference(&p, op, &[], &mut b).is_err());
        assert!(state.preference(&p, op, &[This, N(0)], &mut b).is_err());
    }
    let name = state
        .preference(&p, DefaultName, &[Application], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(name.text(&p, &state).unwrap(), NAME);
    assert!(state.stores.is_empty());
    assert!(
        state
            .preference(&p, Open, &[This, name, N(1)], &mut b)
            .is_err()
    );
    let named = state
        .preference(&p, Open, &[BaseContext, name, N(0)], &mut b)
        .unwrap()
        .unwrap();
    for context in [This, Application, BaseContext] {
        assert_eq!(
            state.preference(&p, DefaultStore, &[context], &mut b),
            Ok(Some(named))
        );
    }
    assert_eq!(state.stores.len(), 1);
    assert!(!state.preferences.dirty);
    for bad in ["", "../other", "dev/orbita.other"] {
        p.package_name = String::from(bad);
        assert!(state.preference(&p, DefaultStore, &[This], &mut b).is_err());
    }
    p.package_name = alloc::format!("a.{}", "b".repeat(50));
    let name = state
        .preference(&p, DefaultName, &[This], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(name.text(&p, &state).unwrap().len(), 64);
    b.text_bytes = 63;
    assert_eq!(
        state.preference(&p, DefaultStore, &[This], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(state.stores.len(), 1);
}

#[cfg(feature = "storage")]
#[test]
fn default_preferences_follow_the_saved_record_package_and_desktop_epoch() {
    use crate::storage;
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
    let package = reviewed();
    assert!(storage::preferences(&fs, &package).is_err());
    storage::install(&mut fs, &package).unwrap();
    let session = |fs: &MemoryVolume| {
        let prefs = storage::preferences(fs, &package).unwrap();
        let program = reviewed().program.unwrap();
        Activity {
            state: initial(&program, prefs),
            program,
            views: Vec::new(),
            history: Vec::new(),
            closed: false,
            title: String::new(),
        }
    };
    let write = |a: &mut Activity, value: Option<Value>| {
        let mut b = Budget::new(&a.state).unwrap();
        let mut call =
            |op, args: &[Value]| a.state.preference(&a.program, op, args, &mut b).unwrap();
        let store = call(DefaultStore, &[Application]).unwrap();
        let editor = call(Edit, &[store]).unwrap();
        if let Some(v) = value {
            call(PutText, &[editor, S("choice"), v]);
        } else {
            call(Erase, &[editor, S("choice")]);
        }
        call(Apply, &[editor]);
        assert!(a.needs_save());
    };
    let read = |a: &mut Activity| {
        let mut b = Budget::new(&a.state).unwrap();
        let mut call = |op, args: &[Value]| {
            a.state
                .preference(&a.program, op, args, &mut b)
                .unwrap()
                .unwrap()
        };
        let store = call(Open, &[This, S(NAME), N(0)]);
        let v = call(Text, &[store, S("choice"), S("No choice")]);
        v.text(&a.program, &a.state).unwrap()
    };
    let mut active = session(&fs);
    let mut stale = session(&fs);
    write(&mut active, Some(S("Blue selected")));
    assert_eq!(read(&mut session(&fs)), "No choice");
    storage::save_preferences(&mut fs, &mut active).unwrap();
    assert!(!active.needs_save());
    write(&mut stale, Some(S("Another window")));
    assert_eq!(
        storage::save_preferences(&mut fs, &mut stale),
        Err(Error::Changed)
    );
    let mut resumed = session(&fs);
    assert_eq!(read(&mut resumed), "Blue selected");
    write(&mut resumed, None);
    storage::save_preferences(&mut fs, &mut resumed).unwrap();
    assert_eq!(read(&mut session(&fs)), "No choice");
    write(&mut resumed, Some(S("Old package")));
    fs.replace_file_path("/home/user/Android/dev.orbita.defaults.apk", APK)
        .unwrap();
    assert_eq!(
        storage::save_preferences(&mut fs, &mut resumed),
        Err(Error::Changed)
    );
    let mut current = session(&fs);
    assert_eq!(read(&mut current), "No choice");
    write(&mut current, Some(S("Old login")));
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert_eq!(
        storage::save_preferences(&mut fs, &mut current),
        Err(Error::Changed)
    );
}

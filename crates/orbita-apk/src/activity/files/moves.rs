//! Transaction boundaries of the private file API, independent of the
//! package's externally granted documents.
use super::*;

fn root(name: &str) -> Path {
    Path::root(false).child(name).unwrap()
}

#[test]
fn replace_preserves_reader_snapshots_and_closed_files_are_visible_immediately() {
    use FileOp::*;
    use Value::{Int, Platform as S, This};
    let apk = include_bytes!("../../../tests/pocket/Pocket.apk");
    let mut app = crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    let mut b = Budget::new(&app.state).unwrap();
    let mut call = |op, args: &[Value]| app.state.file_call(&app.program, op, args, &mut b);
    let temp = call(StreamPath, &[This, S(".note")]).unwrap().unwrap();
    let dest = call(StreamPath, &[This, S("note")]).unwrap().unwrap();
    for op in [CanRead, CanWrite] {
        assert_eq!(call(op, &[temp]).unwrap(), Some(Int(0)));
    }
    assert_eq!(call(IsHidden, &[temp]).unwrap(), Some(Int(1)));
    assert_eq!(call(IsHidden, &[dest]).unwrap(), Some(Int(0)));
    assert_eq!(call(Rename, &[temp, dest]).unwrap(), Some(Int(0)));
    for (name, value) in [("note", 3), (".note", 9)] {
        let out = call(OpenOutput, &[This, S(name), Int(0)]).unwrap().unwrap();
        assert!(call(Rename, &[out, dest]).is_err());
        call(Write, &[out, Int(value)]).unwrap();
        assert_eq!(call(Rename, &[temp, dest]).unwrap(), Some(Int(0)));
        call(CloseOutput, &[out]).unwrap();
    }
    let old = call(OpenInput, &[This, S("note")]).unwrap().unwrap();
    let open = call(OpenOutput, &[This, S("note"), Int(32768)])
        .unwrap()
        .unwrap();
    assert_eq!(call(Rename, &[temp, dest]).unwrap(), Some(Int(0)));
    call(CloseOutput, &[open]).unwrap();
    for invalid in [
        S("note"),
        Int(0),
        old,
        This,
        Value::Application,
        S("/data/user/0/other/files/n"),
    ] {
        assert!(call(Rename, &[temp, invalid]).is_err());
        assert!(call(Rename, &[invalid, dest]).is_err());
    }
    assert_eq!(call(Rename, &[temp, dest]).unwrap(), Some(Int(1)));
    let new = call(OpenInput, &[This, S("note")]).unwrap().unwrap();
    assert_eq!(call(Read, &[old]).unwrap(), Some(Int(3)));
    assert_eq!(call(Read, &[new]).unwrap(), Some(Int(9)));
    for op in [Exists, CanRead, CanWrite] {
        assert_eq!(call(op, &[temp]).unwrap(), Some(Int(0)));
        assert_eq!(call(op, &[dest]).unwrap(), Some(Int(1)));
    }
    assert_eq!(call(Rename, &[dest, dest]).unwrap(), Some(Int(1)));
    assert_eq!(call(Rename, &[temp, temp]).unwrap(), Some(Int(0)));
    assert!(app.state.preferences.dirty);
}

fn denied(prefs: &mut Preferences, h: &Handles, from: &Path, to: &Path) {
    let before = prefs.clone();
    assert!(!h.rename(prefs, from, to), "{from:?} -> {to:?}");
    assert_eq!(prefs.files, before.files);
    assert_eq!(prefs.cache, before.cache);
    assert_eq!(prefs.dirty, before.dirty);
}

#[test]
fn directory_moves_require_roots_types_parent_links_empty_target_and_no_open_writers() {
    let mut p = Preferences::default();
    let mut h = Handles::default();
    for name in ["a/б/в", "ab", "c/d", "q/r/s/t/u", "empty"] {
        assert!(tree::mkdir(&mut p.files, name, true));
    }
    let bytes = Arc::new(vec![7]);
    root("a/б/в/n").publish(&mut p, bytes.clone()).unwrap();
    root("ab/n").publish(&mut p, bytes.clone()).unwrap();
    p.dirty = false;
    let source = root("a");
    for name in [
        "a/dup",
        "a/б/other",
        "missing/child",
        "ab/n",
        "ab/n/k",
        "ab",
        "q/r/s/t/u/deep",
    ] {
        denied(&mut p, &h, &source, &root(name));
    }
    denied(&mut p, &h, &root("ab/n"), &root("empty"));
    for base in [Path::root(false), Path::root(true)] {
        denied(&mut p, &h, &base, &source);
        denied(&mut p, &h, &source, &base);
    }
    let target = root("empty");
    for writer in ["a/new", "a/б/в/n", "empty/new"] {
        let open = Handles(vec![Handle::Writer(root(writer), bytes.clone())]);
        denied(&mut p, &open, &source, &target);
    }
    h.push(Handle::Writer(root("ab/n"), bytes.clone())).unwrap();
    assert!(h.rename(&mut p, &source, &source));
    assert!(!p.dirty);
    assert!(h.rename(&mut p, &source, &target));
    assert!(p.dirty);
    assert!(!p.files.contains_key("a"));
    assert!(p.files.contains_key("ab/n"));
    assert_eq!(p.files["empty/б/в/n"], Entry::File(bytes));
    assert!(tree::size(&p.files).is_ok());
}

#[test]
fn cross_root_moves_validate_both_areas_and_do_not_persist_cache_only_changes() {
    let mut p = Preferences::default();
    let h = Handles::default();
    let cache = Path::root(true);
    let temp = cache.child("staged").unwrap();
    let previous = cache.child("previous").unwrap();
    let final_path = root("report");
    let full = Arc::new(vec![7; tree::MAX_FILE]);
    temp.publish(&mut p, full.clone()).unwrap();
    assert!(h.rename(&mut p, &temp, &previous));
    assert!(!p.dirty);
    for name in ["x", "y", "z"] {
        root(name).publish(&mut p, full.clone()).unwrap();
    }
    final_path.publish(&mut p, Arc::new(vec![1])).unwrap();
    p.dirty = false;
    denied(&mut p, &h, &previous, &final_path);
    assert!(tree::delete(&mut p.files, "z"));
    assert!(h.rename(&mut p, &previous, &final_path));
    assert!(p.dirty && p.cache.is_empty());
    assert_eq!(p.files["report"], Entry::File(full));
    p.dirty = false;
    assert!(h.rename(&mut p, &final_path, &temp));
    assert!(p.dirty && !p.files.contains_key("report"));
    for i in 0..tree::MAX_NODES - 1 {
        assert!(tree::mkdir(&mut p.cache, &format!("dir{i}"), false));
    }
    denied(&mut p, &h, &root("x"), &previous);
}

fn index(value: Value) -> u8 {
    let Value::Directory(slot) = value else {
        panic!("not a directory list");
    };
    slot
}

#[test]
fn listing_returns_one_level_only_and_never_follows_a_moved_path() {
    use FileOp::*;
    use Value::{Application, Int, Platform as S, This};
    let apk = include_bytes!("../../../tests/pocket/Pocket.apk");
    let mut app = crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    let prefs = &mut app.state.preferences;
    assert!(tree::mkdir(&mut prefs.files, "x/y", true));
    root("x/bin").publish(prefs, Arc::new(vec![1, 2])).unwrap();
    root("x/y/deep").publish(prefs, Arc::new(vec![0])).unwrap();
    Path::root(true)
        .child("tmp")
        .unwrap()
        .publish(prefs, Arc::new(vec![9]))
        .unwrap();
    prefs.dirty = false;
    let mut budget = Budget::new(&app.state).unwrap();
    macro_rules! call {
        ($op:expr, $($p:expr),+) => {
            app.state.file_call(&app.program,$op,&[$($p),+],&mut budget).unwrap().unwrap()
        };
    }
    let parent = call!(StreamPath, This, S("x"));
    let root = call!(Files, Application);
    let cache = call!(Cache, This);
    let target = call!(StreamPath, This, S("report"));
    assert_eq!(call!(List, target), Int(0));
    assert_eq!(call!(ListFiles, target), Int(0));
    for (op, arg, label) in [
        (ContextList, This, "x"),
        (ContextList, Application, "x"),
        (List, root, "x"),
        (List, cache, "tmp"),
    ] {
        let array = call!(op, arg);
        let key = index(array);
        assert_eq!(budget.arrays[key as usize].len(), 1);
        let text = budget.directory_at(key, Int(0)).unwrap();
        assert_eq!(text.text(&app.program, &app.state).unwrap(), label);
        assert!(budget.store(array, 0, S("spoof")).is_err());
        assert!(budget.files.file(text).is_err());
    }
    let names = index(call!(List, parent));
    let array = call!(ListFiles, parent);
    let slot = index(array);
    for id in [names, slot] {
        assert_eq!(budget.arrays[id as usize].len(), 2);
        for bad in [Int(-1), Int(2), This] {
            assert!(budget.directory_at(id, bad).is_err());
        }
    }
    assert!(budget.store(array, 1, target).is_err());
    assert!(
        app.state
            .file_call(&app.program, ContextList, &[parent], &mut budget)
            .is_err()
    );
    assert!(
        app.state
            .file_call(&app.program, List, &[S("x")], &mut budget)
            .is_err()
    );
    let file = budget.directory_at(slot, Int(0)).unwrap();
    let folder = budget.directory_at(slot, Int(1)).unwrap();
    assert_eq!(call!(IsFile, file), Int(1));
    assert_eq!(call!(IsDirectory, folder), Int(1));
    assert_eq!(call!(Length, file), Value::Long(2));
    assert_eq!(call!(ListFiles, file), Int(0));
    for (number, child, label) in [(0, file, "bin"), (1, folder, "y")] {
        let name = budget.directory_at(names, Int(number)).unwrap();
        assert_eq!(name.text(&app.program, &app.state).unwrap(), label);
        assert_eq!(
            call!(Name, child).text(&app.program, &app.state).unwrap(),
            label
        );
    }
    assert!(!app.state.preferences.dirty);
    assert_eq!(call!(Rename, file, target), Int(1));
    assert_eq!(call!(Exists, file), Int(0));
    assert_eq!(call!(Exists, target), Int(1));
    assert_eq!(budget.directory_at(slot, Int(0)).unwrap(), file);
    let current = index(call!(ListFiles, parent));
    assert_eq!(budget.arrays[current as usize].len(), 1);
    let fresh = Budget::new(&app.state).unwrap();
    assert!(fresh.files.file(file).is_err());
    assert!(fresh.directory_at(slot, Int(0)).is_err());
}

#[test]
fn a_full_tree_is_listed_in_one_snapshot_and_exhaustion_cannot_truncate_it() {
    use Value::Int;
    let apk = include_bytes!("../../../tests/pocket/Pocket.apk");
    let mut app = crate::Package::inspect(apk.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    let state = &mut app.state;
    let mut b = Budget::new(state).unwrap();
    let base = Path::root(false);
    let empty = index(state.directory_list(&base, true, &mut b).unwrap());
    assert!(b.arrays[empty as usize].is_empty());
    for n in 0..tree::MAX_NODES {
        assert!(tree::mkdir(
            &mut state.preferences.files,
            &format!("d{n:02}"),
            false
        ));
    }
    let slot = index(state.directory_list(&base, true, &mut b).unwrap());
    assert_eq!(b.files.0.len(), 1);
    assert_eq!(b.arrays[slot as usize].len(), tree::MAX_NODES);
    for n in 0..tree::MAX_NODES {
        let item = b.directory_at(slot, Int(n as i32)).unwrap();
        assert_eq!(b.files.file(item).unwrap().name, format!("d{n:02}"));
    }
    assert!(b.files.file(Value::ListedFile(0, 255)).is_err());
    assert!(b.files.file(Value::Private(0)).is_err());
    b.text_bytes = 1;
    assert_eq!(
        state.directory_list(&base, true, &mut b),
        Err(Error::Budget)
    );
    assert_eq!(b.arrays.len(), 2);
    assert_eq!(b.files.0.len(), 1);
    let mut b = Budget::new(state).unwrap();
    for _ in 0..platform::ARRAY_COUNT {
        b.array(1).unwrap();
    }
    assert_eq!(
        state.directory_list(&base, false, &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        state.directory_list(&base, true, &mut b),
        Err(Error::Budget)
    );
    assert!(b.files.0.is_empty());
}

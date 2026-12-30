//! Signed fixture metadata and public native services. The tests neither
//! execute Java on the host nor grant file access to the fixture.
use super::*;
use crate::dex::{FileOp as File, Flavor};
use Value::This;

fn start(p: &Program) -> (State, Budget, Value) {
    let mut s = initial(p);
    let mut b = Budget::new(&s).unwrap();
    let set = s.groups.allocate(Kind::HashSet, &mut b).unwrap();
    s.group_call(p, Change::NewSet, &[set], &mut b).unwrap();
    (s, b, set)
}

#[test]
fn file_members_are_names_only_across_events_and_reused_slots() {
    let package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    let p = package.program.as_ref().unwrap();
    let (mut s, mut b, set) = start(p);
    let slot = p
        .fields
        .iter()
        .position(|f| *f == Field::Group(Kind::HashSet))
        .unwrap();
    s.fields[slot] = set;

    let file = s
        .file_call(p, File::StreamPath, &[This, Platform("record")], &mut b)
        .unwrap()
        .unwrap();
    let text = s
        .file_call(p, File::Absolute, &[file], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.group_call(p, Set(Add), &[set, file], &mut b),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, Hash(Contains), &[set, text], &mut b),
        Ok(Some(Int(0)))
    );
    assert!(s.groups.values(&s.fields).next().is_none());
    let mut next = Budget::new(&s).unwrap();
    assert!(s.file_call(p, File::Absolute, &[file], &mut next).is_err());
    assert!(
        s.group_call(p, Set(Contains), &[set, file], &mut next)
            .is_err()
    );
    let cache = s
        .file_call(p, File::Cache, &[This], &mut next)
        .unwrap()
        .unwrap();
    assert_eq!(file, cache); // The first event slot is reused.
    let wrong = next.files.allocate(Flavor::File).unwrap();
    s.file_call(
        p,
        File::Child,
        &[wrong, cache, Platform("record")],
        &mut next,
    )
    .unwrap();
    let case = s
        .file_call(p, File::StreamPath, &[This, Platform("Record")], &mut next)
        .unwrap()
        .unwrap();
    for other in [cache, wrong, case] {
        assert_eq!(
            s.group_call(p, Set(Contains), &[set, other], &mut next),
            Ok(Some(Int(0)))
        );
    }
    let root = s
        .file_call(p, File::Files, &[This], &mut next)
        .unwrap()
        .unwrap();
    let same = next.files.allocate(Flavor::File).unwrap();
    s.file_call(p, File::Child, &[same, root, Platform("record")], &mut next)
        .unwrap();
    assert_ne!(file, same);
    assert_eq!(
        s.group_call(p, Hash(Contains), &[set, same], &mut next),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, Set(Add), &[set, same], &mut next),
        Ok(Some(Int(0)))
    );
    let mut snapshot = s.clone();
    assert_eq!(
        s.group_call(p, Hash(Remove), &[set, same], &mut next),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, Set(Empty), &[set], &mut next),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        snapshot.group_call(p, Set(Size), &[set], &mut next),
        Ok(Some(Int(1)))
    );
    assert!(!s.preferences.dirty);
}

#[test]
fn file_members_resolve_listed_roots_in_a_signed_two_dex_package() {
    const FILE: &[u8] = include_bytes!("../../../tests/classpath/ClassPath.apk");
    let pkg = crate::Package::inspect(FILE.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let (mut s, mut b, set) = start(p);
    let path = crate::SignedClassPath::read_at(FILE.len(), |at, dst| {
        dst.copy_from_slice(FILE.get(at..at + dst.len())?);
        Some(dst.len())
    })
    .unwrap();
    assert_eq!(path.files, 2);
    assert_eq!(
        path.lookup("dev.orbita.classpath.Helper")
            .unwrap()
            .unwrap()
            .file,
        2
    );
    let dir = s
        .file_call(p, File::DataDir, &[This], &mut b)
        .unwrap()
        .unwrap();
    let source = b.files.allocate(Flavor::File).unwrap();
    let name = Platform("/data/app/dev.orbita.classpath/base.apk");
    s.file_call(p, File::Init, &[source, name], &mut b).unwrap();
    let Some(Value::Directory(list)) = s.file_call(p, File::ListFiles, &[dir], &mut b).unwrap()
    else {
        panic!()
    };
    let roots = [
        b.directory_at(list, Int(0)).unwrap(),
        b.directory_at(list, Int(1)).unwrap(),
    ];
    for key in [dir, source, roots[0], roots[1], name] {
        assert_eq!(
            s.group_call(p, Set(Add), &[set, key], &mut b),
            Ok(Some(Int(1)))
        );
    }
    for op in [File::Files, File::Cache, File::DataDir] {
        let root = s.file_call(p, op, &[This], &mut b).unwrap().unwrap();
        assert_eq!(
            s.group_call(p, Hash(Add), &[set, root], &mut b),
            Ok(Some(Int(0)))
        );
    }
    // A File created from an exact APK name grants no access to its bytes.
    assert_eq!(
        s.file_call(p, File::CanRead, &[source], &mut b).unwrap(),
        Some(Int(0))
    );
    for denied in [
        Value::ListedFile(255, 1),
        Value::ListedFile(2, 255),
        Value::Private(2),
        b.files.allocate(Flavor::Input).unwrap(),
        b.files.allocate(Flavor::File).unwrap(),
    ] {
        assert!(s.group_call(p, Hash(Add), &[set, denied], &mut b).is_err());
    }
    let out = s
        .file_call(
            p,
            File::OpenOutput,
            &[This, Platform("out"), Int(0)],
            &mut b,
        )
        .unwrap()
        .unwrap();
    assert!(s.group_call(p, Hash(Add), &[set, out], &mut b).is_err());
    s.file_call(p, File::CloseOutput, &[out], &mut b).unwrap();
    assert!(s.group_call(p, Set(Contains), &[set, out], &mut b).is_err());
    assert_eq!(
        s.group_call(p, Hash(Size), &[set], &mut b),
        Ok(Some(Int(5)))
    );
    assert_eq!(s.group_call(p, Set(Clear), &[set], &mut b), Ok(None));
    assert_eq!(
        s.group_call(p, Set(Empty), &[set], &mut b),
        Ok(Some(Int(1)))
    );
}

#[test]
fn file_members_share_the_capacity_and_leave_no_partial_write_on_budget_failure() {
    let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
    let p = pkg.program.as_ref().unwrap();
    let (mut s, mut b, set) = start(p);
    let file = s
        .file_call(p, File::StreamPath, &[This, Platform("note")], &mut b)
        .unwrap()
        .unwrap();
    let other = s
        .file_call(p, File::StreamPath, &[This, Platform("else")], &mut b)
        .unwrap()
        .unwrap();
    b.text_bytes = 5;
    assert_eq!(
        s.group_call(p, Set(Add), &[set, file], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Set(Empty), &[set], &mut b),
        Ok(Some(Int(1)))
    );
    b.text_bytes = 8192;
    for i in 0..63 {
        assert_eq!(
            s.group_call(p, Hash(Add), &[set, Integer(i)], &mut b),
            Ok(Some(Int(1)))
        );
    }
    assert_eq!(
        s.group_call(p, Set(Add), &[set, file], &mut b),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.group_call(p, Set(Add), &[set, file], &mut b),
        Ok(Some(Int(0)))
    );
    for key in [other, Integer(63)] {
        assert_eq!(
            s.group_call(p, Set(Add), &[set, key], &mut b),
            Err(Error::Budget)
        );
    }
    b.text_bytes = 64;
    assert_eq!(
        s.group_call(p, Hash(Remove), &[set, file], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Hash(Clear), &[set], &mut b),
        Err(Error::Budget)
    );
    assert_eq!(
        s.group_call(p, Set(Size), &[set], &mut b),
        Ok(Some(Int(64)))
    );
}

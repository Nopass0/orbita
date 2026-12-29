//! Exercise the private namespace using authenticated app metadata, without
//! relying on a trusted Java caller or a mutable package catalogue.
use super::*;
use crate::dex::{CatalogOp, Member};
use FileOp::*;
use Value::{Application, Int, Platform as S, This};

fn app() -> Activity {
    crate::Package::inspect(include_bytes!("../../../tests/pocket/Pocket.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

const HOME: &str = "/data/user/0/dev.orbita.pocket";
const ID: &str = "dev.orbita.pocket";

#[test]
fn owner_metadata_matches_the_context_and_does_not_follow_catalogue_or_archive_entries() {
    let mut a = app();
    let p = &mut a.program;
    let s = &mut a.state;
    let mut b = Budget::new(s).unwrap();
    let row = |id: &str| {
        VisiblePackage::from_info(&crate::Info {
            id: id.into(),
            ..Default::default()
        })
        .unwrap()
    };
    p.catalog.push(row("dev.orbita.other"));
    for source in [This, Application] {
        let owner = s
            .catalog_call(p, CatalogOp::Owner, &[source], &mut b)
            .unwrap();
        let path = s.package_field(p, owner, Member::DataDir, &mut b).unwrap();
        assert_eq!(path.string_ref(p, s).unwrap(), HOME);
        let dir = s.file_call(p, DataDir, &[source], &mut b).unwrap().unwrap();
        let absolute = s.file_call(p, Absolute, &[dir], &mut b).unwrap().unwrap();
        assert_eq!(absolute.string_ref(p, s).unwrap(), HOME);
    }
    let other = s
        .catalog_lookup(
            p,
            CatalogOp::FindApplication,
            &[Value::PackageManager, S("dev.orbita.other"), Int(0)],
            &mut b,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        s.package_field(p, other, Member::DataDir, &mut b),
        Ok(Int(0))
    );
    assert_eq!(
        s.package_field(p, Value::PackageInfo(0), Member::DataDir, &mut b),
        Err(Bad)
    );
    b.archive = Some(Arc::new(row(ID)));
    let metadata = s
        .catalog_call(
            p,
            CatalogOp::Archive,
            &[Value::PackageManager, Value::ArchivePath, Int(0)],
            &mut b,
        )
        .unwrap();
    let archive = s
        .package_field(p, metadata, Member::Application, &mut b)
        .unwrap();
    assert_eq!(
        s.package_field(p, archive, Member::DataDir, &mut b),
        Ok(Int(0))
    );
    b.archive = None;
    assert_eq!(
        s.package_field(p, archive, Member::DataDir, &mut b),
        Err(Bad)
    );
    p.catalog.swap(0, 1);
    assert_eq!(
        s.package_field(p, Value::ApplicationInfo(0), Member::DataDir, &mut b),
        Err(Bad)
    );
    assert!(
        s.catalog_call(p, CatalogOp::Owner, &[This], &mut b)
            .is_err()
    );
}

#[test]
fn data_location_accepts_only_complete_paths_and_valid_relative_children() {
    assert_eq!(Location::parse(ID, HOME), Ok(Location::Data));
    for (cache, root) in [(false, "files"), (true, "cache")] {
        for child in ["", "/a", "/фото/кадр.png", "/a/b/c/d/e/f"] {
            let name = format!("{root}{child}");
            let path = if child.is_empty() {
                Path::root(cache)
            } else {
                Path::root(cache).child(&child[1..]).unwrap()
            };
            assert_eq!(
                Location::parse(ID, &format!("{HOME}/{name}")),
                Ok(Location::Stored(path.clone()))
            );
            assert_eq!(Location::Data.child(&name), Ok(Location::Stored(path)));
        }
    }
    for path in [
        "",
        ".",
        "..",
        "../files",
        "/cache",
        "files/",
        "files//x",
        "files/../cache/x",
        "cache/./x",
        "cache/evil\\a",
        "files/a\0bc",
        "files/hidden/../../settings",
        "files/a/b/c/d/e/f/g",
        "filesx",
        "profile",
        "shared_prefs",
        "databases",
        "code_cache",
        "secrets/n",
        "/data/user/0/dev.orbita.pocket/files/a",
        "/home/user/Android/a",
    ] {
        assert!(Location::Data.child(path).is_err(), "{path:?}");
        assert!(
            Location::parse(ID, &format!("{HOME}/{path}")).is_err(),
            "{path:?}"
        );
    }
    for path in [
        "/data/user/0/dev.orbita.pocket2",
        "/data/user/0/dev.orbita.pocket2/cache",
        "/data/user/1/dev.orbita.pocket",
        "/data/user/0/dev.orbita.pocket/../other",
        "/data/user/0/dev.orbita.other",
        "/home/user/Android/.storage/dev.orbita.pocket.prs",
        "content://orbita.local/document",
        "files/image.png",
        "cache/stage",
    ] {
        assert!(Location::parse(ID, path).is_err(), "{path:?}");
    }
    assert!(data_dir("../files").is_err());
    assert!(Location::parse("../files", "/data/user/0/../files").is_err());
}

#[test]
fn directory_lists_only_the_two_roots_and_never_accepts_streams_or_storage_mutations() {
    let mut a = app();
    let p = &a.program;
    let s = &mut a.state;
    let mut b = Budget::new(s).unwrap();
    let dir = s.file_call(p, DataDir, &[This], &mut b).unwrap().unwrap();
    let file = s.file_call(p, Files, &[This], &mut b).unwrap().unwrap();
    for (op, expected) in [
        (CanRead, 1),
        (CanWrite, 0),
        (IsDirectory, 1),
        (IsHidden, 0),
        (IsFile, 0),
        (Exists, 1),
        (Delete, 0),
        (MakeDir, 0),
        (MakeDirs, 0),
        (Parent, 0),
        (ParentName, 0),
    ] {
        assert_eq!(
            s.file_call(p, op, &[dir], &mut b).unwrap(),
            Some(Int(expected))
        );
    }
    for pair in [[file, dir], [dir, file], [dir, dir]] {
        assert_eq!(s.file_call(p, Rename, &pair, &mut b).unwrap(), Some(Int(0)));
    }
    assert_eq!(s.file_call(p, SameFile, &[dir], &mut b).unwrap(), Some(dir));
    let name = s.file_call(p, Name, &[dir], &mut b).unwrap().unwrap();
    assert_eq!(name.string_ref(p, s).unwrap(), ID);
    for path in [dir, S(HOME)] {
        for (op, flavor) in [(StartInput, Flavor::Input), (StartOutput, Flavor::Output)] {
            let stream = b.files.allocate(flavor).unwrap();
            assert!(matches!(
                s.file_call(p, op, &[stream, path], &mut b),
                Err(Failure::Checked(Fault::Missing))
            ));
        }
    }
    for op in [List, ListFiles] {
        let Some(Value::Directory(list)) = s.file_call(p, op, &[dir], &mut b).unwrap() else {
            panic!("missing private directory");
        };
        assert_eq!(b.arrays[usize::from(list)].len(), 2);
        for (i, expected) in ["cache", "files"].iter().enumerate() {
            let item = b.directory_at(list, Int(i as i32)).unwrap();
            let name = if op == ListFiles {
                let parent = s.file_call(p, Parent, &[item], &mut b).unwrap().unwrap();
                assert!(b.files.is_data(parent));
                s.file_call(p, Name, &[item], &mut b).unwrap().unwrap()
            } else {
                item
            };
            assert_eq!(name.string_ref(p, s).unwrap(), *expected);
        }
    }
    assert!(
        s.preferences.files.is_empty() && s.preferences.cache.is_empty() && !s.preferences.dirty
    );
    let mut fresh = Budget::new(s).unwrap();
    assert!(s.file_call(p, Absolute, &[dir], &mut fresh).is_err());
    assert!(s.file_call(p, DataDir, &[Int(0)], &mut fresh).is_err());
    for object in [
        Value::Uri(0),
        Value::ArchivePath,
        Value::Document(documents::Folder::Root),
    ] {
        assert!(s.private_path(p, object, &mut fresh).is_err());
    }
    b.text_bytes = 0;
    assert!(matches!(
        s.file_call(p, List, &[dir], &mut b),
        Err(Failure::Runtime(Error::Budget))
    ));
}

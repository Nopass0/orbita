use super::*;

const STEPS: &[u8] = include_bytes!("../../../../tests/stepsbase/StepsBase.apk");
const COUNT: &[u8] = include_bytes!("../../../../tests/launchcount/LaunchCount.apk");

fn read(bytes: &[u8], at: usize, out: &mut [u8]) -> Option<usize> {
    assert!(out.len() <= 65536);
    out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
    Some(out.len())
}

fn signed(bytes: &[u8]) -> SignedModules {
    SignedModules::read_at(bytes.len(), |at, out| read(bytes, at, out)).unwrap()
}

#[test]
fn signed_class_path_resolves_cross_file_parents_without_rereading_sources() {
    let mut calls = 0;
    let index = SignedClassPath::read_at(STEPS.len(), |at, out| {
        calls += 1;
        read(STEPS, at, out)
    })
    .unwrap();
    assert_eq!(index.classes(), 7);
    let base = index
        .lookup("dev.orbita.reading.SectionActivity")
        .unwrap()
        .unwrap();
    let child = index
        .lookup("dev.orbita.stepsbase.BookActivity")
        .unwrap()
        .unwrap();
    assert_eq!((child.file, base.file), (1, 2));
    assert_eq!(child.parent, base.descriptor);
    assert_eq!(child.parent_definition, Some((2, base.type_id)));
    assert_eq!(index.lookup("dev.orbita.other.SectionActivity"), Ok(None));
    assert_eq!(
        calls,
        index.reads.verification_calls + index.reads.page_calls
    );
    for bad in [
        "",
        "a..b",
        ".Example",
        "example.",
        "../Activity",
        "java.lang.Object",
        "dalvik.system.DexFile",
        "android.os.Build",
        "javax.crypto.Cipher",
        "Ldev/orbita/reading/SectionActivity;",
    ] {
        assert!(index.lookup(bad).is_err());
    }
    let mut remaining = calls;
    let revoked = SignedClassPath::read_at(STEPS.len(), |at, out| {
        remaining -= 1;
        if remaining == 0 {
            return None;
        }
        read(STEPS, at, out)
    });
    assert!(revoked.is_err());
    let mut bad = STEPS.to_vec();
    bad[0] ^= 1;
    assert!(SignedClassPath::read_at(bad.len(), |at, out| read(&bad, at, out)).is_err());
}

#[test]
fn all_definitions_are_checked_but_only_manifest_modules_are_revisited() {
    let report = signed(COUNT);
    assert_eq!((report.files, report.selected), (2, 1));
    assert_eq!(
        (report.dex_bytes, report.selected_bytes, report.dex_capacity),
        (4164, 2924, 2924)
    );
    assert_eq!(report.classes, DexIndex::inspect(COUNT).unwrap().classes());
    assert_eq!(report.reads.page_calls, 2);
    assert_eq!(report.reads.digest_bytes, 32);
    assert_eq!(report.reads.cache_bytes, COUNT.len());
    assert!(report.retained_bytes() < report.dex_bytes);
    assert!(report.entries.iter().all(|e| e.file == 1));
    assert!(report.links.is_empty());
    assert!(format!("{report}").contains("Static links and selected provider checks"));
    let proof = crate::Package::inspect(COUNT.to_vec()).unwrap().signature();
    assert_eq!(
        proof,
        crate::Signature::V2(report.verified.certificate_sha256)
    );
}

#[test]
fn links_check_the_declaring_file_local_id_parent_and_inherited_signature() {
    let report = signed(STEPS);
    assert_eq!((report.files, report.selected, report.classes), (2, 2, 7));
    assert_eq!(report.dex_bytes, 3060);
    assert_eq!(report.selected_bytes, 3060);
    assert_eq!(report.dex_capacity, 2120);
    assert_eq!(report.links.len(), 2);
    let [init, create] = report.links.as_slice() else {
        unreachable!()
    };
    assert_eq!(
        (init.source, init.reference, init.target, init.method),
        (1, 1, 2, 2)
    );
    assert_eq!(init.name, "<init>");
    assert_eq!(init.requested, init.owner);
    assert!(init.owner.ends_with("/SectionActivity;"));
    assert_eq!(
        (
            create.source,
            create.reference,
            create.target,
            create.method
        ),
        (1, 2, 2, 4)
    );
    assert_eq!((create.name, create.signature), ("onCreate", BUNDLE));
    assert_eq!(create.requested, init.owner);
    assert!(create.owner.ends_with("/TitleActivity;"));

    let direct = signed(include_bytes!("../../../../tests/inherited/StepsMulti.apk"));
    assert_eq!(direct.links.len(), 2);
    assert_eq!((direct.links[1].reference, direct.links[1].method), (11, 3));
    assert_eq!(direct.links[1].requested, direct.links[1].owner);
}

#[test]
fn duplicates_in_a_secondary_module_and_excessive_class_text_fail() {
    let index = DexIndex::inspect(COUNT).unwrap();
    let mut directory = Directory::default();
    for n in 1..=2 {
        directory.index(n, &index.parts[1]).unwrap();
    }
    assert!(matches!(directory.finish(), Err(Error::Multidex)));
    let mut directory = Directory {
        declarations: NAME_BYTES,
        ..Directory::default()
    };
    assert!(matches!(
        directory.index(1, &index.parts[1]),
        Err(Error::Limit)
    ));
}

#[test]
fn a_second_pass_cannot_use_a_revoked_changed_or_unauthenticated_source() {
    let good = signed(STEPS);
    let last = good.reads.verification_calls + good.reads.page_calls;
    for fault in [1, good.reads.verification_calls + 1, last] {
        let mut calls = 0;
        let result = SignedModules::read_at(STEPS.len(), |at, out| {
            calls += 1;
            if calls == fault {
                return None;
            }
            read(STEPS, at, out)
        });
        assert_eq!(result.unwrap_err(), SignatureError::Input(Error::Storage));
        assert_eq!(calls, fault);
    }
    let mut calls = 0;
    let result = SignedModules::read_at(STEPS.len(), |at, out| {
        calls += 1;
        read(STEPS, at, out)?;
        if calls == last {
            out[0] ^= 1;
        }
        Some(out.len())
    });
    assert_eq!(result.unwrap_err(), SignatureError::Input(Error::Changed));
    let mut broken = STEPS.to_vec();
    broken[72] ^= 1;
    assert!(SignedModules::read_at(broken.len(), |at, out| read(&broken, at, out)).is_err());
    assert_eq!(
        SignedModules::read_at(orbita_zip::MAX_MANIFEST_REPORT + 1, |_, _| unreachable!())
            .unwrap_err(),
        SignatureError::Input(Error::Limit)
    );
}

#[test]
fn provider_with_storage_effects_cannot_be_reported_as_a_constant_pair() {
    let bytes = include_bytes!("../../../../tests/application/Application.apk");
    let report = signed(bytes);
    let e = report
        .entries
        .iter()
        .find(|e| e.role == "Provider")
        .unwrap();
    assert!(e.owner.ends_with("/JournalProvider;"));
    assert!(
        e.methods
            .iter()
            .any(|m| m.name == "onCreate" && m.code_units > 2)
    );
    assert!(e.provider.is_none());
    assert!(!format!("{report}").contains("Provider pair"));
    // An ordinary complete package has a separate seven-method check.
    crate::Package::inspect(bytes.to_vec())
        .unwrap()
        .installable()
        .unwrap();
}

#[test]
fn provider_entry_check_rejects_wrong_result_opcode_and_static_access() {
    let bytes = include_bytes!("../../../../tests/application/Application.apk");
    let mut class = DexIndex::inspect(bytes)
        .unwrap()
        .class("Ldev/orbita/application/JournalProvider;")
        .unwrap()
        .unwrap();
    let method = class
        .methods
        .iter_mut()
        .find(|m| m.name == "onCreate")
        .unwrap();
    let proto = Proto {
        descriptor: "()Z".into(),
        count: 0,
    };
    // Isolated verifier inputs, unrelated to the fixture's instruction bytes.
    let words = [0x12, 0x10, 0x0f, 0];
    let valid = [Op::Const(0, 1), Op::Return(Some(0))];
    provider::check_entry(method, &proto, 2, &words, &valid).unwrap();
    for invalid in [
        [Op::Const(0, 2), Op::Return(Some(0))],
        [Op::Const(0, 1), Op::Return(Some(1))],
        [Op::Const(0, 1), Op::Return(None)],
    ] {
        assert!(provider::check_entry(method, &proto, 2, &words, &invalid).is_err());
    }
    assert!(provider::check_entry(method, &proto, 2, &[0x12, 0x10, 0x11, 0], &valid).is_err());
    method.access |= 8;
    assert!(provider::check_entry(method, &proto, 2, &words, &valid).is_err());
}

#[test]
fn shared_descriptors_charge_every_reference_and_stay_in_one_member() {
    let index = DexIndex::inspect(STEPS).unwrap();
    let mut directory = Directory::default();
    directory.index(1, &index.parts[0]).unwrap();
    let first = &directory.rows;
    assert_eq!((first[0].ty, first[1].parent_id), (8, 8));
    assert_eq!(first[0].owner.at, first[1].parent.at);
    assert_eq!(first[2].parent.at, first[3].parent.at);
    assert_eq!(first[2].parent.at, first[4].parent.at);
    let account = |directory: &Directory| {
        directory
            .rows
            .iter()
            .map(|row| usize::from(row.owner.len) + usize::from(row.parent.len))
            .sum::<usize>()
    };
    assert_eq!(directory.referenced_bytes, account(&directory));
    assert_eq!(
        directory.referenced_bytes - directory.text.len(),
        "Ldev/orbita/stepsbase/BookActivity;".len() + 2 * OBJECT.len()
    );
    let previous = directory.text.len();
    directory.index(2, &index.parts[1]).unwrap();
    assert_eq!(directory.referenced_bytes, account(&directory));
    // A shared descriptor in another DEX keeps an independent local identity.
    assert_eq!(
        directory.rows[0].parent.get(&directory.text),
        directory.rows[6].owner.get(&directory.text)
    );
    assert!((directory.rows[6].owner.at as usize) >= previous);
    assert_eq!(directory.rows[5].owner.at, directory.rows[6].parent.at);
    directory.finish().unwrap();
    assert_eq!(
        directory
            .get("Ldev/orbita/reading/SectionActivity;")
            .unwrap()
            .file,
        2
    );
}

#[test]
fn descriptor_sharing_never_buys_a_larger_parse_budget() {
    let index = DexIndex::inspect(STEPS).unwrap();
    let mut measured = Directory::default();
    measured.index(1, &index.parts[0]).unwrap();
    let first = measured.referenced_bytes;
    assert!(first > measured.text.len());
    measured.index(2, &index.parts[1]).unwrap();
    // class_name also charges one terminator per occurrence in this DEX.
    let exact = POOL - measured.referenced_bytes - 2 * 2;
    for (extra, succeeds) in [(0, true), (1, false)] {
        let mut directory = Directory {
            referenced_bytes: exact + extra,
            ..Directory::default()
        };
        directory.index(1, &index.parts[0]).unwrap();
        let result = directory.index(2, &index.parts[1]);
        if succeeds {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Limit)));
        }
    }
    let mut directory = Directory::default();
    let mut slot = Span::default();
    let a = directory
        .intern(OBJECT.as_bytes(), Some(&mut slot))
        .unwrap();
    let b = directory.intern(OBJECT.as_bytes(), None).unwrap();
    assert_ne!(a.at, b.at);
    assert!(matches!(
        directory.intern(b"Ltest/Other;", Some(&mut slot)),
        Err(Bad)
    ));
}

#[test]
fn a_parent_slot_is_local_even_when_the_previous_dex_used_that_id_as_an_owner() {
    let first = DexIndex::inspect(STEPS).unwrap();
    let next =
        DexIndex::inspect(include_bytes!("../../../../tests/inherited/StepsMulti.apk")).unwrap();
    let mut directory = Directory::default();
    directory.index(1, &first.parts[0]).unwrap();
    let old = directory.rows.iter().find(|row| row.ty == 9).unwrap().owner;
    let first_count = directory.rows.len();
    directory.index(2, &next.parts[0]).unwrap();
    let child = &directory.rows[first_count];
    assert_eq!((child.file, child.parent_id), (2, 9));
    assert_eq!(
        old.get(&directory.text),
        "Ldev/orbita/stepsbase/PageActivity;"
    );
    assert_eq!(
        child.parent.get(&directory.text),
        "Ldev/orbita/inherited/BaseActivity;"
    );
    assert_ne!(child.parent.at, old.at);
}

#[test]
fn byte_sorted_directory_preserves_unicode_lookups_and_rejects_duplicate_owners() {
    let mut directory = Directory::default();
    fn insert(directory: &mut Directory, name: &str, file: u16) {
        let owner = directory.add(name.as_bytes()).unwrap();
        directory.rows.push(Class {
            owner,
            parent: Span::default(),
            flags: 0,
            file,
            ty: 1,
            parent_id: 0,
        });
    }
    let names = ["L猫;", "La/b;", "Lя;", "La;", "Lя/A;", "La/A;"];
    for (i, name) in names.iter().enumerate() {
        insert(&mut directory, name, (i + 1) as u16);
    }
    directory.finish().unwrap();
    let mut ordered = names;
    ordered.sort_unstable();
    assert!(
        directory
            .rows
            .iter()
            .map(|row| row.owner.get(&directory.text))
            .eq(ordered)
    );
    for (i, name) in names.iter().enumerate() {
        assert_eq!(directory.get(name).unwrap().file as usize, i + 1);
    }
    assert!(directory.get("LЯ;").is_none());
    insert(&mut directory, "Lя;", 7);
    assert_eq!(directory.finish(), Err(Error::Multidex));
}

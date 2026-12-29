use super::*;
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const DEST: &str = "/home/user/Android/dev.orbita.transit.apk";
const NAME: &str = "/home/user/Android/.storage/dev.orbita.transit.prs";
const BYTES: &[u8] = include_bytes!("../../../tests/transit/Transit.apk");

fn package() -> Package {
    Package::inspect(BYTES.to_vec()).unwrap()
}

fn volume() -> MemoryVolume {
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
    fs.create_dir_all("/home/user").unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    install(&mut fs, &package()).unwrap();
    fs
}

fn open(fs: &MemoryVolume) -> Activity {
    let p = package();
    assert!(p.uses_preferences());
    let profile = preferences(fs, &p).unwrap();
    p.launch_with(profile).unwrap()
}

fn noted(fs: &mut MemoryVolume, pos: usize) {
    let mut app = open(fs);
    app.click(pos).unwrap();
    assert!(app.needs_save());
    save_preferences(fs, &mut app).unwrap();
    assert!(!app.needs_save());
}

#[test]
fn android_preferences_persist_inside_an_installation_and_clear_on_removal() {
    let mut fs = volume();
    assert!(fs.read_file_path(NAME).is_err());
    assert_eq!(open(&fs).views()[0].text, "Choose a stop");
    noted(&mut fs, 19);
    assert_eq!(open(&fs).views()[0].text, "19 · West Farm");
    let p = package().with_language("ru");
    let values = preferences(&fs, &p).unwrap();
    assert_eq!(
        p.launch_with(values).unwrap().views()[0].text,
        "№ 19 · West Farm"
    );
    fs.select_desktop_home(1001, [1; 16], true).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(open(&fs).views()[0].text, "Choose a stop");
    noted(&mut fs, 4);
    assert_eq!(open(&fs).views()[0].text, "4 · Planetarium");
    remove(&mut fs, &package()).unwrap();
    assert!(fs.read_file_path(NAME).is_err());
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(open(&fs).views()[0].text, "19 · West Farm");
    remove(&mut fs, &package()).unwrap();
    assert!(fs.read_file_path(NAME).is_err());
    install(&mut fs, &package()).unwrap();
    assert_eq!(open(&fs).views()[0].text, "Choose a stop");
}

#[test]
fn android_pending_preferences_fail_on_switch_replacement_or_another_writer() {
    let mut fs = volume();
    let mut held = open(&fs);
    held.click(2).unwrap();
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut held), Err(Error::Changed));
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut held), Err(Error::Changed));
    let mut previous = open(&fs);
    previous.click(8).unwrap();
    noted(&mut fs, 5);
    assert_eq!(
        save_preferences(&mut fs, &mut previous),
        Err(Error::Changed)
    );
    let mut old = open(&fs);
    old.click(2).unwrap();
    let snapshot = preferences(&fs, &package()).unwrap();
    let mut changed = BYTES.to_vec();
    // Alter only the ZIP timestamp. Even a parseable alternate APK with
    // the same Java name cannot read the first installation's preferences.
    changed[10] ^= 1;
    fs.replace_file_path(DEST, &changed).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut old), Err(Error::Changed));
    let other = Package::inspect(changed).unwrap();
    assert_eq!(preferences(&fs, &other).err(), Some(Error::SignerInvalid));
    assert_eq!(
        other.launch_with(snapshot).err(),
        Some(Error::SignerInvalid)
    );
    fs.remove_path(DEST).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(open(&fs).views()[0].text, "Choose a stop");
}

#[test]
fn android_private_record_never_follows_a_link_or_deletes_decoy_data() {
    let mut fs = volume();
    let mut held = open(&fs);
    held.click(2).unwrap();
    let target = "/home/user/other";
    fs.create_dir_all(target).unwrap();
    fs.create_symlink_path(ROOT, target).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut held), Err(Error::Storage));
    assert_eq!(preferences(&fs, &package()).err(), Some(Error::Storage));
    fs.remove_path(ROOT).unwrap();
    fs.create_dir_all(ROOT).unwrap();
    let unrelated = "/home/user/readme";
    fs.replace_file_path(unrelated, b"owner data").unwrap();
    for hard in [false, true] {
        if hard {
            fs.create_hard_link_path(unrelated, NAME).unwrap();
        } else {
            fs.create_symlink_path(NAME, unrelated).unwrap();
        }
        assert_eq!(save_preferences(&mut fs, &mut held), Err(Error::Storage));
        assert_eq!(remove(&mut fs, &package()), Err(Error::Storage));
        assert_eq!(fs.read_file_path(unrelated).unwrap(), b"owner data");
        fs.remove_path(NAME).unwrap();
    }
    fs.replace_file_path(NAME, b"not a private record").unwrap();
    assert_eq!(remove(&mut fs, &package()), Err(Error::Storage));
    assert_eq!(fs.read_file_path(NAME).unwrap(), b"not a private record");
    assert_eq!(fs.read_file_path(DEST).unwrap(), BYTES);
    fs.remove_path(NAME).unwrap();
    noted(&mut fs, 1);
    let mut stale = open(&fs);
    stale.click(2).unwrap();
    fs.create_hard_link_path(NAME, "/home/user/copy").unwrap();
    assert_eq!(save_preferences(&mut fs, &mut stale), Err(Error::Storage));
}

#[test]
fn android_private_records_require_valid_length_unique_keys_and_plain_text() {
    let mut fs = volume();
    noted(&mut fs, 7);
    let data = fs.read_file_path(NAME).unwrap();
    let id = "dev.orbita.transit";
    assert_eq!(decode(&data, id, None).unwrap().data.len(), 3);
    for i in 0..data.len() {
        assert!(decode(&data[..i], id, None).is_err());
    }
    let mut extra = data.to_vec();
    extra.push(0);
    assert!(decode(&extra, id, None).is_err());
    let count = MAGIC.len() + 1 + id.len() + 32;
    let mut duplicate = data.to_vec();
    duplicate[count] *= 2;
    duplicate.extend_from_slice(&data[count + 1..]);
    assert!(decode(&duplicate, id, None).is_err());
    assert!(!key("../bad") && !key("..") && !plain("line\nbreak"));
    fs.replace_file_path(NAME, &[0; LIMIT + 1]).unwrap();
    assert_eq!(preferences(&fs, &package()).err(), Some(Error::Limit));
}

#[test]
fn private_file_records_survive_relaunch_are_bound_to_profile_and_ignore_cache() {
    let apk = include_bytes!("../../../tests/pocket/Pocket.apk");
    let package = || Package::inspect(apk.to_vec()).unwrap();
    let load = |fs: &MemoryVolume| {
        let pkg = package();
        assert!(pkg.uses_preferences());
        let prefs = preferences(fs, &pkg).unwrap();
        pkg.launch_with(prefs).unwrap()
    };
    let mut fs = volume();
    let id = "dev.orbita.pocket";
    let name = path(id).unwrap();
    install(&mut fs, &package()).unwrap();
    let mut a = load(&fs);
    let mut second = load(&fs);
    a.click(2).unwrap();
    a.private_values()
        .cache
        .insert("temporary".into(), Node::File(Arc::new(alloc::vec![42])));
    save_preferences(&mut fs, &mut a).unwrap();
    assert!(!a.needs_save());
    let mut reopened = load(&fs);
    assert_eq!(reopened.views()[1].text, "counter.bin  1");
    assert!(reopened.private_values().cache.is_empty());
    second.click(2).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut second), Err(Error::Changed));
    let valid = fs.read_file_path(&name).unwrap().to_vec();
    assert!(valid.starts_with(FILE_MAGIC));
    for n in 0..valid.len() {
        assert!(decode(&valid[..n], id, None).is_err());
    }
    assert!(decode(&valid, "dev.orbita.other", None).is_err());
    let mut foreign = valid.clone();
    let at = foreign.windows(8).position(|x| x == b"settings").unwrap();
    foreign[at] = b'/';
    assert!(decode(&foreign, id, None).is_err());
    reopened.click(2).unwrap();
    fs.select_desktop_home(1001, [1; 16], true).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(load(&fs).views()[1].text, "No saved file");
    assert_eq!(
        save_preferences(&mut fs, &mut reopened),
        Err(Error::Changed)
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(load(&fs).views()[1].text, "counter.bin  1");
    remove(&mut fs, &package()).unwrap();
    assert!(fs.read_file_path(&name).is_err());
    assert!(fs.read_file_path(NAME).is_err());
}

#[test]
fn inherited_application_restores_only_completed_launches_for_the_current_install() {
    let package = || {
        let apk = include_bytes!("../../../tests/launchbase/LaunchBase.apk");
        Package::inspect(apk.to_vec()).unwrap()
    };
    let launch = |fs: &MemoryVolume| {
        let p = package();
        let data = preferences(fs, &p).unwrap();
        p.launch_with(data).unwrap()
    };
    let mut fs = volume();
    install(&mut fs, &package()).unwrap();
    let mut first = launch(&fs);
    assert_eq!(first.views()[1].text, "0");
    assert!(first.needs_save());
    save_preferences(&mut fs, &mut first).unwrap();
    assert!(!first.needs_save());
    drop(first);

    // An error after attach has changed the in-memory ledger must not
    // publish those changes to the profile or advance the launch count.
    let mut data = preferences(&fs, &package()).unwrap();
    data.data
        .insert(("ledger".into(), "launches".into()), Scalar::Flag(false));
    assert!(matches!(package().launch_with(data), Err(Error::State)));
    let mut second = launch(&fs);
    assert_eq!(second.views()[1].text, "1");
    save_preferences(&mut fs, &mut second).unwrap();

    let mut stale = launch(&fs);
    assert_eq!(stale.views()[1].text, "2");
    fs.select_desktop_home(1001, [1; 16], true).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(save_preferences(&mut fs, &mut stale), Err(Error::Changed));
    assert_eq!(launch(&fs).views()[1].text, "0");
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(launch(&fs).views()[1].text, "2");
    remove(&mut fs, &package()).unwrap();
    install(&mut fs, &package()).unwrap();
    assert_eq!(launch(&fs).views()[1].text, "0");
}

#[test]
fn measure_saves_only_the_selected_size_and_delay_to_the_installed_profile() {
    let apk = include_bytes!("../../../tests/measure/Measure.apk");
    let image = &include_bytes!("../../../../../assets/wallpapers/glacier-arc.png")[..];
    let source = "/home/user/Изображения/Glacier.png";
    let package = || Package::inspect(apk.to_vec()).unwrap();
    let mut fs = volume();
    fs.create_dir_all("/home/user/Изображения").unwrap();
    fs.create_file_path(source, image).unwrap();
    let pkg = package();
    install(&mut fs, &pkg).unwrap();
    let name = path(&pkg.info().id).unwrap();
    assert!(pkg.uses_preferences());
    let initial = preferences(&fs, &pkg).unwrap();
    let mut app = pkg.with_language("en").launch_with(initial).unwrap();
    app.click(2).unwrap();
    app.media_result(None).unwrap();
    assert!(!app.needs_save());
    app.click(2).unwrap();
    let selected = fs.read_file_path(source).unwrap();
    app.media_result(Some(("image/png", selected))).unwrap();
    assert!(fs.read_file_path(&name).is_err());
    assert!(!app.needs_save());
    app.click(3).unwrap();
    assert_eq!(app.views()[1].text, "Saved size.txt");
    save_preferences(&mut fs, &mut app).unwrap();
    let n = image.len();
    let report = format!("{n} bytes\n{} ms at 128 kb/s\n", n.div_ceil(16)).into_bytes();
    let saved = preferences(&fs, &package()).unwrap();
    assert!(saved.data.is_empty() && saved.cache.is_empty());
    assert_eq!(saved.files.len(), 1);
    assert_eq!(saved.files["size.txt"], Node::File(Arc::new(report)));
    assert_eq!(fs.read_file_path(source).unwrap(), image);
    remove(&mut fs, &package()).unwrap();
    assert!(fs.read_file_path(&name).is_err());
    assert_eq!(fs.read_file_path(source).unwrap(), image);
}

#[test]
fn signed_blocks_checks_the_first_chunk_and_exact_boundaries_in_the_apk() {
    let mut app = Package::inspect(include_bytes!("../../../tests/blocks/Blocks.apk").to_vec())
        .unwrap()
        .with_language("en")
        .launch()
        .unwrap();
    let png = &include_bytes!("../../../../../assets/wallpapers/glacier-arc.png")[..];
    for n in [4096, 4097, 65536, 65537, crate::MAX_DROP_BYTES] {
        let mut bytes = png[..33].to_vec();
        bytes.resize(n, 0);
        app.click(2).unwrap();
        app.media_result(Some(("image/png", bytes))).unwrap();
        assert_eq!(
            app.views()[0].text,
            format!("{} blocks of 4 KiB", n.div_ceil(4096))
        );
        assert_eq!(
            app.views()[1].text,
            format!("{} blocks of 64 KiB", n.div_ceil(65536))
        );
        assert!(!app.needs_save());
    }
    // These pass the picker's PNG signature check. The unchanged DEX
    // reads the chunk header, rejects a malformed IHDR and clears the report.
    for offset in 8..=16 {
        let mut bytes = png[..33].to_vec();
        if offset == 16 {
            bytes.truncate(15);
        } else {
            bytes[offset] ^= 1;
        }
        app.click(2).unwrap();
        app.media_result(Some(("image/png", bytes))).unwrap();
        assert_eq!(app.views()[0].text, "Size unavailable");
        app.click(3).unwrap();
        assert!(!app.needs_save());
    }
    app.click(2).unwrap();
    assert!(
        app.media_result(Some(("image/png", alloc::vec![0; 64])))
            .is_err()
    );
    assert!(app.media_result(Some(("image/png", png.to_vec()))).is_err());
    assert!(!app.needs_save());
}

fn file_report(
    apk: &[u8],
    supplied: &str,
    filename: &str,
    replacement: &[u8],
    expected: impl FnOnce(&[u8]) -> (String, String, Vec<u8>),
) {
    let image = &include_bytes!("../../../../../assets/wallpapers/glacier-arc.png")[..];
    let source = "/home/user/Изображения/Glacier.png";
    let mut fs = volume();
    fs.create_dir_all("/home/user/Изображения").unwrap();
    fs.create_file_path(source, image).unwrap();
    fs.create_file_path(supplied, apk).unwrap();
    let pkg = Package::inspect_snapshot(super::super::snapshot(&fs, supplied).unwrap()).unwrap();
    assert!(pkg.info().permissions.is_empty());
    assert_eq!(pkg.info().dex_files, 2);
    assert!(matches!(pkg.signature(), crate::Signature::V2(_)));
    assert_eq!(pkg.compatible(), Ok(()));
    pkg.installable().unwrap();
    install(&mut fs, &pkg).unwrap();
    let installed = crate::installed_path(&pkg.info().id).unwrap();
    let name = path(&pkg.info().id).unwrap();
    let package = |fs: &orbita_fs::MemoryVolume| {
        Package::inspect_snapshot(super::super::snapshot(fs, &installed).unwrap()).unwrap()
    };
    let pkg = package(&fs);
    let mut app = pkg
        .with_language("en")
        .launch_with(preferences(&fs, &package(&fs)).unwrap())
        .unwrap();
    app.click(2).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "No file selected");
    assert!(!app.needs_save());
    app.click(2).unwrap();
    let selected = fs.read_file_path(source).unwrap();
    app.media_result(Some(("image/png", selected))).unwrap();
    assert!(fs.read_file_path(&name).is_err());
    assert!(!app.needs_save());
    let (first, second, report) = expected(image);
    assert_eq!(app.views()[0].text, first);
    assert_eq!(app.views()[1].text, second);
    app.click(3).unwrap();
    assert_eq!(app.views()[1].text, format!("Saved {filename}"));
    save_preferences(&mut fs, &mut app).unwrap();
    let saved = preferences(&fs, &package(&fs)).unwrap();
    assert!(saved.data.is_empty() && saved.cache.is_empty());
    assert_eq!(saved.files.len(), 1);
    assert_eq!(saved.files[filename], Node::File(Arc::new(report)));
    // A fresh launch discovers the previous report through Context.fileList
    // or File.listFiles. The next selection does not overwrite it.
    let mut reopened = package(&fs)
        .with_language("en")
        .launch_with(saved.clone())
        .unwrap();
    assert_eq!(reopened.views()[1].text, format!("Saved {filename}"));
    assert!(!reopened.needs_save());
    let mut another = image[..4097].to_vec();
    another[25] = 6;
    reopened.click(2).unwrap();
    reopened.media_result(Some(("image/png", another))).unwrap();
    assert!(!reopened.needs_save());
    assert_eq!(preferences(&fs, &package(&fs)).unwrap().files, saved.files);
    reopened.click(3).unwrap();
    assert_eq!(reopened.views()[1].text, format!("Saved {filename}"));
    assert!(reopened.needs_save());
    save_preferences(&mut fs, &mut reopened).unwrap();
    let updated = preferences(&fs, &package(&fs)).unwrap();
    assert!(updated.cache.is_empty() && updated.data.is_empty());
    assert_eq!(updated.files.len(), 1);
    assert_eq!(
        updated.files[filename],
        Node::File(Arc::new(replacement.to_vec()))
    );
    assert_ne!(updated.files, saved.files);
    let pkg = package(&fs);
    remove(&mut fs, &pkg).unwrap();
    assert!(fs.read_file_path(&name).is_err());
    assert_eq!(fs.read_file_path(source).unwrap(), image);
    assert_eq!(fs.read_file_path(supplied).unwrap(), apk);
}

#[test]
fn signed_blocks_uses_delegated_constructors_for_one_confirmed_file() {
    let apk = include_bytes!("../../../tests/blocks/Blocks.apk");
    file_report(
        apk,
        "/home/user/Blocks.apk",
        "blocks.txt",
        b"4097 bytes\n4 KiB: 2\n64 KiB: 1\n",
        |image| {
            let n = image.len();
            let (small, large) = (n.div_ceil(4096), n.div_ceil(65536));
            (
                format!("{small} blocks of 4 KiB"),
                format!("{large} blocks of 64 KiB"),
                format!("{n} bytes\n4 KiB: {small}\n64 KiB: {large}\n").into_bytes(),
            )
        },
    );
}

#[test]
fn signed_png_info_uses_two_local_integer_tables_on_one_confirmed_file() {
    let apk = include_bytes!("../../../tests/pnginfo/PngInfo.apk");
    file_report(
        apk,
        "/home/user/PngInfo.apk",
        "png-info.txt",
        b"RGB\nDepth 8\nType 6\nAlpha channel\n",
        |image| {
            assert_eq!(&image[24..26], &[8, 2]);
            (
                "RGB, 8 bit".into(),
                "No alpha channel".into(),
                b"RGB\nDepth 8\nType 2\nNo alpha channel\n".to_vec(),
            )
        },
    );
}

#[test]
fn signed_png_info_matches_both_entries_and_rejects_bad_header_values() {
    let mut app = Package::inspect(include_bytes!("../../../tests/pnginfo/PngInfo.apk").to_vec())
        .unwrap()
        .with_language("en")
        .launch()
        .unwrap();
    // The program inspects header bytes only. Other bytes, including the
    // pixel data and CRC, are irrelevant to these test vectors.
    let header = &include_bytes!("../../../../../assets/wallpapers/glacier-arc.png")[..33];
    for (depth, ty, expected, alpha) in [
        (1, 0, "Grayscale", false),
        (8, 2, "RGB", false),
        (4, 3, "Indexed", false),
        (8, 4, "Grayscale", true),
        (16, 6, "RGB", true),
        (8, 6, "RGB", true),
    ] {
        let mut bytes = header.to_vec();
        bytes[24..26].copy_from_slice(&[depth, ty]);
        app.click(2).unwrap();
        app.media_result(Some(("image/png", bytes))).unwrap();
        assert_eq!(app.views()[0].text, format!("{expected}, {depth} bit"));
        assert_eq!(
            app.views()[1].text,
            if alpha {
                "Alpha channel"
            } else {
                "No alpha channel"
            }
        );
    }
    for (depth, ty) in [(16, 3), (8, 1), (8, 5), (4, 2), (1, 4), (8, 255), (255, 3)] {
        let mut bytes = header.to_vec();
        bytes[24..26].copy_from_slice(&[depth, ty]);
        app.click(2).unwrap();
        app.media_result(Some(("image/png", bytes))).unwrap();
        assert_eq!(app.views()[0].text, "Invalid PNG header");
        app.click(3).unwrap();
        assert!(!app.needs_save());
    }
}

#[test]
fn signed_attachment_queries_one_confirmed_document_without_persisting_data() {
    let apk = include_bytes!("../../../tests/attach/Attachment.apk");
    let origin = "/home/user/Attachment.apk";
    let file = "/home/user/Документы/Note.txt";
    let bytes = b"Orbita\nLocal document\n";
    let mut fs = volume();
    fs.create_dir_all("/home/user/Документы").unwrap();
    fs.create_file_path(file, bytes).unwrap();
    fs.create_file_path(origin, apk).unwrap();
    let pkg = Package::inspect_snapshot(super::super::snapshot(&fs, origin).unwrap()).unwrap();
    assert_eq!(pkg.info().id, "dev.orbita.attach");
    assert!(pkg.info().permissions.is_empty());
    assert!(matches!(pkg.signature(), crate::Signature::V2(_)));
    assert_eq!(pkg.compatible(), Ok(()));
    pkg.installable().unwrap();
    install(&mut fs, &pkg).unwrap();
    let installed = crate::installed_path(&pkg.info().id).unwrap();
    let state = path(&pkg.info().id).unwrap();
    let pkg = Package::inspect_snapshot(super::super::snapshot(&fs, &installed).unwrap()).unwrap();
    let mut app = pkg.with_language("en").launch().unwrap();
    assert_eq!(app.views()[4].text, "Choose file");
    app.click(4).unwrap();
    assert_eq!(app.media_request().unwrap().mime(), "*/*");
    assert!(app.views()[5].text.is_empty());
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Selection cancelled");
    assert!(app.views()[1].text.is_empty() && app.views()[5].text.is_empty());
    app.click(4).unwrap();
    app.media_document(
        "Note.txt",
        "text/plain",
        fs.read_file_path(file).unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(
        app.views()[0].text,
        format!("text/plain · {} bytes", bytes.len())
    );
    assert_eq!(app.views()[1].text, "Prefix 79 · 114 · 98 · 105");
    assert_eq!(app.views()[5].text, "Note.txt");
    assert!(!app.needs_save());
    assert!(app.media_request().is_none());
    assert!(
        app.media_document("second.txt", "text/plain", bytes.to_vec(), None)
            .is_err()
    );
    assert_eq!(fs.read_file_path(file).unwrap(), bytes);
    assert_eq!(fs.read_file_path(origin).unwrap(), apk);
    assert_eq!(fs.read_file_path(&installed).unwrap(), apk);
    assert!(fs.read_file_path(&state).is_err());
}

#[test]
fn signed_reports_decline_a_directory_target_without_replacing_the_previous_entry() {
    let image = &include_bytes!("../../../../../assets/wallpapers/glacier-arc.png")[..];
    for (apk, name) in [
        (
            &include_bytes!("../../../tests/blocks/Blocks.apk")[..],
            "blocks.txt",
        ),
        (
            &include_bytes!("../../../tests/pnginfo/PngInfo.apk")[..],
            "png-info.txt",
        ),
    ] {
        let mut fs = volume();
        let package = || Package::inspect(apk.to_vec()).unwrap();
        install(&mut fs, &package()).unwrap();
        let mut old = preferences(&fs, &package()).unwrap();
        old.files.insert(name.into(), Node::Directory);
        old.files
            .insert(format!("{name}/old"), Node::File(Arc::new(alloc::vec![7])));
        let original = old.files.clone();
        let mut app = package().with_language("en").launch_with(old).unwrap();
        assert_ne!(app.views()[1].text, format!("Saved {name}"));
        app.click(2).unwrap();
        app.media_result(Some(("image/png", image.to_vec())))
            .unwrap();
        app.click(3).unwrap();
        assert_eq!(app.views()[1].text, "Could not save");
        assert!(!app.needs_save());
        assert_eq!(app.private_values().files, original);
        assert!(app.private_values().cache.is_empty());
    }
}

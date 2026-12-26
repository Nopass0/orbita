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
    assert_eq!(other.launch_with(snapshot).err(), Some(Error::SignerInvalid));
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

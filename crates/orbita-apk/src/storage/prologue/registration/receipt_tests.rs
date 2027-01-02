//! Lower-level publication tests with a small, genuinely signed fixture.
//! The stream UI remains restricted to large packages.
use super::*;
use crate::activity::prologue::checked_reference_paths;
use crate::{Package, storage};
use record::Kind;

const ID: &str = "dev.orbita.application";
const CANONICAL: &str = "/home/user/Android/dev.orbita.application.apk";
const PRIVATE: &str = "/home/user/Android/.storage/dev.orbita.application.prs";

fn plan(fs: &mut MemoryVolume) -> Bootstrap {
    prepare_file(fs, 1000, HOME, SOURCE, true).unwrap()
}

fn installed() -> (MemoryVolume, Bootstrap) {
    let mut fs = volume(1024);
    let mut program = plan(&mut fs);
    record::publish(&mut fs, 1000, &mut program, Kind::Installation).unwrap();
    (fs, program)
}

fn cold(fs: &mut MemoryVolume) -> Result<Bootstrap> {
    let mut program = plan(fs);
    let files = program.loader()?.files;
    let a = program.attach.as_mut().unwrap();
    let receipt = record::reviewed(
        fs,
        &a.source,
        &program.package,
        program.version_code,
        files,
        &program.verified,
    )?
    .ok_or(Error::Changed)?;
    a.file.as_mut().unwrap().register(receipt)?;
    Ok(program)
}

fn paths(program: &Bootstrap) {
    let file = program.attach.as_ref().unwrap().file.as_ref().unwrap();
    assert!(file.installed_reference());
    assert_eq!(file.installed_size(), Ok(APP.len()));
    assert_eq!(
        checked_reference_paths(program),
        Ok((
            "/data/app/dev.orbita.application/base.apk".into(),
            "/data/user/0/dev.orbita.application".into(),
        ))
    );
}

#[test]
fn attach_contract_rejects_malformed_arguments_registrations_and_an_incomplete_api() {
    let (mut fs, plan) = installed();
    let mut session = ProbeSession::default();
    let rev = fs.revision();
    for input in [
        "0",
        "3",
        "4",
        "19",
        "20",
        "21",
        "256",
        "+19",
        "019",
        "19 ",
        "19 --open",
        "../19",
        "",
    ] {
        let provider = format!("apk-prologue --providers {input} {ID}");
        assert!(
            session
                .dispatch(&mut fs, 1000, HOME, &provider, no_entry)
                .is_err()
        );
        let command = format!("apk-prologue --contract {input} {ID}");
        assert!(
            session
                .dispatch(&mut fs, 1000, HOME, &command, no_entry)
                .is_err()
        );
        assert!(plan.attach.as_ref().unwrap().contract.is_none());
        assert!(plan.installed_attach_contract().unwrap().is_none());
        assert!(session.slot.is_none());
        assert_eq!(fs.revision(), rev);
    }
    record::remove(&mut fs, 1000, ID, Kind::Installation).unwrap();
    session
        .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
        .unwrap();
    let provider = format!("apk-prologue --providers 19 {ID}");
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, &provider, no_entry)
            .is_err()
    );
    let command = format!("apk-prologue --contract 19 {ID}");
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, &command, no_entry)
            .is_err()
    );
    let (_, text) = session
        .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
        .unwrap();
    assert!(text.contains("reused=true"));
    assert!(
        session
            .slot
            .as_ref()
            .unwrap()
            .plan
            .attach
            .as_ref()
            .unwrap()
            .contract
            .is_none()
    );
}

#[test]
fn installed_reference_is_owner_only_and_registration_commands_cannot_open_or_remove_it() {
    let (mut fs, program) = installed();
    let bytes = fs.read_file_path(REF).unwrap();
    assert!(bytes.starts_with(b"ORBREF\x02"));
    let revision = fs.revision();
    paths(&program);
    paths(&cold(&mut fs).unwrap());
    assert!(record::reopen(&mut fs, 1000, ID).is_err());
    assert!(record::remove(&mut fs, 1000, ID, Kind::Registration).is_err());
    assert_eq!(fs.revision(), revision);
    record::remove(&mut fs, 1000, ID, Kind::Installation).unwrap();
    assert_eq!(checked_reference_paths(&program), Err(Error::Changed));
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), APP);
    let mut legacy = plan(&mut fs);
    record::publish(&mut fs, 1000, &mut legacy, Kind::Registration).unwrap();
    assert!(fs.read_file_path(REF).unwrap().starts_with(b"ORBREF\x01"));
    for old in [legacy, cold(&mut fs).unwrap()] {
        inspect(&old).unwrap();
        assert_eq!(checked_reference_paths(&old), Err(Error::Storage));
    }
    assert!(record::remove(&mut fs, 1000, ID, Kind::Installation).is_err());
}

#[test]
fn installed_reference_rechecks_record_owner_source_and_conflicting_names() {
    for case in 0..10 {
        let (mut fs, program) = installed();
        paths(&program);
        let mut record = fs.read_file_path(REF).unwrap().to_vec();
        match case {
            0 => fs.replace_file_path(REF, &record).unwrap(),
            1 => fs.replace_file_path(SOURCE, APP).unwrap(),
            2 => fs.set_owner_path(REF, 1001, 1001).unwrap(),
            3 => fs
                .set_permissions_path(REF, InodePermissions(0o644))
                .unwrap(),
            4 => fs.replace_file_path(CANONICAL, APP).unwrap(),
            5 => {
                fs.create_dir_all("/home/user/Android/.storage").unwrap();
                fs.replace_file_path(PRIVATE, b"untrusted").unwrap();
            }
            6..=9 => {
                let fields = 7 + 4 + ID.len() + 1;
                let index = [6, fields, fields + 17, fields + 49][case - 6];
                record[index] ^= 4;
                fs.replace_file_path(REF, &record).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(
            checked_reference_paths(&program),
            Err(Error::Changed),
            "case {case}"
        );
        if case <= 1 {
            paths(&cold(&mut fs).unwrap());
        } else {
            assert!(cold(&mut fs).is_err(), "case {case}");
        }
    }
}

#[test]
fn installed_reference_requires_matching_live_private_state_on_cold_reopen() {
    // Save genuine state in an independent volume using the normal installer.
    let mut original = volume(1024);
    storage::install(&mut original, &Package::inspect(APP.to_vec()).unwrap()).unwrap();
    let pkg = Package::inspect_snapshot(storage::snapshot(&original, CANONICAL).unwrap()).unwrap();
    let prefs = storage::preferences(&original, &pkg).unwrap();
    let mut app = pkg.launch_with(prefs).unwrap();
    storage::save_preferences(&mut original, &mut app).unwrap();
    let mut saved = original.read_file_path(PRIVATE).unwrap().to_vec();
    let (mut fs, program) = installed();
    fs.create_dir_all("/home/user/Android/.storage").unwrap();
    fs.replace_file_path(PRIVATE, &saved).unwrap();
    assert_eq!(checked_reference_paths(&program), Err(Error::Changed));
    let fresh = cold(&mut fs).unwrap();
    paths(&fresh);
    fs.replace_file_path(PRIVATE, &saved).unwrap();
    assert_eq!(checked_reference_paths(&fresh), Err(Error::Changed));
    paths(&cold(&mut fs).unwrap());
    saved[9 + ID.len()] ^= 1;
    fs.replace_file_path(PRIVATE, &saved).unwrap();
    assert!(cold(&mut fs).is_err());
    assert_eq!(fs.read_file_path(PRIVATE).unwrap(), saved);
}

#[test]
fn installed_reference_preferences_keep_defaults_and_never_create_private_data() {
    let (mut fs, program) = installed();
    let digest = program.verified.file_sha256;
    let file = program.attach.as_ref().unwrap().file.as_ref().unwrap();
    let rev = fs.revision();
    assert!(fs.stat_path_nofollow(PRIVATE).is_err());
    let store = file.private_store(ID, &digest, "settings").unwrap();
    assert_eq!(store.flag("enabled", false), Ok(false));
    assert_eq!(store.flag("enabled", true), Ok(true));
    assert!(store.flag("../enabled", true).is_err());
    assert!(file.private_store(ID, &digest, "../other").is_err());
    assert!(
        file.private_store("dev.orbita.other", &digest, "settings")
            .is_err()
    );
    assert!(file.private_store(ID, &[0; 32], "settings").is_err());
    assert_eq!(fs.revision(), rev);
    assert!(fs.stat_path_nofollow(PRIVATE).is_err());
    fs.create_dir_all("/home/user/Android/.storage").unwrap();
    assert_eq!(store.flag("enabled", true), Err(Error::Changed));
    let active = cold(&mut fs).unwrap();
    let file = active.attach.as_ref().unwrap().file.as_ref().unwrap();
    let absent = file.private_store(ID, &digest, "settings").unwrap();
    assert_eq!(absent.flag("enabled", true), Ok(true));
    fs.replace_file_path(PRIVATE, b"untrusted").unwrap();
    assert_eq!(absent.flag("enabled", true), Err(Error::Changed));
    assert!(cold(&mut fs).is_err());
}

#[test]
fn installed_reference_preferences_recheck_kind_owner_and_exact_version() {
    use crate::activity::preferences::Scalar;
    let mut original = volume(1024);
    storage::install(&mut original, &Package::inspect(APP.to_vec()).unwrap()).unwrap();
    let pkg = Package::inspect_snapshot(storage::snapshot(&original, CANONICAL).unwrap()).unwrap();
    let mut prefs = storage::preferences(&original, &pkg).unwrap();
    for (name, key, value) in [
        ("settings", "enabled", Scalar::Flag(true)),
        ("quiet", "enabled", Scalar::Flag(false)),
        ("settings", "count", Scalar::Integer(3)),
    ] {
        prefs.data.insert((name.into(), key.into()), value);
    }
    prefs.dirty = true;
    let mut app = pkg.launch_with(prefs).unwrap();
    storage::save_preferences(&mut original, &mut app).unwrap();
    let data = original.read_file_path(PRIVATE).unwrap().to_vec();
    let (mut fs, _plan) = installed();
    fs.create_dir_all("/home/user/Android/.storage").unwrap();
    fs.replace_file_path(PRIVATE, &data).unwrap();
    let program = cold(&mut fs).unwrap();
    let file = program.attach.as_ref().unwrap().file.as_ref().unwrap();
    let digest = program.verified.file_sha256;
    let rev = fs.revision();
    let store = file.private_store(ID, &digest, "settings").unwrap();
    assert_eq!(store.flag("enabled", false), Ok(true));
    assert_eq!(store.flag("other", false), Ok(false));
    assert_eq!(store.flag("count", true), Err(Error::Framework));
    assert_eq!(
        file.private_store(ID, &digest, "quiet")
            .unwrap()
            .flag("enabled", true),
        Ok(false)
    );
    assert!(
        file.private_store("dev.orbita.other", &digest, "settings")
            .is_err()
    );
    assert_eq!(fs.revision(), rev);
    fs.replace_file_path(PRIVATE, &data).unwrap();
    assert_eq!(store.flag("enabled", false), Err(Error::Changed));
    assert!(file.private_store(ID, &digest, "settings").is_err());
    let mut registry = volume(1024);
    let mut registered = plan(&mut registry);
    record::publish(&mut registry, 1000, &mut registered, Kind::Registration).unwrap();
    let source = registered.attach.as_ref().unwrap().file.as_ref().unwrap();
    assert!(source.private_store(ID, &digest, "settings").is_err());
}

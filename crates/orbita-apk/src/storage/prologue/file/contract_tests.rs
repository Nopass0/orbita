//! The host validates actual installed service contracts and native text.
//! No CPU entry, source edits, substitute registers or skipped callbacks.
use super::*;
use crate::activity::prologue::checked_reference_paths;

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_attach_contract_scoped_to_one_installed_source() {
    const COMMAND: &str = "apk-prologue --contract 19 org.telegram.messenger.beta";
    let (mut fs, source) = volume();
    let mut session = ProbeSession::default();
    let absent = |_: &Bootstrap| -> Result<(u32, String)> { panic!("unbound contract") };
    assert!(
        session
            .dispatch(&mut fs, 1000, "/", COMMAND, absent)
            .is_err()
    );
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);

    let mut card = preview(&fs, PATH).unwrap();
    while !card.advance() {
        assert!(card.percent() < 100);
    }
    assert_eq!(card.info.min_sdk, Some(19));
    let mut stream = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
    stream.verify_dex().unwrap();
    assert_eq!(stream.apply(&mut fs, StreamAction::Install), Ok(None));
    let ordinary = stream.linked_for_test();
    let version = fs.revision();
    let reads = source.calls.load(Ordering::Relaxed);
    assert_eq!(ordinary.loader().unwrap().min_sdk, Some(19));
    for api in [0, 3, 4, 13, 14, 18, 21, 255] {
        assert_eq!(
            ordinary.checked_attach_contract(api).err(),
            Some(Error::Framework)
        );
    }
    for api in [19, 20] {
        assert!(ordinary.checked_attach_contract(api).is_ok());
    }
    assert!(
        session
            .dispatch(&mut fs, 1001, "/", COMMAND, absent)
            .is_err()
    );
    assert_eq!(source.calls.load(Ordering::Relaxed), reads);

    let mut visited = false;
    session
        .dispatch(&mut fs, 1000, "/", COMMAND, |plan| {
            visited = true;
            let loader = plan.loader()?;
            assert_eq!(
                (loader.min_sdk, loader.files, loader.classes()),
                (Some(19), 6, 32710)
            );
            assert_eq!(loader.verified, ordinary.verified);
            assert!(plan.attach.as_ref().unwrap().contract.is_some());
            assert!(plan.checked_attach_contract(20).is_err());
            assert_eq!(plan.early.as_ref().unwrap().sdk, Some((45, 0)));
            assert_eq!(
                checked_reference_paths(plan),
                Ok((
                    "/data/app/org.telegram.messenger.beta/base.apk".into(),
                    "/data/user/0/org.telegram.messenger.beta".into()
                ))
            );
            let image = plan.native_image()?;
            assert_eq!(image.code().len(), 6561);
            assert_eq!(image.starts.load(Ordering::Relaxed), 0);
            assert_eq!(image.code(), ordinary.native_image()?.code());
            Ok((0, String::new()))
        })
        .unwrap();
    assert!(visited);
    assert_eq!(fs.revision(), version);
    assert!(ordinary.attach.as_ref().unwrap().contract.is_none());
    assert_eq!(ordinary.early.as_ref().unwrap().sdk, Some((45, 0)));
    assert_eq!(
        crate::activity::prologue::startup_property("java.vm.version"),
        Ok(None)
    );
    assert_eq!(stream.apply(&mut fs, StreamAction::Remove), Ok(None));
    assert!(
        session
            .dispatch(&mut fs, 1000, "/", COMMAND, absent)
            .is_err()
    );
    std::println!(
        "verified signed minSdk 19 and installed attach APIs 19/20, platform SDK 0, same signed six-DEX loader and identical native text, no host entry"
    );
}

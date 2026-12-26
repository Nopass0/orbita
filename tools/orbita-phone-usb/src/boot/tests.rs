use super::*;
use crate::{
    discover::mock::{FAST_ID, Mock},
    profile::tests::demo,
    transport::Response,
};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Loader {
    boots: Cell<usize>,
    changes: Cell<bool>,
    refused: Cell<bool>,
    disconnected: Cell<bool>,
    file: RefCell<Option<PathBuf>>,
    digest: RefCell<String>,
}

impl Transport for Loader {
    fn query(&self, r: Request<'_>) -> Result<Response> {
        match r {
            Request::Boot(serial, path) => {
                assert_eq!(serial, FAST_ID);
                self.boots.set(self.boots.get() + 1);
                self.file.replace(Some(path.to_owned()));
                self.digest.replace(fingerprint(&fs::read(path).unwrap()));
                Ok(Response {
                    ok: !self.refused.get(),
                    stdout: "".into(),
                    stderr: "".into(),
                })
            }
            Request::Devices(_) if self.disconnected.get() => Mock::Absent.query(r),
            Request::Devices(_) if self.changes.get() => {
                let mut response = Mock::Loader.query(r)?;
                response.stdout = response.stdout.replace("usb:1-7", "usb:3-1");
                Ok(response)
            }
            _ => Mock::Loader.query(r),
        }
    }
}

#[test]
fn cancellation_or_device_change_never_delivers_bytes() {
    let bus = Loader::default();
    let p = demo();
    assert_eq!(run(&bus, &p, |_| false), Err(CANCEL));
    assert!(
        run(&bus, &p, |_| {
            bus.changes.set(true);
            true
        })
        .is_err()
    );
    assert!(
        run(&bus, &p, |_| {
            bus.disconnected.set(true);
            true
        })
        .is_err()
    );
    assert_eq!(bus.boots.get(), 0);
    assert!(bus.file.borrow().is_none());
}

#[test]
fn locked_bootloader_fastbootd_or_missing_device_cannot_even_prompt() {
    let p = demo();
    for sdk in [Mock::Locked, Mock::Fastbootd, Mock::Absent, Mock::Android] {
        assert!(run(&sdk, &p, |_| panic!("ineligible user prompt")).is_err());
    }
}

#[test]
fn approved_transfer_is_single_use_bound_to_digest_and_staging_is_removed() {
    let p = demo();
    for refused in [true, false] {
        let bus = Loader::default();
        bus.refused.set(refused);
        let result = run(&bus, &p, |prompt| {
            assert_eq!(
                prompt,
                format!("BOOT mock-arm {}", &p.review().image_sha256[..16])
            );
            true
        });
        assert_eq!(result.is_ok(), !refused);
        assert_eq!(bus.boots.get(), 1);
        assert_eq!(bus.digest.borrow().as_str(), p.review().image_sha256);
        let path = bus.file.borrow();
        let staged = path.as_ref().unwrap();
        assert!(!staged.exists());
        assert!(!staged.parent().unwrap().exists());
    }
}

#[test]
fn changed_staging_is_rejected_even_at_the_original_length() {
    let p = demo();
    let stage = Staged::write(&p).unwrap();
    let mut modified = p.bytes().to_vec();
    modified[100] ^= 1;
    fs::write(&stage.file, modified).unwrap();
    assert!(stage.check(&p).is_err());
}

//! The scanner may keep data only for one explicit admission. A digest
//! hit on a subsequent launch has no bytes to offer and does no new I/O.
use super::{Arc, FileSource, SourceTcp, Startup};
use crate::runtime::console::linked::SourceWindow;

impl SourceTcp {
    /// Opt in to retaining bounded R and RW prefixes of this exact main
    /// while checking its complete digest. No allocation or file access.
    pub fn retain_startup(&mut self, program: &SourceWindow, free: usize) {
        if self.ready()
            || self.read != 0
            || !self.live()
            || program
                .disk_source()
                .is_none_or(|f| !Arc::ptr_eq(f, &self.file))
            || self.profile.path.strip_prefix("/programs/") != Some(program.name())
        {
            return;
        }
        if let Some((read, write)) = program.initial_ranges() {
            self.startup = Startup::new(&self.file, read, write, free);
        }
    }

    pub(super) fn admit_capture(
        mut self,
        name: &str,
        source: &Arc<dyn FileSource>,
    ) -> Result<Option<Arc<Startup>>, &'static str> {
        let captured = self.startup.take();
        self.admit(name, source)?;
        Ok(captured.filter(|w| w.matches(source)).map(Arc::new))
    }

    pub(super) fn admit_window(
        self,
        mut program: SourceWindow,
    ) -> Result<(SourceWindow, Option<Arc<Startup>>), &'static str> {
        let source = program.disk_source().ok_or(super::DENIED)?;
        let startup = self.admit_capture(program.name(), source)?;
        if let Some(data) = &startup {
            program.retain_initial(data);
        }
        Ok((program, startup))
    }
}

#[cfg(test)]
#[cfg(feature = "source-r128")]
#[test]
#[ignore = "requires the original ORBITA_TELEGRAM_EXECUTABLE, read only"]
fn one_pass_original_reuses_r_and_rw_without_launching_code() {
    use super::{CHUNK, PAIR};
    use crate::store::desktop::file::DesktopFile;
    use alloc::vec::Vec;
    use orbita_fs::FsError;
    use sha2::{Digest, Sha256};
    use std::{fs::File, io::Read, sync::Mutex};

    // Only sequential reads are supported. A second request for any
    // input byte would fail this test even if it reached a host cache.
    struct Stream(Mutex<(File, usize)>);
    impl FileSource for Stream {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("unexpected whole-file allocation")
        }

        fn range_len(&self) -> Option<usize> {
            Some(279_234_536)
        }

        fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
            let mut state = self.0.lock().unwrap();
            assert_eq!(at, state.1);
            state.0.read_exact(out).unwrap();
            state.1 += out.len();
            Ok(out.len())
        }

        fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
            assert_eq!(out.len(), PAIR);
            self.read_at(at, out).map(Some)
        }
    }

    let input = File::open(std::env::var_os("ORBITA_TELEGRAM_EXECUTABLE").unwrap()).unwrap();
    let bytes = Arc::new(Stream(Mutex::new((input, 0))));
    let source: Arc<dyn FileSource> = bytes.clone();
    let mut check = SourceTcp::begin("/programs/Telegram", source.clone()).unwrap();
    // The offsets in the 7.5.4 fixture belong only to this test. A real
    // launch gets its ranges from the validated plan in SourceWindow.
    let ro = 0x9fdc000..0x9fdc000 + 0x5b83190;
    let rw = 0xfb5f1c0..0xfb5f1c0 + 0x7af800;
    check.startup = Startup::new(&source, ro.clone(), rw.clone(), usize::MAX);
    while !check.advance(|| 0).unwrap() {}
    let captured = check.admit_capture("Telegram", &source).unwrap().unwrap();
    let mut mapped = DesktopFile::open(source).unwrap();
    mapped.startup = Some(Arc::downgrade(&captured));

    let mut digest = Sha256::new();
    for index in 0..128 {
        let at = ro.start + index * PAIR;
        assert_eq!(
            mapped.visit_primary_pair(at..at + PAIR, |data| {
                digest.update(data);
                Ok(())
            }),
            Ok(Some(()))
        );
    }
    assert_eq!(
        digest.finalize_reset()[..],
        [
            43, 181, 11, 21, 20, 203, 42, 67, 194, 216, 100, 122, 196, 174, 198, 204, 8, 109, 255,
            66, 200, 229, 176, 14, 134, 15, 14, 242, 226, 147, 26, 55,
        ]
    );
    let mut at = rw.start;
    while at < rw.end {
        let prefix = at % 4096;
        let end = rw
            .end
            .min(at + if prefix == 0 { CHUNK } else { 4096 - prefix });
        mapped
            .visit(at..end, prefix, |data| {
                assert!(data[..prefix].iter().all(|&x| x == 0));
                digest.update(&data[prefix..]);
                Ok(())
            })
            .unwrap();
        at = end;
    }
    assert_eq!(
        digest.finalize()[..],
        [
            24, 199, 151, 60, 139, 128, 92, 245, 219, 218, 116, 131, 48, 210, 199, 209, 97, 217,
            111, 191, 206, 109, 115, 132, 146, 61, 8, 90, 243, 201, 225, 67,
        ]
    );
    let mut state = bytes.0.lock().unwrap();
    assert_eq!(state.1, 279_234_536);
    assert_eq!(state.0.read(&mut [0]).unwrap(), 0);
}

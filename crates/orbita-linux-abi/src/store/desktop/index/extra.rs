//! Exactly one supplemental archive may accompany the normal verified
//! system. Never let its directory replace a name, link or loader.
use super::{
    BAD, DesktopFile, Indexed, LIB, Range, Rc, Reader, Vec, immutable_directory, library,
};
use crate::memory;
use orbita_compat::native::image::source::{DesktopSupplement, EXTRA_BYTES};

pub(super) const LIST: &str = include_str!("../../../../profiles/source-desktop-extra.list");
const DIRECT: u64 = 0x07_f220_0000;
pub(super) type Supplement = Indexed<EXTRA_BYTES>;

pub(super) fn open(
    base: &Indexed, pair: DesktopSupplement,
) -> Result<Rc<Supplement>, &'static str> {
    let file = DesktopFile::open(pair.archive().clone()).map_err(|_| BAD)?;
    let reader = Supplement::parse(pair.index().clone(), file, 28, 0)?;
    verify(base, &reader, LIST)?;
    Ok(Rc::new(reader))
}

pub(super) fn verify(base: &Indexed, extra: &Supplement, list: &str) -> Result<(), &'static str> {
    let mut direct = 0u64;
    let mut modules = extra.directory.files.iter();
    for row in list.lines().filter(|line| !line.starts_with('#')) {
        let mut fields = row.split_ascii_whitespace();
        let bit = fields.next().ok_or(BAD)?;
        if bit != "-" {
            let mask = 1u64.checked_shl(bit.parse().map_err(|_| BAD)?).ok_or(BAD)?;
            if mask & direct != 0 || mask & DIRECT == 0 {
                return Err(BAD);
            }
            direct |= mask;
        }
        fields.next().filter(|s| s.starts_with("deb-")).ok_or(BAD)?;
        let name = fields.next().ok_or(BAD)?;
        let (path, extent) = modules.next().ok_or(BAD)?;
        if !library(path) || path.strip_prefix(LIB) != Some(name) || name.contains('/')
            || base.directory.files.contains_key(path) || base.directory.links.contains_key(path)
        {
            return Err(BAD);
        }
        immutable_directory(extra.prefix(extent)?, extent.len(), |_, _, _, _, _| {})?;
        // The manifest also binds the DT_NEEDED edges checked by the host
        // builder. Follow base aliases only through its own pinned directory.
        for dependency in fields {
            if dependency == name || dependency.contains('/') {
                return Err(BAD);
            }
            let key = [LIB, dependency].concat();
            if !extra.directory.files.contains_key(&key) {
                let target = base.directory.file(&key)?;
                if !base.prefix(&target)?.starts_with(b"ORBIMG\x04\x01") {
                    return Err(BAD);
                }
            }
        }
    }
    if direct != DIRECT || modules.next().is_some() || !base.authorized() || !extra.authorized() {
        return Err(BAD);
    }
    Ok(())
}

struct Both {
    base: Rc<Indexed>,
    extra: Rc<Supplement>,
}

pub(super) fn both(base: Rc<Indexed>, extra: Rc<Supplement>) -> Rc<dyn Reader> {
    Rc::new(Both { base, extra })
}

impl Reader for Both {
    fn io_usage(&self) -> Option<(u64, u64)> {
        let (a, b) = self.base.io_usage()?;
        let (c, d) = self.extra.io_usage()?;
        Some((a.saturating_add(c), b.saturating_add(d)))
    }

    fn failed(&self) -> bool {
        self.base.failed() || self.extra.failed()
    }

    fn authorized(&self) -> bool {
        self.base.authorized() && self.extra.authorized()
    }

    fn load(
        &self, name: &str, range: Range<usize>, rights: Option<u32>,
    ) -> memory::Result<Option<Vec<u8>>> {
        if !self.authorized() {
            return Err(5);
        }
        let result = if self.extra.directory.files.contains_key(name) {
            self.extra.load(name, range, rights)
        } else {
            self.base.load(name, range, rights)
        };
        if !self.authorized() {
            return Err(5);
        }
        result
    }
}

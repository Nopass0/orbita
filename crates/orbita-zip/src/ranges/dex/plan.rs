//! One bounded index for a manifest review followed by a separately
//! authenticated DEX scan. Do not retain input buffers or a source handle.
use super::*;

struct Candidate<F> {
    archive: AndroidDex<F, 32>,
    eligible: bool,
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Prefix for Candidate<F> {
    fn read<'a>(&'a mut self, at: usize, out: &'a mut [u8]) -> Result<&'a [u8]> {
        self.archive.read(at, out)
    }

    fn member(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        self.archive.source.member(name, offset, entry)?;
        // A bad DEX name disqualifies the index but must not hide a
        // later manifest or prevent structural checks of other headers.
        if self.eligible {
            self.eligible = self.archive.record(name, offset, entry).is_ok();
        }
        Ok(())
    }
}

/// Original member locations for one stable ZIP32 file. This index
/// confers no authenticity or permission to install. Neither the reader
/// nor any payload is retained, and the index can only be consumed once.
pub struct AndroidModulePlan {
    size: usize,
    layout: crate::Layout,
    manifest: Member,
    members: [Option<Member>; 32],
    count: usize,
    provider: Option<alloc::boxed::Box<provider::AndroidProviderFiles>>,
}

impl AndroidModulePlan {
    /// As [crate::android_manifest_layout_at], also collecting the offsets
    /// required by [AndroidModules::with_provider_files] during the same
    /// header walk. If DEX names or size limits fail, a manifest report is
    /// still possible but no plan is returned. No DEX data is decoded.
    pub fn report<T>(
        size: usize,
        read_at: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        report: impl FnOnce(&[u8], &mut dyn Iterator<Item = &str>) -> T,
    ) -> Result<Option<(T, crate::Layout, Option<Self>)>> {
        if size > REPORT.size {
            return Err(Error::Limit);
        }
        let mut candidate = Candidate {
            archive: AndroidDex::empty(size, read_at, true),
            eligible: true,
        };
        let (dir, data) = candidate
            .archive
            .source
            .directory(REPORT.entries, REPORT.directory)?;
        let (records, layout) = dir.validate(&data, REPORT.expanded, &mut candidate)?;
        let mut archive = candidate.archive;
        let Some(manifest) = archive.source.manifest.clone() else {
            return Ok(None);
        };
        let raw = archive.source.payload()?.ok_or(Bad)?;
        let mut names = records.iter().map(|r| r.name);
        let result = report(&raw, &mut names);
        let eligible = candidate.eligible && archive.check_members(REPORT).is_ok();
        let plan = eligible.then_some(Self {
            size,
            layout,
            manifest,
            count: archive.count,
            members: archive.members,
            provider: archive.provider,
        });
        Ok(Some((result, layout, plan)))
    }

    /// Consume a reviewed index with a fresh, exact-range reader. **The
    /// caller must independently authenticate all original header bytes
    /// and every new range as belonging to the same file.** Size and
    /// layout checks alone do not establish this. The manifest is read
    /// again, with all original size, decompression and CRC checks.
    pub fn resume<F: FnMut(usize, &mut [u8]) -> Option<usize>>(
        self,
        size: usize,
        layout: crate::Layout,
        reader: F,
    ) -> Result<(Vec<u8>, AndroidModules<F>, crate::Layout)> {
        if self.size != size || self.layout != layout {
            return Err(Bad);
        }
        let mut archive = AndroidDex {
            source: Parts {
                reader,
                end: layout.central,
                manifest: Some(self.manifest),
            },
            members: self.members,
            count: self.count,
            provider: self.provider,
        };
        let manifest = archive.source.payload()?.ok_or(Bad)?;
        Ok((manifest, AndroidModules(archive), layout))
    }
}

#[cfg(test)]
mod tests;

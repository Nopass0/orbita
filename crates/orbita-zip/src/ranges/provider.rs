//! Locations collected during AndroidModules' original ZIP validation.
//! No paths into the host, no file handles or general extraction API.
use super::*;
use alloc::string::String;
const XML_ENTRIES: usize = 128;
const XML_BYTES: usize = 64 * 1024;
const STORED_TABLE: usize = 8 * 1024 * 1024;

/// Untrusted locations of resources.arsc and at most 128 res/xml or
/// AAPT-shortened XML files. Always authenticate the ZIP independently
/// and read from exactly the same immutable version. No file is retained.
#[derive(Default)]
pub struct AndroidProviderFiles {
    table: Option<Member>,
    xml: Vec<(String, Member)>,
}

impl AndroidProviderFiles {
    pub(super) fn record(&mut self, name: &str, offset: usize, data: &[u8]) -> Result<()> {
        let is_table = name == "resources.arsc";
        if !is_table {
            let Some(stem) = name
                .strip_prefix("res/")
                .and_then(|n| n.strip_suffix(".xml"))
            else {
                return Ok(());
            };
            let key = stem.strip_prefix("xml/").unwrap_or(stem);
            if key.contains('/') {
                return Ok(());
            }
            if key.is_empty() || key.len() > 96 || self.xml.len() >= XML_ENTRIES {
                return Err(Error::Limit);
            }
        }
        let member = Member {
            offset,
            packed: long(data, 20)?,
            size: long(data, 24)?,
            crc: long(data, 16)? as u32,
            deflated: short(data, 10)? == 8,
        };
        if is_table {
            self.table = Some(member);
        } else {
            let mut path = String::new();
            path.try_reserve_exact(name.len())
                .map_err(|_| Error::Limit)?;
            path.push_str(name);
            self.xml.try_reserve(1).map_err(|_| Error::Limit)?;
            self.xml.push((path, member));
        }
        Ok(())
    }

    /// Read only the package resource table. Stored tables are bounded by
    /// 8 MiB. DEFLATE input and output retain the 256 KiB metadata policy.
    /// The callback must fill exactly each requested range, at most 64 KiB.
    pub fn table(&self, read: impl FnMut(usize, &mut [u8]) -> Option<usize>) -> Result<Vec<u8>> {
        let member = self.table.as_ref().ok_or(Bad)?;
        let limit = if member.deflated {
            METADATA
        } else {
            STORED_TABLE
        };
        checked(member, limit, read)
    }

    /// Read one exact indexed XML member, bounded to 64 KiB after
    /// decompression. The caller must first resolve its resource ID.
    pub fn xml(
        &self,
        name: &str,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<Vec<u8>> {
        let (_, member) = self.xml.iter().find(|(n, _)| n == name).ok_or(Bad)?;
        checked(member, XML_BYTES, read)
    }
}

fn checked(
    m: &Member,
    limit: usize,
    mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
) -> Result<Vec<u8>> {
    if m.size > limit || m.packed > limit + 4096 {
        return Err(Error::Limit);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(m.packed).map_err(|_| Error::Limit)?;
    data.resize(m.packed, 0);
    // Do not read or hash an unaligned 64 KiB page twice.
    let mut at = m.offset;
    let mut remaining = data.as_mut_slice();
    while !remaining.is_empty() {
        let n = remaining.len().min(TRANSFER - at % TRANSFER);
        let (chunk, tail) = remaining.split_at_mut(n);
        if read(at, chunk) != Some(n) {
            return Err(Bad);
        }
        remaining = tail;
        at += n;
    }
    let entry = Entry {
        packed: &data,
        size: m.size,
        crc: m.crc,
        deflated: m.deflated,
    };
    Ok(match entry.checked_data(limit)? {
        Cow::Borrowed(_) => data,
        Cow::Owned(bytes) => bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AndroidModules, Writer};
    use alloc::vec;

    fn apk(count: usize) -> Vec<u8> {
        let mut zip = Writer::default();
        zip.file("AndroidManifest.xml", b"manifest").unwrap();
        zip.file("classes.dex", b"classes").unwrap();
        zip.file("resources.arsc", b"table").unwrap();
        zip.file("res/layout/provider.xml", b"layout").unwrap();
        for i in 0..count {
            zip.file(&alloc::format!("res/xml/file{i}.xml"), &[0x42; 333])
                .unwrap();
        }
        zip.finish().unwrap()
    }

    #[test]
    fn provider_index_is_opt_in_validated_and_has_no_arbitrary_path() {
        let bytes = apk(1);
        let input = |at: usize, out: &mut [u8]| {
            out.copy_from_slice(&bytes[at..at + out.len()]);
            Some(out.len())
        };
        let (_, mut ordinary, layout) = AndroidModules::open(bytes.len(), input).unwrap();
        assert!(ordinary.take_provider_files().is_none());
        let (_, mut indexed, other) =
            AndroidModules::with_provider_files(bytes.len(), input).unwrap();
        assert_eq!(layout, other);
        let files = indexed.take_provider_files().unwrap();
        assert!(indexed.take_provider_files().is_none());
        assert_eq!(files.table(input).unwrap(), b"table");
        assert_eq!(files.xml("res/xml/file0.xml", input).unwrap(), [0x42; 333]);
        for name in [
            "res/layout/provider.xml",
            "resources.arsc",
            "classes.dex",
            "../file0.xml",
            "res/xml//file0.xml",
        ] {
            assert_eq!(files.xml(name, |_, _| panic!()), Err(Bad));
        }
        let mut reads = 0;
        assert_eq!(
            files.table(|_, _| {
                reads += 1;
                Some(0)
            }),
            Err(Bad)
        );
        assert_eq!(reads, 1);
        assert_eq!(
            files.table(|at, out| {
                let n = input(at, out);
                out[0] ^= 1;
                n
            }),
            Err(Error::Integrity)
        );
    }

    #[test]
    fn over_budget_index_never_hides_a_corrupt_header_or_exposes_a_prefix() {
        let mut bytes = apk(XML_ENTRIES + 1);
        let open = |bytes: &[u8]| {
            let (_, mut archive, _) =
                AndroidModules::with_provider_files(bytes.len(), |i, out| {
                    out.copy_from_slice(&bytes[i..i + out.len()]);
                    Some(out.len())
                })?;
            Ok::<_, Error>(archive.take_provider_files().is_some())
        };
        assert_eq!(open(&bytes), Ok(false));
        bytes[0] ^= 1;
        assert_eq!(open(&bytes), Err(Bad));
    }

    #[test]
    fn provider_input_is_page_aligned_with_bounded_output_and_short_read_stop() {
        let bytes = vec![3; TRANSFER * 2 + 7];
        let mut member = Member {
            offset: 17,
            packed: bytes.len(),
            size: bytes.len(),
            crc: crc32fast::hash(&bytes),
            deflated: false,
        };
        let mut ranges = vec![];
        assert_eq!(
            checked(&member, STORED_TABLE, |at, out| {
                ranges.push((at, out.len()));
                out.fill(3);
                Some(out.len())
            }),
            Ok(bytes)
        );
        assert_eq!(
            ranges,
            [
                (17, TRANSFER - 17),
                (TRANSFER, TRANSFER),
                (2 * TRANSFER, 24)
            ]
        );
        let mut n = 0;
        assert_eq!(
            checked(&member, STORED_TABLE, |_, out| {
                n += 1;
                (n < 2).then_some(out.len())
            }),
            Err(Bad)
        );
        assert_eq!(n, 2);
        member.size = STORED_TABLE + 1;
        assert_eq!(
            checked(&member, STORED_TABLE, |_, _| panic!()),
            Err(Error::Limit)
        );
        assert_eq!(
            checked(&member, XML_BYTES, |_, _| panic!()),
            Err(Error::Limit)
        );
    }
}

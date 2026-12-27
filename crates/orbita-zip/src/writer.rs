//! Deterministic file-only ZIP32 output for small document packages.
use super::{Error, MAX_ARCHIVE, MAX_ENTRIES, MAX_EXPANDED, Result, valid_name};
use alloc::{collections::BTreeSet, string::String, vec::Vec};

/// Build an archive in memory without touching the file system.
///
/// Entries have a fixed 1980-01-01 timestamp, UTF-8 names and no host
/// permissions. The same input order and bytes give the same output.
/// Compression is limited to 2 MiB per file to bound temporary allocations.
#[derive(Default)]
pub struct Writer {
    data: Vec<u8>,
    central: Vec<u8>,
    names: BTreeSet<String>,
    expanded: usize,
}

impl Writer {
    /// Append a file, using DEFLATE if it is smaller than the original.
    /// On error the previous files can still be saved with [Self::finish].
    pub fn file(&mut self, name: &str, data: &[u8]) -> Result<()> {
        if !valid_name(name) || name.ends_with('/') || self.names.contains(name) {
            return Err(Error::Archive);
        }
        if self.names.len() >= MAX_ENTRIES || data.len() > MAX_EXPANDED - self.expanded {
            return Err(Error::Limit);
        }
        let compressed = (96..=2 * 1024 * 1024)
            .contains(&data.len())
            .then(|| miniz_oxide::deflate::compress_to_vec(data, 4))
            .filter(|c| c.len() < data.len());
        let payload = compressed.as_deref().unwrap_or(data);
        let offset = self.data.len();
        let size = 30 + name.len() + payload.len();
        let entry = 46 + name.len();
        if offset + size + self.central.len() + entry + 22 > MAX_ARCHIVE {
            return Err(Error::Limit);
        }
        self.data.try_reserve(size).map_err(|_| Error::Limit)?;
        self.central.try_reserve(entry).map_err(|_| Error::Limit)?;
        self.expanded += data.len();
        self.names.insert(name.into());
        let method: u16 = if compressed.is_some() { 8 } else { 0 };
        let crc = crc32fast::hash(data);
        self.data.extend_from_slice(b"PK\x03\x04");
        self.central.extend_from_slice(b"PK\x01\x02\x14\x00");
        for out in [&mut self.data, &mut self.central] {
            for field in [20, 0x800, method, 0, 0x21] {
                out.extend_from_slice(&field.to_le_bytes());
            }
            for field in [crc, payload.len() as u32, data.len() as u32] {
                out.extend_from_slice(&field.to_le_bytes());
            }
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0; 2]);
        }
        self.central.extend_from_slice(&[0; 10]);
        self.central
            .extend_from_slice(&(offset as u32).to_le_bytes());
        self.central.extend_from_slice(name.as_bytes());
        self.data.extend_from_slice(name.as_bytes());
        self.data.extend_from_slice(payload);
        Ok(())
    }

    /// Finalize a nonempty archive accepted by [crate::Archive::open].
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let count = self.names.len() as u16;
        if count == 0 {
            return Err(Error::Archive);
        }
        self.data
            .try_reserve_exact(self.central.len() + 22)
            .map_err(|_| Error::Limit)?;
        let offset = self.data.len() as u32;
        self.data.extend_from_slice(&self.central);
        self.data.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        self.data.extend_from_slice(&count.to_le_bytes());
        self.data.extend_from_slice(&count.to_le_bytes());
        self.data
            .extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        self.data.extend_from_slice(&offset.to_le_bytes());
        self.data.extend_from_slice(&[0; 2]);
        Ok(self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Archive;
    use alloc::{format, vec};

    #[test]
    fn stable_stored_compressed_and_empty_round_trip() {
        let source = "Ячейка ".repeat(1_000);
        let write = || {
            let mut writer = Writer::default();
            writer.file("word/Глава.xml", source.as_bytes()).unwrap();
            writer.file("a", b"012").unwrap();
            writer.file("z", &[]).unwrap();
            writer.finish().unwrap()
        };
        let bytes = write();
        assert_eq!(bytes, write());
        assert!(bytes.len() < source.len() / 4);
        let archive = Archive::open(&bytes).unwrap();
        for (name, data) in [
            ("word/Глава.xml", source.as_bytes()),
            ("a", b"012"),
            ("z", b""),
        ] {
            assert_eq!(
                archive.extract(name, data.len()).unwrap().as_deref(),
                Some(data)
            );
        }
    }

    #[test]
    fn failure_does_not_change_the_archive() {
        assert_eq!(Writer::default().finish(), Err(Error::Archive));
        let mut writer = Writer::default();
        writer.file("word/data", b"valid").unwrap();
        for path in [
            "",
            "/",
            "a/",
            "a//b",
            "../a",
            "a/..",
            "./t",
            "/evil",
            "x:y",
            "b\\c",
            "a\0",
            "word/data",
            &"я".repeat(121),
        ] {
            assert_eq!(writer.file(path, b"x"), Err(Error::Archive), "{path:?}");
        }
        assert_eq!(writer.file("abc", &vec![0; MAX_ARCHIVE]), Err(Error::Limit));
        writer.file("abc", b"ok").unwrap();
        let data = writer.finish().unwrap();
        let archive = Archive::open(&data).unwrap();
        assert_eq!(archive.names().count(), 2);
        assert_eq!(archive.extract("word/data", 5).unwrap().unwrap(), b"valid");
    }

    #[test]
    fn compressed_size_limit_includes_eocd_and_both_names() {
        let mut writer = Writer::default();
        let data = vec![3; MAX_ARCHIVE - (30 + 46 + 22 + 2)];
        writer.file("x", &data).unwrap();
        assert_eq!(writer.file("empty", b""), Err(Error::Limit));
        let output = writer.finish().unwrap();
        assert_eq!(output.len(), MAX_ARCHIVE);
        let zip = Archive::open(&output).unwrap();
        assert_eq!(zip.extract("x", data.len()).unwrap().unwrap(), data);
    }

    #[test]
    fn counts_include_the_directory_and_obey_reader_limits() {
        let mut writer = Writer::default();
        for i in 0..MAX_ENTRIES {
            writer.file(&format!("slide{i}"), &[]).unwrap();
        }
        assert_eq!(writer.file("excess", &[]), Err(Error::Limit));
        let data = writer.finish().unwrap();
        assert_eq!(Archive::open(&data).unwrap().names().count(), MAX_ENTRIES);
        let mut writer = Writer {
            expanded: MAX_EXPANDED - 1,
            ..Writer::default()
        };
        assert_eq!(writer.file("two", b"ab"), Err(Error::Limit));
        writer.file("one", b"a").unwrap();
    }
}

//! Optional RT_GROUP_ICON and RT_ICON artwork from an immutable PE image.
//! Never follow filenames, load a DLL, or treat resource bytes as commands.
use crate::Task;
use object::{
    LittleEndian as LE, pe,
    read::pe::{ImageNtHeaders, PeFile, PeFile32, PeFile64, ResourceDirectory},
};

const MAX_BYTES: usize = 256 * 1024;
const MAX_IMAGES: usize = 16;
const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
type Entry = pe::ImageResourceDirectoryEntry;

impl Task {
    /// Extract one candidate PNG from an in-image Windows icon group. The
    /// decoder must still verify the PNG stream and its checksums. A missing
    /// or unsupported resource uses the launcher's system glyph.
    pub fn shortcut_png(&self) -> Option<&[u8]> {
        let data = self.source.as_slice();
        if let Ok(file) = PeFile64::parse(data) {
            return artwork(file);
        }
        artwork(PeFile32::parse(data).ok()?)
    }
}

fn artwork<'a, H: ImageNtHeaders>(file: PeFile<'a, H>) -> Option<&'a [u8]> {
    let section = file.data_directory(pe::IMAGE_DIRECTORY_ENTRY_RESOURCE)?;
    let raw = section.data(file.data(), &file.section_table()).ok()?;
    extract(raw, section.virtual_address.get(LE))
}

struct Resources<'a> {
    dir: ResourceDirectory<'a>,
    raw: &'a [u8],
    base: u32,
}

impl<'a> Resources<'a> {
    fn table(&self, node: &Entry) -> Option<&'a [Entry]> {
        let entries = node.data(self.dir).ok()?.table()?.entries;
        (entries.len() <= MAX_IMAGES).then_some(entries)
    }

    fn leaf(&self, node: &Entry) -> Option<(u16, &'a [u8])> {
        let [language] = self.table(node)? else {
            return None;
        };
        let lang = u16::try_from(language.name_or_id.get(LE)).ok()?;
        let item = language.data(self.dir).ok()?.data()?;
        let start = item.offset_to_data.get(LE).checked_sub(self.base)? as usize;
        let size = item.size.get(LE) as usize;
        if start % 4 != 0 || item.reserved.get(LE) != 0 || size == 0 || size > MAX_BYTES {
            return None;
        }
        Some((lang, self.raw.get(start..start.checked_add(size)?)?))
    }
}

fn unique(entries: &[Entry], id: u32) -> Option<&Entry> {
    let mut matches = entries.iter().filter(|e| e.name_or_id.get(LE) == id);
    let entry = matches.next()?;
    matches.next().is_none().then_some(entry)
}

fn extract(raw: &[u8], base: u32) -> Option<&[u8]> {
    if raw.len() > MAX_BYTES {
        return None;
    }
    let resources = Resources {
        raw,
        base,
        dir: ResourceDirectory::new(raw),
    };
    let types = resources.dir.root().ok()?.entries;
    if types.len() > 32 {
        return None;
    }
    let [group] = resources.table(unique(types, RT_GROUP_ICON)?)? else {
        return None;
    };
    let icons = resources.table(unique(types, RT_ICON)?)?;
    let (language, group) = resources.leaf(group)?;
    let prefix = group.strip_prefix(&[0, 0, 1, 0])?;
    let count = usize::from(u16::from_le_bytes(prefix.get(..2)?.try_into().ok()?));
    if !(1..=MAX_IMAGES).contains(&count) || prefix.len() != 2 + count * 14 {
        return None;
    }
    let mut best = None;
    let mut best_side = 0;
    let mut seen = [0u16; MAX_IMAGES];
    for (i, entry) in prefix[2..].as_chunks::<14>().0.iter().enumerate() {
        let id = u16::from_le_bytes([entry[12], entry[13]]);
        if id == 0 || seen[..i].contains(&id) {
            return None;
        }
        seen[i] = id;
        let (lang, bytes) = resources.leaf(unique(icons, u32::from(id))?)?;
        let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        if size != bytes.len() || language != lang || entry[3] != 0 {
            return None;
        }
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            continue; // Classic bitmap entries may coexist in the same group.
        }
        let side = if entry[0] == 0 {
            256u32
        } else {
            u32::from(entry[0])
        };
        if entry[0] != entry[1]
            || bytes.get(16..20)? != side.to_be_bytes()
            || bytes.get(20..24)? != side.to_be_bytes()
        {
            return None;
        }
        if side > best_side {
            best_side = side;
            best = Some(bytes);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    fn p32(raw: &mut [u8], index: usize, value: u32) {
        raw[index..index + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn resource() -> Vec<u8> {
        let mut raw = vec![0; 232];
        raw[14] = 2;
        for (at, id, table) in [(16, 3, 32), (24, 14, 56), (48, 1, 80), (72, 7, 104)] {
            p32(&mut raw, at, id);
            p32(&mut raw, at + 4, 0x8000_0000 | table);
            raw[table as usize + 14] = 1;
        }
        for (at, payload, data, len) in [(96, 128, 208, 24), (120, 144, 176, 20)] {
            p32(&mut raw, at, 1033);
            p32(&mut raw, at + 4, payload as u32);
            p32(&mut raw, payload, 0x5000 + data);
            p32(&mut raw, payload + 4, len);
        }
        raw[176..196].copy_from_slice(&[
            0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 24, 0, 0, 0, 1, 0,
        ]);
        raw[208..].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10");
        raw
    }

    #[test]
    fn numeric_group_only_returns_the_bounded_linked_png_candidate() {
        let raw = resource();
        assert_eq!(extract(&raw, 0x5000), Some(&raw[208..]));
        for i in 0..raw.len() {
            assert!(extract(&raw[..i], 0x5000).is_none());
        }
        assert_eq!(extract(&raw, 0x6000), None);
        let mut no_icon = raw.clone();
        no_icon[208] = 40;
        assert_eq!(extract(&no_icon, 0x5000), None);
        assert_eq!(extract(&vec![0; MAX_BYTES + 1], 0), None);
    }

    #[test]
    fn dimensions_aliases_language_and_offsets_fail_closed() {
        for (at, value) in [
            (16, 14),
            (46, 17),
            (120, 0),
            (128, u32::MAX),
            (132, 25),
            (140, 1),
            (180, 17),
            (190, 1000),
            (194, 2),
            (224, 0x0100_0000),
            (228, 0x0100_0000),
        ] {
            let mut raw = resource();
            p32(&mut raw, at, value);
            assert!(extract(&raw, 0x5000).is_none(), "offset {at}");
        }
    }
}

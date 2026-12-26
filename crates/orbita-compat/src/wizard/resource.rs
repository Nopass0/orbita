//! Bounded RT_DIALOG reader for in-image DIALOG and DIALOGEX resources.
use super::{Control, Error, Kind, Page, Result, String, Vec};
use Error::Format as Bad;
use object::{
    LittleEndian as LE, pe,
    read::pe::{ImageNtHeaders, PeFile, ResourceDirectory},
};

pub(crate) fn read<H: ImageNtHeaders>(pe: &PeFile<'_, H>) -> Result<Vec<Page>> {
    let entry = pe
        .data_directory(pe::IMAGE_DIRECTORY_ENTRY_RESOURCE)
        .ok_or(Bad)?;
    let raw = entry
        .data(pe.data(), &pe.section_table())
        .map_err(|_| Bad)?;
    if raw.len() > 256 * 1024 {
        return Err(Error::Limit);
    }
    let dir = ResourceDirectory::new(raw);
    let root = dir.root().map_err(|_| Bad)?;
    let mut types = root.entries.iter().filter(|e| e.name_or_id.get(LE) == 5);
    let group = types
        .next()
        .ok_or(Bad)?
        .data(dir)
        .map_err(|_| Bad)?
        .table()
        .ok_or(Bad)?;
    if types.next().is_some() || group.entries.is_empty() || group.entries.len() > 16 {
        return Err(Error::Limit);
    }
    let mut pages = Vec::new();
    let mut count = 0;
    for resource in group.entries {
        let id = u16::try_from(resource.name_or_id.get(LE)).map_err(|_| Bad)?;
        if id == 0 || pages.iter().any(|p: &Page| p.id == id) {
            return Err(Bad);
        }
        let lang = resource.data(dir).map_err(|_| Bad)?.table().ok_or(Bad)?;
        let [lang] = lang.entries else {
            return Err(Error::Subsystem);
        };
        if lang.name_or_id.get(LE) > u16::MAX as u32 {
            return Err(Bad);
        }
        let item = lang.data(dir).map_err(|_| Bad)?.data().ok_or(Bad)?;
        let start = item
            .offset_to_data
            .get(LE)
            .checked_sub(entry.virtual_address.get(LE))
            .ok_or(Bad)? as usize;
        let size = item.size.get(LE) as usize;
        if size > 8192 || start % 4 != 0 || item.reserved.get(LE) != 0 {
            return Err(Bad);
        }
        let data = raw
            .get(start..start.checked_add(size).ok_or(Bad)?)
            .ok_or(Bad)?;
        let page = parse(id, data)?;
        count += page.controls.len();
        if count > 96 {
            return Err(Error::Limit);
        }
        pages.push(page);
    }
    Ok(pages)
}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn word(&mut self) -> Result<u16> {
        let bytes = self.data.get(self.at..self.at + 2).ok_or(Bad)?;
        self.at += 2;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }
    fn dword(&mut self) -> Result<u32> {
        Ok(u32::from(self.word()?) | (u32::from(self.word()?) << 16))
    }
    fn string(&mut self, start: u16) -> Result<String> {
        let mut units = [0; 64];
        let mut len = 0;
        let mut word = start;
        while word != 0 {
            *units.get_mut(len).ok_or(Error::Limit)? = word;
            len += 1;
            word = self.word()?;
        }
        let value = String::from_utf16(&units[..len]).map_err(|_| Bad)?;
        if !crate::dialog::plain_line(&value) {
            return Err(Error::Output);
        }
        Ok(value)
    }
    fn title(&mut self) -> Result<String> {
        let start = self.word()?;
        self.string(start)
    }
    fn class(&mut self, style: u32) -> Result<Kind> {
        let start = self.word()?;
        let ordinal = if start == 0xffff {
            self.word()?
        } else {
            let name = self.string(start)?;
            match name.to_ascii_lowercase().as_str() {
                "button" => 0x80,
                "edit" => 0x81,
                "static" => 0x82,
                "combobox" => 0x85,
                "richedit" | "richedit20w" | "richedit50w" => return Ok(Kind::RichEdit),
                "systreeview32" | "syslistview32" => return Ok(Kind::List),
                "msctls_progress32" => return Ok(Kind::Progress),
                _ => return Err(Error::Subsystem),
            }
        };
        Ok(match ordinal {
            0x80 => match style & 0xf {
                0 | 1 => Kind::Button,
                7 => Kind::Group,
                2..=6 | 9 => Kind::Toggle,
                _ => return Err(Error::Subsystem),
            },
            0x81 => Kind::Edit,
            0x82 => match style & 0x1f {
                3 => Kind::Icon,
                4..=9 => Kind::Frame,
                16 => Kind::Line,
                _ => Kind::Label,
            },
            0x83 | 0x85 => Kind::List,
            _ => return Err(Error::Subsystem),
        })
    }
}

fn parse(id: u16, data: &[u8]) -> Result<Page> {
    let mut r = Cursor { data, at: 0 };
    let first = r.dword()?;
    let extended = first == 0xffff0001;
    let style = if extended {
        r.dword()?; // help ID
        r.dword()?; // extended style
        r.dword()?
    } else {
        r.dword()?;
        first
    };
    let count = r.word()?;
    r.dword()?; // origin is assigned by the local window manager
    let width = r.word()?;
    let height = r.word()?;
    if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) || count > 32 {
        return Err(Error::Limit);
    }
    if r.word()? != 0 || r.word()? != 0 {
        return Err(Error::Subsystem); // menu or custom class
    }
    let title = r.title()?;
    if style & 0x40 != 0 {
        r.word()?;
        if extended {
            r.dword()?;
        }
        r.title()?; // no external font loading
    }
    let mut controls = Vec::new();
    for _ in 0..count {
        r.at = (r.at + 3) & !3;
        let flags = if extended {
            r.dword()?;
            r.dword()?;
            r.dword()?
        } else {
            let flags = r.dword()?;
            r.dword()?;
            flags
        };
        let x = r.word()?;
        let y = r.word()?;
        let w = r.word()?;
        let h = r.word()?;
        if x >= width || y >= height || w > 1024 || h > 1024 {
            return Err(Error::Layout);
        }
        let mut control_id = if extended {
            r.dword()?
        } else {
            u32::from(r.word()?)
        };
        if control_id == 0xffff {
            control_id = u32::MAX;
        }
        if control_id != u32::MAX && controls.iter().any(|c: &Control| c.id == control_id) {
            return Err(Bad);
        }
        let kind = r.class(flags)?;
        let token = r.word()?;
        let text = if token == 0xffff {
            if kind != Kind::Icon {
                return Err(Error::Subsystem);
            }
            r.word()?;
            String::new()
        } else {
            r.string(token)?
        };
        if r.word()? != 0 {
            return Err(Error::Subsystem); // no custom creation bytes
        }
        controls.push(Control {
            id: control_id,
            kind,
            x,
            y,
            width: w.min(width - x),
            height: h.min(height - y),
            text,
            visible: flags & 0x1000_0000 != 0,
            enabled: flags & 0x0800_0000 == 0,
        });
    }
    Ok(Page {
        id,
        width,
        height,
        controls,
        title,
        child: style & 0x4000_0000 != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(extended: bool) -> Vec<u8> {
        // A 160 x 65 dialog with one standard, visible IDOK button.
        let mut words: Vec<u16> = if extended {
            alloc::vec![1, 0xffff, 0, 0, 0, 0, 0, 0]
        } else {
            alloc::vec![0, 0, 0, 0]
        };
        words.extend_from_slice(&[1, 0, 0, 160, 65, 0, 0, 0]);
        if words.len() % 2 != 0 {
            words.push(0);
        }
        if extended {
            words.extend_from_slice(&[0, 0, 0, 0, 0, 0x5000]);
        } else {
            words.extend_from_slice(&[0, 0x5000, 0, 0]);
        }
        words.extend_from_slice(&[2, 4, 72, 14, 1]);
        if extended {
            words.push(0);
        }
        words.extend_from_slice(&[0xffff, 0x80, 79, 75, 0, 0]);
        words.into_iter().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn both_template_formats_require_complete_bounded_controls() {
        for extended in [false, true] {
            let raw = sample(extended);
            for cut in 0..raw.len() {
                assert!(parse(1, &raw[..cut]).is_err());
            }
            let page = parse(7, &raw).unwrap();
            assert_eq!((page.id, page.width, page.height), (7, 160, 65));
            let control = &page.controls[0];
            assert_eq!(
                (control.id, control.kind, control.text.as_str()),
                (1, Kind::Button, "OK")
            );
            assert!(control.visible && control.enabled);
            let mut extra = raw.clone();
            let end = extra.len();
            extra[end - 2] = 1;
            assert_eq!(parse(7, &extra), Err(Error::Subsystem));
            let mut bad = raw;
            bad[end - 8..end - 6].copy_from_slice(&0x202eu16.to_le_bytes());
            assert_eq!(parse(7, &bad), Err(Error::Output));
        }
    }

    #[test]
    fn unknown_classes_unbounded_counts_and_oversize_strings_are_refused() {
        let mut raw = sample(false);
        raw[8] = 33;
        assert_eq!(parse(1, &raw), Err(Error::Limit));
        raw[8] = 1;
        let n = raw.len();
        raw[n - 10] = 0xfe;
        assert_eq!(parse(1, &raw), Err(Error::Subsystem));
        raw[n - 10] = 0x80;
        raw.truncate(n - 8);
        for _ in 0..65 {
            raw.extend_from_slice(&[b'a', 0]);
        }
        raw.extend_from_slice(&[0; 4]);
        assert_eq!(parse(1, &raw), Err(Error::Limit));
    }
}

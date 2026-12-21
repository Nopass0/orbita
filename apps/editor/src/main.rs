//! Owns the open file, line-ending convention and a transactional save buffer.
//! The screen widget edits an LF-normalized working copy without waiting for I/O.
use orbita_sdk::{sys::fs::{self, FsError}, view::workspace};

const FOLDER: &str = "/home/user/Документы";

fn vacant(entries: &[String]) -> String {
    let names: std::collections::BTreeSet<_> = entries.iter().map(|s| s.trim_end_matches('/')).collect();
    for i in 1..=names.len() + 1 {
        let name = if i == 1 { "без имени.txt".into() } else { format!("без имени {i}.txt") };
        if !names.contains(name.as_str()) { return format!("{FOLDER}/{name}"); }
    }
    unreachable!()
}

#[derive(Default)]
struct Document {
    path: String,
    newline: &'static str,
    text: String,
    offset: usize,
    incoming: String,
    writable: bool,
}

impl Document {
    fn load(&mut self, path: &str, bytes: Result<Vec<u8>, FsError>) -> String {
        *self = Self { path: path.into(), ..Self::default() };
        let data = match bytes {
            Ok(data) => data,
            Err(FsError::NotFound) => Vec::new(),
            Err(e) => return format!("error\n{e:?}"),
        };
        let Some(text) = String::from_utf8(data).ok().filter(|s| !s.contains('\0')) else {
            return "error\nне текст UTF-8; запись отключена".into();
        };
        self.newline = match text.find(['\n', '\r']).map(|i| &text[i..]) {
            Some(s) if s.starts_with("\r\n") => "\r\n",
            Some(s) if s.starts_with('\r') => "\r",
            _ => "\n",
        };
        self.text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.writable = true;
        self.next()
    }

    fn next(&mut self) -> String {
        let piece = workspace::chunk(&self.text[self.offset..]);
        self.offset += piece.len();
        let kind = if self.offset == self.text.len() { "loaded" } else { "piece" };
        format!("{kind}\n{piece}")
    }

    // Replace complete lines. Positions count LF-normalized rows and never
    // depend on UTF-8 byte offsets calculated in another address space.
    fn splice(&mut self, value: &str) -> Option<()> {
        let (rows, replacement) = value.split_once('\n')?;
        let (first, removed) = rows.split_once(':')?;
        let first = first.parse::<usize>().ok()?;
        let removed = removed.parse::<usize>().ok()?;
        if removed == 0 || replacement.contains(['\0', '\r']) { return None; }
        let mut breaks = self.text.match_indices('\n').map(|(i, _)| i);
        let start = if first == 0 { 0 } else { breaks.nth(first - 1)? + 1 };
        if removed > 1 { breaks.nth(removed - 2)?; }
        let end = breaks.next().unwrap_or(self.text.len());
        self.text.try_reserve(replacement.len().saturating_sub(end - start)).ok()?;
        self.text.replace_range(start..end, replacement);
        self.offset = self.text.len();
        Some(())
    }

    fn save(&mut self, path: String, write: impl FnOnce(&str, &[u8]) -> Result<(), FsError>) -> String {
        let text = std::mem::take(&mut self.incoming);
        let data = text.replace('\n', self.newline);
        match write(&path, data.as_bytes()) {
            Ok(()) => {
                self.path = path;
                self.text = text;
                self.offset = self.text.len();
                format!("saved\n{}", self.path)
            }
            Err(e) => format!("error\n{e:?}"),
        }
    }

    fn handle(&mut self, op: &str, value: &str) -> String {
        match op {
            "load" => self.load(value, if value.is_empty() { Ok(Vec::new()) } else { fs::read(value) }),
            "more" if self.offset < self.text.len() => self.next(),
            "splice" if self.writable && self.offset == self.text.len() && self.incoming.is_empty() => {
                if self.splice(value).is_some() { "edited".into() } else { "resync".into() }
            }
            "append" | "save" | "commit" if self.writable && self.offset == self.text.len() => {
                if op == "commit" {
                    if !self.incoming.is_empty() || !value.is_empty() { return "error\nstale edit".into(); }
                    self.incoming.clone_from(&self.text);
                }
                if self.incoming.try_reserve(value.len()).is_err() || value.contains('\0') {
                    self.incoming.clear();
                    return "error\ninvalid or oversized document".into();
                }
                self.incoming.push_str(value);
                if op == "append" { return "continue".into(); }
                let path = if self.path.is_empty() {
                    match fs::list_dir(FOLDER) {
                        Ok(entries) => vacant(&entries),
                        Err(e) => {
                            self.incoming.clear();
                            return format!("error\n{e:?}");
                        }
                    }
                } else { self.path.clone() };
                self.save(path, fs::write)
            }
            _ => "error\nзапись отключена".into(),
        }
    }
}

fn main() {
    let mut document = Document::default();
    workspace::run(|event, value| document.handle(event, value));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_inserts_splits_and_joins_utf8_rows_and_rejects_invalid_ranges() {
        let mut doc = Document::default();
        doc.load("/a", Ok("a\r\nб\r\n".as_bytes().to_vec()));
        assert_eq!(doc.handle("splice", "1:1\nб\nв"), "edited");
        assert_eq!(doc.text, "a\nб\nв\n");
        assert_eq!(doc.handle("splice", "0:2\nаб"), "edited");
        assert_eq!(doc.text, "аб\nв\n");
        assert_eq!(doc.handle("splice", "2:1\nЯ"), "edited");
        assert_eq!(doc.handle("splice", "3:1\nbad"), "resync");
        assert_eq!(doc.handle("splice", "0:4\nbad"), "resync");
        assert_eq!(doc.handle("splice", "0:0\nbad"), "resync");
        assert_eq!(doc.text, "аб\nв\nЯ");
        assert_eq!(doc.offset, doc.text.len());
    }

    #[test]
    fn line_endings_and_dirty_snapshot_survive_failed_write() {
        let mut doc = Document::default();
        assert_eq!(doc.load("/a", Ok(b"a\r\nb\r\n".to_vec())), "loaded\na\nb\n");
        doc.incoming = "new\n".into();
        assert!(doc.save("/b".into(), |_, _| Err(FsError::Io)).starts_with("error"));
        assert_eq!(doc.path, "/a");
        assert_eq!(doc.text, "a\nb\n");
        doc.incoming = "new\n".into();
        assert_eq!(doc.save("/b".into(), |_, bytes| {
            assert_eq!(bytes, b"new\r\n");
            Ok(())
        }), "saved\n/b");
    }

    #[test]
    fn invalid_text_and_io_errors_never_enable_overwriting() {
        for data in [Ok(vec![0]), Ok(vec![0xff]), Err(FsError::Io)] {
            let mut doc = Document::default();
            assert!(doc.load("/binary", data).starts_with("error"));
            assert!(doc.handle("save", "oops").starts_with("error"));
        }
    }

    #[test]
    fn reads_large_unicode_documents_in_complete_chunks() {
        let mut doc = Document::default();
        let text = "тест\n".repeat(50000);
        let mut msg = doc.load("/file", Ok(text.clone().into_bytes()));
        let mut copy = String::new();
        loop {
            let (op, chunk) = workspace::split(&msg);
            assert!(msg.len() <= workspace::LIMIT);
            copy.push_str(chunk);
            if op == "loaded" { break; }
            msg = doc.handle("more", "");
        }
        assert_eq!(text, copy);
        assert_eq!(vacant(&["без имени.txt".into(), "без имени 2.txt/".into()]),
            format!("{FOLDER}/без имени 3.txt"));
    }
}

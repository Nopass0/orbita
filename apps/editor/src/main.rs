//! Owns the open file, line-ending convention and a transactional save buffer.
//! The screen widget edits an LF-normalized working copy without waiting for I/O.
use orbita_sdk::{sys::fs::{self, FsError}, view::workspace};
use std::io::{Read, ErrorKind};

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
    source: Option<Box<dyn Read>>,
    carry: Vec<u8>,
    incoming: String,
    writable: bool,
}

impl Document {
    fn open(&mut self, path: &str) -> String {
        if path.is_empty() { return self.begin(path, std::io::empty()); }
        match std::fs::File::open(path) {
            Ok(file) => self.begin(path, file),
            Err(e) if e.kind() == ErrorKind::NotFound => self.begin(path, std::io::empty()),
            Err(e) => {
                *self = Self::default();
                format!("error\n{e}")
            }
        }
    }

    fn begin(&mut self, path: &str, input: impl Read + 'static) -> String {
        *self = Self { path: path.into(), source: Some(Box::new(input)), ..Self::default() };
        self.next()
    }

    #[cfg(test)]
    fn load(&mut self, path: &str, bytes: Result<Vec<u8>, FsError>) -> String {
        match bytes {
            Ok(data) => self.begin(path, std::io::Cursor::new(data)),
            Err(e) => { *self = Self::default(); format!("error\n{e:?}") }
        }
    }

    fn next(&mut self) -> String {
        match self.read_piece() {
            Ok(msg) => msg,
            Err(message) => {
                *self = Self::default();
                format!("error\n{message}")
            }
        }
    }

    // Read in bounded batches. Keep an incomplete UTF-8 scalar or trailing
    // CR for the next packet so even a split CRLF uses the original convention.
    fn read_piece(&mut self) -> Result<String, &'static str> {
        const BLOCK: usize = 96 * 1024;
        const INVALID: &str = "не текст UTF-8; запись отключена";
        let reader = self.source.as_mut().ok_or("нет файла")?;
        let mut raw = Vec::with_capacity(BLOCK + 4);
        raw.append(&mut self.carry);
        let count = reader.take(BLOCK as u64).read_to_end(&mut raw).map_err(|_| "ошибка чтения")?;
        let last = count < BLOCK;
        let mut end = match std::str::from_utf8(&raw) {
            Ok(_) => raw.len(),
            Err(e) if e.error_len().is_none() && !last => e.valid_up_to(),
            _ => return Err(INVALID),
        };
        if !last && raw[..end].ends_with(b"\r") { end -= 1; }
        self.carry.extend_from_slice(&raw[end..]);
        let source = std::str::from_utf8(&raw[..end]).map_err(|_| INVALID)?;
        if source.contains('\0') { return Err(INVALID); }
        if self.newline.is_empty() && let Some(i) = source.find(['\n', '\r']) {
            self.newline = if source[i..].starts_with("\r\n") { "\r\n" }
                else if source[i..].starts_with('\r') { "\r" } else { "\n" };
        }
        let from = self.text.len();
        self.text.try_reserve(source.len()).map_err(|_| "файл слишком большой")?;
        let mut remaining = source;
        while let Some((line, rest)) = remaining.split_once('\r') {
            self.text.push_str(line);
            self.text.push('\n');
            remaining = rest.strip_prefix('\n').unwrap_or(rest);
        }
        self.text.push_str(remaining);
        if last {
            if self.newline.is_empty() { self.newline = "\n"; }
            self.source = None;
            self.writable = true;
        }
        let op = if last { "loaded" } else { "piece" };
        Ok(format!("{op}\n{}", &self.text[from..]))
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
        Some(())
    }

    fn save(&mut self, path: String, commit: bool, write: impl FnOnce(&str, &[u8]) -> Result<(), FsError>) -> String {
        // An acknowledged LF document can be written directly. A failed
        // snapshot must preserve the old document and its original path.
        let text = if commit { &self.text } else { &self.incoming };
        let mut converted = String::new();
        let output = if self.newline == "\n" { text.as_str() } else {
            let extra = if self.newline == "\r\n" { text.matches('\n').count() } else { 0 };
            if converted.try_reserve_exact(text.len() + extra).is_err() {
                self.incoming.clear();
                return "error\nфайл слишком большой".into();
            }
            for (i, row) in text.split('\n').enumerate() {
                if i > 0 { converted.push_str(self.newline); }
                converted.push_str(row);
            }
            &converted
        };
        match write(&path, output.as_bytes()) {
            Ok(()) => {
                self.path = path;
                if !commit { self.text = std::mem::take(&mut self.incoming); }
                format!("saved\n{}", self.path)
            }
            Err(e) => { self.incoming = String::new(); format!("error\n{e:?}") }
        }
    }

    fn handle(&mut self, op: &str, value: &str) -> String {
        match op {
            "load" => self.open(value),
            "more" if self.source.is_some() => self.next(),
            "splice" if self.writable && self.incoming.is_empty() => {
                if self.splice(value).is_some() { "edited".into() } else { "resync".into() }
            }
            "append" | "save" | "commit" if self.writable => {
                if op == "commit" && (!self.incoming.is_empty() || !value.is_empty()) {
                    return "error\nstale edit".into();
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
                self.save(path, op == "commit", fs::write)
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
        assert!(doc.writable && doc.source.is_none());
    }

    #[test]
    fn line_endings_and_dirty_snapshot_survive_failed_write() {
        let mut doc = Document::default();
        assert_eq!(doc.load("/a", Ok(b"a\r\nb\r\n".to_vec())), "loaded\na\nb\n");
        doc.incoming = "new\n".into();
        assert!(doc.save("/b".into(), false, |_, _| Err(FsError::Io)).starts_with("error"));
        assert_eq!(doc.path, "/a");
        assert_eq!(doc.text, "a\nb\n");
        doc.incoming = "new\n".into();
        assert_eq!(doc.save("/b".into(), false, |_, bytes| {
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
    fn split_crlf_unicode_and_failed_final_chunk_keep_the_writer_consistent() {
        let mut doc = Document::default();
        let first = "x".repeat(96 * 1024 - 1);
        for split in ["\r\n", "界"] {
            let original = format!("{first}{split}я");
            assert_eq!(doc.load("/a", Ok(original.clone().into_bytes())), format!("piece\n{first}"));
            assert!(!doc.writable);
            assert!(doc.handle("commit", "").starts_with("error"));
            let expected = if split == "\r\n" { "loaded\n\nя" } else { "loaded\n界я" };
            assert_eq!(doc.handle("more", ""), expected);
            assert_eq!(doc.save("/a".into(), true, |_, bytes| {
                assert_eq!(bytes, original.as_bytes());
                Ok(())
            }), "saved\n/a");
        }
        let mut late = vec![b'a'; 96 * 1024];
        late.extend([0xff]);
        assert!(doc.load("/bad", Ok(late)).starts_with("piece"));
        assert!(doc.handle("more", "").starts_with("error"));
        assert!(!doc.writable && doc.text.is_empty());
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

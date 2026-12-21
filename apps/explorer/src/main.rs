//! Explorer owns filesystem access and file operations. Only literal paths
//! from the window's private channel are accepted; no command interpreter.
use orbita_sdk::{sys::fs::{self, FsError}, view::workspace::{self, tags::{self, Tag, Tags}}};
use std::fmt::Write;
mod preview;

fn child(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

fn next_name(entries: &[String], folder: bool) -> String {
    let base = if folder { "Новая папка" } else { "Новый файл.txt" };
    let names: std::collections::BTreeSet<_> = entries.iter().map(|n| n.trim_end_matches('/')).collect();
    if !names.contains(base) { return base.into(); }
    (2..=entries.len() + 1).map(|i| format!("{base} {i}"))
        .find(|n| !names.contains(n.as_str())).unwrap()
}

fn read_tags() -> Result<Vec<u8>, FsError> {
    match fs::read(tags::FILE) {
        Err(FsError::NotFound) => Ok(Vec::new()),
        result => result,
    }
}

fn encode(path: &str, mut entries: Vec<String>, tags: &Tags, filter: Option<Tag>, size: impl Fn(&str) -> u64) -> String {
    entries.sort_by(|a, b| b.ends_with('/').cmp(&a.ends_with('/'))
        .then(a.trim_end_matches('/').cmp(b.trim_end_matches('/'))));
    let mut response = String::from("entries\n");
    for entry in entries {
        let directory = entry.ends_with('/');
        let name = entry.trim_end_matches('/');
        if name.is_empty() || name.contains('/') || name.chars().any(char::is_control) { continue; }
        let full = child(path, name);
        if filter.is_some_and(|tag| !tags.has(tag, &full)) { continue; }
        let bits = u8::from(directory) | u8::from(tags.has(Tag::Work, &full)) << 1
            | u8::from(tags.has(Tag::Archive, &full)) << 2;
        let len = if directory { 0 } else { size(&full) };
        let _ = writeln!(response, "{bits}\t{len}\t{name}");
    }
    response
}

fn handle(op: &str, path: &str) -> Result<String, FsError> {
    if op == "move" {
        let plan = workspace::transfer::Move::parse(path).ok_or(FsError::InvalidArgument)?;
        let existing = fs::list_dir(plan.target())?;
        if plan.names().iter().any(|name| existing.iter().any(|e| e.trim_end_matches('/') == name)) {
            return Ok("conflict".into());
        }
        // Orbita FS_RENAME also rejects collisions at commit time. Run the
        // whole group under the same credentials as the listing process.
        if let Err((_, restored)) = plan.apply(|a, b| std::fs::rename(a, b)) {
            return Ok(if restored { "failed" } else { "partial" }.into());
        }
        if let Ok(index) = read_tags()
            && let Some(text) = Tags::decode(&index).moved(&plan)
            && fs::write(tags::FILE, text.as_bytes()).is_err() {
            return Ok("untagged".into());
        }
        return Ok("moved".into());
    }
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return Err(FsError::InvalidArgument);
    }
    match op {
        "thumbnail" => Ok(preview::read(path).unwrap_or_else(|| "unavailable".into())),
        "open" => Ok(format!("viewer\n{}", workspace::files::viewer(path))),
        "list" | "visit" | "list-work" | "list-archive" => {
            let entries = fs::list_dir(path)?;
            let index = Tags::decode(&read_tags().unwrap_or_default());
            let filter = match op {
                "list-work" => Some(Tag::Work),
                "list-archive" => Some(Tag::Archive),
                _ => None,
            };
            Ok(encode(path, entries, &index, filter, |p| std::fs::metadata(p).map_or(0, |m| m.len())))
        }
        "work" | "archive" => {
            let index = Tags::decode(&read_tags()?);
            let tag = if op == "work" { Tag::Work } else { Tag::Archive };
            let bytes = index.toggle_serialized(tag, path).ok_or(FsError::BufferTooSmall)?;
            fs::write(tags::FILE, bytes.as_bytes())?;
            Ok("refresh".into())
        }
        "delete" => {
            fs::delete(path)?;
            Ok("deleted".into())
        }
        "file" | "folder" => {
            let folder = op == "folder";
            let name = next_name(&fs::list_dir(path)?, folder);
            let full = child(path, &name);
            if folder {
                std::fs::create_dir(&full).map_err(|_| FsError::Io)?;
            } else {
                fs::write(&full, b"")?;
            }
            Ok(format!("created\n{name}"))
        }
        _ => Err(FsError::InvalidArgument),
    }
}

fn main() {
    workspace::run(|op, path| handle(op, path).unwrap_or_else(|error| format!("error\n{error:?}")));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listings_match_folder_first_order_and_keep_unicode_tags() {
        let tags = Tags::decode("work\t/документ\narchive\t/a\n".as_bytes());
        let data = encode("/", vec!["документ".into(), "b/".into(), "a/".into()], &tags, None, |_| 42);
        assert_eq!(data, "entries\n5\t0\ta\n1\t0\tb\n2\t42\tдокумент\n");
        let work = encode("/", vec!["документ".into(), "b".into()], &tags, Some(Tag::Work),
            |path| { assert_eq!(path, "/документ"); 42 });
        assert_eq!(work, "entries\n2\t42\tдокумент\n");
        assert_eq!(handle("open", "/x.Mp4").unwrap(), "viewer\nvideo");
    }
    #[test]
    fn paths_and_new_names_are_literal() {
        assert!(handle("move", "/x\n/x/y\ny").is_err());
        assert!(handle("move", "/x\n/z\n../y").is_err());
        let entries = ["Новая папка/".into(), "Новая папка 2".into(), "Новый файл.txt".into()];
        assert_eq!(next_name(&entries, true), "Новая папка 3");
        assert_eq!(next_name(&entries, false), "Новый файл.txt 2");
        assert!(handle("delete", "relative").is_err());
        assert!(handle("delete", "/a\nb").is_err());
    }
}

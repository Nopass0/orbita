//! Open Packaging Conventions. All paths refer to in-memory members.
use crate::{
    Error, Kind, Result,
    xml::{self, HEADER, REL},
};
use orbita_zip::{Archive, Writer};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPE_BASE: &str = "application/vnd.openxmlformats-officedocument.";
pub(crate) const PART_BYTES: usize = 512 * 1024;
const TOTAL_BYTES: usize = 3 * 1024 * 1024;

fn rel_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((folder, file)) => format!("{folder}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

// Relative targets are common for presentation parts. Do not treat package
// names as OS paths or perform URL decoding. Reject escape above the root.
fn resolve(part: &str, target: &str) -> Result<String> {
    if target.is_empty()
        || target.len() > 240
        || target.contains([':', '\\', '?', '#', '%'])
        || target.chars().any(char::is_control)
    {
        return Err(Error::Format);
    }
    let mut path = vec![];
    if !target.starts_with('/')
        && let Some((parent, _)) = part.rsplit_once('/')
    {
        path.extend(parent.split('/'));
    }
    for segment in target.strip_prefix('/').unwrap_or(target).split('/') {
        match segment {
            "" => return Err(Error::Format),
            "." => continue,
            ".." => {
                path.pop().ok_or(Error::Format)?;
            }
            name => path.push(name),
        }
    }
    let path = path.join("/");
    if path.is_empty() || path.len() > 240 {
        return Err(Error::Format);
    }
    Ok(path)
}

#[derive(Default)]
pub(crate) struct Links(BTreeMap<String, (String, String)>);

impl Links {
    pub fn target(&self, id: &str, role: &str) -> Result<&str> {
        self.0
            .get(id)
            .filter(|(kind, _)| kind == role)
            .map(|(_, target)| target.as_str())
            .ok_or(Error::Format)
    }

    pub fn single(&self, role: &str) -> Result<Option<&str>> {
        let mut matches = self.0.values().filter(|(kind, _)| kind == role);
        let target = matches.next().map(|(_, target)| target.as_str());
        if matches.next().is_some() {
            return Err(Error::Format);
        }
        Ok(target)
    }
}

pub(crate) struct Input<'a> {
    archive: Archive<'a>,
    used: Cell<usize>,
}

impl<'a> Input<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<(Self, Kind, String)> {
        let archive = Archive::open(bytes)?;
        for name in archive.names() {
            if name
                .rsplit('/')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("vbaProject.bin"))
            {
                return Err(Error::Unsupported);
            }
        }
        let input = Self {
            archive,
            used: Cell::new(0),
        };
        let root = input.links("")?;
        let path = root
            .single("officeDocument")?
            .ok_or(Error::Format)?
            .to_owned();
        let data = input.text("[Content_Types].xml")?;
        let doc = xml::parse(&data)?;
        let node = doc.root_element();
        if !node.has_tag_name((TYPES, "Types")) {
            return Err(Error::Format);
        }
        let mut kind = None;
        for child in node.children().filter(|n| n.is_element()) {
            let ct = child.attribute("ContentType").ok_or(Error::Format)?;
            let lower = ct.to_ascii_lowercase();
            if lower.contains("macroenabled") || lower.contains("vbaproject") {
                return Err(Error::Unsupported);
            }
            if child.has_tag_name((TYPES, "Override"))
                && child
                    .attribute("PartName")
                    .and_then(|p| p.strip_prefix('/'))
                    == Some(&path)
            {
                if kind.is_some() {
                    return Err(Error::Format);
                }
                kind = Some(
                    [Kind::Text, Kind::Book, Kind::Slides]
                        .into_iter()
                        .find(|k| ct.strip_prefix(TYPE_BASE) == Some(k.main_type()))
                        .ok_or(Error::Unsupported)?,
                );
            }
        }
        Ok((input, kind.ok_or(Error::Format)?, path))
    }

    pub fn text(&self, path: &str) -> Result<String> {
        let used = self.used.get();
        let cap = PART_BYTES.min(TOTAL_BYTES - used);
        let bytes = self.archive.extract(path, cap)?.ok_or(Error::Format)?;
        self.used.set(used + bytes.len());
        String::from_utf8(bytes).map_err(|_| Error::Format)
    }

    pub fn links(&self, part: &str) -> Result<Links> {
        let body = self.text(&rel_path(part))?;
        let document = xml::parse(&body)?;
        let root = document.root_element();
        if !root.has_tag_name((REL_NS, "Relationships")) {
            return Err(Error::Format);
        }
        let mut links = Links::default();
        for entry in root
            .children()
            .filter(|n| n.has_tag_name((REL_NS, "Relationship")))
        {
            if entry
                .attribute("TargetMode")
                .is_some_and(|s| s != "Internal")
            {
                continue;
            }
            let Some(role) = entry
                .attribute("Type")
                .and_then(|t| t.strip_prefix(REL))
                .and_then(|s| s.strip_prefix('/'))
            else {
                continue;
            };
            if !matches!(
                role,
                "officeDocument" | "worksheet" | "sharedStrings" | "slide"
            ) {
                continue;
            }
            let id = entry.attribute("Id").ok_or(Error::Format)?;
            let target = resolve(part, entry.attribute("Target").ok_or(Error::Format)?)?;
            if id.is_empty()
                || id.len() > 128
                || links.0.len() >= 128
                || links
                    .0
                    .insert(id.to_owned(), (role.to_owned(), target))
                    .is_some()
            {
                return Err(Error::Format);
            }
        }
        Ok(links)
    }
}

#[derive(Default)]
pub(crate) struct Output {
    zip: Writer,
    types: String,
    used: usize,
}

impl Output {
    fn xml(&mut self, path: &str, data: &str) -> Result<()> {
        if data.len() > PART_BYTES - HEADER.len()
            || data.len() + HEADER.len() > TOTAL_BYTES - self.used
        {
            return Err(Error::Limit);
        }
        let body = format!("{HEADER}{data}");
        // The reader has a node budget independent of compressed byte size.
        // Never export a file that cannot be parsed within the same budget.
        xml::parse(&body)?;
        self.zip.file(path, body.as_bytes())?;
        self.used += body.len();
        Ok(())
    }

    // All paths, relationship types and parts are generated by the writer.
    pub fn part(&mut self, name: &str, kind: &str, text: &str) -> Result<()> {
        self.xml(name, text)?;
        write!(
            self.types,
            r#"<Override PartName="/{name}" ContentType="{TYPE_BASE}{kind}"/>"#
        )
        .unwrap();
        Ok(())
    }

    pub fn links(&mut self, part: &str, links: &[(&str, &str)]) -> Result<()> {
        let mut text = format!(r#"<Relationships xmlns="{REL_NS}">"#);
        for (index, (role, target)) in links.iter().enumerate() {
            write!(
                text,
                r#"<Relationship Id="rId{}" Type="{REL}/{role}" Target="{target}"/>"#,
                index + 1
            )
            .unwrap();
        }
        text.push_str("</Relationships>");
        self.xml(&rel_path(part), &text)
    }

    pub fn finish(mut self, kind: Kind) -> Result<Vec<u8>> {
        self.links("", &[("officeDocument", kind.main_part())])?;
        let content = format!(
            r#"<Types xmlns="{TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}</Types>"#,
            self.types
        );
        self.xml("[Content_Types].xml", &content)?;
        Ok(self.zip.finish()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_only_internal_data() {
        let part = "xl/workbook.xml";
        for (input, expected) in [
            ("worksheets/s1.xml", "xl/worksheets/s1.xml"),
            ("/data.xml", "data.xml"),
            ("../data.xml", "data.xml"),
        ] {
            assert_eq!(resolve(part, input).unwrap(), expected);
        }
        for bad in [
            "",
            "../../secret",
            "/../file",
            "https://example.test",
            "\\\\server",
            "file:%2e",
            "//share/data",
            "foo\\bar",
            "?unknown",
            "/",
        ] {
            assert!(resolve(part, bad).is_err(), "{bad}");
        }
    }
}

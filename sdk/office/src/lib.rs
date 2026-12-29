//! Native document formats for Orbita Office.
//!
//! The reader follows internal package relationships only. A save creates a
//! fresh archive from the editable model, never copying opaque embedded code
//! or external links. Keep the original file when importing a rich document.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod book;
pub mod document;
mod package;
pub mod slides;
mod xml;

pub use book::Workbook;
pub use document::Document;
pub use slides::Presentation;

use package::{Input, Output};

/// The file could not be read or exported in the supported profile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A corrupt ZIP directory, compressed member or checksum.
    Archive,
    /// Invalid XML, relationships, version or cell coordinates.
    Format,
    /// Unsupported content such as VBA, external data, or encryption.
    Unsupported,
    /// A file, member, or editable model exceeds the configured budget.
    Limit,
    /// Text contains a character that XML cannot represent.
    Character,
}

impl From<orbita_zip::Error> for Error {
    fn from(value: orbita_zip::Error) -> Self {
        match value {
            orbita_zip::Error::Limit => Self::Limit,
            _ => Self::Archive,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::Archive => "Invalid or damaged ZIP package",
            Self::Format => "Invalid document data",
            Self::Unsupported => "Unsupported document feature",
            Self::Limit => "Document exceeds the import or export budget",
            Self::Character => "Text cannot be represented in XML",
        })
    }
}
impl std::error::Error for Error {}

/// Result of a document operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Recognized, editable file types. Detection uses the actual package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Word-processing document.
    Text,
    /// Spreadsheet workbook.
    Book,
    /// Presentation.
    Slides,
}

impl Kind {
    /// Conventional lowercase file extension without a leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Text => "docx",
            Self::Book => "xlsx",
            Self::Slides => "pptx",
        }
    }

    /// Identify a supported extension, ignoring ASCII case.
    pub fn from_extension(name: &str) -> Option<Self> {
        [Self::Text, Self::Book, Self::Slides]
            .into_iter()
            .find(|kind| kind.extension().eq_ignore_ascii_case(name))
    }

    fn main_type(self) -> &'static str {
        match self {
            Self::Text => "wordprocessingml.document.main+xml",
            Self::Book => "spreadsheetml.sheet.main+xml",
            Self::Slides => "presentationml.presentation.main+xml",
        }
    }

    fn main_part(self) -> &'static str {
        match self {
            Self::Text => "word/document.xml",
            Self::Book => "xl/workbook.xml",
            Self::Slides => "ppt/presentation.xml",
        }
    }
}

/// A complete editable Orbita Office file.
#[derive(Clone, Debug, PartialEq)]
pub enum File {
    /// Text, paragraphs and inline formatting.
    Text(Document),
    /// Worksheets, cells and formulas.
    Book(Workbook),
    /// Slides in presentation order.
    Slides(Presentation),
}

impl File {
    /// Start a new file without opening or creating a system file.
    pub fn new(kind: Kind) -> Self {
        match kind {
            Kind::Text => Self::Text(Document::default()),
            Kind::Book => Self::Book(Workbook::default()),
            Kind::Slides => Self::Slides(Presentation::default()),
        }
    }

    /// Read a bounded Office Open XML file from memory.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let (package, kind, path) = Input::open(bytes)?;
        Ok(match kind {
            Kind::Text => Self::Text(Document::read(&package, &path)?),
            Kind::Book => Self::Book(Workbook::read(&package, &path)?),
            Kind::Slides => Self::Slides(Presentation::read(&package, &path)?),
        })
    }

    /// Identify the current model.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Text(_) => Kind::Text,
            Self::Book(_) => Kind::Book,
            Self::Slides(_) => Kind::Slides,
        }
    }

    /// Serialize a new OOXML package. No source entry is copied implicitly.
    pub fn save(&self) -> Result<Vec<u8>> {
        let mut package = Output::default();
        match self {
            Self::Text(doc) => doc.write(&mut package)?,
            Self::Book(book) => book.write(&mut package)?,
            Self::Slides(deck) => deck.write(&mut package)?,
        }
        package.finish(self.kind())
    }
}

#[cfg(test)]
mod tests {
    mod shared;

    use super::*;
    use orbita_zip::{Archive, Writer};

    #[test]
    fn blank_documents_reopen_and_export_identically() {
        for kind in [Kind::Text, Kind::Book, Kind::Slides] {
            let file = File::new(kind);
            let bytes = file.save().unwrap();
            let copy = File::open(&bytes).unwrap();
            assert_eq!(copy, file);
            assert_eq!(copy.save().unwrap(), bytes);
        }
    }

    fn mutate(target: &str, update: impl FnOnce(String) -> String) -> Vec<u8> {
        let data = File::new(Kind::Book).save().unwrap();
        let archive = Archive::open(&data).unwrap();
        let mut writer = Writer::default();
        for path in archive.names().filter(|&p| p != target) {
            writer
                .file(path, &archive.extract(path, 65536).unwrap().unwrap())
                .unwrap();
        }
        let bytes = archive.extract(target, 65536).unwrap().unwrap_or_default();
        writer
            .file(target, update(String::from_utf8(bytes).unwrap()).as_bytes())
            .unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn no_external_parts_duplicate_relationships_dtd_or_macros() {
        for path in ["https://example.test/workbook.xml", "../../file.xml"] {
            let data = mutate("_rels/.rels", |s| s.replace("xl/workbook.xml", path));
            assert_eq!(File::open(&data), Err(Error::Format));
        }
        let external = mutate("_rels/.rels", |s| {
            s.replace("Target=", r#"TargetMode="External" Target="#)
        });
        assert_eq!(File::open(&external), Err(Error::Format));
        let duplicate = mutate("xl/_rels/workbook.xml.rels", |s| {
            let entry =
                &s[s.find("<Relationship Id").unwrap()..s.find("</Relationships>").unwrap()];
            s.replace("</Relationships>", &format!("{entry}</Relationships>"))
        });
        assert_eq!(File::open(&duplicate), Err(Error::Format));
        let data = mutate("xl/vbaProject.bin", |_| "untrusted content".into());
        assert_eq!(File::open(&data), Err(Error::Unsupported));
        let data = mutate("xl/workbook.xml", |_| {
            "<!DOCTYPE book [<!ENTITY x 'test'>]><book>&x;</book>".into()
        });
        assert_eq!(File::open(&data), Err(Error::Format));
    }

    #[test]
    fn malformed_zip_and_member_corruption() {
        assert_eq!(File::open(b"PK"), Err(Error::Archive));
        let mut data = File::new(Kind::Text).save().unwrap();
        let offset = 30 + "word/document.xml".len();
        data[offset] ^= 0x70;
        assert_eq!(File::open(&data), Err(Error::Archive));
    }
}

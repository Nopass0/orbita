//! Resolve an APK's own default string and layout resources. No Android
//! framework resource fallback, file paths, external packages or themes.
mod layout;
mod table;

use super::{Error, Error::Resources as Bad, Result, dex::Node, xml};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use orbita_zip::Archive;

const MAX_LAYOUTS: usize = 8;
const MAX_ENTRIES: usize = 256;
pub(crate) const MAX_NODES: usize = 48;

/// A validated, parent-first, shallow hierarchy. Every index and literal
/// belongs to this particular APK. Inflation doesn't touch the ZIP or VFS.
pub(crate) struct Item {
    pub kind: Node,
    pub parent: Option<usize>,
    pub id: i32,
    pub text: Option<u16>,
    pub size: Option<f32>,
    pub centered: bool,
    pub enabled: bool,
    pub padding: [u16; 4],
}

#[derive(Default)]
pub(crate) struct Resources {
    text: Vec<String>,
    strings: BTreeMap<u32, u16>,
    layouts: BTreeMap<u32, Vec<Item>>,
}

impl Resources {
    pub(crate) fn read(zip: &Archive<'_>, package: &str) -> Result<Self> {
        let Some(raw) = zip.extract("resources.arsc", 256 * 1024)? else {
            return Ok(Self::default());
        };
        let mut table = table::read(&raw, package).map_err(xml_error)?;
        let mut total = 0;
        for (id, path) in table.paths {
            let bytes = zip.extract(&path, 64 * 1024)?.ok_or(Bad)?;
            total += bytes.len();
            if total > 256 * 1024 {
                return Err(Error::Limit);
            }
            let items = layout::read(&bytes, &mut table.res, &table.ids).map_err(xml_error)?;
            table.res.layouts.insert(id, items);
        }
        Ok(table.res)
    }

    fn literal(&mut self, text: &str) -> Result<u16> {
        if !text.is_empty() && !xml::visible(text, 512) {
            return Err(Bad);
        }
        // At most one string per resource and one literal per node.
        if self.text.len() >= MAX_ENTRIES + MAX_LAYOUTS * MAX_NODES {
            return Err(Error::Limit);
        }
        let index = self.text.len() as u16;
        self.text.push(String::from(text));
        Ok(index)
    }

    pub(crate) fn reference(&self, id: u32) -> Result<u16> {
        self.strings.get(&id).copied().ok_or(Bad)
    }
    pub(crate) fn text(&self, index: u16) -> Result<&str> {
        self.text
            .get(usize::from(index))
            .map(String::as_str)
            .ok_or(Bad)
    }
    pub(crate) fn layout(&self, id: u32) -> Result<&[Item]> {
        self.layouts.get(&id).map(Vec::as_slice).ok_or(Bad)
    }
}

fn xml_error(e: Error) -> Error {
    match e {
        Error::Manifest => Bad,
        _ => e,
    }
}

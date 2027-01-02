//! Resolve an APK's own localized strings and qualified layouts. No Android
//! framework resource fallback, filesystem paths or external packages.
mod dimension;
use dimension::Dimension;
mod layout;
mod locale;
mod menu;
mod preference;
mod qualifiers;
use qualifiers::Qualifiers;
pub use menu::{MenuItem, OptionsMenu};
pub use preference::{Preference, PreferenceKind, PreferenceScreen};
mod table;
pub(super) use table::preview::resolve as preview;
#[cfg(feature = "stream-launch")]
pub(crate) use table::provider::provider_values;

use super::{Error, Error::Resources as Bad, Result, dex::Node, xml};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use orbita_zip::Archive;

const MAX_LAYOUTS: usize = 8;
const MAX_ENTRIES: usize = 256;
pub(crate) const MAX_ARRAY_ITEMS: usize = 16;
pub(crate) const MAX_NODES: usize = 48;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    #[default]
    Plain,
    Single,
    Multiple,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Picker {
    pub choice: Choice,
    pub threshold: u16,
    pub width: u16,
    pub columns: u8,
    pub row_gap: u8,
    pub gap: u8,
}

/// Determinate progress. Integer scaling is bounded independently of the
/// number of controls, and invalid XML never changes the native slider range.
#[derive(Clone, Copy)]
pub(crate) struct Meter {
    pub value: u16,
    pub maximum: u16,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            value: 0,
            maximum: 100,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
    Visible,
    Invisible,
    Gone,
}

impl Visibility {
    pub(crate) fn parse(value: u32) -> Result<Self> {
        match value {
            0 => Ok(Self::Visible),
            4 => Ok(Self::Invisible),
            8 => Ok(Self::Gone),
            _ => Err(Bad),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FrameParams {
    pub visibility: Visibility,
    pub wrap_width: bool,
    pub center: bool,
}

/// A validated, parent-first, shallow hierarchy. Every index and literal
/// belongs to this particular APK. Inflation doesn't touch the ZIP or VFS.
pub(crate) struct Item {
    pub frame: Option<FrameParams>,
    pub kind: Node,
    pub parent: Option<usize>,
    pub id: i32,
    pub click: Option<String>,
    pub text: Option<u16>,
    pub hint: Option<u16>,
    pub max_units: u16,
    pub picker: Picker,
    pub meter: Meter,
    pub ems: u8,
    pub toggle: Option<[u16; 2]>,
    pub radio_id: i32,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub weight: f32,
    pub fills_height: bool,
    pub image_height: u16,
    pub spacing: f32,
    pub color: Option<u32>,
    pub centered: bool,
    pub right_aligned: bool,
    pub enabled: bool,
    pub checked: bool,
    pub padding: [u16; 4],
}

pub(super) enum IconFile {
    Raster {
        png: Vec<u8>,
        background: Option<u32>,
    },
    Vector(Vec<u8>),
}

/// Native colors for the application surface. System chrome, prompts
/// and OS warnings always use Orbita's own theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowTheme {
    Dark,
    Black,
    Light,
    White,
}

#[derive(Default)]
pub(crate) struct Resources {
    themes: BTreeMap<u32, (WindowTheme, Option<u32>)>,
    activity_themes: Vec<Option<WindowTheme>>,
    text: Vec<String>,
    translations: locale::Translations,
    strings: BTreeMap<u32, u16>,
    // Original key index and unique localized text slots in array order.
    arrays: BTreeMap<u32, (u32, Vec<u16>)>,
    colors: BTreeMap<u32, u32>,
    dimensions: BTreeMap<u32, Dimension>,
    layouts: BTreeMap<u32, Vec<Item>>,
    alternatives: BTreeMap<(u32, Qualifiers), Vec<Item>>,
    menus: BTreeMap<u32, Vec<menu::Entry>>,
    // Inflation uses a checked ZIP member only when requested.
    xml_files: BTreeMap<u32, String>,
    settings: Option<(u32, Vec<u8>)>,
    xml_remaining: usize,
}

pub(crate) fn supported_tag(tag: &str) -> bool {
    locale::Locale::parse(tag).is_some()
}

fn label(text: &str) -> bool {
    text.len() <= 512
        && text.split('\n').count() <= 16
        && text
            .split('\n')
            .all(|line| line.is_empty() || xml::visible(line, 512))
}

impl Resources {
    pub(super) fn bind_themes(&mut self, ids: &[Option<u32>]) {
        // Unresolved custom styles keep the system's own surface.
        self.activity_themes = ids
            .iter()
            .map(|id| id.and_then(|id| self.theme(id).ok()))
            .collect();
    }

    pub(crate) fn initial_theme(&self, slot: Option<usize>) -> Option<WindowTheme> {
        self.activity_themes.get(slot?).copied().flatten()
    }

    pub(crate) fn read(zip: &Archive<'_>, package: &str) -> Result<Self> {
        Self::read_with_icon(zip, package, None).map(|(res, _)| res)
    }

    pub(super) fn read_with_icon(
        zip: &Archive<'_>,
        package: &str,
        icon: Option<u32>,
    ) -> Result<(Self, Option<IconFile>)> {
        let Some(raw) = zip.extract_cow("resources.arsc", 256 * 1024)? else {
            return Ok((Self::default(), None));
        };
        let mut table = table::read(&raw, package, icon).map_err(xml_error)?;
        let mut total = menu::read(zip, &mut table).map_err(xml_error)?;
        for ((id, variant), path) in table.paths {
            let bytes = zip.extract_cow(&path, 64 * 1024)?.ok_or(Bad)?;
            total += bytes.len();
            if total > 256 * 1024 {
                return Err(Error::Limit);
            }
            let items = layout::read(&bytes, &mut table.res, &table.ids).map_err(xml_error)?;
            if variant == Qualifiers::default() {
                table.res.layouts.insert(id, items);
            } else {
                table.res.alternatives.insert((id, variant), items);
            }
        }
        table.res.xml_remaining = 256 * 1024 - total;
        let icon = table.icons.select(zip, icon, &table.res);
        Ok((table.res, icon))
    }

    pub(super) fn shortcut(
        zip: &Archive<'_>,
        package: &str,
        icon: Option<u32>,
    ) -> Result<(Self, Option<IconFile>)> {
        let Some(raw) = zip.extract_cow("resources.arsc", 256 * 1024)? else {
            return Ok((Self::default(), None));
        };
        let table = table::read(&raw, package, icon).map_err(xml_error)?;
        let icon = table.icons.select(zip, icon, &table.res);
        Ok((table.res, icon))
    }

    fn literal(&mut self, text: &str) -> Result<u16> {
        if !label(text) {
            return Err(Bad);
        }
        // Plain strings and array items share the original fixed text
        // budget with the labels and hints of inflated layouts.
        if self.text.len() >= MAX_ENTRIES + 2 * MAX_LAYOUTS * MAX_NODES {
            return Err(Error::Limit);
        }
        let index = self.text.len() as u16;
        self.text.push(String::from(text));
        Ok(index)
    }

    pub(crate) fn reference(&self, id: u32) -> Result<u16> {
        self.strings.get(&id).copied().ok_or(Bad)
    }
    pub(crate) fn dimension(&self, id: u32) -> Result<Dimension> {
        self.dimensions.get(&id).copied().ok_or(Bad)
    }
    pub(crate) fn string_array(&self, id: u32) -> Result<&[u16]> {
        self.arrays
            .get(&id)
            .map(|(_, slots)| slots.as_slice())
            .ok_or(Bad)
    }
    pub(crate) fn locale_parts(&self) -> (&str, &str, &str) {
        self.translations.selected_parts()
    }

    pub(crate) fn select_language(&mut self, tag: &str) {
        self.translations.select(tag);
    }

    pub(crate) fn text(&self, index: u16) -> Result<&str> {
        if let Some(translation) = self.translations.text(index) {
            return Ok(translation);
        }
        self.text
            .get(usize::from(index))
            .map(String::as_str)
            .ok_or(Bad)
    }
    pub(crate) fn layout_for(
        &self,
        id: u32,
        viewport: Option<crate::Viewport>,
    ) -> Result<&[Item]> {
        if let Some(viewport) = viewport {
            let (dp, dark) = viewport.layout_configuration();
            // Reverse priority order. All alternatives together are bounded
            // by the XML byte and layout count limits of this APK.
            for ((candidate, qualifier), items) in self.alternatives.iter().rev() {
                if *candidate == id && qualifier.matches(dp, dark) {
                    return Ok(items);
                }
            }
        }
        self.layout(id)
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

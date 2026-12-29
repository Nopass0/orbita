//! Local options menu resources. Only flat item lists, never XML event
//! handlers, code, action providers, submenus or external resource paths.
use super::*;
use xml::{Attrs, Value, Visitor};

pub(super) const MAX_MENUS: usize = 8;
const MAX_ITEMS: usize = u32::BITS as usize;

pub(crate) struct Entry {
    pub(crate) id: u32,
    pub(crate) title: u16,
    icon: Option<u32>,
    if_room: bool,
}

/// A single inflation. Changes to this menu never alter the APK or another
/// Activity's menu. The backing text belongs to the selected locale.
pub struct OptionsMenu<'a>(Vec<MenuItem<'a>>);

pub struct MenuItem<'a> {
    entry: &'a Entry,
    title: &'a str,
    visible: bool,
}

impl<'a> OptionsMenu<'a> {
    /// Hidden entries remain addressable by their Android resource IDs.
    pub fn find_item(&mut self, id: u32) -> Option<&mut MenuItem<'a>> {
        self.0.iter_mut().find(|item| item.id() == id)
    }

    pub fn visible_items(&self) -> impl Iterator<Item = &MenuItem<'a>> {
        self.0.iter().filter(|item| item.visible)
    }
}

impl<'a> MenuItem<'a> {
    pub fn id(&self) -> u32 {
        self.entry.id
    }
    pub fn title(&self) -> &'a str {
        self.title
    }
    pub fn icon_id(&self) -> Option<u32> {
        self.entry.icon
    }
    pub fn show_if_room(&self) -> bool {
        self.entry.if_room
    }
    pub fn set_visible(&mut self, visible: bool) -> &mut Self {
        self.visible = visible;
        self
    }
}

impl Resources {
    pub(crate) fn menu_entries(&self, resource: u32) -> Result<&[Entry]> {
        let items = self.menus.get(&resource).ok_or(Bad)?;
        if !(1..=MAX_ITEMS).contains(&items.len()) {
            return Err(Bad);
        }
        Ok(items)
    }

    pub(crate) fn options_menu(&self, resource: u32) -> Result<OptionsMenu<'_>> {
        let source = self.menu_entries(resource)?;
        let mut items = Vec::with_capacity(source.len());
        for entry in source {
            let title = self.text(entry.title)?;
            if !xml::visible(title, 512) {
                return Err(Bad);
            }
            items.push(MenuItem {
                entry,
                title,
                visible: true,
            });
        }
        Ok(OptionsMenu(items))
    }
}

struct Menu<'a> {
    res: &'a mut Resources,
    ids: &'a BTreeSet<u32>,
    entries: Vec<Entry>,
}

impl Visitor for Menu<'_> {
    const ANDROID_ATTRIBUTES: Option<&'static [(&'static str, u32)]> = Some(&[
        ("icon", 0x0101_0002),
        ("id", 0x0101_00d0),
        ("title", 0x0101_01e1),
        ("showAsAction", 0x0101_02d9),
    ]);

    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        if (depth, parent, tag) == (0, "", "menu") && attrs.0.is_empty() {
            return Ok(());
        }
        if (depth, parent, tag) != (1, "menu", "item") {
            return Err(Bad);
        }
        if self.entries.len() >= MAX_ITEMS {
            return Err(Error::Limit);
        }
        let mut attrs = attrs.0;
        let Some(Value::Reference(id)) = attrs.remove("id") else {
            return Err(Bad);
        };
        if !self.ids.contains(&id) || self.entries.iter().any(|entry| entry.id == id) {
            return Err(Bad);
        }
        let if_room = match attrs.remove("showAsAction") {
            None | Some(Value::Integer(0)) => false,
            Some(Value::Integer(1)) => true,
            _ => return Err(Bad),
        };
        let icon = match attrs.remove("icon") {
            Some(Value::Reference(icon)) => Some(icon),
            None => None,
            _ => return Err(Bad),
        };
        let title = match attrs.remove("title") {
            Some(Value::Reference(rid)) => self.res.reference(rid)?,
            Some(Value::String(text)) => self.res.literal(text)?,
            _ => return Err(Bad),
        };
        if !attrs.is_empty() || !xml::visible(self.res.text(title)?, 512) {
            return Err(Bad);
        }
        self.entries.push(Entry {
            id,
            title,
            icon,
            if_room,
        });
        Ok(())
    }
}

/// Menu XML and raster checks share the existing aggregate layout budget.
/// No unverified headers or user-controlled filesystem paths are consulted.
pub(super) fn read(zip: &Archive<'_>, table: &mut table::Table) -> Result<usize> {
    let mut total = 0usize;
    let mut seen = BTreeSet::new();
    for (&id, path) in &table.menus {
        let bytes = zip
            .extract_cow(path, (256 * 1024 - total).min(64 * 1024))?
            .ok_or(Bad)?;
        total += bytes.len();
        let mut menu = Menu {
            res: &mut table.res,
            ids: &table.ids,
            entries: Vec::new(),
        };
        xml::walk(&bytes, &mut menu)?;
        if menu.entries.is_empty() {
            return Err(Bad);
        }
        for icon in menu.entries.iter().filter_map(|entry| entry.icon) {
            let path = table.icons.raster(icon).ok_or(Bad)?;
            if seen.insert(path) {
                let png = zip
                    .extract_cow(path, (256 * 1024 - total).min(160 * 1024))?
                    .ok_or(Bad)?;
                total += png.len();
                if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Err(Bad);
                }
            }
        }
        menu.res.menus.insert(id, menu.entries);
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rejects_foreign_ids_duplicate_entries_and_unsupported_attributes() {
        let mut res = Resources::default();
        let ids = BTreeSet::from([0x7f05_0001]);
        let mut menu = Menu {
            res: &mut res,
            ids: &ids,
            entries: Vec::new(),
        };
        let attrs = || {
            Attrs(BTreeMap::from([
                ("id", Value::Reference(0x7f05_0001)),
                ("title", Value::String("Open")),
            ]))
        };
        assert!(menu.enter("item", "item", attrs(), 2).is_err());
        for (key, value) in [
            ("id", Value::Reference(0x0102_0001)),
            ("title", Value::Reference(0x7f05_0001)),
            ("title", Value::String("")),
            ("title", Value::String("Open\nFile")),
            ("onClick", Value::String("open")),
            ("showAsAction", Value::Integer(4)),
            ("icon", Value::String("res/file.png")),
        ] {
            let mut a = attrs();
            a.0.insert(key, value);
            assert!(menu.enter("menu", "item", a, 1).is_err());
        }
        assert!(menu.entries.is_empty());
        menu.enter("menu", "item", attrs(), 1).unwrap();
        assert!(menu.enter("menu", "item", attrs(), 1).is_err());
        assert_eq!(menu.entries.len(), 1);
    }

    #[test]
    fn menu_paths_reject_aliases_to_other_directories() {
        for path in ["res/menu/actions.xml", "res/s-.xml"] {
            assert!(table::xml_path(path, "actions", "menu"));
        }
        for path in [
            "res/layout/actions.xml",
            "res/menu/other.xml",
            "res/menu/../actions.xml",
            "res/_.//actions.xml",
            "res/..xml",
        ] {
            assert!(!table::xml_path(path, "actions", "menu"));
        }
    }
}

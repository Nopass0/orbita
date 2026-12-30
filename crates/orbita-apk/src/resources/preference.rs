//! A bounded draft of Android's legacy PreferenceScreen. Only the owning
//! Activity may commit edits or dispatch a click through its normal services.
use super::*;
use crate::{
    Preferences,
    activity::preferences::{self, Scalar},
};
use xml::{Attrs, Value, Visitor};

pub struct PreferenceScreen<'a>(Vec<Preference<'a>>);

pub struct Preference<'a> {
    pub key: Option<String>,
    pub title: String,
    pub kind: PreferenceKind<'a>,
    summary: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum PreferenceKind<'a> {
    Category,
    Action,
    CheckBox(bool),
    List {
        /// Display labels and corresponding stable private-store values.
        entries: Vec<(&'a str, &'a str)>,
        selected: Option<usize>,
    },
}

impl Preference<'_> {
    pub(crate) fn follows_selection(&self) -> bool {
        self.summary.as_deref() == Some("%s") && matches!(self.kind, PreferenceKind::List { .. })
    }

    pub fn summary(&self) -> Option<&str> {
        match (&self.kind, self.summary.as_deref()) {
            (PreferenceKind::List { entries, selected }, Some("%s")) => {
                Some(selected.map_or("", |index| entries[index].0))
            }
            (_, summary) => summary,
        }
    }
}

impl<'a> PreferenceScreen<'a> {
    pub fn items(&self) -> &[Preference<'a>] {
        &self.0
    }

    pub fn find_preference(&self, key: &str) -> Option<&Preference<'a>> {
        self.0.iter().find(|r| r.key.as_deref() == Some(key))
    }

    fn get(&mut self, key: &str) -> Result<&mut Preference<'a>> {
        self.0
            .iter_mut()
            .find(|r| r.key.as_deref() == Some(key))
            .ok_or(Bad)
    }

    /// Select by index, returning the stored value, never its translated label.
    pub fn select(&mut self, key: &str, index: usize) -> Result<&'a str> {
        let PreferenceKind::List { entries, selected } = &mut self.get(key)?.kind else {
            return Err(Bad);
        };
        let value = entries.get(index).ok_or(Bad)?.1;
        *selected = Some(index);
        Ok(value)
    }

    pub fn set_checked(&mut self, key: &str, value: bool) -> Result<()> {
        let PreferenceKind::CheckBox(checked) = &mut self.get(key)?.kind else {
            return Err(Bad);
        };
        *checked = value;
        Ok(())
    }

    /// Replace a plain action's description in this inflation only.
    pub fn set_summary(&mut self, key: &str, text: &str) -> Result<()> {
        let row = self.get(key)?;
        if row.kind != PreferenceKind::Action || !label(text) {
            return Err(Bad);
        }
        row.summary = Some(String::from(text));
        Ok(())
    }

    /// Only direct children of the specified category may be removed.
    pub fn remove_preference(&mut self, category: &str, key: &str) -> bool {
        let mut inside = false;
        for (i, item) in self.0.iter().enumerate() {
            if item.kind == PreferenceKind::Category {
                inside = item.key.as_deref() == Some(category);
            } else if inside && item.key.as_deref() == Some(key) {
                self.0.remove(i);
                return true;
            }
        }
        false
    }
}

struct Screen<'a, 'p> {
    res: &'a Resources,
    prefs: &'p Preferences,
    store: String,
    rows: PreferenceScreen<'a>,
}

impl<'a> Screen<'a, '_> {
    fn label(&self, value: Value<'_>) -> Result<String> {
        let text = match value {
            Value::String(s) => s,
            Value::Reference(id) => self.res.text(self.res.reference(id)?)?,
            _ => return Err(Bad),
        };
        if text.is_empty() || !label(text) {
            return Err(Bad);
        }
        Ok(String::from(text))
    }

    fn choices(
        &self,
        names: Option<Value<'_>>,
        values: Option<Value<'_>>,
        current: Option<&str>,
        initial: Option<&str>,
    ) -> Result<PreferenceKind<'a>> {
        let (Some(Value::Reference(names)), Some(Value::Reference(values))) = (names, values)
        else {
            return Err(Bad);
        };
        let labels = self.res.string_array(names)?;
        let values = self.res.string_array(values)?;
        if labels.is_empty() || labels.len() != values.len() {
            return Err(Bad);
        }
        let mut entries = Vec::with_capacity(labels.len());
        let mut seen = BTreeSet::new();
        for (&label, &slot) in labels.iter().zip(values) {
            let name = self.res.text(label)?;
            let value = self.res.text(slot)?;
            if !xml::visible(name, 512)
                || !xml::visible(value, 256)
                || self.res.text.get(usize::from(slot)).ok_or(Bad)? != value
                || !seen.insert(value)
            {
                return Err(Bad);
            }
            entries.push((name, value));
        }
        if initial.is_some_and(|value| !seen.contains(value)) {
            return Err(Bad);
        }
        let selected = current
            .map(|value| entries.iter().position(|&(_, v)| v == value).ok_or(Bad))
            .transpose()?;
        Ok(PreferenceKind::List { entries, selected })
    }
}

impl Visitor for Screen<'_, '_> {
    const ANDROID_ATTRIBUTES: Option<&'static [(&'static str, u32)]> = Some(&[
        ("entries", 0x0101_00b2),
        ("title", 0x0101_01e1),
        ("key", 0x0101_01e8),
        ("summary", 0x0101_01e9),
        ("defaultValue", 0x0101_01ed),
        ("entryValues", 0x0101_01f8),
    ]);

    // The general XML reader normally represents all integer types alike.
    fn accepts_type(name: &str, kind: u8) -> bool {
        name != "defaultValue" || matches!(kind, 3 | 0x12)
    }

    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        if (depth, parent, tag) == (0, "", "PreferenceScreen") && attrs.0.is_empty() {
            return Ok(());
        }
        if self.rows.0.len() >= preferences::ENTRIES {
            return Err(Error::Limit);
        }
        let category = (depth, parent, tag) == (1, "PreferenceScreen", "PreferenceCategory");
        if !category && (depth, parent) != (2, "PreferenceCategory") {
            return Err(Bad);
        }
        let mut a = attrs.0;
        let key = match a.remove("key") {
            None if category => None,
            Some(Value::String(k))
                if preferences::key(k) && self.rows.find_preference(k).is_none() =>
            {
                Some(String::from(k))
            }
            _ => return Err(Bad),
        };
        let title = self.label(a.remove("title").ok_or(Bad)?)?;
        if !xml::visible(&title, 512) {
            return Err(Bad);
        }
        let summary = a.remove("summary").map(|v| self.label(v)).transpose()?;
        let current = || {
            self.prefs
                .data
                .get(&(self.store.clone(), key.clone().unwrap_or_default()))
        };
        let kind = match tag {
            "PreferenceCategory" if category && summary.is_none() => PreferenceKind::Category,
            "Preference" => PreferenceKind::Action,
            "CheckBoxPreference" => {
                let initial = match a.remove("defaultValue") {
                    None | Some(Value::Integer(0)) => false,
                    Some(Value::Integer(u32::MAX)) => true,
                    _ => return Err(Bad),
                };
                PreferenceKind::CheckBox(match current() {
                    None => initial,
                    Some(Scalar::Flag(v)) => *v,
                    _ => return Err(Bad),
                })
            }
            "ListPreference" => {
                if summary
                    .as_deref()
                    .is_some_and(|s| s.contains('%') && s != "%s")
                {
                    return Err(Bad);
                }
                let initial = match a.remove("defaultValue") {
                    None => None,
                    Some(Value::String(s)) => Some(s),
                    _ => return Err(Bad),
                };
                let value = match current() {
                    None => initial,
                    Some(Scalar::Text(v)) => Some(v.as_str()),
                    _ => return Err(Bad),
                };
                self.choices(a.remove("entries"), a.remove("entryValues"), value, initial)?
            }
            _ => return Err(Bad),
        };
        if !a.is_empty() {
            return Err(Bad);
        }
        self.rows.0.push(Preference {
            title,
            key,
            summary,
            kind,
        });
        Ok(())
    }
}

impl Resources {
    pub(crate) fn preference_screen(
        &self,
        zip: &Archive<'_>,
        id: u32,
        package: &str,
        prefs: &Preferences,
    ) -> Result<PreferenceScreen<'_>> {
        let path = self.xml_files.get(&id).ok_or(Bad)?;
        let bytes = zip.extract_cow(path, 64 * 1024)?.ok_or(Bad)?;
        self.inflate_preferences(&bytes, package, prefs)
    }

    // Retain just the declared XML when the verified Fragment needs it.
    // This shares the layout/menu budget. Localized labels and private
    // values are resolved only at addPreferencesFromResource.
    pub(crate) fn load_settings(
        &mut self,
        zip: &Archive<'_>,
        id: u32,
        package: &str,
    ) -> Result<()> {
        let path = self.xml_files.get(&id).ok_or(Bad)?;
        let bytes = zip
            .extract_cow(path, self.xml_remaining.min(64 * 1024))?
            .ok_or(Bad)?;
        self.inflate_preferences(&bytes, package, &Preferences::default())?;
        self.settings = Some((id, bytes.into_owned()));
        Ok(())
    }

    pub(crate) fn settings_screen(
        &self,
        id: u32,
        package: &str,
        prefs: &Preferences,
    ) -> Result<PreferenceScreen<'_>> {
        let (expected, bytes) = self.settings.as_ref().ok_or(Bad)?;
        if *expected != id {
            return Err(Bad);
        }
        self.inflate_preferences(bytes, package, prefs)
    }

    fn inflate_preferences(
        &self,
        bytes: &[u8],
        package: &str,
        prefs: &Preferences,
    ) -> Result<PreferenceScreen<'_>> {
        prefs.check_private()?;
        let mut screen = Screen {
            res: self,
            prefs,
            store: preferences::default_name(package)?,
            rows: PreferenceScreen(Vec::new()),
        };
        xml::walk(bytes, &mut screen).map_err(xml_error)?;
        if screen.rows.0.is_empty() {
            return Err(Bad);
        }
        Ok(screen.rows)
    }
}

#[cfg(test)]
pub(super) mod tests;

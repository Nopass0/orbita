//! The kernel snapshots the xHCI device tree. Reading it here never calls a
//! control endpoint. The VID is an observation, not a claim of authentication.
use super::{Group, Inventory, Language, PATHS, String, Vec, format};
use crate::system::SystemPort;

pub(super) const SOURCE: usize = 1;

/// Ignore transient contention to avoid dropping a selected row for one
/// frame. A complete absence of the report still removes stale entries.
pub(super) fn current(sys: &mut dyn SystemPort, cached: &mut Option<Vec<u8>>) -> bool {
    let snapshot = sys
        .read_optional(PATHS[SOURCE], super::inventory::LIMIT)
        .ok()
        .flatten()
        .filter(|row| row.len() <= super::inventory::LIMIT);
    if snapshot.as_deref() == Some(b"USB bus busy, retry") || snapshot == *cached {
        return false;
    }
    *cached = snapshot;
    true
}

fn device_id(line: &str) -> Option<&str> {
    let mut fields = line.split_ascii_whitespace();
    let port = fields.next()?.strip_prefix("port=")?;
    if port.split('.').any(|n| n.parse::<u8>().is_err()) {
        return None;
    }
    fields.next()?.strip_prefix("slot=")?.parse::<u8>().ok()?;
    fields.next()?.strip_prefix("speed=")?.parse::<u8>().ok()?;
    let id = fields.next()?;
    let (vendor, product) = id.split_once(':')?;
    [vendor, product]
        .iter()
        .all(|part| part.len() == 4 && part.bytes().all(|c| c.is_ascii_hexdigit()))
        .then_some(id)
}

fn label(line: &str, language: Language) -> (String, &'static str) {
    if line.starts_with("xHCI ") {
        return (
            language.text("Контроллер xHCI", "xHCI controller").into(),
            "контроллер controller",
        );
    }
    let Some(id) = device_id(line) else {
        return ("USB".into(), "");
    };
    let mut mouse = false;
    let mut keyboard = false;
    let mut storage = false;
    for field in line.split_ascii_whitespace() {
        mouse |= field == "Mouse";
        keyboard |= field == "Keyboard";
        storage |= field.starts_with("disk=");
    }
    let (kind, aliases) = match (mouse, keyboard, storage) {
        (true, true, _) => (
            language.text("Клавиатура и мышь", "Keyboard and mouse"),
            "клавиатура мышь keyboard mouse hid",
        ),
        (true, false, _) => (language.text("Мышь", "Mouse"), "мышь mouse hid"),
        (false, true, _) => (
            language.text("Клавиатура", "Keyboard"),
            "клавиатура keyboard hid",
        ),
        (_, _, true) => (
            language.text("Накопитель", "Drive"),
            "диск накопитель storage disk",
        ),
        _ => ("USB", ""),
    };
    let vendor = if id.starts_with("1532:") {
        "Razer "
    } else {
        ""
    };
    let state = if line.contains("(offline)") {
        language.text(" · неактивный интерфейс", " · offline interface")
    } else {
        ""
    };
    (format!("{vendor}{kind} · {id}{state}"), aliases)
}

impl Inventory {
    pub(super) fn add_usb(&mut self, line: &str, language: Language) {
        let (title, aliases) = label(line, language);
        let before = self.entries.len();
        self.add(Group::Usb, &title, line, PATHS[SOURCE]);
        if self.entries.len() > before
            && let Some(last) = self.entries.last_mut()
        {
            last.search.push(' ');
            last.search.push_str(aliases);
            if device_id(line).is_some() {
                last.search.push_str(" vid pid");
            }
        }
    }
}

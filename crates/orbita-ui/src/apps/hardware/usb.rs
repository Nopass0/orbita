//! The kernel snapshots the xHCI device tree. Reading it here never calls a
//! control endpoint. The VID is an observation, not a claim of authentication.
use super::{Group, Inventory, Language, PATHS, String, Vec, format};
use crate::system::SystemPort;

mod hci;
mod probe;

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
    let slot = fields.next()?.strip_prefix("slot=")?.parse::<u8>().ok()?;
    let speed = fields.next()?.strip_prefix("speed=")?.parse::<u8>().ok()?;
    let id = fields.next()?;
    (probe::port(port) && slot > 0 && (1..=5).contains(&speed) && probe::id(id)).then_some(id)
}

pub(super) fn controller(line: &str) -> Option<&str> {
    probe::controller(line)
}

fn keyboard_id(line: &str) -> Option<u8> {
    line.split_ascii_whitespace().find_map(|field| {
        field
            .strip_prefix("Keyboard#")?
            .parse::<u8>()
            .ok()
            .filter(|&id| id > 0)
    })
}

fn volume(line: &str) -> bool {
    line.split_ascii_whitespace().any(|s| {
        s.strip_prefix("volume_id=")
            .is_some_and(|id| id.parse::<u8>().is_ok())
    })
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
    let mut hub = false;
    for field in line.split_ascii_whitespace() {
        mouse |= field == "Mouse";
        keyboard |= field == "Keyboard";
        storage |= field.starts_with("disk=");
        hub |= field == "Hub";
    }
    keyboard |= mouse && keyboard_id(line).is_some();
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
        _ if volume(line) => (
            language.text("Кнопки громкости", "Volume keys"),
            "громкость volume hid",
        ),
        _ if hub => (language.text("USB-хаб", "USB hub"), "хаб hub"),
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
    pub(super) fn add_usb(&mut self, line: &str, language: Language, bus: Option<&str>) {
        if line == "USB inventory truncated" {
            self.truncated = true;
            return;
        }
        if let Some(mut adapter) = hci::parse(line, language)
            && let Some(pci) = bus
        {
            let before = self.entries.len();
            adapter.detail.push_str(" · xHCI ");
            adapter.detail.push_str(pci);
            self.add(Group::Usb, &adapter.title, &adapter.detail, PATHS[SOURCE]);
            if self.entries.len() > before
                && let Some(last) = self.entries.last_mut()
            {
                last.hci = Some((adapter.instance, adapter.idle));
                last.search
                    .push_str(" bluetooth bt hci блютуз адаптер vid pid");
            }
            return;
        }
        let failure = probe::unbound(line, language);
        let (title, mut detail, aliases, has_id) = if let Some(note) = failure {
            self.truncated |= note.truncated;
            (note.title, note.detail, "без драйвера unbound", note.has_id)
        } else {
            let (title, aliases) = label(line, language);
            let id = device_id(line).is_some();
            let detail = if id && let Some(key) = keyboard_id(line) {
                format!(
                    "{} {key} · {line}",
                    language.text("Клавиатура ID", "Keyboard ID")
                )
            } else if id
                && line.contains("(offline)")
                && let Some((_, status)) = line.split_once(" completion=")
            {
                let code = status.split_ascii_whitespace().next().unwrap_or_default();
                format!("{} {code} · {line}", language.text("Код xHCI", "xHCI code"))
            } else {
                String::from(line)
            };
            (title, detail, aliases, id)
        };
        if !line.starts_with("xHCI ")
            && let Some(pci) = bus
        {
            detail.push_str(" · xHCI ");
            detail.push_str(pci);
        }
        let before = self.entries.len();
        self.add(Group::Usb, &title, &detail, PATHS[SOURCE]);
        if self.entries.len() > before
            && let Some(last) = self.entries.last_mut()
        {
            last.search.push(' ');
            last.search.push_str(aliases);
            if has_id {
                last.search.push_str(" vid pid");
                if volume(line) {
                    last.search.push_str(" громкость volume consumer mute");
                }
            }
            if line.starts_with("unbound ") {
                last.search.push(' ');
                last.search.push_str(&line.to_lowercase());
            }
        }
    }
}

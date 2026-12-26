//! Bounded, read-only snapshots. Only the four registered reports can be
//! opened. Data from firmware never acts as a path, markup or an action.
use crate::system::SystemPort;
use alloc::{format, string::String, vec::Vec};
use orbita_abi::appearance::Language;

pub(super) const PATHS: [&str; 4] = [
    "/proc/hardware.txt",
    "/proc/usb.txt",
    "/proc/pci.txt",
    "/proc/gpu.txt",
];
pub(super) const LIMIT: usize = 64 * 1024;
const MAX_ROWS: usize = 384;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub(super) enum Group {
    All,
    System,
    Memory,
    Display,
    Gpu,
    Usb,
    Pci,
    Network,
    Disk,
    Other,
}

impl Group {
    pub(super) const ITEMS: [Self; 10] = [
        Self::All,
        Self::System,
        Self::Memory,
        Self::Display,
        Self::Gpu,
        Self::Usb,
        Self::Pci,
        Self::Network,
        Self::Disk,
        Self::Other,
    ];
    pub(super) fn label(self, l: Language) -> &'static str {
        use Group::*;
        match self {
            All => l.text("Все", "All"),
            System => l.text("Система", "System"),
            Memory => l.text("Память", "Memory"),
            Display => l.text("Экраны", "Displays"),
            Gpu => l.text("Графика", "Graphics"),
            Usb => "USB",
            Pci => "PCI",
            Network => l.text("Сеть", "Network"),
            Disk => l.text("Накопители", "Storage"),
            Other => l.text("Другие", "Other"),
        }
    }
    fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "system" | "cpu" | "bios" | "firmware" | "uefi" | "platform" | "board" => Self::System,
            "memory" | "ram" => Self::Memory,
            "display" | "screen" | "monitor" | "edid" => Self::Display,
            "gpu" | "graphics" | "video" | "renderer" => Self::Gpu,
            "usb" | "hid" | "usb hid" => Self::Usb,
            "pci" | "pcie" => Self::Pci,
            "network" | "net" | "ethernet" | "wifi" | "wi-fi" => Self::Network,
            "storage" | "disk" | "nvme" | "sata" => Self::Disk,
            _ => Self::Other,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Entry {
    pub group: Group,
    pub title: String,
    pub detail: String,
    pub source: &'static str,
    pub search: String,
    /// Ephemeral USB generation and query permission from the driver.
    pub hci: Option<(u64, bool)>,
}

fn clean(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(768)
        .collect()
}

/// Use the same UTF-8 boundaries for animated height and drawing. Keep
/// identifiers intact when possible. Split a long token only if necessary.
pub(super) fn lines(mut text: &str, width: usize) -> impl Iterator<Item = &str> {
    core::iter::from_fn(move || {
        text = text.trim_start();
        if text.is_empty() {
            return None;
        }
        let mut boundary = text.len();
        if let Some((at, ch)) = text.char_indices().nth(width.max(1)) {
            boundary = if ch.is_whitespace() {
                at
            } else {
                text[..at].rfind(char::is_whitespace).unwrap_or(at)
            };
        }
        let (line, rest) = text.split_at(boundary);
        text = rest;
        Some(line.trim_end())
    })
}

#[derive(Default)]
pub(super) struct Inventory {
    pub entries: Vec<Entry>,
    pub available: [bool; 4],
    pub counts: [usize; 10],
    pub truncated: bool,
}

impl Inventory {
    pub(super) fn add(&mut self, group: Group, label: &str, detail: &str, source: &'static str) {
        if self.entries.len() >= MAX_ROWS {
            self.truncated = true;
            return;
        }
        let title = clean(label);
        let detail = clean(detail);
        if title.is_empty()
            || detail.is_empty()
            || self
                .entries
                .iter()
                .any(|e| e.group == group && e.title == title && e.detail == detail)
        {
            return;
        }
        let search = format!(
            "{} {} {} {} {title} {detail}",
            group.label(Language::Russian),
            group.label(Language::English),
            super::design::GROUPS[group as usize],
            source
        )
        .to_lowercase();
        self.counts[group as usize] += 1;
        self.counts[0] += 1;
        self.entries.push(Entry {
            group,
            title,
            detail,
            source,
            search,
            hci: None,
        });
    }

    pub(super) fn read(
        sys: &mut dyn SystemPort,
        language: Language,
        size: [u32; 2],
        usb: Option<&[u8]>,
    ) -> Self {
        let mut result = Self::default();
        let info = sys.info();
        let [width, height] = size;
        result.add(Group::System, &info.os, &info.machine, "Orbita");
        if info.cpus > 0 {
            result.add(
                Group::System,
                "CPU",
                &format!(
                    "{} {}",
                    info.cpus,
                    language.text("логических процессоров", "logical processors")
                ),
                "Orbita",
            );
        }
        result.add(Group::Memory, "RAM", &info.memory, "Orbita");
        if width != 0 && height != 0 {
            result.add(
                Group::Display,
                language.text("Область рабочего стола", "Desktop surface"),
                &format!("{width} × {height} px"),
                "Orbita",
            );
        }
        result.add(Group::Gpu, &info.gpu, &info.renderer, "Orbita");
        result.add(Group::Network, "Ethernet", &sys.network(), "Orbita");
        for (source, path) in PATHS.iter().enumerate() {
            if source == super::usb::SOURCE {
                if let Some(bytes) = usb {
                    result.parse(source, bytes, language);
                }
            } else if let Ok(Some(bytes)) = sys.read_optional(path, LIMIT) {
                result.parse(source, &bytes, language);
            }
        }
        result
    }

    pub(super) fn parse(&mut self, source: usize, bytes: &[u8], language: Language) {
        let Some(path) = PATHS.get(source) else {
            return;
        };
        if bytes.len() > LIMIT {
            self.truncated = true;
            return;
        }
        let Ok(text) = core::str::from_utf8(bytes) else {
            return;
        };
        let before = self.entries.len();
        let mut bus = None;
        for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if self.entries.len() >= MAX_ROWS {
                self.truncated = true;
                break;
            }
            if line.len() > 1536 {
                self.truncated = true;
                continue;
            }
            let mut fields = line.splitn(3, '|').map(str::trim);
            if let (Some(group), Some(label), Some(detail)) =
                (fields.next(), fields.next(), fields.next())
            {
                let kind = if source == super::usb::SOURCE {
                    Group::Usb
                } else {
                    Group::parse(group)
                };
                if kind == Group::Other && !group.is_empty() {
                    self.add(kind, &format!("{group} · {label}"), detail, path);
                } else {
                    self.add(kind, label, detail, path);
                }
                continue;
            }
            match source {
                super::usb::SOURCE => {
                    if line.starts_with("xHCI ") {
                        bus = super::usb::controller(line);
                    }
                    self.add_usb(line, language, bus);
                }
                2 => {
                    if let Some((head, detail)) = line.split_once(" vendor=") {
                        let name = line
                            .split_once("class=")
                            .and_then(|(_, s)| s.split_once(" ("))
                            .map_or("PCI", |(name, _)| name);
                        self.add(
                            Group::Pci,
                            &format!("{name} · {head}"),
                            &format!("vendor={detail}"),
                            path,
                        );
                    } else {
                        self.add(Group::Pci, "PCI", line, path);
                    }
                }
                3 => {
                    let (label, detail) = line.split_once('=').unwrap_or(("GPU", line));
                    self.add(Group::Gpu, label, detail, path);
                }
                _ => {}
            }
        }
        self.available[source] = self.entries.len() > before;
    }

    pub(super) fn visible(&self, group: Group, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                ((group == Group::All || e.group == group)
                    && query.split_whitespace().all(|word| e.search.contains(word)))
                .then_some(i)
            })
            .collect()
    }
}

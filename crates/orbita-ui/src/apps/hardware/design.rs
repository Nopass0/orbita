//! Validated, compiled layout for the test image only.
use super::super::layout::{Document, Order, Style, Surface};
use alloc::string::String;

pub(super) const GROUPS: [&str; 10] = [
    "all", "system", "memory", "display", "gpu", "usb", "pci", "network", "disk", "other",
];
pub(super) const COMMANDS: [&str; 3] = ["monitor", "copy", "refresh"];
pub(super) const HTML: &str = include_str!("../../../../../assets/apps/hardware/v1/layout.html");
pub(super) const CSS: &str = include_str!("../../../../../assets/apps/hardware/v1/style.css");

#[derive(Clone, Copy)]
pub(super) struct Design {
    pub groups: Order<10>,
    pub commands: Order<3>,
    pub background: Surface,
    pub card: Surface,
    pub inset: f32,
    pub gap: f32,
    pub radius: f32,
    pub row: f32,
    pub sidebar: f32,
    pub split: f32,
}

impl Design {
    pub(super) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut document = Document::read(html)?;
        let mut style = Style::read(css)?;
        let result = Self {
            groups: document.nav("hardware-groups", GROUPS, &["all"])?,
            commands: document.nav("hardware-controls", COMMANDS, &["refresh"])?,
            background: style.surface()?,
            card: style.pair("--card-dark", "--card-light")?,
            inset: style.px("--inset", 6, 28)?,
            gap: style.px("--gap", 4, 14)?,
            radius: style.px("--radius", 4, 28)?,
            row: style.px("--row-height", 60, 96)?,
            sidebar: style.px("--sidebar", 160, 216)?,
            split: style.px("--split-width", 620, 900)?,
        };
        document.end()?;
        style.end()?;
        Ok(result)
    }
}

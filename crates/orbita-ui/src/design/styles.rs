//! Small CSS subset resolving exactly one material per declared region.
use super::{DesignError, Material, WindowStyle};

pub(super) fn parse(mut tail: &str, sidebar: bool) -> Result<WindowStyle, DesignError> {
    use DesignError::{Regions, Style};
    let mut rules = [None; 3];
    while !tail.trim().is_empty() {
        let (selector, rest) = tail.split_once('{').ok_or(Style)?;
        let (body, next) = rest.split_once('}').ok_or(Style)?;
        tail = next;
        let i = match selector.trim() {
            "#titlebar" => 0,
            "#sidebar" if sidebar => 1,
            "#content" => 2,
            "#sidebar" => return Err(Regions),
            _ => return Err(Style),
        };
        if rules[i].is_some() {
            return Err(Regions);
        }
        let mut material = None;
        for declaration in body.split(';').map(str::trim).filter(|d| !d.is_empty()) {
            let (property, value) = declaration.split_once(':').ok_or(Style)?;
            if material.is_some() {
                return Err(Style);
            }
            material = Some(match (property.trim(), value.trim()) {
                ("--orbita-material", "glass") => Material::Glass,
                ("background-color", value) => {
                    let rgb = value.strip_prefix('#').ok_or(Style)?;
                    if rgb.len() != 6 || !rgb.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(Style);
                    }
                    Material::Solid(u32::from_str_radix(rgb, 16).map_err(|_| Style)?)
                }
                _ => return Err(Style),
            });
        }
        rules[i] = Some(material.ok_or(Style)?);
    }
    if sidebar && rules[1].is_none() {
        return Err(Regions);
    }
    Ok(WindowStyle { titlebar: rules[0].ok_or(Regions)?, sidebar: rules[1], content: rules[2].ok_or(Regions)? })
}

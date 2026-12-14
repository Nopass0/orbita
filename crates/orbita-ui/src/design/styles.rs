//! Small CSS subset resolving exactly one material per declared region.
use super::{DesignError, Material, WindowStyle};

/// Skip formatting whitespace and inert, complete CSS comments between rules.
/// The returned slice borrows the same source; no comment is copied or kept.
/// Disallow nested or unclosed comments so failed edits retain the last design.
fn rule_trivia(mut tail: &str) -> Result<&str, DesignError> {
    loop {
        tail = tail.trim_start();
        let Some(body) = tail.strip_prefix("/*") else {
            return Ok(tail);
        };
        let (comment, rest) = body.split_once("*/").ok_or(DesignError::Style)?;
        if comment.contains("/*") {
            return Err(DesignError::Style);
        }
        tail = rest;
    }
}

/// Parse one material per allowed region. Comments are accepted only at
/// rule boundaries and never alter selector or declaration tokenization.
pub(super) fn parse(mut tail: &str, sidebar: bool) -> Result<WindowStyle, DesignError> {
    use DesignError::{Regions, Style};
    let mut rules = [None; 3];
    loop {
        tail = rule_trivia(tail)?;
        if tail.is_empty() { break; }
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


#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str =
        "#titlebar { background-color: #f0e8dd; } #content { background-color: #123456; }";

    #[test]
    fn boundary_comments_do_not_influence_material_or_split_rules() {
        let commented = "/* внешний { } ; #sidebar */ #titlebar { background-color: #f0e8dd; } /* */ /* inside { } */ #content { background-color: #123456; } /* end */";
        assert_eq!(parse(commented, false), parse(CSS, false));
        assert_eq!(parse(commented, false).unwrap().content, Material::Solid(0x123456));
    }

    #[test]
    fn reject_unclosed_nested_and_inline_comments_in_the_pilot() {
        for invalid in [
            "/* unclosed",
            "/* outer /* inner */",
            "#titlebar /* inline */ { background-color: #f0e8dd; } #content { background-color: #123456; }",
            "#titlebar { background-color: #f0e8dd; } #content { /* inline */ background-color: #123456; }",
        ] {
            assert_eq!(parse(invalid, false), Err(DesignError::Style));
        }
    }
}

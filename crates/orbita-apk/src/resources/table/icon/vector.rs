//! Android VectorDrawable paths share their grammar with the platform SVG
//! renderer. Generate only a small static document of filled paths. Never
//! copy element names, attributes, arbitrary URLs or markup from the APK.
use super::*;
use core::fmt::Write;
use xml::{Attrs, Value, Visitor};

const VECTOR: &[(&str, u32)] = &[
    ("height", 0x0101_0155),
    ("width", 0x0101_0159),
    ("viewportWidth", 0x0101_0402),
    ("viewportHeight", 0x0101_0403),
];
const PATH: &[(&str, u32)] = &[
    ("fillColor", 0x0101_0404),
    ("pathData", 0x0101_0405),
    ("fillAlpha", 0x0101_04cc),
    ("fillType", 0x0101_051e),
];
const PATHS: usize = 32;
const DATA: usize = 8192;
const DOCUMENT: usize = 16 * 1024;

pub(super) fn read(bytes: &[u8], res: &Resources) -> Option<IconFile> {
    if bytes.len() > DOCUMENT {
        return None;
    }
    let mut document = Document {
        res,
        output: String::new(),
        paths: 0,
        remaining: DATA,
    };
    xml::walk(bytes, &mut document).ok()?;
    if document.paths == 0 {
        return None;
    }
    document.output.push_str("</svg>");
    (document.output.len() <= DOCUMENT).then(|| IconFile::Vector(document.output.into_bytes()))
}

struct Document<'a> {
    res: &'a Resources,
    output: String,
    paths: usize,
    remaining: usize,
}

impl Visitor for Document<'_> {
    const CHECK_MAP: bool = true;

    fn attributes(_: &str, tag: &str) -> Option<&'static [(&'static str, u32)]> {
        Some(match tag {
            "vector" => VECTOR,
            "path" => PATH,
            _ => &[],
        })
    }

    fn accepts_type(name: &str, kind: u8) -> bool {
        match name {
            "width" | "height" => kind == 5,
            "viewportWidth" | "viewportHeight" | "fillAlpha" => kind == 4,
            "pathData" => kind == 3,
            "fillColor" => matches!(kind, 1 | 0x1c..=0x1f),
            "fillType" => matches!(kind, 0x10 | 0x11),
            _ => false,
        }
    }

    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        match (parent, tag, depth) {
            ("", "vector", 0) if self.output.is_empty() => {
                for key in ["width", "height"] {
                    let Some(Value::Dimension(raw)) = attrs.0.get(key) else {
                        return Err(Bad);
                    };
                    if raw & 15 != 1 || !(1.0..=512.).contains(&Dimension::new(*raw)?.logical()) {
                        return Err(Bad);
                    }
                }
                let side = |key| match attrs.0.get(key) {
                    Some(Value::Float(bits)) if (1.0..=2048.).contains(&f32::from_bits(*bits)) => {
                        Ok(f32::from_bits(*bits))
                    }
                    _ => Err(Bad),
                };
                let w = side("viewportWidth")?;
                let h = side("viewportHeight")?;
                write!(
                    self.output,
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}">"#
                )
                .map_err(|_| Bad)?;
            }
            ("vector", "path", 1) if !self.output.is_empty() => {
                if self.paths >= PATHS {
                    return Err(Error::Limit);
                }
                let data = attrs.text("pathData").ok_or(Bad)?.trim();
                self.remaining = self.remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
                if !data.starts_with(['M', 'm'])
                    || !data.bytes().all(|byte| {
                        byte.is_ascii_digit()
                            || b"MmLlHhVvCcQqTtSsAaZzEe.+-, \r\n\t".contains(&byte)
                    })
                {
                    return Err(Bad);
                }
                let argb = match attrs.0.get("fillColor") {
                    Some(Value::Color(color)) => *color,
                    Some(Value::Reference(id)) => *self.res.colors.get(id).ok_or(Bad)?,
                    _ => return Err(Bad),
                };
                let alpha = match attrs.0.get("fillAlpha") {
                    Some(Value::Float(bits)) if (0.0..=1.).contains(&f32::from_bits(*bits)) => {
                        f32::from_bits(*bits)
                    }
                    None => 1.,
                    _ => return Err(Bad),
                } * (argb >> 24) as f32
                    / 255.;
                let rule = match attrs.0.get("fillType") {
                    None | Some(Value::Integer(0)) => "nonzero",
                    Some(Value::Integer(1)) => "evenodd",
                    _ => return Err(Bad),
                };
                // Numeric path syntax and rendering work are checked again
                // by the bounded no-network SVG rasterizer.
                let rgb = argb & 0xffffff;
                write!(self.output,r##"<path d="{data}" fill="#{rgb:06x}" fill-opacity="{alpha}" fill-rule="{rule}"/>"##).map_err(|_| Bad)?;
                self.paths += 1;
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
    fn leave(&mut self, _: &str, _: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    #[test]
    fn path_rejects_markup_references_or_excess_work() {
        let res = Resources::default();
        let mut doc = Document {
            res: &res,
            output: String::from("<svg>"),
            paths: 0,
            remaining: 128,
        };
        let attrs = |text| {
            Attrs(BTreeMap::from([
                ("pathData", Value::String(text)),
                ("fillColor", Value::Color(0xff123456)),
            ]))
        };
        for invalid in [
            "",
            "L0,0",
            "M0,0\"/><image href='x'/>",
            "M1,1&url(#ref)",
            "M1;2Z",
        ] {
            let mut isolated = Document {
                res: &res,
                output: String::from("<svg>"),
                paths: 0,
                remaining: 128,
            };
            assert!(isolated.enter("vector", "path", attrs(invalid), 1).is_err());
            assert_eq!(isolated.output, "<svg>");
        }
        let mut external = attrs("M0,0Z");
        external.0.insert("fillColor", Value::Reference(0x01060000));
        assert!(doc.enter("vector", "path", external, 1).is_err());
        assert!(doc.enter("vector", "group", attrs("M0,0Z"), 1).is_err());
        doc.remaining = 5;
        doc.enter("vector", "path", attrs("M0,0Z"), 1).unwrap();
        assert_eq!(
            doc.enter("vector", "path", attrs("M0,0Z"), 1),
            Err(Error::Limit)
        );
        doc.remaining = DATA;
        doc.paths = PATHS;
        assert_eq!(
            doc.enter("vector", "path", attrs("M0,0Z"), 1),
            Err(Error::Limit)
        );
        assert!(!Document::accepts_type("fillColor", 3));
        assert!(!Document::accepts_type("pathData", 1));
        assert!(!Document::accepts_type("width", 4));
    }
}

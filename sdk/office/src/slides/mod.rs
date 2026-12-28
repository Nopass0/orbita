//! Widescreen slides. Titles, body paragraphs and a per-slide color theme.
mod write;
use crate::{
    Error, Result,
    package::Input,
    xml::{self, REL, child},
};
use roxmltree::Node;

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
/// Maximum number of slides in the portable profile.
pub const MAX_SLIDES: usize = 48;

/// Coordinated background, title, body and divider colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Bright blue with white lettering.
    #[default]
    Ocean,
    /// Navy with mint accents.
    Night,
    /// A pale lavender page.
    Iris,
    /// Neutral print-like page.
    Paper,
}

impl Theme {
    /// 24-bit RGB for the background, title, body and divider.
    pub fn colors(self) -> [u32; 4] {
        match self {
            Self::Ocean => [0x1557be, 0xffffff, 0xe1efff, 0x8cf5de],
            Self::Night => [0x132339, 0xf5fbff, 0xd1e4fd, 0x58dbc4],
            Self::Iris => [0xefe9ff, 0x322759, 0x4b3b75, 0x774ac8],
            Self::Paper => [0xf9fafc, 0x102943, 0x30516c, 0x087565],
        }
    }

    /// The next color set in the editor palette.
    pub fn next(self) -> Self {
        match self {
            Self::Ocean => Self::Night,
            Self::Night => Self::Iris,
            Self::Iris => Self::Paper,
            Self::Paper => Self::Ocean,
        }
    }
}

/// One slide's editable content, with hard breaks between paragraphs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slide {
    /// Main heading.
    pub title: String,
    /// Subheading or body text.
    pub body: String,
    /// Shared editing and export colors.
    pub theme: Theme,
}

/// A presentation ordered by the slide list, independent of ZIP order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    /// Presentation order.
    pub slides: Vec<Slide>,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            slides: vec![Slide::default()],
        }
    }
}

fn shape_text(body: Node<'_, '_>) -> String {
    let mut text = String::new();
    for (i, p) in body
        .children()
        .filter(|n| n.has_tag_name((A, "p")))
        .enumerate()
    {
        if i > 0 {
            text.push('\n');
        }
        for n in p.children() {
            if n.has_tag_name((A, "br")) {
                text.push('\n');
            }
            if n.has_tag_name((A, "r")) || n.has_tag_name((A, "fld")) {
                for t in n.children().filter(|c| c.has_tag_name((A, "t"))) {
                    text.push_str(t.text().unwrap_or_default());
                }
            }
        }
    }
    text
}

// Explicit placeholder roles survive renaming and changes in drawing order.
// Older Orbita files used shape names, and plain text boxes have no roles.
fn slide_text(tree: Node<'_, '_>) -> (String, String) {
    let mut title = None;
    let mut legacy_title = None;
    let mut has_body = false;
    let mut blocks = vec![];
    for shape in tree.descendants().filter(|n| n.has_tag_name((P, "sp"))) {
        let Some(text) = child(shape, P, "txBody") else {
            continue;
        };
        let header = child(shape, P, "nvSpPr");
        let role = header
            .and_then(|n| child(n, P, "nvPr"))
            .and_then(|n| child(n, P, "ph"))
            .map(|n| n.attribute("type").unwrap_or("obj"));
        let name = header
            .and_then(|n| child(n, P, "cNvPr"))
            .and_then(|n| n.attribute("name"));
        match (role, name) {
            (Some("title" | "ctrTitle"), _) if title.is_none() => title = Some(blocks.len()),
            (None, Some("Orbita Title")) if legacy_title.is_none() => {
                legacy_title = Some(blocks.len())
            }
            (Some("body" | "subTitle" | "obj"), _) | (None, Some("Orbita Body")) => has_body = true,
            _ => {}
        }
        blocks.push(shape_text(text));
    }
    // A deleted title must not move a long body into the 1 KiB title field.
    let title = title
        .or(legacy_title)
        .or_else(|| {
            if has_body {
                None
            } else {
                blocks.iter().position(|t| !t.is_empty())
            }
        })
        .map(|i| blocks.remove(i))
        .unwrap_or_default();
    blocks.retain(|text| !text.is_empty());
    (title, blocks.join("\n"))
}

impl Slide {
    fn read(input: &Input<'_>, path: &str) -> Result<Self> {
        let data = input.text(path)?;
        let doc = xml::parse(&data)?;
        let root = doc.root_element();
        if !root.has_tag_name((P, "sld")) {
            return Err(Error::Format);
        }
        let content = child(root, P, "cSld").ok_or(Error::Format)?;
        let tree = child(content, P, "spTree").ok_or(Error::Format)?;
        let background = child(content, P, "bg")
            .and_then(|b| b.descendants().find(|c| c.has_tag_name((A, "srgbClr"))))
            .and_then(|c| c.attribute("val"))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok());
        let theme = [Theme::Ocean, Theme::Night, Theme::Iris, Theme::Paper]
            .into_iter()
            .find(|t| Some(t.colors()[0]) == background)
            .unwrap_or(Theme::Paper);
        let (title, body) = slide_text(tree);
        Ok(Self { title, body, theme })
    }
}

impl Presentation {
    /// Check count, individual text fields and the total text budget.
    pub fn check(&self) -> Result<()> {
        if self.slides.is_empty() {
            return Err(Error::Format);
        }
        if self.slides.len() > MAX_SLIDES {
            return Err(Error::Limit);
        }
        let mut total = 0;
        for slide in &self.slides {
            total += slide.title.len() + slide.body.len();
            if slide.title.len() > 1024
                || slide.body.len() > 8192
                || total > 65_536
                || slide.title.lines().count() > 16
                || slide.body.lines().count() > 96
            {
                return Err(Error::Limit);
            }
        }
        Ok(())
    }

    pub(crate) fn read(input: &Input<'_>, main: &str) -> Result<Self> {
        let refs = input.links(main)?;
        let data = input.text(main)?;
        let doc = xml::parse(&data)?;
        let root = doc.root_element();
        if !root.has_tag_name((P, "presentation")) {
            return Err(Error::Format);
        }
        let order = child(root, P, "sldIdLst").ok_or(Error::Format)?;
        let mut slides = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for entry in order.children().filter(|n| n.has_tag_name((P, "sldId"))) {
            if slides.len() >= MAX_SLIDES {
                return Err(Error::Limit);
            }
            let id = entry.attribute((REL, "id")).ok_or(Error::Format)?;
            let target = refs.target(id, "slide")?;
            if !seen.insert(target) {
                return Err(Error::Format);
            }
            let slide = Slide::read(input, target)?;
            if slide.title.len() > 1024 || slide.body.len() > 8192 {
                return Err(Error::Limit);
            }
            slides.push(slide);
        }
        let result = Self { slides };
        result.check()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn read_shapes(shapes: &[(&str, &str, &str)]) -> (String, String) {
        let mut tree = format!(r#"<p:spTree xmlns:p="{P}" xmlns:a="{A}">"#);
        for (name, ph, text) in shapes {
            write!(
                tree,
                r#"<p:sp><p:nvSpPr><p:cNvPr name="{name}"/><p:nvPr>{ph}</p:nvPr></p:nvSpPr>
                <p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
            )
            .unwrap();
        }
        tree.push_str("</p:spTree>");
        slide_text(xml::parse(&tree).unwrap().root_element())
    }

    #[test]
    fn explicit_title_wins_over_shape_names_and_drawing_order() {
        let (title, body) = read_shapes(&[
            ("Orbita Title", "", "A"),
            ("Orbita Title", r#"<p:ph type="body" idx="1"/>"#, "B"),
            ("Заголовок", r#"<p:ph type="ctrTitle"/>"#, "C"),
        ]);
        assert_eq!(title, "C");
        assert_eq!(body, "A\nB");
    }

    #[test]
    fn missing_or_empty_title_keeps_text_in_the_body() {
        let long = "А".repeat(600);
        for ph in [
            r#"<p:ph type="body"/>"#,
            r#"<p:ph type="subTitle"/>"#,
            r#"<p:ph idx="1"/>"#,
        ] {
            let (title, body) = read_shapes(&[("Orbita Title", ph, &long)]);
            assert!(title.is_empty());
            assert_eq!(body, long);
        }
        let (title, body) = read_shapes(&[
            ("Заголовок", r#"<p:ph type="title"/>"#, ""),
            ("Поле", "", "Текст"),
        ]);
        assert!(title.is_empty());
        assert_eq!(body, "Текст");
    }

    #[test]
    fn legacy_named_shapes_and_ordinary_text_boxes_still_open() {
        let (title, body) = read_shapes(&[("Orbita Body", "", "B"), ("Orbita Title", "", "A")]);
        assert_eq!(title, "A");
        assert_eq!(body, "B");
        let (title, body) = read_shapes(&[("", "", ""), ("", "", "A"), ("", "", "B")]);
        assert_eq!(title, "A");
        assert_eq!(body, "B");
    }
}

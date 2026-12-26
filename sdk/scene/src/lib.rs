//! Small retained layouts for RGB24 SDK surfaces. A scene has bounded
//! geometry and an explicit, application-owned list of permitted actions.
//! Parsing or rendering a design never opens a file or interprets a script.
mod raster;
mod style;

pub use raster::{Bitmap, Font};
pub use style::{Color, Rect, Style};

/// A checked element of an installed layout, in painter's order.
#[derive(Clone, Debug)]
pub struct Item {
    /// Stable identity used for state updates.
    pub id: String,
    /// Optional name from the immutable action manifest.
    pub action: Option<String>,
    /// Text content. Markup has already been decoded.
    pub label: String,
    /// Resolved element geometry and appearance.
    pub style: Style,
}

/// A reusable scene. Geometry used for picking and drawing is identical.
pub struct Scene {
    root: Style,
    items: Vec<Item>,
}

impl Scene {
    /// Parse a flat XML-compatible HTML document and the strict CSS subset
    /// accepted by this SDK version. Untrusted edits must be applied atomically.
    pub fn parse(html: &str, css: &str, bindings: &[&str]) -> Option<Self> {
        if html.len() > 16384 || css.len() > 16384 || bindings.len() > 96 {
            return None;
        }
        let doc = roxmltree::Document::parse_with_options(
            html,
            roxmltree::ParsingOptions {
                nodes_limit: 512,
                ..Default::default()
            },
        )
        .ok()?;
        let root = doc.root_element();
        if !root.has_tag_name("main")
            || root.attribute("data-version")? != "1"
            || root.attributes().len() != 1
            || root
                .children()
                .any(|n| n.is_text() && !n.text().unwrap_or("").trim().is_empty())
        {
            return None;
        }
        let sheet = style::Sheet::parse(css)?;
        let base = sheet.style(":root", None, None)?;
        let bounds = base.rect;
        if bounds.x != 0
            || bounds.y != 0
            || bounds.w == 0
            || bounds.h == 0
            || bounds.w > 1920
            || bounds.h > 1080
        {
            return None;
        }
        let mut items: Vec<Item> = Vec::new();
        for n in root.children().filter(|n| n.is_element()) {
            let tag = n.tag_name().name();
            let id = n.attribute("id")?;
            if !matches!(tag, "button" | "section" | "label" | "canvas")
                || n.tag_name().namespace().is_some()
                || n.children().any(|c| !c.is_text())
                || n.children().count() > 1
                || !style::name(id)
                || items.iter().any(|item| item.id == id)
                || items.len() >= 96
                || n.attributes().any(|a| {
                    a.namespace().is_some() || !matches!(a.name(), "id" | "class" | "data-action")
                })
            {
                return None;
            }
            let class = n.attribute("class");
            if class.is_some_and(|s| !style::name(s)) {
                return None;
            }
            let action = n.attribute("data-action");
            if action.is_some_and(|a| !matches!(tag, "button" | "canvas") || !bindings.contains(&a))
                || (tag == "button" && action.is_none())
            {
                return None;
            }
            let style = sheet.style(tag, class, Some(id))?;
            if !bounds.contains(style.rect) || style.rect.w == 0 || style.rect.h == 0 {
                return None;
            }
            let text = n.text().unwrap_or("").trim();
            if text.len() > 192 || text.chars().any(|c| c.is_control()) {
                return None;
            }
            items.push(Item {
                id: id.into(),
                style,
                label: text.into(),
                action: action.map(str::to_owned),
            });
        }
        (!items.is_empty()).then_some(Self { root: base, items })
    }

    /// Background and overall surface size.
    pub fn root(&self) -> Style {
        self.root
    }
    /// Visible nodes in painter's order.
    pub fn items(&self) -> impl DoubleEndedIterator<Item = &Item> {
        self.items.iter().filter(|n| n.style.visible)
    }
    /// Look up a node, including a hidden one.
    pub fn get(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|n| n.id == id)
    }
    /// Resolve a source-grid hit. Labels and hidden buttons cannot intercept it.
    pub fn hit(&self, x: u16, y: u16) -> Option<&str> {
        self.items()
            .rev()
            .find(|n| n.action.is_some() && n.style.rect.hit(x, y))?
            .action
            .as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = r#"<main data-version="1"><button id="a" class="key" data-action="save">Сохранить</button>
    <button id="b" class="key" data-action="clear">Очистить</button></main>"#;
    const CSS: &str = ":root{width:128px;height:72px;} .key {width:64px;height:20px;top:2px;color:#422366;} #a{left:4px;} #b{left:24px;}";
    #[test]
    fn cascade_bounds_and_input_follow_the_same_coordinates() {
        let s = Scene::parse(HTML, CSS, &["save", "clear"]).unwrap();
        assert_eq!(s.hit(4, 2), Some("save"));
        assert_eq!(s.hit(28, 9), Some("clear"));
        assert_eq!(s.hit(88, 10), None);
        assert_eq!(s.hit(24, 22), None);
        assert_eq!(s.get("a").unwrap().style.color, [66, 35, 102]);
        let s = Scene::parse(
            HTML,
            &format!("{CSS}#b{{display:none;}}"),
            &["save", "clear"],
        )
        .unwrap();
        assert_eq!(s.hit(28, 9), Some("save"));
    }
    #[test]
    fn only_interactive_elements_can_bind_actions() {
        for tag in ["section", "label"] {
            let html = HTML.replace("button", tag);
            assert!(Scene::parse(&html, CSS, &["save", "clear"]).is_none());
        }
        let html = HTML.replace("button", "canvas");
        assert_eq!(
            Scene::parse(&html, CSS, &["save", "clear"])
                .unwrap()
                .hit(7, 9),
            Some("save")
        );
        assert!(
            Scene::parse(
                &HTML.replace("Сохранить", "Со<!-- x -->хранить"),
                CSS,
                &["save", "clear"]
            )
            .is_none()
        );
        assert!(
            Scene::parse(
                &HTML.replace("</main>", "bad</main>"),
                CSS,
                &["save", "clear"]
            )
            .is_none()
        );
    }

    #[test]
    fn reject_unknown_code_duplicate_nodes_and_resource_overflow() {
        assert!(Scene::parse(HTML, CSS, &["save"]).is_none());
        for html in [
            HTML.replace("button", "script"),
            HTML.replace("1", "9"),
            HTML.replace("id=\"b\"", "id=\"a\""),
            HTML.replace("class=", "onclick="),
            HTML.repeat(900),
        ] {
            assert!(Scene::parse(&html, CSS, &["save", "clear"]).is_none());
        }
        for css in [
            CSS.replace("64px", "999px"),
            CSS.replace("px", "rem"),
            CSS.replace("20px", "-1px"),
            CSS.replace("422366", "00我9"),
            CSS.replace("#422366", "url(a)"),
            format!("{CSS}#a{{rotate:90;}}"),
        ] {
            assert!(Scene::parse(HTML, &css, &["save", "clear"]).is_none());
        }
    }
}

//! Generated content belongs to the host's paint and hit regions only.
//! It is never appended to the document or exposed as script input.
use super::*;

const MAX_BYTES: usize = 2048;
const MAX_PARTS: usize = 24;

fn string<'a>(value: &mut &'a str, out: &mut String) -> Option<()> {
    let quote = value.chars().next()?;
    let mut input = &value[quote.len_utf8()..];
    while let Some(c) = input.chars().next() {
        input = &input[c.len_utf8()..];
        if c == quote {
            *value = input;
            return Some(());
        }
        if matches!(c, '\n' | '\r' | '\x0c') {
            return None;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        let digits = input
            .bytes()
            .take(6)
            .take_while(u8::is_ascii_hexdigit)
            .count();
        if digits == 0 {
            let ch = input.chars().next()?;
            input = &input[ch.len_utf8()..];
            if ch == '\r' {
                input = input.strip_prefix('\n').unwrap_or(input)
            }
            if !matches!(ch, '\n' | '\r' | '\x0c') {
                out.push(ch)
            }
            continue;
        }
        let cp = u32::from_str_radix(&input[..digits], 16).ok()?;
        out.push(
            char::from_u32(cp)
                .filter(|&ch| ch != '\0')
                .unwrap_or('\u{fffd}'),
        );
        input = &input[digits..];
        if input.starts_with("\r\n") {
            input = &input[2..];
        } else if input.starts_with(|c: char| c.is_ascii_whitespace()) {
            input = &input[1..];
        }
    }
    None
}

fn content(node: &Node, mut raw: &str) -> Option<String> {
    raw = raw.trim();
    if raw.is_empty() || raw == "none" || raw == "normal" {
        return None;
    }
    let mut out = String::new();
    for _ in 0..MAX_PARTS {
        if raw.starts_with(['\'', '"']) {
            string(&mut raw, &mut out)?;
        } else if let Some(after) = raw.strip_prefix("attr(") {
            let (name, next) = after.split_once(')')?;
            let name = name.trim();
            if name.is_empty()
                || name.len() > 120
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
            {
                return None;
            }
            let text = node.get(&name.to_ascii_lowercase());
            if text.len() > MAX_BYTES - out.len() {
                return None;
            }
            out.push_str(text);
            raw = next;
        } else {
            return None;
        }
        if out.len() > MAX_BYTES {
            return None;
        }
        raw = raw.trim_start();
        if raw.is_empty() {
            return Some(out);
        }
    }
    None
}

impl Output<'_> {
    pub(super) fn generated(
        &mut self,
        t: &Tree,
        css: &mut super::super::css::Cascade<'_>,
        side: usize,
        frame: &Frame,
        inline: &Node,
        root: f32,
        view: Viewport,
    ) -> Result<(), Problem> {
        if !css.has_generated(side) {
            return Ok(());
        }
        let i = frame.host;
        let host = &t.nodes[i];
        let parent = frame.parent;
        let inherited = frame.ink;
        let mut style = Computed::initial(
            inline,
            i,
            inherited,
            Units {
                em: inherited.text.size,
                root,
                view,
            },
        );
        let mut text = None;
        let vars = css.matching(t, i, side, |name, value| {
            if name == "content" {
                text = content(host, value)
            } else {
                style.apply(name, value, inherited, root, view)
            }
        });
        css.pop(vars);
        let Some(text) = text else { return Ok(()) };
        if style.hidden || style.layout.display == Display::None {
            return Ok(());
        }
        let grouped = self
            .boxes
            .get(parent)
            .is_some_and(|b| matches!(b.layout.display, Display::Grid | Display::Flex));
        let block = !style.contents
            && (!style.inline
                || grouped
                || !style.background.src.is_empty()
                || matches!(
                    style.decor.position,
                    super::super::css::Placement::Absolute
                        | super::super::css::Placement::Fixed
                        | super::super::css::Placement::Sticky
                ));
        let mut ink = style.ink;
        if !block {
            if let Some(Paint::Solid(color)) = style.decor.fill {
                ink.background = Some(color)
            }
            return self.text(parent, &text, ink, false);
        }
        style.decor.generated = side as u8;
        if self.animations.len() < 256 {
            let tracks = css.animations(&style, inherited, root);
            if !tracks.is_empty() {
                self.animations.insert((host.key, side as u8), tracks);
            }
        }
        style.decor.image = self.backgrounds.insert(style.background);
        self.drop_space(parent);
        let at = self.add(Element {
            layout: style.layout,
            decor: style.decor,
            ink,
            node: i,
            parent,
            end: 0,
            kind: Kind::Box,
            disabled: frame.disabled || style.disabled,
        })?;
        self.text(at, &text, ink, false)?;
        self.drop_space(at);
        self.boxes[at].end = self.boxes.len();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(doc: &Document) -> String {
        doc.spans
            .iter()
            .map(|s| s.content.as_str())
            .collect::<String>()
    }

    #[test]
    fn before_after_scope_tracks_nested_host_variables_and_final_child() {
        let mut doc = Document::html(
            r#"<style>
            main { --tag: "Outer" }
            main::before { content: var(--tag) " " attr(data-count) ": " }
            main::after { content: " (" var(--tag) ")" }
            strong { --tag:"Inner" }
            strong:before { content: var(--tag) "\20 \2192\20 " }
            strong:after { content: "!" }
            @media (max-width:500px){main::before{content:none}}
            </style><main data-count=2><strong>Now</strong></main>"#,
            true,
        )
        .unwrap();
        assert_eq!(words(&doc), "Outer 2: Inner → Now! (Outer)");
        assert_eq!(doc.tree.contents(doc.tree.body), "Now");
        assert!(!doc.tree.snapshot().unwrap().contains("Inner → Now!"));
        doc.prepare(Viewport {
            width: 390.,
            ..Viewport::default()
        })
        .unwrap();
        assert_eq!(words(&doc), "Inner → Now! (Outer)");
    }

    #[test]
    fn invalid_content_stays_inert_and_empty_strings_can_create_decorations() {
        let mut doc = Document::html(
            r#"<style>
            article {display:flex;}
            article::before {content:""; width:12px; height:12px; background:#44ddbb;}
            article::after {content:open-quote;}
            p::after {content:url(file:///hidden);}
            @media (max-width:500px){article::before{display:none}}
            </style><article><p>Now</p></article>"#,
            true,
        )
        .unwrap();
        let icon = doc.boxes.iter().find(|b| b.decor.generated == 1).unwrap();
        assert!(icon.decor.fill.is_some());
        assert!(doc.boxes.iter().all(|b| b.decor.generated != 2));
        assert!(doc.backgrounds.urls.is_empty());
        assert_eq!(words(&doc), "Now");
        doc.prepare(Viewport {
            width: 390.,
            ..Default::default()
        })
        .unwrap();
        assert!(doc.boxes.iter().all(|b| b.decor.generated == 0));
    }

    #[test]
    fn limits_and_escapes_cannot_insert_markup_as_elements() {
        let mut node = Node::default();
        node.attrs.push(("data-title".into(), "<a>Text</a>".into()));
        node.attrs
            .push(("data-big".into(), "z".repeat(MAX_BYTES + 1)));
        assert_eq!(
            content(&node, r#"attr(DATA-title) "\00203a" ' Y'"#).as_deref(),
            Some("<a>Text</a>› Y")
        );
        for malformed in [
            "'missing",
            "attr(data-big)",
            "attr(na me)",
            "url(x)",
            "open-quote",
            "normal",
        ] {
            assert!(content(&node, malformed).is_none(), "{malformed}");
        }
    }
}

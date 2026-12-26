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

/// Private-use codepoints have no universal meaning. Resolve them only
/// when the computed family is Font Awesome. Use the system icon palette
/// so a web page cannot install a font into the shell or draw outside its run.
fn pictogram(text: &str) -> Option<super::super::layout::symbols::Symbol> {
    use super::super::layout::symbols::Symbol;
    use crate::icons::Icon::*;
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(Symbol::Native(match ch as u32 {
        0xf0e0 => return Some(Symbol::Mail),
        0xf0c9 => return Some(Symbol::Menu),
        0xf071 => return Some(Symbol::Warning),
        0xf4b9 => return Some(Symbol::Donation),
        0xf002 => ISearch,
        0xf004 => IHeart,
        0xf005 => IStar,
        0xf007 => IUser,
        0xf00c | 0xf058 => ICheck,
        0xf00d | 0xf057 | 0xf05e => IClose,
        0xf015 => IHome,
        0xf019 | 0xf358 => IDownload,
        0xf022 | 0xf03a => IList,
        0xf023 => ILock,
        0xf024 => IFlag,
        0xf02d => IBook,
        0xf040 => IPencil,
        0xf04b | 0xf144 => IPlay,
        0xf053 => IChevL,
        0xf054 => IChevR,
        0xf055 | 0xf067 => IPlus,
        0xf056 | 0xf068 => IMinus,
        0xf05a | 0xf06a => IInfo,
        0xf06e => IEye,
        0xf073 | 0xf133 => ICalendar,
        0xf077 => IChevU,
        0xf078 => IChevD,
        0xf08e | 0xf35d => IOpenExternal,
        0xe13c | 0xf09b | 0xf0c3 | 0xf126 | 0xf1c9 => ICode,
        0xf09e => ISignal,
        0xf0ac | 0xf1ab => IGlobe,
        0xf0c1 => ILink,
        0xf0c5 => ICopy,
        0xf11c => IKeypad,
        0xf15b => IFile,
        0xf1b2 => IArchive,
        0xf1da => IHistory,
        0xf3ed | 0xf577 => IShield,
        _ => return None,
    }))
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
        style.finish_background();
        if style.hidden || style.clipped || style.layout.display == Display::None {
            return Ok(());
        }
        let grouped = self
            .boxes
            .get(parent)
            .is_some_and(|b| matches!(b.layout.display, Display::Grid | Display::Flex));
        // A small generated glyph with automatic dimensions belongs on
        // the same line as its label even when it has inline-block style.
        let auto_glyph = style.inline_box
            && style.layout.size.width.is_auto()
            && style.layout.size.height.is_auto()
            && text.chars().count() == 1
            && style.decor.fill.is_none();
        let block = !style.contents
            && (!style.inline && !auto_glyph
                || grouped
                || !style.background.src.is_empty()
                || matches!(
                    style.decor.position,
                    super::super::css::Placement::Absolute
                        | super::super::css::Placement::Fixed
                        | super::super::css::Placement::Sticky
                ));
        let mut ink = style.ink;
        // Generated dropdown indicators may be absent from the bundled
        // text face. Unlike private-use codes, these have a Unicode meaning.
        use super::super::layout::symbols::Symbol;
        ink.symbol = match text.as_str() {
            "▼" | "▾" => Some(Symbol::Triangle { up: false }),
            "▲" | "▴" => Some(Symbol::Triangle { up: true }),
            _ if ink.symbol_font => pictogram(&text),
            _ => None,
        };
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
    fn generated_dropdown_indicators_keep_their_text_and_direction() {
        use crate::apps::browser::layout::symbols::Symbol;
        let doc = Document::html(
            r#"<style>i::after{content:"▼"} .active i::after{content:"▲"}</style>
            <button>Menu<i></i></button><button class=active>Menu<i></i></button>"#,
            true,
        )
        .unwrap();
        let icons: alloc::vec::Vec<_> = doc
            .spans
            .iter()
            .filter_map(|span| span.style.symbol.map(|icon| (span.content.as_str(), icon)))
            .collect();
        assert_eq!(
            icons,
            [
                ("▼", Symbol::Triangle { up: false }),
                ("▲", Symbol::Triangle { up: true }),
            ]
        );
    }

    #[test]
    fn icon_font_fallback_uses_the_effective_family_and_keeps_adjacent_text_inline() {
        let d = Document::html(r#"<style>
            i {--family:"Font Awesome 7 Free";display:inline-block;font-family:var(--family);--icon:"\f002"}
            i:before {content:var(--icon)}
            b:before {content:"\f002"}
            </style><p><i></i>Search</p><b></b>"#, true).unwrap();
        assert_eq!(d.spans.len(), 3);
        assert_eq!(
            d.spans[0].style.symbol,
            Some(crate::apps::browser::layout::symbols::Symbol::Native(
                crate::icons::Icon::ISearch
            ))
        );
        assert_eq!(d.spans[1].content, "Search");
        assert!(d.spans[1].break_before.is_none());
        assert_eq!(d.spans[2].style.symbol, None);
    }

    #[test]
    fn donation_symbol_is_scoped_to_the_icon_font() {
        use crate::apps::browser::layout::symbols::Symbol;
        let doc = Document::html(
            r#"<style>i{font-family:'Font Awesome 7 Free'}
          i,b{--coin:'\f4b9'} i:before,b:before{content:var(--coin)}
          </style><p><i></i>Donate</p><b></b>"#,
            true,
        )
        .unwrap();
        assert_eq!(doc.spans[0].style.symbol, Some(Symbol::Donation));
        assert_eq!(doc.spans[1].content, "Donate");
        assert_eq!(doc.spans[2].style.symbol, None);
    }

    #[test]
    fn alternate_glyphs_and_a_single_colored_edge_use_css_values() {
        use crate::Color;
        use crate::apps::browser::layout::symbols::Symbol;
        use taffy::prelude::BoxSizing;
        let doc = Document::html(
            r#"<style>html{box-sizing:border-box}*{box-sizing:inherit}
            span{font-family:"Font Awesome 7 Free"} span:before{content:"\f0e0"}
            a{display:block;border:2px solid transparent;border-bottom-color:#006dad}
            </style><a><span></span> Mail</a>"#,
            true,
        )
        .unwrap();
        assert_eq!(doc.spans[0].style.symbol, Some(Symbol::Mail));
        let button = doc
            .boxes
            .iter()
            .find(|b| doc.tree.nodes[b.node].tag == "a")
            .unwrap();
        assert_eq!(button.layout.box_sizing, BoxSizing::BorderBox);
        let default = button.decor.border.unwrap();
        assert_eq!(
            button.decor.border_colors(default),
            [default, default, Color::rgb_hex(0x006dad), default]
        );
    }

    #[test]
    fn list_markers_follow_inheritance_and_display() {
        let d = Document::html(
            r#"<style>
            nav ul {list-style-type:none}
            li.box {display:block} li.special {list-style:disc inside}
            </style><nav><ul><li>A</li><li>B</li><li class="special">C</li></ul></nav>
            <ol start=6><li>D</li><li class=box>E</li><li value=10>F</li></ol>"#,
            true,
        )
        .unwrap();
        assert_eq!(words(&d).replace(' ', ""), "AB•C6.DE10.F");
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

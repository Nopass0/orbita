//! A bounded author cascade for visibility in the reading view. All CSS syntax
//! (including escapes, comments, nesting and invalid declaration recovery) is
//! tokenized by Servo's cssparser. No selector can access the desktop layout.
use cssparser::{
    AtRuleParser, Delimiter, ParseError, Parser, ParserState, QualifiedRuleParser,
    StyleSheetParser, Token, parse_important,
};
use html5gum::{
    Span, Tokenizer,
    emitters::callback::{CallbackEmitter, CallbackEvent},
};
use std::collections::BTreeMap;
use std::rc::Rc;

const MAX_CSS: usize = 96 * 1024;
const MAX_SELECTORS: u16 = 256;
const MAX_GROUP: usize = 16;
const MAX_NAME: usize = 128;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Visibility {
    #[default]
    Visible,
    // Descendants may opt back in via visibility:visible.
    Invisible,
    // display:none removes the entire subtree.
    Suppressed,
}

#[derive(Default, Clone, Copy)]
struct Winner {
    rank: (bool, u8, u16), // !important, specificity, source order
    hidden: Option<bool>,  // None means inherit
}

#[derive(Default, Clone, Copy)]
struct Values {
    display: Winner,
    visibility: Winner,
}

impl Values {
    fn apply(&mut self, declarations: Self, specificity: u8, order: u16) {
        for (target, mut value) in [
            (&mut self.display, declarations.display),
            (&mut self.visibility, declarations.visibility),
        ] {
            if value.rank.2 == 0 {
                continue;
            }
            value.rank = (value.rank.0, specificity, order);
            if value.rank >= target.rank {
                *target = value;
            }
        }
    }
}

fn declaration(input: &mut Parser<'_>) -> Result<(bool, Winner), ParseError<()>> {
    let name = input.expect_ident_cloned()?;
    let display = name.eq_ignore_ascii_case("display");
    if !display && !name.eq_ignore_ascii_case("visibility") {
        return Err(ParseError::unexpected_token());
    }
    input.expect_colon()?;
    let ident = input.expect_ident()?;
    if ident.len() > 24 {
        return Err(ParseError::unexpected_token());
    }
    let hidden = match (display, ident.to_ascii_lowercase().as_str()) {
        (true, "none") | (false, "hidden" | "collapse") => Some(true),
        (_, "initial") | (false, "visible") => Some(false),
        (_, "inherit" | "unset") => None,
        (
            true,
            "inline" | "block" | "contents" | "flow-root" | "inline-block" | "list-item" | "flex"
            | "inline-flex" | "grid" | "inline-grid" | "table" | "inline-table" | "table-row"
            | "table-cell" | "table-row-group" | "table-header-group" | "table-footer-group"
            | "table-column" | "table-column-group" | "table-caption" | "ruby" | "flow",
        ) => Some(false),
        _ => return Err(ParseError::unexpected_token()),
    };
    let important = input.try_parse(parse_important).is_ok();
    Ok((
        display,
        Winner {
            rank: (important, 0, 1),
            hidden,
        },
    ))
}

fn declarations(input: &mut Parser<'_>) -> Values {
    let mut result = Values::default();
    while !input.is_exhausted() {
        // At the current nesting level only. Strings/functions containing ';'
        // and trailing garbage cannot inject a second declaration.
        if let Ok((display, value)) = input.parse_until_after(Delimiter::Semicolon, declaration) {
            let target = if display {
                &mut result.display
            } else {
                &mut result.visibility
            };
            if value.rank >= target.rank {
                *target = value;
            }
        }
    }
    result
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    All = 0,
    Type = 1,
    Class = 2,
    Id = 4,
}

pub(super) struct Selector {
    kind: Kind,
    key: String,
    tag: Option<String>,
}

fn selector(input: &mut Parser<'_>) -> Result<Selector, ParseError<()>> {
    let mut tag = None;
    let mut token = input.next()?.clone();
    let invalid = ParseError::unexpected_token;
    if matches!(token, Token::Ident(_) | Token::Delim('*')) {
        if let Token::Ident(name) = token {
            if name.len() > MAX_NAME {
                return Err(invalid());
            }
            tag = Some(name.to_ascii_lowercase());
        }
        if input.is_exhausted() {
            return Ok(Selector {
                kind: if tag.is_some() { Kind::Type } else { Kind::All },
                key: tag.unwrap_or_default(),
                tag: None,
            });
        }
        // "p .name" is not the supported compound selector "p.name".
        token = input.next_including_whitespace()?.clone();
    }
    let (kind, name) = match token {
        Token::IDHash(id) => (Kind::Id, id),
        Token::Delim('.') => match input.next_including_whitespace()? {
            Token::Ident(class) => (Kind::Class, class.clone()),
            _ => return Err(invalid()),
        },
        _ => return Err(invalid()),
    };
    if name.len() > MAX_NAME {
        return Err(invalid());
    }
    Ok(Selector {
        kind,
        key: name.to_string(),
        tag,
    })
}

struct Rule {
    kind: Kind,
    tag: Option<String>,
    values: Values,
    order: u16,
}

#[derive(Default)]
pub(super) struct Sheet {
    // Exact keys avoid scanning every selector for every word of a class list.
    rules: BTreeMap<String, Vec<Rule>>,
    count: u16,
}

impl AtRuleParser<'_> for Sheet {
    type Prelude = ();
    type AtRule = ();
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for Sheet {
    type Prelude = Vec<Selector>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Vec<Selector>, ParseError<()>> {
        let mut remaining = MAX_GROUP.min((MAX_SELECTORS - self.count) as usize);
        input.parse_comma_separated(|part| {
            if remaining == 0 {
                return Err(ParseError::unexpected_token());
            }
            remaining -= 1;
            selector(part)
        })
    }

    fn parse_block(
        &mut self,
        group: Vec<Selector>,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        let values = declarations(input);
        if values.display.rank.2 != 0 || values.visibility.rank.2 != 0 {
            for Selector { kind, key, tag } in group {
                self.count += 1;
                self.rules.entry(key).or_default().push(Rule {
                    kind,
                    tag,
                    values,
                    order: self.count,
                });
            }
        }
        Ok(())
    }
}

impl Sheet {
    #[cfg(test)]
    pub(super) fn collect(html: &str) -> Self {
        Self::with_links(html, |_, _| None)
    }

    /// Collect in source order, including rules following the affected text.
    /// The caller owns transport policy and per-document resource limits.
    pub(super) fn with_links(
        html: &str,
        mut load: impl FnMut(&str, usize) -> Option<Rc<str>>,
    ) -> Self {
        let mut sheet = Self::default();
        if !html
            .as_bytes()
            .windows(4)
            .any(|s| s.eq_ignore_ascii_case(b"<sty") || s.eq_ignore_ascii_case(b"<lin"))
        {
            return sheet;
        }
        let mut budget = MAX_CSS;
        let mut template = 0usize;
        let mut active = false;
        let mut link = false;
        let mut href = String::new();
        let mut sheet_link = false;
        let mut count = 0;
        let mut attr = None;
        let mut emitter = CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| {
            match event {
                CallbackEvent::OpenStartTag { name } => {
                    if name == b"template" {
                        template += 1;
                    }
                    link = name == b"link";
                    active = template == 0 && (name == b"style" || link);
                    sheet_link = false;
                    href.clear();
                    attr = None;
                }
                CallbackEvent::AttributeName { name } if active => {
                    attr = match name {
                        b"type" => Some("type"),
                        b"media" => Some("media"),
                        b"href" => Some("href"),
                        b"rel" => Some("rel"),
                        b"disabled" | b"integrity" => {
                            active = false;
                            None
                        }
                        _ => None,
                    };
                }
                CallbackEvent::AttributeValue { value } if active => {
                    let value = value.trim_ascii();
                    if !value.is_empty() {
                        active = match attr {
                            Some("type") => value.eq_ignore_ascii_case(b"text/css"),
                            Some("media") => {
                                value.eq_ignore_ascii_case(b"screen")
                                    || value.eq_ignore_ascii_case(b"all")
                            }
                            Some("href") if value.len() <= 4096 => {
                                href = String::from_utf8_lossy(value).into_owned();
                                true
                            }
                            Some("rel") => {
                                sheet_link = value.eq_ignore_ascii_case(b"stylesheet");
                                true
                            }
                            _ => true,
                        };
                    }
                }
                CallbackEvent::CloseStartTag { .. } if active && link => {
                    active = false;
                    if sheet_link && !href.is_empty() && count < 4 {
                        count += 1;
                        if let Some(css) = load(&href, budget)
                            && css.len() <= budget
                        {
                            budget -= css.len();
                            let mut parser = Parser::new(&css);
                            for _ in StyleSheetParser::new(&mut parser, &mut sheet) {}
                        }
                    }
                }
                CallbackEvent::String { value } if active => {
                    if value.len() > budget {
                        return Some(());
                    }
                    budget -= value.len();
                    if let Ok(text) = std::str::from_utf8(value) {
                        let mut parser = Parser::new(text);
                        for _ in StyleSheetParser::new(&mut parser, &mut sheet) {}
                    }
                }
                CallbackEvent::EndTag { name } => {
                    if name == b"template" {
                        template = template.saturating_sub(1);
                    }
                    active = false;
                }
                _ => {}
            }
            (budget == 0 || sheet.count == MAX_SELECTORS).then_some(())
        });
        emitter.naively_switch_states(true);
        let _ = Tokenizer::new_with_emitter(html, emitter).next();
        sheet
    }

    pub(super) fn resolve(
        &self,
        parent: Visibility,
        tag: &str,
        id: &str,
        classes: &str,
        inline: &str,
    ) -> Visibility {
        if parent == Visibility::Suppressed {
            return parent;
        }
        let mut values = Values::default();
        if self.count != 0 {
            let mut apply = |kind: Kind, key: &str| {
                if let Some(rules) = self.rules.get(key) {
                    for rule in rules {
                        if rule.kind == kind && rule.tag.as_deref().is_none_or(|t| t == tag) {
                            let weight = kind as u8 + u8::from(rule.tag.is_some());
                            values.apply(rule.values, weight, rule.order);
                        }
                    }
                }
            };
            apply(Kind::All, "");
            apply(Kind::Type, tag);
            if !id.is_empty() {
                apply(Kind::Id, id);
            }
            for class in classes.split_ascii_whitespace() {
                apply(Kind::Class, class);
            }
        }
        if !inline.is_empty() {
            values.apply(declarations(&mut Parser::new(inline)), 8, u16::MAX);
        }
        if values.display.hidden == Some(true) {
            Visibility::Suppressed
        } else if values
            .visibility
            .hidden
            .unwrap_or(parent == Visibility::Invisible)
        {
            Visibility::Invisible
        } else {
            Visibility::Visible
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{html, net};
    use orbita_sdk::{sys::appearance::Language, view::workspace::document::Role};
    use url::Url;

    fn document(markup: &str) -> html::Document {
        html::render(
            net::Response {
                meta: Default::default(),
                url: Url::parse("https://example.org/").unwrap(),
                status: 200,
                content_type: "text/html".into(),
                body: markup.as_bytes().to_vec(),
            },
            Language::English,
        )
    }

    fn words(markup: &str) -> String {
        document(markup)
            .page
            .runs
            .iter()
            .map(|r| r.text.trim())
            .collect()
    }

    #[test]
    fn inline_tokens_are_not_substrings() {
        assert_eq!(
            words(
                r#"
            <p style="DISPLAY:/**/n\6f ne ! IMPORTANT;display:block">0</p>
            <p style="content:';display:none'; --display:none; width:calc(10px);">1</p>
            <p style="display:none;display:garbage;visibility:visible">2</p>
            <p style="display:none; display:block;visibility:hidden trailing">3</p>
            <p style="ViSiBiLiTy : collapse">4</p>
            <p style="visibility:hidden; visibility:initial">5</p>
            <p style="display:none;display:inline!important">6</p>
        "#
            ),
            "1356"
        );
    }

    #[test]
    fn later_sheet_handles_selector_collisions_importance_order_and_case() {
        assert_eq!(
            words(
                r#"
            <p class="ad">0</p><p class="ads">1</p><p id="ad" class="ad">2</p>
            <p class="ad reveal">3</p><p class="AD">4</p><span class="ad">5</span>
            <p class="ad" style="display:block">6</p>
            <p id="gone" style="display:block">7</p>
            <p class="reveal ad">8</p><p id="gone" style="display:block !important">9</p>
            <style>
                #ad {display:block}
                .ad, #other {display:none}
                .reveal {display:block}
                span.ad { display:contents }
                p#gone { display:none !important }
            </style>
        "#
            ),
            "12345689"
        );
    }

    #[test]
    fn hidden_parent_visible_child_void_elements_and_get_forms() {
        let doc = document(
            r#"
            <style>img,input,button {display:none} .off {visibility:hidden}</style>
            <section class="off">x<span>y</span><b style="visibility:visible">ok</b></section>
            <main style="display:none"><p style="visibility:visible">x</p><a href="/x">x</a></main>
            <img src="/tracking" alt="x"><br hidden><p hidden>x<p>next</p>
            <form action="/search">
                <input type="hidden" name="fixed" value="1">
                <input name="omit"><input name="q" style="display:inline">
                <button>x</button>
            </form><p>end</p>"#,
        );
        assert!(
            doc.page
                .runs
                .iter()
                .all(|r| !matches!(r.role, Role::Image | Role::Submit | Role::Link))
        );
        assert_eq!(
            doc.page
                .runs
                .iter()
                .map(|r| r.text.trim())
                .collect::<String>(),
            "oknextqend"
        );
        assert_eq!(
            doc.forms[0].submit("0\ttest").unwrap().query(),
            Some("fixed=1&q=test")
        );
    }

    #[test]
    fn unsupported_selectors_print_and_inert_documents_do_not_hide_content() {
        assert_eq!(
            words(
                r#"
            <style media="print">p {display:none}</style>
            <style type="text/plain">p {display:none}</style>
            <template><style>p {display:none}</style></template>
            <!-- <style>p {display:none}</style> -->
            <style>
              @media (max-width:20em) {p {display:none}}
              p .visible {display:none} .visible:hover {display:none}
              .hidden {display:none}
            </style>
            <p class="visible">visible</p><p class="hidden">hidden</p>
        "#
            ),
            "visible"
        );
    }

    #[test]
    fn quickjs_keeps_style_text_and_mutations_for_the_same_cascade() {
        assert_eq!(
            words(
                r#"
            <style>.hidden { display:none } #show { display:block !important }</style>
            <p id="show" style="display:none">good</p><p id="hide">bad</p>
            <script>
                document.getElementById('hide').className='hidden';
                document.getElementById('show').textContent='changed';
            </script>
        "#
            ),
            "changed"
        );
    }

    #[test]
    fn stylesheet_limits_reject_whole_rules_without_partial_identifiers() {
        let group = vec![".unused"; MAX_GROUP + 1].join(",");
        let excess = "x".repeat(MAX_NAME + 1);
        let markup = format!(
            "<style>{group}{{display:none}} .{excess}{{display:none}} \
            {} .tail{{display:none}}</style>",
            ".a{display:none}".repeat(MAX_SELECTORS.into())
        );
        let sheet = Sheet::collect(&markup);
        assert_eq!(sheet.count, MAX_SELECTORS);
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.resolve(Visibility::Visible, "p", "", "a", ""),
            Visibility::Suppressed
        );
        let huge = format!(
            "<style>p{{display:none}}{}</style><p>ok</p>",
            " ".repeat(MAX_CSS)
        );
        assert_eq!(words(&huge), "ok");
    }
}

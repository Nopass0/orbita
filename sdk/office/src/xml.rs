//! XML is parsed as data. Never load a DTD or consult a system resolver.
use crate::{Error, Result};
use roxmltree::{Document, Node, ParsingOptions};

pub(crate) const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
pub(crate) const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub(crate) fn parse(text: &str) -> Result<Document<'_>> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 14_000,
            ..Default::default()
        },
    )
    .map_err(|_| Error::Format)
}

pub(crate) fn child<'a, 'i>(
    parent: Node<'a, 'i>,
    namespace: &str,
    name: &str,
) -> Option<Node<'a, 'i>> {
    parent
        .children()
        .find(|node| node.has_tag_name((namespace, name)))
}

pub(crate) fn esc(value: &str) -> Result<String> {
    let mut result = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '&' => result.push_str("&amp;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            '\r' => result.push_str("&#13;"),
            '\t' | '\n' => result.push(c),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => return Err(Error::Character),
            _ => result.push(c),
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_round_trip_and_dtd_denial() {
        let text = "<&>\"' \n\r\t Ёж こんにちは ♩";
        let s = format!("<p>{}</p>", esc(text).unwrap());
        assert_eq!(parse(&s).unwrap().root_element().text(), Some(text));
        assert_eq!(esc("\0"), Err(Error::Character));
        assert!(parse("<!DOCTYPE p [<!ENTITY key 'untrusted'>]><p>&key;</p>").is_err());
    }
}

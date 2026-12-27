use super::*;
use crate::{
    Kind,
    package::{Input, Output},
    xml::{child, esc, parse},
};
use roxmltree::Node;
use std::fmt::Write as _;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
fn property<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    child(node, W, tag)?.attribute((W, "val"))
}

fn enabled(node: Node<'_, '_>, tag: &str) -> bool {
    child(node, W, tag).is_some_and(|p| {
        !matches!(
            p.attribute((W, "val")),
            Some("false" | "off" | "none" | "0")
        )
    })
}

fn face(run: Node<'_, '_>) -> Face {
    let Some(props) = child(run, W, "rPr") else {
        return Face::default();
    };
    Face {
        bold: enabled(props, "b"),
        italic: enabled(props, "i"),
        underline: enabled(props, "u"),
        color: property(props, "color")
            .filter(|c| c.len() == 6)
            .and_then(|c| u32::from_str_radix(c, 16).ok()),
        size: property(props, "sz")
            .and_then(|s| s.parse().ok())
            .filter(|s| (2..=1638).contains(s)),
    }
}

fn read_run(p: &mut Paragraph, node: Node<'_, '_>) {
    let face = face(node);
    for value in node
        .children()
        .filter(|n| n.tag_name().namespace() == Some(W))
    {
        match value.tag_name().name() {
            "t" => p.push(value.text().unwrap_or_default(), face),
            "br" | "cr" => p.push("\n", face),
            "tab" => p.push("\t", face),
            "noBreakHyphen" => p.push("\u{2011}", face),
            _ => {}
        }
    }
}

fn paragraph(node: Node<'_, '_>) -> Paragraph {
    let mut p = Paragraph::default();
    if let Some(props) = child(node, W, "pPr") {
        p.role = match property(props, "pStyle") {
            Some("Title") => Role::Title,
            Some("Heading1" | "Heading2" | "Heading3") => Role::Heading,
            Some("Quote" | "IntenseQuote") => Role::Quote,
            _ => Role::Body,
        };
        p.align = match property(props, "jc") {
            Some("center") => Align::Center,
            Some("right" | "end") => Align::Right,
            Some("both" | "distribute") => Align::Justify,
            _ => Align::Left,
        };
    }
    for n in node.children() {
        if n.has_tag_name((W, "r")) {
            read_run(&mut p, n);
        }
        if n.has_tag_name((W, "hyperlink")) || n.has_tag_name((W, "ins")) {
            for run in n.children().filter(|r| r.has_tag_name((W, "r"))) {
                read_run(&mut p, run);
            }
        }
    }
    p
}

impl Document {
    pub(crate) fn read(input: &Input<'_>, main: &str) -> Result<Self> {
        let data = input.text(main)?;
        let doc = parse(&data)?;
        let root = doc.root_element();
        if !root.has_tag_name((W, "document")) {
            return Err(Error::Format);
        }
        let body = child(root, W, "body").ok_or(Error::Format)?;
        let mut paragraphs = Vec::new();
        for n in body.descendants().filter(|n| n.has_tag_name((W, "p"))) {
            if paragraphs.len() >= MAX_PARAGRAPHS {
                return Err(Error::Limit);
            }
            paragraphs.push(paragraph(n));
        }
        let doc = Self { paragraphs };
        doc.check()?;
        Ok(doc)
    }

    pub(crate) fn write(&self, out: &mut Output) -> Result<()> {
        self.check()?;
        let mut text = format!(r#"<w:document xmlns:w="{W}"><w:body>"#);
        for p in &self.paragraphs {
            let style = match p.role {
                Role::Body => "Normal",
                Role::Title => "Title",
                Role::Heading => "Heading1",
                Role::Quote => "Quote",
            };
            let align = match p.align {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
                Align::Justify => "both",
            };
            write!(
                text,
                r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:jc w:val="{align}"/></w:pPr>"#
            )
            .unwrap();
            for run in &p.runs {
                if run.text.is_empty() {
                    continue;
                }
                let f = run.face;
                text.push_str("<w:r><w:rPr>");
                if f.bold {
                    text.push_str("<w:b/>");
                }
                if f.italic {
                    text.push_str("<w:i/>");
                }
                if let Some(rgb) = f.color {
                    write!(text, r#"<w:color w:val="{rgb:06X}"/>"#).unwrap();
                }
                if let Some(size) = f.size {
                    write!(text, r#"<w:sz w:val="{size}"/>"#).unwrap();
                }
                if f.underline {
                    text.push_str(r#"<w:u w:val="single"/>"#);
                }
                text.push_str("</w:rPr>");
                let mut start = 0;
                for (i, c) in run
                    .text
                    .char_indices()
                    .filter(|(_, c)| matches!(c, '\t' | '\n'))
                {
                    write_text(&mut text, &run.text[start..i])?;
                    text.push_str(if c == '\n' { "<w:br/>" } else { "<w:tab/>" });
                    start = i + 1;
                }
                write_text(&mut text, &run.text[start..])?;
                text.push_str("</w:r>");
            }
            text.push_str("</w:p>");
        }
        text.push_str(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:bottom="1134" w:left="1134" w:right="1134" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#);
        let path = Kind::Text.main_part();
        out.part(path, Kind::Text.main_type(), &text)?;
        out.links(path, &[("styles", "styles.xml")])?;
        out.part("word/styles.xml", "wordprocessingml.styles+xml", &styles())
    }
}

fn write_text(out: &mut String, text: &str) -> Result<()> {
    if !text.is_empty() {
        write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, esc(text)?).unwrap();
    }
    Ok(())
}

fn styles() -> String {
    let mut body = format!(
        r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="140" w:line="288" w:lineRule="auto"/></w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:style>"#
    );
    for (id, name, size, color, face) in [
        ("Title", "Title", 52, "142D4F", "<w:b/>"),
        ("Heading1", "heading 1", 34, "176CAE", "<w:b/>"),
        ("Quote", "Quote", 26, "416686", "<w:i/>"),
    ] {
        write!(body,r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:rPr>{face}<w:color w:val="{color}"/><w:sz w:val="{size}"/></w:rPr></w:style>"#).unwrap();
    }
    body.push_str("</w:styles>");
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::File;
    #[test]
    fn docx_round_trip() {
        let mut doc = Document::from_text("Лес & вода\n\nСумма < 100\t€").unwrap();
        doc.paragraphs[0].role = Role::Title;
        doc.paragraphs[0].align = Align::Center;
        doc.paragraphs[2].format(0, 5, |f| {
            f.bold = true;
            f.color = Some(0xff0022);
            f.size = Some(27)
        });
        doc.paragraphs[2].push(
            "\nДалее",
            Face {
                italic: true,
                underline: true,
                ..Default::default()
            },
        );
        let file = File::Text(doc);
        let bytes = file.save().unwrap();
        assert_eq!(File::open(&bytes).unwrap(), file);
    }

    #[test]
    fn rejects_large_or_invalid_output() {
        assert_eq!(Document::from_text(&"\n".repeat(1024)), Err(Error::Limit));
        let file = File::Text(Document::from_text("a\0b").unwrap());
        assert_eq!(file.save(), Err(Error::Character));
    }
}

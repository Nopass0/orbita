//! The declarative portion of OV01 never adds actions or image assets.
use super::{Node, Resources, ident, style::{self, Root}};
use alloc::vec::Vec;
use crate::Key;

pub(super) fn parse(layout: &str, css: &str, resources: &Resources) -> Option<(Vec<Node>, Root)> {
    if layout.len() > 8192 || css.len() > 8192 { return None; }
    let mut nodes: Vec<Node> = Vec::new();
    let mut row_ids = Vec::new();
    let mut open_row = None;
    for line in layout.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line == "</row>" {
            let row = open_row.take()?;
            if nodes.last()?.row != Some(row) { return None; }
            continue;
        }
        let (tag, rest) = line.strip_prefix('<')?.split_once(" id=\"")?;
        let (id, rest) = rest.split_once('"')?;
        if !ident(id) || row_ids.contains(&id) || nodes.iter().any(|n| n.id == id) { return None; }
        if tag == "row" {
            if rest != ">" || open_row.is_some() { return None; }
            open_row = Some(row_ids.len() as u32);
            row_ids.push(id);
            continue;
        }
        if nodes.len() == 32 { return None; }
        let (tag, end) = match tag {
            "button" => ("button", "</button>"),
            "h1" => ("h1", "</h1>"),
            "p" => ("p", "</p>"),
            "img" => ("img", ""),
            "slot" if resources.panel && id == "workspace" && open_row.is_none() => ("slot", ""),
            _ => return None,
        };
        let mut node = Node::new(id, tag, open_row);
        if tag == "slot" {
            if rest != ">" { return None; }
            node.height = 0.;
        } else if tag == "img" {
            let src = rest.strip_prefix(" src=\"")?.strip_suffix("\">")?;
            node.image = Some(resources.images.iter().find(|(n, _)| n == src)?.1.clone());
        } else {
            let (mut attrs, content) = rest.split_once('>')?;
            if let Some((head, value)) = attrs.rsplit_once(" data-en=\"") {
                let value = value.strip_suffix('"')?;
                if value.len() > 256 || value.contains(['"', '<']) { return None; }
                node.english = Some(value.into());
                attrs = head;
            }
            if tag == "button" {
                if let Some((head, value)) = attrs.rsplit_once(" accesskey=\"") {
                    if resources.panel { return None; }
                    let key = access_key(value.strip_suffix('"')?)?;
                    if nodes.iter().any(|n| n.shortcut == Some(key)) { return None; }
                    node.shortcut = Some(key);
                    attrs = head;
                }
                // Only a registered name or the exact name() form is permitted.
                let name = if attrs.is_empty() { id }
                    else if let Some(value) = attrs.strip_prefix(" onclick=\"") {
                        value.strip_suffix("()\"")?
                    } else { attrs.strip_prefix(" data-action=\"")?.strip_suffix('"')? };
                node.action = Some(resources.actions.iter().position(|a| a == name)? as u64 + 1);
            } else if !attrs.is_empty() { return None; }
            let label = content.strip_suffix(end)?;
            if label.contains('<') || label.len() > 256 { return None; }
            node.label = label.into();
        }
        nodes.push(node);
    }
    if open_row.is_some() || nodes.is_empty() { return None; }
    let root = style::apply(css, &mut nodes, &row_ids)?;
    if resources.panel {
        super::panel::validate(&nodes, &root)?;
    }
    Some((nodes, root))
}

fn access_key(name: &str) -> Option<Key> {
    match name {
        "Enter" => Some(Key::Enter),
        "Backspace" => Some(Key::Backspace),
        _ => {
            let mut chars = name.chars();
            let c = chars.next()?;
            if c.is_control() || c.is_whitespace() || matches!(c, '<' | '"') || chars.next().is_some() {
                return None;
            }
            Some(Key::Char(c))
        }
    }
}

//! The declarative portion of OV01 never adds actions or image assets.
use super::{Node, Resources, ident, style::{self, Root}};
use alloc::vec::Vec;
use crate::Key;
use orbita_sdk::view::menu::{Trigger, MAX_ITEMS};

pub(super) fn parse(layout: &str, css: &str, resources: &Resources) -> Option<(Vec<Node>, Root)> {
    if layout.len() > 8192 || css.len() > 8192 { return None; }
    let mut nodes: Vec<Node> = Vec::new();
    let mut row_ids = Vec::new();
    let mut open_row = None;
    let mut open_menu = None;
    let mut references = Vec::new();
    let mut sidebar = false;
    let mut has_sidebar = false;
    for line in layout.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line == "</menu>" {
            let start = open_menu.take()?;
            if !(1..=MAX_ITEMS).contains(&(nodes.len() - start - 1)) { return None; }
            continue;
        }
        if line == "</column>" {
            if !sidebar || !nodes.last()?.sidebar { return None; }
            sidebar = false;
            continue;
        }
        if line == "</row>" {
            let row = open_row.take()?;
            if nodes.last()?.row != Some(row) { return None; }
            continue;
        }
        let (tag, rest) = line.strip_prefix('<')?.split_once(" id=\"")?;
        let (id, rest) = rest.split_once('"')?;
        if open_menu.is_some() && tag != "button" { return None; }
        if !ident(id) || row_ids.contains(&id) || nodes.iter().any(|n| n.id == id) { return None; }
        if id == "sidebar" && resources.panel {
            if tag != "column" || rest != ">" || open_row.is_some() || has_sidebar { return None; }
            sidebar = true;
            has_sidebar = true;
            continue;
        }
        if tag == "row" {
            if rest != ">" || open_row.is_some() || sidebar { return None; }
            open_row = Some(row_ids.len() as u32);
            row_ids.push(id);
            continue;
        }
        if nodes.len() == if resources.panel { 64 } else { 32 } { return None; }
        if tag == "menu" {
            if rest != ">" || sidebar || open_row.is_some() { return None; }
            open_menu = Some(nodes.len());
            nodes.push(Node::new(id, "menu", None));
            continue;
        }
        let titlebar = resources.panel && open_row.is_some_and(|row| row_ids[row as usize] == "titlebar");
        let (tag, end) = match tag {
            "button" => ("button", "</button>"),
            "h1" => ("h1", "</h1>"),
            "p" => ("p", "</p>"),
            "img" => ("img", ""),
            "video" if !resources.panel && open_row.is_none()
                && nodes.iter().all(|n| n.tag != "video") => ("video", ""),
            "progress" if !resources.panel => ("progress", ""),
            "meter" if !resources.panel => ("meter", ""),
            "slot" if resources.panel && id == "workspace" && open_row.is_none() && !sidebar => ("slot", ""),
            "slot" if resources.titlebar && titlebar && id == "address" => ("slot", ""),
            "slot" if resources.widgets && sidebar && id == "search" => ("slot", ""),
            "widget" if resources.widgets && !sidebar && open_row.is_none() => ("widget", "</widget>"),
            _ => return None,
        };
        let mut node = Node::new(id, tag, open_row);
        let (trigger, rest) = Trigger::parse(rest)?;
        if let Some(trigger) = trigger {
            if open_menu.is_some() || matches!(tag, "slot" | "widget") { return None; }
            let name = match trigger {
                Trigger::Context(name) => name,
                Trigger::Popup(name) if tag == "button" => {
                    node.popup = true;
                    name
                }
                Trigger::Popup(_) => return None,
            };
            references.push((nodes.len(), name));
        }
        node.titlebar = titlebar;
        node.sidebar = sidebar;
        let double = |attrs: &str| {
            let action = attrs.strip_prefix(" ondblclick=\"")?.strip_suffix("()\"")?;
            resources.actions.iter().position(|name| name == action).map(|n| n as u64 + 1)
        };
        if matches!(tag, "video" | "progress") {
            if rest != ">" {
                let mut attrs = rest.strip_suffix('>')?;
                if tag == "video" && let Some(at) = attrs.find(" ondblclick=") {
                    node.double_action = Some(double(&attrs[at..])?);
                    attrs = &attrs[..at];
                }
                if tag == "video" && let Some((head, value)) = attrs.rsplit_once(" accesskey=\"") {
                    let key = access_key(value.strip_suffix('"')?)?;
                    if nodes.iter().any(|n| n.shortcut == Some(key) || n.alternate == Some(key)) { return None; }
                    node.shortcut = Some(key);
                    attrs = head;
                }
                let action = attrs.strip_prefix(" data-action=\"")?.strip_suffix('"')?;
                node.action = Some(resources.actions.iter().position(|a| a == action)? as u64 + 1);
            }
            node.contain = tag == "video";
            node.height = if node.contain { 160. } else { 4. };
        } else if tag == "slot" {
            if rest != ">" { return None; }
            if !sidebar { node.height = 0.; }
        } else if tag == "meter" {
            let (kind, watch) = rest.strip_prefix(" source=\"")?.strip_suffix("\">")?.split_once("\" data-watch=\"")?;
            node.meter = Some(super::meter::Meter::new(kind, watch)?);
        } else if tag == "img" {
            let (src, attrs) = rest.strip_prefix(" src=\"")?.strip_suffix('>')?.split_once('"')?;
            if !attrs.is_empty() { node.double_action = Some(double(attrs)?); }
            node.image = Some(resources.images.iter().find(|(n, _)| n == src)?.1.clone());
        } else {
            let (mut attrs, content) = rest.split_once('>')?;
            if let Some((head, value)) = attrs.rsplit_once(" data-en=\"") {
                let value = value.strip_suffix('"')?;
                if value.len() > 256 || value.contains(['"', '<']) { return None; }
                node.english = Some(value.into());
                attrs = head;
            }
            if tag == "widget" {
                if !attrs.is_empty() { return None; }
                node.action = Some(resources.actions.iter().position(|a| a == id)? as u64 + 1);
            } else if tag == "button" {
                if let Some(head) = attrs.strip_suffix(" data-paste=\"keys\"") {
                    node.paste = true;
                    attrs = head;
                }
                if let Some((head, value)) = attrs.rsplit_once(" data-key=\"") {
                    if resources.panel { return None; }
                    let value = value.strip_suffix('"')?;
                    if value == "Ctrl+C" {
                        if nodes.iter().any(|n| n.copy_key) { return None; }
                        node.copy_key = true;
                    } else {
                        let key = access_key(value)?;
                        if nodes.iter().any(|n| n.shortcut == Some(key) || n.alternate == Some(key)) { return None; }
                        node.alternate = Some(key);
                    }
                    attrs = head;
                }
                if let Some((head, value)) = attrs.rsplit_once(" icon=\"") {
                    use crate::icons::Icon;
                    node.icon = Some(match value.strip_suffix('"')? {
                        "IChevL" => Icon::IChevL,
                        "IChevR" => Icon::IChevR,
                        "IGrid" => Icon::IGrid,
                        "IList" => Icon::IList,
                        name => Icon::by_name(name)?,
                    });
                    attrs = head;
                }
                if let Some((head, value)) = attrs.rsplit_once(" accesskey=\"") {
                    if resources.panel { return None; }
                    let key = access_key(value.strip_suffix('"')?)?;
                    if node.alternate == Some(key) || nodes.iter().any(|n| n.shortcut == Some(key) || n.alternate == Some(key)) { return None; }
                    node.shortcut = Some(key);
                    attrs = head;
                }
                if open_menu.is_some() || node.popup {
                    if node.paste || node.copy_key || node.alternate.is_some() || node.shortcut.is_some() {
                        return None;
                    }
                }
                if node.popup {
                    if !attrs.is_empty() { return None; }
                } else {
                    // Only a registered name or the exact name() form is permitted.
                    let name = if attrs.is_empty() { id }
                        else if let Some(value) = attrs.strip_prefix(" onclick=\"") {
                            value.strip_suffix("()\"")?
                        } else { attrs.strip_prefix(" data-action=\"")?.strip_suffix('"')? };
                    node.action = Some(resources.actions.iter().position(|a| a == name)? as u64 + 1);
                }
                if node.paste && !matches!(node.shortcut, Some(Key::Char('0'..='9' | '+' | '-' | '*' | '/' | '(' | ')' | '.' | ','))) {
                    return None;
                }
            } else if !attrs.is_empty() { return None; }
            let label = content.strip_suffix(end)?;
            if label.contains('<') || label.len() > 256 { return None; }
            node.label = label.into();
            if let Some(menu) = open_menu {
                if label.trim().is_empty() { return None; }
                node.tag = "menuitem";
                node.menu = Some(menu);
            }
        }
        nodes.push(node);
    }
    if open_row.is_some() || open_menu.is_some() || sidebar || nodes.iter().all(Node::in_menu) { return None; }
    for (index, name) in references {
        nodes[index].menu = Some(nodes.iter().position(|n| n.tag == "menu" && n.id == name)?);
    }
    for meter in nodes.iter().filter_map(|n| n.meter.as_ref()) {
        if !nodes.iter().any(|n| n.id == meter.watch && matches!(n.tag, "button" | "p" | "h1")) {
            return None;
        }
    }
    let root = style::apply(css, &mut nodes, &row_ids)?;
    for (index, node) in nodes.iter().enumerate().filter(|(_, n)| n.tag == "menu") {
        let visible = nodes.iter().any(|n| n.tag == "menuitem" && n.menu == Some(index) && !n.hidden);
        if !visible || node.hidden { return None; }
    }
    if resources.panel {
        super::panel::validate(&nodes, &root)?;
    }
    Some((nodes, root))
}

fn access_key(name: &str) -> Option<Key> {
    match name {
        "Enter" => Some(Key::Enter),
        "Backspace" => Some(Key::Backspace),
        "Escape" => Some(Key::Escape),
        "Up" => Some(Key::Up),
        "Down" => Some(Key::Down),
        "Left" => Some(Key::Left),
        "Right" => Some(Key::Right),
        "Space" => Some(Key::Space),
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

//! Constrained, non-executable markup decoder for the pilot window format.
use super::{DesignError, MAX_ACTIONS, Region};

pub(super) struct Layout {
    pub sidebar: bool,
    pub declared_titlebar_controls: bool,
    pub actions: [Option<(u16, Region)>; MAX_ACTIONS],
}

fn strip_tag<'a>(tail: &mut &'a str) -> Result<&'a str, DesignError> {
    let rest = tail.trim_start().strip_prefix('<').ok_or(DesignError::Markup)?;
    let (tag, next) = rest.split_once('>').ok_or(DesignError::Markup)?;
    *tail = next;
    Ok(tag)
}

pub(super) fn parse(mut tail: &str, names: &[&str]) -> Result<Layout, DesignError> {
    use DesignError::{Action, Markup, Regions};
    if strip_tag(&mut tail)? != r#"section data-orbita-design="1""# {
        return Err(Markup);
    }
    let mut actions = [None; MAX_ACTIONS];
    let mut count = 0;
    let mut surfaces = 0u8;
    let mut declared_titlebar_controls = false;
    loop {
        let region = strip_tag(&mut tail)?;
        let (bit, close, region) = match region {
            r#"header id="titlebar""# => (1, "/header", Region::Titlebar),
            r#"header id="titlebar" data-controls="declared""# => {
                declared_titlebar_controls = true;
                (1, "/header", Region::Titlebar)
            }
            r#"nav id="sidebar""# => (2, "/nav", Region::Sidebar),
            r#"main id="content""# => (4, "/main", Region::Content),
            "/section" if tail.trim().is_empty() => break,
            _ => return Err(Markup),
        };
        if surfaces & bit != 0 {
            return Err(Regions);
        }
        surfaces |= bit;
        loop {
            let tag = strip_tag(&mut tail)?;
            if tag == close {
                break;
            }
            let action = tag.strip_prefix(r#"button data-action=""#)
                .and_then(|rest| rest.strip_suffix('"')).ok_or(Markup)?;
            if action.is_empty() || !action.bytes().all(|b| b.is_ascii_lowercase() || b == b'.' || b == b'-') {
                return Err(Markup);
            }
            let mut matches = names.iter().enumerate().filter(|(_, name)| **name == action);
            let i = matches.next().and_then(|(i, _)| u16::try_from(i).ok()).ok_or(Action)?;
            if matches.next().is_some() || count == MAX_ACTIONS || actions.iter().flatten().any(|&(id, _)| id == i) {
                return Err(Action);
            }
            if strip_tag(&mut tail)? != "/button" {
                return Err(Markup);
            }
            actions[count] = Some((i, region));
            count += 1;
        }
    }
    if surfaces & 5 != 5 {
        return Err(Regions);
    }
    Ok(Layout { sidebar: surfaces & 2 != 0, declared_titlebar_controls, actions })
}

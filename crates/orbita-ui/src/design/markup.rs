//! Constrained, non-executable markup decoder for the pilot window format.
use super::{DEFAULT_SIDEBAR_WIDTH, DesignError, MAX_ACTIONS, Region};

pub(super) struct Layout {
    pub sidebar_width: Option<u16>,
    pub declared_titlebar_controls: bool,
    pub declared_content_controls: bool,
    pub actions: [Option<(u16, Region)>; MAX_ACTIONS],
}

/// Skip whitespace and whole comments between tags, never inside attributes.
/// Returns the remaining slice without allocating or counting comments as actions.
fn skip_trivia(mut tail: &str) -> Result<&str, DesignError> {
    loop {
        tail = tail.trim_start();
        let Some(comment) = tail.strip_prefix("<!--") else { return Ok(tail) };
        let (body, rest) = comment.split_once("-->").ok_or(DesignError::Markup)?;
        if body.contains("--") {
            return Err(DesignError::Markup);
        }
        tail = rest;
    }
}

fn strip_tag<'a>(tail: &mut &'a str) -> Result<&'a str, DesignError> {
    let rest = skip_trivia(tail)?.strip_prefix('<').ok_or(DesignError::Markup)?;
    let (tag, next) = rest.split_once('>').ok_or(DesignError::Markup)?;
    *tail = next;
    Ok(tag.trim_end_matches(|c: char| c.is_ascii_whitespace()))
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
    let mut declared_content_controls = false;
    let mut sidebar_width = None;
    loop {
        let region = strip_tag(&mut tail)?;
        let (bit, close, region) = match region {
            r#"header id="titlebar""# => (1, "/header", Region::Titlebar),
            r#"header id="titlebar" data-controls="declared""# => {
                declared_titlebar_controls = true;
                (1, "/header", Region::Titlebar)
            }
            r#"nav id="sidebar""# => {
                sidebar_width = Some(DEFAULT_SIDEBAR_WIDTH);
                (2, "/nav", Region::Sidebar)
            }
            tag if tag.starts_with(r#"nav id="sidebar""#) => {
                let attributes = tag.strip_prefix(r#"nav id="sidebar""#).ok_or(Markup)?;
                if !attributes.as_bytes().first().is_some_and(u8::is_ascii_whitespace) {
                    return Err(Markup);
                }
                let attributes = attributes.trim_start_matches(|c: char| c.is_ascii_whitespace());
                sidebar_width = Some(if attributes == "hidden" {
                    0
                } else {
                    let value = attributes.strip_prefix(r#"data-width=""#)
                        .and_then(|rest| rest.strip_suffix('"')).ok_or(Markup)?;
                    if value.len() != 3 || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(Markup);
                    }
                    let width = value.parse::<u16>().map_err(|_| Markup)?;
                    if !(160..=280).contains(&width) {
                        return Err(Markup);
                    }
                    width
                });
                (2, "/nav", Region::Sidebar)
            }
            r#"main id="content""# => (4, "/main", Region::Content),
            r#"main id="content" data-controls="declared""# => {
                declared_content_controls = true;
                (4, "/main", Region::Content)
            }
            "/section" if skip_trivia(tail)?.is_empty() => break,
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
    Ok(Layout { sidebar_width, declared_titlebar_controls, declared_content_controls, actions })
}

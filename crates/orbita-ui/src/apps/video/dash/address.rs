//! URL expansion is limited to DASH's numeric substitutions and the
//! representation identifier. All URLs go back through the browser's
//! resolver before the first network request can be scheduled.
use super::{Resolve, decimal, one, time};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;
use roxmltree::Node;

const MAX_URL: usize = 2048;

pub(super) struct Track {
    pub(super) init: String,
    pub(super) segments: Vec<(String, f64)>,
}

fn reference(resolve: Resolve<'_>, base: &str, value: &str) -> Option<String> {
    if value.is_empty()
        || value.len() > MAX_URL
        || value.contains(['\\', '#', '{', '}'])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    resolve(base, value).filter(|url| !url.is_empty() && url.len() <= MAX_URL)
}

pub(super) fn root(resolve: Resolve<'_>, base: &str, node: Node<'_, '_>) -> Option<String> {
    let Some(url) = one(node, "BaseURL")? else {
        return Some(String::from(base));
    };
    if url.children().any(|n| n.is_element()) {
        return None;
    }
    reference(resolve, base, url.text()?.trim())
}

struct Template<'a> {
    id: Option<&'a str>,
    rate: u64,
}

impl Template<'_> {
    fn expand(&self, mut value: &str, index: Option<(u64, u64)>) -> Option<String> {
        if value.len() > MAX_URL {
            return None;
        }
        let mut out = String::new();
        while let Some((prefix, rest)) = value.split_once('$') {
            out.push_str(prefix);
            let (key, tail) = rest.split_once('$')?;
            match key {
                "" => out.push('$'),
                "RepresentationID" => {
                    let id = self.id?;
                    if id.is_empty()
                        || id.len() > 96
                        || matches!(id, "." | "..")
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    {
                        return None;
                    }
                    out.push_str(id);
                }
                _ => {
                    let (key, width) = if let Some((name, format)) = key.split_once('%') {
                        let pad = format.strip_prefix('0')?.strip_suffix('d')?;
                        if pad.len() != 1 {
                            return None;
                        }
                        (name, pad.parse::<usize>().ok()?)
                    } else {
                        (key, 0)
                    };
                    let counter = match key {
                        "Bandwidth" => self.rate,
                        "Number" => index?.0,
                        "Time" => index?.1,
                        _ => return None,
                    };
                    write!(&mut out, "{counter:0width$}").ok()?;
                }
            }
            if out.len() > MAX_URL {
                return None;
            }
            value = tail;
        }
        out.push_str(value);
        (out.len() <= MAX_URL).then_some(out)
    }
}

pub(super) fn track(
    resolve: Resolve<'_>,
    base: &str,
    rep: Node<'_, '_>,
    rate: u64,
    seconds: f64,
) -> Option<Track> {
    let base = root(resolve, base, rep)?;
    let url = |s: &str| reference(resolve, &base, s);
    let parent = rep.parent_element()?;
    let mut nodes = [parent, rep]
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|n| {
            n.is_element() && matches!(n.tag_name().name(), "SegmentTemplate" | "SegmentList")
        });
    let node = nodes.next()?;
    if nodes.next().is_some() {
        return None;
    }
    let points = time::boundaries(node, seconds)?;
    let first = decimal(node.attribute("startNumber"), 1)?;
    if first == 0 || first > u32::MAX as u64 {
        return None;
    }
    if node.attribute("endNumber").is_some()
        && decimal(node.attribute("endNumber"), 0)? != first + points.len() as u64 - 1
    {
        return None;
    }
    let mut segments = Vec::with_capacity(points.len());
    let init = if node.tag_name().name() == "SegmentList" {
        let init = url(one(node, "Initialization")??.attribute("sourceURL")?)?;
        let mut entries = node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "SegmentURL");
        for p in points {
            segments.push((url(entries.next()?.attribute("media")?)?, p.end));
        }
        if entries.next().is_some() {
            return None;
        }
        init
    } else {
        let template = Template {
            id: rep.attribute("id"),
            rate,
        };
        let init = url(&template.expand(node.attribute("initialization")?, None)?)?;
        let pattern = node.attribute("media")?;
        for (i, p) in points.into_iter().enumerate() {
            let value = template.expand(pattern, Some((first + i as u64, p.start)))?;
            segments.push((url(&value)?, p.end));
        }
        init
    };
    Some(Track { init, segments })
}

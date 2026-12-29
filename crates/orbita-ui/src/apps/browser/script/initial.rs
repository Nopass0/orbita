//! Publish the initial tree in order, before the first page script. Large
//! pages repeat tag/attribute combinations and indentation many times. A
//! local dictionary bounds both JSON parsing and temporary memory per part.
//! Each packet is independent. The same page fuel and output limits apply.
use super::{Batch, Fault, Tree};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use orbita_js::MESSAGE_BYTES;

const EAGER_NODES: usize = 96;
const PART_NODES: usize = 1024;
// A page must also fit the DOM limits. Do not allow a long stream of
// maximum-size mailboxes to accumulate while waiting for a worker.
const BUDGET: usize = 4 * MESSAGE_BYTES;

pub(super) fn queue(batch: &mut Batch, tree: &Tree, env: &str) -> Result<(), Fault> {
    if env.len() > MESSAGE_BYTES - 16 {
        return Err(Fault::Capacity);
    }
    let dense = tree
        .nodes
        .iter()
        .enumerate()
        .all(|(i, node)| node.key as usize == i + 1);
    if (tree.nodes.len() <= EAGER_NODES || !dense)
        && let Ok(rows) = tree.snapshot()
        && rows.len() + env.len() + 4 <= MESSAGE_BYTES
    {
        batch.setup(format!("[0,{rows},{}", &env[1..]));
        return Ok(());
    }
    if !dense || tree.nodes.is_empty() {
        return Err(Fault::Message);
    }
    batch.initial_nodes = tree.nodes.len() as u16;
    let begin = format!("[0,null,{}", &env[1..]);
    let mut remaining = BUDGET - begin.len();
    batch.setup(begin);
    // Decide namespace once on the native tree. Observing a time, anchor
    // or image must not also construct its entire chain of ancestors in JS.
    let mut namespaces = Vec::with_capacity(tree.nodes.len());
    for (i, n) in tree.nodes.iter().enumerate() {
        let inherited = if i == 0 {
            0
        } else if n.parent >= i {
            return Err(Fault::Message);
        } else {
            namespaces[n.parent]
        };
        namespaces.push(
            if n.tag == "svg" || (inherited == 1 && tree.nodes[n.parent].tag != "foreignobject") {
                1u8
            } else if n.tag == "math" || inherited == 2 {
                2
            } else {
                0
            },
        );
    }
    for start in (0..tree.nodes.len()).step_by(PART_NODES) {
        let end = (start + PART_NODES).min(tree.nodes.len());
        part(tree, &namespaces, start, end, &mut remaining, batch)?;
    }
    let mut by_selector: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut head = 0;
    let mut body = 0;
    let mut entries = 0;
    // Bound the extra work even if a hostile class attribute contains a
    // huge number of distinct tokens. An incomplete index is never used.
    let mut add = |prefix: &str, name: &str, key| -> Result<(), Fault> {
        if name.is_empty() || name.len() > 128 {
            return Ok(());
        }
        entries += 1;
        if entries > 65536 {
            return Err(Fault::Capacity);
        }
        let bucket = by_selector.entry(format!("{prefix}{name}")).or_default();
        if bucket.last() != Some(&key) {
            bucket.push(key);
        }
        Ok(())
    };
    for n in &tree.nodes {
        if n.tag == "#text" {
            continue;
        }
        if n.tag == "head" {
            head = n.key;
        }
        if n.tag == "body" {
            body = n.key;
        }
        add(":", &n.tag, n.key)?;
        for (k, v) in &n.attrs {
            add("[", k, n.key)?;
            match k.as_str() {
                "id" => add("#", v, n.key)?,
                "class" => {
                    for name in v.split(|c: char| c.is_whitespace() || c == '\u{feff}') {
                        add(".", name, n.key)?;
                    }
                }
                _ => (),
            }
        }
    }
    let finish = serde_json::to_string(&(10, tree.nodes.len(), head, body, by_selector))
        .map_err(|_| Fault::Capacity)?;
    if finish.len() > remaining.min(MESSAGE_BYTES) {
        return Err(Fault::Capacity);
    }
    batch.setup(finish);
    Ok(())
}

fn index<T: Ord + Copy>(map: &mut BTreeMap<T, u32>, items: &mut Vec<T>, item: T) -> u32 {
    *map.entry(item).or_insert_with(|| {
        let key = items.len() as u32;
        items.push(item);
        key
    })
}

fn part(
    tree: &Tree,
    namespaces: &[u8],
    start: usize,
    end: usize,
    remaining: &mut usize,
    batch: &mut Batch,
) -> Result<(), Fault> {
    let mut shapes = Vec::new();
    let mut shape_ids = BTreeMap::new();
    let mut strings = Vec::new();
    let mut string_ids = BTreeMap::new();
    let mut records = Vec::with_capacity((end - start) * 4);
    for i in start..end {
        let n = &tree.nodes[i];
        // Only the original light tree may enter a fresh realm. In particular
        // a rendered shadow subtree must never become a light DOM descendant.
        if n.host
            || n.scope != 0
            || n.assigned
            || (n.tag == "video" && tree.media_provider(n.key).is_some())
        {
            return Err(Fault::Message);
        }
        let parent = if i == 0 { 0 } else { tree.nodes[n.parent].key };
        let text = if n.script() { "" } else { n.text.as_str() };
        if text.len() > MESSAGE_BYTES {
            return Err(Fault::Capacity);
        }
        let shape = index(
            &mut shape_ids,
            &mut shapes,
            (n.tag.as_str(), n.attrs.as_slice(), namespaces[i]),
        );
        let value = index(&mut string_ids, &mut strings, text);
        records.extend([parent, shape, value, n.end as u32]);
    }
    let message = serde_json::to_string(&(9, start + 1, shapes, strings, records))
        .map_err(|_| Fault::Capacity)?;
    if message.len() > MESSAGE_BYTES {
        if end - start == 1 {
            return Err(Fault::Capacity);
        }
        drop(message);
        let mid = start + (end - start) / 2;
        part(tree, namespaces, start, mid, remaining, batch)?;
        return part(tree, namespaces, mid, end, remaining, batch);
    }
    *remaining = remaining
        .checked_sub(message.len())
        .ok_or(Fault::Capacity)?;
    batch.setup(message);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_setup_also_rejects_an_existing_page_provider() {
        let rows = serde_json::json!([
            [1, 0, "html", [], ""],
            [2, 1, "head", [], ""],
            [3, 1, "body", [], ""],
            [
                4,
                3,
                "video",
                [],
                "",
                0,
                "blob:https://example.test/0123456789abcdef0123456789abcdef"
            ]
        ]);
        let tree = Tree::replace(rows.as_array().unwrap()).unwrap();
        assert!(tree.snapshot().is_err());
        let mut batch = Batch::default();
        assert!(matches!(
            queue(&mut batch, &tree, "[]"),
            Err(Fault::Message)
        ));
    }
}

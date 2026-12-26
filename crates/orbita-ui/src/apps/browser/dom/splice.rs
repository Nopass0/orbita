//! Structural DOM updates may name an intact subtree by its native key.
//! Rebuild into a fresh bounded tree before changing the document. Never
//! accept offsets, subtree lengths or shadow composition from a reference.
use super::{Builder, Node, Problem, Tree, raw, void};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
};
use serde_json::Value;

pub(super) struct Previous<'a> {
    tree: &'a Tree,
    by_key: BTreeMap<u32, usize>,
}

impl Tree {
    pub fn splice(&self, rows: &[Value]) -> Result<Self, Problem> {
        Self::rebuild(rows, Some(self))
    }
}

impl<'a> Previous<'a> {
    pub fn new(tree: &'a Tree) -> Self {
        Self {
            tree,
            by_key: tree
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.key, i))
                .collect(),
        }
    }

    pub fn append(
        &self,
        b: &mut Builder,
        seen: &mut BTreeSet<u32>,
        key: u32,
        parent: u32,
    ) -> Result<(), Problem> {
        let &first = self.by_key.get(&key).ok_or(Problem::Invalid)?;
        let old = &self.tree.nodes;
        let root = &old[first];
        // Keep the same strict header validation as a full snapshot.
        if first < 2 || matches!(root.tag.as_str(), "html" | "head" | "body") {
            return Err(Problem::Invalid);
        }
        while b
            .stack
            .last()
            .is_some_and(|&top| b.tree.nodes[top].key != parent)
        {
            b.close_to(b.stack.len() - 1);
        }
        let depth = b.stack.len();
        if depth < 2 || b.stack.iter().any(|&top| b.tree.nodes[top].host) {
            return Err(Problem::Invalid);
        }
        for (i, n) in old[first..root.end].iter().enumerate() {
            if n.key == 0 || n.host || n.assigned || n.scope != 0 || !seen.insert(n.key) {
                return Err(Problem::Invalid);
            }
            if i != 0 {
                let up = old[n.parent].key;
                while b.stack.len() > depth && b.tree.nodes[b.stack[b.stack.len() - 1]].key != up {
                    b.close_to(b.stack.len() - 1);
                }
                if b.stack.len() == depth {
                    return Err(Problem::Invalid);
                }
            }
            let tag = n.tag.as_str();
            b.add(
                Node {
                    key: n.key,
                    tag: tag.into(),
                    attrs: n.attrs.clone(),
                    // Inline script source is transferred separately from light DOM.
                    text: if n.script() {
                        String::new()
                    } else {
                        n.text.clone()
                    },
                    ..Node::default()
                },
                tag != "#text" && !raw(tag) && !void(tag),
            )?;
        }
        // An intact reference is closed: no later row may add a second
        // copy of its children or attach a new node inside it.
        b.close_to(depth);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> Tree {
        Tree::parse("<head></head><body><div id='box'><span>x</span></div><p>y</p></body>").unwrap()
    }

    #[test]
    fn subtree_reuse_recomputes_siblings_positions_and_ancestor_ranges() {
        let old = tree();
        let rows = json!([
            [1, 0, "html", [], ""],
            [2, 1, "head", [], ""],
            [3, 1, "body", [], ""],
            [7, 3],
            [15, 3, "aside", [], ""],
            [4, 15],
            [17, 15, "#text", [], "!"]
        ]);
        let rows = rows.as_array().unwrap();
        assert!(Tree::replace(rows).is_err());
        let result = old.splice(rows).unwrap();
        assert_eq!(result.contents(2), "yx!");
        assert_eq!(result.nodes[5].position, 2);
        assert_eq!(result.nodes[5].previous, Some(3));
        assert_eq!(result.nodes[6].parent, 5);
        assert_eq!(result.nodes[6].get("id"), "box");
        assert_eq!(result.nodes[6].end, 9);
        assert_eq!(result.nodes[7].key, 5);
        assert_eq!(result.nodes[8].key, 6);
        assert_eq!(result.nodes[9].key, 17);
        assert_eq!(old.contents(2), "xy");
    }

    #[test]
    fn unknown_nested_duplicate_cyclic_and_shadow_references_are_atomic() {
        let mut old = tree();
        let base = json!([
            [1, 0, "html", [], ""],
            [2, 1, "head", [], ""],
            [3, 1, "body", [], ""]
        ]);
        for parts in [
            json!([[4, 3], [4, 3]]),
            json!([[5, 3], [4, 3]]),
            json!([[9999, 3]]),
            json!([[2, 3]]),
            json!([[3, 3]]),
            json!([[4, 4]]),
            json!([[5, 1]]),
            json!([[4, 3], [7, 4]]),
            json!([[4, 3], [5, 3, "div", [], ""]]),
            json!([[15, 3, "div", [], "", 1], [4, 15]]),
        ] {
            let mut rows = base.as_array().unwrap().clone();
            rows.extend_from_slice(parts.as_array().unwrap());
            assert!(old.splice(&rows).is_err(), "{parts:?}");
            assert_eq!(old.contents(2), "xy");
        }
        old.nodes[4].host = true;
        let mut rows = base.as_array().unwrap().clone();
        rows.push(json!([4, 3]));
        assert!(old.splice(&rows).is_err());
    }
}

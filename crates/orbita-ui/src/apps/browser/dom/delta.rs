//! A small value-only DOM transaction. Changes can neither reparent a node
//! nor change its kind. Check the cumulative document limits before applying
//! any edit so repeated tiny packets cannot bypass the snapshot budget.
use super::{ATTRS, MAX_DOCUMENT, Problem, TOTAL_ATTRS, Tree, attribute_name};
use alloc::{string::String, vec::Vec};
use serde_json::Value;

const LIMIT: usize = 32;
type Attributes = Vec<(String, String)>;
enum Update {
    Text(String),
    Attributes(Attributes),
}
struct Edit {
    key: u32,
    index: usize,
    value: Update,
}

fn bytes(attrs: &Attributes) -> usize {
    attrs.iter().map(|(k, v)| k.len() + v.len()).sum()
}

#[derive(Default)]
pub(in crate::apps::browser) struct Edits(Vec<Edit>);

impl Edits {
    pub fn decode(value: &Value) -> Result<Self, Problem> {
        let object = value
            .as_object()
            .filter(|v| v.len() == 1)
            .ok_or(Problem::Invalid)?;
        let rows = object
            .get("updates")
            .and_then(Value::as_array)
            .filter(|v| (1..=LIMIT).contains(&v.len()))
            .ok_or(Problem::Invalid)?;
        let mut edits = Vec::<Edit>::with_capacity(rows.len());
        for row in rows {
            let [k, value] = row.as_array().ok_or(Problem::Invalid)?.as_slice() else {
                return Err(Problem::Invalid);
            };
            let key = k
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or(Problem::Invalid)?;
            if key == 0 || edits.iter().any(|item| item.key == key) {
                return Err(Problem::Invalid);
            }
            let value = if let Some(text) = value.as_str() {
                Update::Text(text.into())
            } else {
                let attrs = value
                    .as_array()
                    .filter(|a| a.len() <= ATTRS)
                    .ok_or(Problem::Invalid)?;
                let mut fields = Attributes::with_capacity(attrs.len());
                for attr in attrs {
                    let [name, data] = attr.as_array().ok_or(Problem::Invalid)?.as_slice() else {
                        return Err(Problem::Invalid);
                    };
                    let name = name
                        .as_str()
                        .filter(|s| attribute_name(s))
                        .ok_or(Problem::Invalid)?
                        .to_ascii_lowercase();
                    let data = data.as_str().ok_or(Problem::Invalid)?;
                    if fields.iter().any(|(k, _)| k == &name) {
                        return Err(Problem::Invalid);
                    }
                    fields.push((name, data.into()));
                }
                Update::Attributes(fields)
            };
            edits.push(Edit {
                key,
                index: usize::MAX,
                value,
            });
        }
        Ok(Self(edits))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn validate(&mut self, tree: &Tree) -> Result<(), Problem> {
        if self.0.is_empty() {
            return Ok(());
        }
        let (mut count, mut hidden) = (0, 0);
        let mut visible = tree.provider_bytes();
        for node in &tree.nodes {
            count += node.attrs.len();
            visible += bytes(&node.attrs);
            if node.tag == "script" {
                hidden += node.text.len();
            } else {
                visible += node.text.len();
            }
        }
        for edit in &mut self.0 {
            let index = tree.index(edit.key).ok_or(Problem::Invalid)?;
            let node = &tree.nodes[index];
            let changed = match &edit.value {
                Update::Text(text) if node.tag == "#text" => {
                    visible = visible - node.text.len() + text.len();
                    text != &node.text
                }
                Update::Attributes(attrs) if node.tag != "#text" => {
                    visible = visible - bytes(&node.attrs) + bytes(attrs);
                    count = count - node.attrs.len() + attrs.len();
                    attrs != &node.attrs
                }
                _ => return Err(Problem::Invalid),
            };
            if changed {
                edit.index = index;
            }
        }
        if count > TOTAL_ATTRS
            || visible > orbita_js::MESSAGE_BYTES
            || visible + hidden > MAX_DOCUMENT
        {
            return Err(Problem::Limit);
        }
        self.0.retain(|entry| entry.index != usize::MAX);
        Ok(())
    }
    // The same Tab owns both this transaction and its destination tree.
    // Validation and publication happen in the same poll.
    pub fn apply(self, tree: &mut Tree) {
        for edit in self.0 {
            let node = &mut tree.nodes[edit.index];
            debug_assert_eq!(node.key, edit.key);
            match edit.value {
                Update::Text(text) => node.text = text,
                Update::Attributes(attrs) => node.attrs = attrs,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn value_edits_validate_existing_kinds_names_and_total_bytes_atomically() {
        let mut tree = Tree::parse("<body><p>One</p><p>Two</p></body>").unwrap();
        let idx = tree.nodes.iter().position(|n| n.tag == "p").unwrap();
        let pid = tree.nodes[idx].key;
        let text = tree.nodes[idx + 1].key;
        let last = tree.nodes.last().unwrap().key;
        for rows in [
            json!([]),
            json!([[0, "invalid"]]),
            json!([[text, "a"], [text, "b"]]),
            json!([[pid, [["bad name", "1"]]]]),
            json!([[pid, [["id", "a"], ["ID", "b"]]]]),
        ] {
            assert!(Edits::decode(&json!({"updates":rows})).is_err());
        }
        for rows in [
            json!([[text, "Other"], [pid, "not text"]]),
            json!([[pid, [["id", "ok"]]], [text, []]]),
            json!([[text, "Other"], [99999, "missing"]]),
        ] {
            let mut edits = Edits::decode(&json!({"updates":rows})).unwrap();
            assert!(edits.validate(&tree).is_err());
            assert_eq!(tree.contents(tree.body), "OneTwo");
            assert!(tree.nodes[idx].attrs.is_empty());
        }
        let mut packet =
            Edits::decode(&json!({"updates":[[text,"Three"],[pid,[["CLASS","visible"]]]]}))
                .unwrap();
        packet.validate(&tree).unwrap();
        packet.apply(&mut tree);
        assert_eq!(tree.contents(tree.body), "ThreeTwo");
        assert_eq!(tree.nodes[idx].get("class"), "visible");
        let huge = "v".repeat(300_000);
        let mut first = Edits::decode(&json!({"updates":[[text,huge]]})).unwrap();
        let mut next = Edits::decode(&json!({"updates":[[last,huge]]})).unwrap();
        first.validate(&tree).unwrap();
        first.apply(&mut tree);
        assert!(matches!(next.validate(&tree), Err(Problem::Limit)));
        assert_eq!(tree.nodes.last().unwrap().text, "Two");
    }
}

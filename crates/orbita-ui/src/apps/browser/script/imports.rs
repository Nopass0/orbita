//! Inline import maps are inert declarations. Collect bounded text on the UI
//! thread, then parse it once in the document's launch job on a worker.
use super::{Tree, message::shallow};
use alloc::{string::String, vec::Vec};
use orbita_js::ImportMap;
use orbita_web::Address;
use serde_json::Value;

const MAX_BYTES: usize = 64 * 1024;
const MAX_MAPS: usize = 8;
const MAX_RULES: usize = 256;

#[derive(Default)]
pub(super) struct Maps {
    base: Option<Address>,
    sources: Vec<String>,
}

impl Maps {
    pub fn collect(&mut self, tree: &Tree, url: &str) {
        let Some(base) = Address::parse(url) else {
            return;
        };
        let mut left = MAX_BYTES;
        for node in &tree.nodes {
            if node.tag != "script" {
                continue;
            }
            let kind = node.get("type").trim();
            if kind.eq_ignore_ascii_case("module") {
                break;
            }
            if !kind.eq_ignore_ascii_case("importmap")
                || node.has("src")
                || node.text.trim().is_empty()
            {
                continue;
            }
            if self.sources.len() >= MAX_MAPS || node.text.len() > left {
                break;
            }
            left -= node.text.len();
            self.sources.push(node.text.clone());
        }
        if !self.sources.is_empty() {
            self.base = Some(base);
        }
    }

    pub fn compile(self) -> ImportMap {
        let mut output = ImportMap::default();
        let Some(base) = self.base else { return output };
        let mut left = MAX_RULES;
        for raw in self.sources {
            if !shallow(&raw) {
                continue;
            }
            let Ok(Value::Object(map)) = serde_json::from_str(&raw) else {
                continue;
            };
            if map.get("imports").is_some_and(|v| !v.is_object())
                || map.get("scopes").is_some_and(|v| {
                    v.as_object()
                        .is_none_or(|obj| obj.values().any(|v| !v.is_object()))
                })
            {
                continue;
            }
            let mut add = |scope: Option<&str>, values: &Value| {
                if let Some(rules) = values.as_object() {
                    for (name, target) in rules {
                        if left == 0 {
                            break;
                        }
                        left -= 1;
                        output.insert(&base, scope, name, target.as_str());
                    }
                }
            };
            if let Some(imports) = map.get("imports") {
                add(None, imports)
            }
            if let Some(scopes) = map.get("scopes").and_then(Value::as_object) {
                for (scope, rules) in scopes {
                    add(Some(scope), rules);
                }
            }
        }
        output
    }
}

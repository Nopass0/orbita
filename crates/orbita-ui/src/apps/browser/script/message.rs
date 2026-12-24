//! Decode the entire untrusted reply before publishing any part. Reject
//! oversized lists and deep JSON before recursive deserialization on an AP.
use super::super::{dom::Tree, location::LIMIT};
use super::{Change, Fault};
use alloc::{string::String, vec::Vec};
use serde_json::Value;

fn key(v: &Value) -> Result<u32, Fault> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(Fault::Message)
}
fn text(v: &Value, max: usize) -> Result<String, Fault> {
    v.as_str()
        .filter(|s| s.len() <= max)
        .map(String::from)
        .ok_or(Fault::Message)
}
fn list(v: &Value, max: usize) -> Result<&[Value], Fault> {
    v.as_array()
        .map(|v| v.as_slice())
        .filter(|a| a.len() <= max)
        .ok_or(Fault::Message)
}

fn shallow(source: &str) -> bool {
    let (mut inside, mut escaped, mut depth) = (false, false, 0u8);
    // The valid DOM payload needs at most five array levels.
    for c in source.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        if inside && c == b'\\' {
            escaped = true;
            continue;
        }
        if c == b'"' {
            inside = !inside;
            continue;
        }
        if inside {
            continue;
        }
        match c {
            b'[' | b'{' => {
                depth += 1;
                if depth > 8 {
                    return false;
                }
            }
            b']' | b'}' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    depth == 0 && !inside
}

impl Change {
    pub fn decode(source: &str) -> Result<Self, Fault> {
        if source.len() > orbita_js::MESSAGE_BYTES || !shallow(source) {
            return Err(Fault::Message);
        }
        let json: Value = serde_json::from_str(source).map_err(|_| Fault::Message)?;
        let [nodes, fields, requests, delay, prevented, go, focus, errors] = list(&json, 8)? else {
            return Err(Fault::Message);
        };
        let tree = if nodes.is_null() {
            None
        } else {
            Some(
                Tree::replace(list(nodes, super::super::dom::NODES)?)
                    .map_err(|_| Fault::Message)?,
            )
        };
        let mut values = Vec::new();
        for row in list(fields, 256)? {
            let [k, v, b] = list(row, 3)? else {
                return Err(Fault::Message);
            };
            values.push((
                key(k)?,
                text(v, 16_384)?,
                b.as_bool().ok_or(Fault::Message)?,
            ));
        }
        let mut fetch = Vec::new();
        for row in list(requests, 16)? {
            let [id, url] = list(row, 2)? else {
                return Err(Fault::Message);
            };
            fetch.push((key(id)?, text(url, LIMIT)?));
        }
        Ok(Self {
            tree,
            values,
            fetch,
            delay: if delay.is_null() {
                None
            } else {
                Some(key(delay)?.max(4))
            },
            prevented: prevented.as_bool().ok_or(Fault::Message)?,
            redirect: if go.is_null() {
                None
            } else {
                Some(text(go, LIMIT)?)
            },
            focus: if focus.is_null() {
                None
            } else {
                Some(key(focus)?)
            },
            errors: key(errors)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_the_whole_batch_including_shape_and_depth() {
        assert!(Change::decode(r#"[null,[[7,"]\"[",false]],[],1,false,null,0,1]"#).is_ok());
        for bad in [
            "[null,[],[],1,false,null,-1,1]",
            "[[],[],[],null,false,null,null,0]",
            "[null,[],[],1,false,null,0,1,0]",
            "[null,[],[[-1,\"a\"]],1,false,null,0,1]",
        ] {
            assert!(Change::decode(bad).is_err());
        }
        assert!(!shallow(&"[".repeat(2048)));
    }
}

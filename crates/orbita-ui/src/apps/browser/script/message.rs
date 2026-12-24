//! Decode the entire untrusted reply before publishing any part. Reject
//! oversized lists and deep JSON before recursive deserialization on an AP.
use super::super::{
    dom::{Edits, Tree},
    history::Route,
    location::LIMIT,
};
use super::{
    Change, Fault, Fetch,
    media::{Control, Playback},
};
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

fn controls(rows: &Value) -> Result<Vec<Control>, Fault> {
    let mut controls = Vec::<Control>::new();
    for row in list(rows, 8)? {
        let [id, action, time, volume, muted, speed @ ..] = list(row, 6)? else {
            return Err(Fault::Message);
        };
        let target = key(id)?;
        if target == 0 || controls.iter().any(|c| c.key == target) {
            return Err(Fault::Message);
        }
        let state = match key(action)? {
            0 => Playback::Unchanged,
            1 => Playback::Play,
            2 => Playback::Pause,
            _ => return Err(Fault::Message),
        };
        let seek = (!time.is_null()).then(|| key(time)).transpose()?;
        let volume = if volume.is_null() {
            None
        } else {
            let v = key(volume)?;
            if v > 100 {
                return Err(Fault::Message);
            }
            Some(v as u8)
        };
        let muted = if muted.is_null() {
            None
        } else {
            Some(muted.as_bool().ok_or(Fault::Message)?)
        };
        let rate = match speed {
            [value] if !value.is_null() => match key(value)? {
                n @ (25 | 50 | 100 | 150 | 200) => Some(n as u8),
                _ => return Err(Fault::Message),
            },
            _ => None,
        };
        controls.push(Control {
            rate,
            key: target,
            state,
            seek,
            volume,
            muted,
        });
    }
    Ok(controls)
}

impl Change {
    pub fn decode(source: &str) -> Result<Self, Fault> {
        if source.len() > orbita_js::MESSAGE_BYTES || !shallow(source) {
            return Err(Fault::Message);
        }
        let json: Value = serde_json::from_str(source).map_err(|_| Fault::Message)?;
        let [
            nodes,
            fields,
            requests,
            delay,
            prevented,
            go,
            focus,
            errors,
            extra @ ..,
        ] = list(&json, 9)?
        else {
            return Err(Fault::Message);
        };
        let mut media = Vec::new();
        let mut writes = Vec::new();
        let (watch_geometry, watch_scroll, scroll) = if let [state] = extra {
            let [watch, y, commands @ ..] = list(state, 5)? else {
                return Err(Fault::Message);
            };
            let watch = watch.as_bool().ok_or(Fault::Message)?;
            let mut watch_scroll = watch;
            if let [rows, tail @ ..] = commands {
                media = controls(rows)?;
                if let [scrolling, extra @ ..] = tail {
                    if let [rows] = extra {
                        writes = super::storage::decode(rows)?;
                    }
                    watch_scroll = scrolling.as_bool().ok_or(Fault::Message)?;
                    if watch_scroll && !watch {
                        return Err(Fault::Message);
                    }
                }
            }
            let scroll = if y.is_null() {
                None
            } else {
                let y = key(y)?;
                if y > 10_000_000 {
                    return Err(Fault::Message);
                }
                Some(y)
            };
            (watch, watch_scroll, scroll)
        } else {
            (false, false, None)
        };
        let mut edits = Edits::default();
        let tree = if nodes.is_object() {
            edits = Edits::decode(nodes).map_err(|_| Fault::Message)?;
            None
        } else if nodes.is_null() {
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
        // Up to sixteen new operations and cancellations of older requests.
        let mut admitted = 0;
        for row in list(requests, 32)? {
            if let [id] = list(row, 4)? {
                fetch.push(Fetch::Abort(key(id)?));
                continue;
            }
            admitted += 1;
            if admitted > 16 {
                return Err(Fault::Message);
            }
            let (id, url, body) = match list(row, 4)? {
                [id, url] => (id, url, None),
                [id, url, mime, data] => {
                    let body = orbita_web::Post::new(
                        mime.as_str().ok_or(Fault::Message)?,
                        text(data, orbita_web::POST_LIMIT)?,
                    )
                    .ok_or(Fault::Message)?;
                    (id, url, Some(body))
                }
                _ => return Err(Fault::Message),
            };
            fetch.push(Fetch::Request {
                id: key(id)?,
                path: text(url, LIMIT)?,
                body,
            });
        }
        let mut routes = Vec::new();
        let go = if go.is_array() {
            let [ops, redirect] = list(go, 2)? else {
                return Err(Fault::Message);
            };
            for row in list(ops, 16)? {
                let route = match list(row, 3)? {
                    [op, n] if key(op)? == 3 => Route::Traverse(
                        n.as_i64()
                            .and_then(|n| i32::try_from(n).ok())
                            .filter(|n| (-63..=63).contains(n))
                            .ok_or(Fault::Message)?,
                    ),
                    [op, url, state] => {
                        let op = key(op)?;
                        if !matches!(op, 0 | 1 | 2 | 4) {
                            return Err(Fault::Message);
                        }
                        Route::State {
                            target: text(url, LIMIT)?,
                            json: text(state, 4096)?,
                            replace: matches!(op, 1 | 4),
                            anchor: matches!(op, 2 | 4),
                        }
                    }
                    _ => return Err(Fault::Message),
                };
                routes.push(route);
            }
            redirect
        } else {
            go
        };
        Ok(Self {
            writes,
            watch_geometry,
            watch_scroll,
            media,
            scroll,
            routes,
            tree,
            edits,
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
            r#"[null,[],[[1,"/data","text/plain\r\nHost: other","value"]],1,false,null,0,1]"#,
            r#"[null,[],[[1,"/data","application/json","value","ignored"]],1,false,null,0,1]"#,
            r#"[null,[],[[1,"/data","DELETE"]],1,false,null,0,1]"#,
            "[null,[],[],1,false,null,-1,1]",
            "[[],[],[],null,false,null,null,0]",
            "[null,[],[],1,false,null,0,1,0]",
            "[null,[],[],1,false,null,0,1,[null,10]]",
            "[null,[],[],1,false,null,0,1,[true,-1]]",
            "[null,[],[],1,false,null,0,1,[true,10000001]]",
            "[null,[],[],1,false,null,0,1,[true,0,1]]",
            "[null,[],[[-1,\"a\"]],1,false,null,0,1]",
        ] {
            assert!(Change::decode(bad).is_err());
        }
        assert!(!shallow(&"[".repeat(2048)));
    }
}

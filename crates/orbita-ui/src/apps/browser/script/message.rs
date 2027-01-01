//! Decode the entire untrusted reply before publishing any part. Reject
//! oversized lists and deep JSON before recursive deserialization on an AP.
use super::super::{
    dom::{Edits, Tree},
    history::Route,
    location::LIMIT,
    resources::source::{Action, Command, Tracks},
};
use super::{
    Change, Fault, Fetch,
    media::{Control, Playback},
};
use alloc::{boxed::Box, string::String, vec::Vec};
use serde_json::Value;

fn key(v: &Value) -> Result<u32, Fault> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(Fault::Message)
}
fn camera_command(v: &Value) -> Result<super::super::capture::Command, Fault> {
    use super::super::capture::Command;
    let [request, op, video, photo] = list(v, 4)? else {
        return Err(Fault::Message);
    };
    let (request, op, video, photo) = (key(request)?, key(op)?, key(video)?, key(photo)?);
    if request == 0 || request > i32::MAX as u32 || photo > i32::MAX as u32 {
        return Err(Fault::Message);
    }
    match op {
        1 if video == 0 && photo == 0 => Ok(Command::Start(request)),
        2 | 3 => Ok(Command::State {
            request,
            enabled: op == 2,
            video,
            photo,
        }),
        4 if video == 0 && photo == 0 => Ok(Command::Stop(request)),
        _ => Err(Fault::Message),
    }
}

fn presentation(request: &Value) -> Result<(u32, Option<u32>), Fault> {
    let [token, id] = list(request, 2)? else {
        return Err(Fault::Message);
    };
    let (token, id) = (key(token)?, key(id)?);
    if token == 0 || token > i32::MAX as u32 {
        return Err(Fault::Message);
    }
    Ok((token, (id != 0).then_some(id)))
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

// A byte payload is an exact one-item tuple. Cap encoded length before
// allocation and let Post recheck the decoded size and media type.
fn post_body(mime: &Value, data: &Value) -> Result<orbita_web::Post, Fault> {
    use base64ct::{Base64, Encoding};
    use orbita_web::{POST_LIMIT, Post};
    let post = if data.is_string() {
        Post::new(
            mime.as_str().ok_or(Fault::Message)?,
            text(data, POST_LIMIT)?,
        )
    } else {
        let [encoded] = list(data, 1)? else {
            return Err(Fault::Message);
        };
        let encoded = encoded
            .as_str()
            .filter(|s| s.len() <= POST_LIMIT.div_ceil(3) * 4)
            .ok_or(Fault::Message)?;
        let mime = match mime {
            Value::Null => None,
            Value::String(value) => Some(value.as_str()),
            _ => return Err(Fault::Message),
        };
        let bytes = Base64::decode_vec(encoded).map_err(|_| Fault::Message)?;
        Post::from_bytes(mime, bytes)
    };
    post.ok_or(Fault::Message)
}

// Never trust a worker-provided name, case, value, or claim that no
// preflight is needed. A malformed field invalidates the complete reply.
fn fetch_headers(v: &Value) -> Result<Box<orbita_web::FetchHeaders>, Fault> {
    let mut headers = orbita_web::FetchHeaders::default();
    for pair in list(v, 8)? {
        let [key, value] = list(pair, 2)? else { return Err(Fault::Message) };
        if !headers.insert(
            key.as_str().ok_or(Fault::Message)?,
            value.as_str().ok_or(Fault::Message)?,
        ) {
            return Err(Fault::Message);
        }
    }
    if headers.is_empty() { return Err(Fault::Message); }
    Ok(Box::new(headers))
}

pub(super) fn shallow(source: &str) -> bool {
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
        let [id, action, time, volume, muted, speed @ ..] = list(row, 8)? else {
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
            [value, ..] if !value.is_null() => match key(value)? {
                n @ 25..=200 if n % 25 == 0 => Some(n as u8),
                _ => return Err(Fault::Message),
            },
            _ => None,
        };
        let preserve_pitch = if let [_, _, value] = speed {
            Some(value.as_bool().ok_or(Fault::Message)?)
        } else {
            None
        };
        // JSON encodes a hole as null when only preservesPitch was set.
        let caption = if let [_, value, ..] = speed
            && (!value.is_null() || preserve_pitch.is_none())
        {
            let id = key(value)?;
            Some((id != 0).then_some(id))
        } else {
            None
        };
        controls.push(Control {
            caption,
            rate,
            preserve_pitch,
            key: target,
            state,
            seek,
            volume,
            muted,
        });
    }
    Ok(controls)
}

fn source_command(value: &Value) -> Result<Command, Fault> {
    use base64ct::{Base64, Encoding};
    const BLOCK: usize = 256 * 1024;
    let [
        generation,
        node,
        sequence,
        action,
        track,
        tracks,
        duration,
        payload,
    ] = list(value, 8)?
    else {
        return Err(Fault::Message);
    };
    let (generation, node, sequence) = (key(generation)?, key(node)?, key(sequence)?);
    let tracks = match tracks {
        Value::Bool(false) => Tracks::Mp4,
        Value::Bool(true) => Tracks::Separate,
        Value::String(s) if s == "webm" => Tracks::Webm,
        Value::String(s) if s == "webm-paired" => Tracks::WebmSeparate,
        _ => return Err(Fault::Message),
    };
    let duration = (!duration.is_null())
        .then(|| key(duration))
        .transpose()?
        .map(|ms| f64::from(ms) / 1000.);
    let track = key(track)?;
    if generation == 0
        || node == 0
        || sequence == 0
        || track > u32::from(matches!(tracks, Tracks::Separate | Tracks::WebmSeparate))
        || duration == Some(0.)
    {
        return Err(Fault::Message);
    }
    let action = match (key(action)?, sequence) {
        (0, 1) if tracks == Tracks::Mp4 && duration.is_none() && payload.is_null() => Action::Open,
        (_, 1) => return Err(Fault::Message),
        (1, _) => {
            let text = payload
                .as_str()
                .filter(|s| s.len() <= BLOCK.div_ceil(3) * 4)
                .ok_or(Fault::Message)?;
            let data = Base64::decode_vec(text).map_err(|_| Fault::Message)?;
            if data.len() > BLOCK {
                return Err(Fault::Message);
            }
            Action::Append(track as u8, data)
        }
        (2, _) if track == 0 && payload.is_null() => Action::End,
        (3, _) => Action::Remove(key(payload)?),
        (4, _) if track == 0 && payload.is_null() => Action::Fail,
        _ => return Err(Fault::Message),
    };
    Ok(Command {
        generation,
        key: node,
        sequence,
        tracks,
        duration,
        action,
    })
}

#[cfg(feature = "web-timing")]
fn counters<const N: usize>(sample: &Value) -> Result<[u16; N], Fault> {
    let values = list(sample, N)?;
    if values.len() != N {
        return Err(Fault::Message);
    }
    let mut result = [0; N];
    for (out, value) in result.iter_mut().zip(values) {
        *out = u16::try_from(key(value)?).map_err(|_| Fault::Message)?;
    }
    Ok(result)
}

// A detail only refines a header bit already attributed to this packet.
// Classes 1..4 match their respective bits, 5..15 refine "other".
// Codes 1..5 mean value, field count, byte count, method, blocked name.
// For Authorization, 4 means a missing JS value, 6 and 7 mean an
// insecure transport and a scheme without its required token.
#[cfg(feature = "web-request-profile")]
fn first_header_code(code: u16, reasons: u16) -> Result<u8, Fault> {
    let kind = code >> 3;
    let valid = matches!(
        (kind, code & 7),
        (1 | 4..=7 | 10, 1..=3) | (2, 1 | 4) | (3, 4) | (8..=15, 5) | (10, 4 | 6 | 7)
    );
    if !valid || reasons & (1 << (kind.min(5) - 1)) == 0 {
        return Err(Fault::Message);
    }
    Ok(code as u8)
}

// Bits 0..4 denote MSE type refusals. Bits 5..14 are normal negative
// decodingInfo results. Every event has exactly one reason, but equal
// reasons coalesce. An absent mask is allowed for older or full replies.
#[cfg(feature = "web-request-profile")]
fn refusal_sample(sample: &Value, n: usize) -> Result<([u16; 32], u16, u8, Option<u8>), Fault> {
    let mut first = None;
    let (all, reasons) = if n >= 34 {
        let counts = if n == 35 {
            let full = counters::<35>(sample)?;
            // A dispatched header rejection requires both a Fetch call
            // and a Request constructor, including XHR's internal Fetch.
            if full[17] > full[12].min(full[14]) {
                return Err(Fault::Message);
            }
            first = Some(first_header_code(full[34], full[33])?);
            full[..34].try_into().map_err(|_| Fault::Message)?
        } else {
            counters::<34>(sample)?
        };
        let reasons = counts[33];
        // Header reasons are script-only bits 0..4. A reason requires
        // at least one rejection in Request counter 5 of this reply.
        if reasons == 0 || reasons > 31 || reasons.count_ones() > u32::from(counts[12 + 5]) {
            return Err(Fault::Message);
        }
        (
            counts[..33].try_into().map_err(|_| Fault::Message)?,
            reasons as u8,
        )
    } else {
        (counters::<33>(sample)?, 0)
    };
    let mask = all[32];
    if (mask == 0 && reasons == 0) || mask & 0x8000 != 0 {
        return Err(Fault::Message);
    }
    for (bits, count) in [(mask & 31, all[3]), (mask >> 5, all[5])] {
        if (bits == 0) != (count == 0) || bits.count_ones() > u32::from(count) {
            return Err(Fault::Message);
        }
    }
    Ok((
        all[..32].try_into().map_err(|_| Fault::Message)?,
        mask,
        reasons,
        first,
    ))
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
        ] = list(&json, if cfg!(feature = "web-timing") { 13 } else { 11 })?
        else {
            return Err(Fault::Message);
        };
        let errors = key(errors)?;
        #[cfg(feature = "web-timing")]
        let (dom_sources, extra) = if let [_, _, _, _, sample] = extra {
            let sites = counters::<7>(sample)?;
            if !(1..=u32::from(u16::MAX)).contains(&errors)
                || sites.iter().copied().map(u32::from).sum::<u32>() != errors
            {
                return Err(Fault::Message);
            }
            (Some(sites), &extra[..4])
        } else {
            (None, extra)
        };
        #[cfg(feature = "web-request-profile")]
        let mut request_profile = None;
        #[cfg(feature = "web-request-profile")]
        let mut codec_refusals = 0;
        #[cfg(feature = "web-request-profile")]
        let mut header_refusals = 0;
        #[cfg(feature = "web-request-profile")]
        let mut first_header = None;
        #[cfg(feature = "web-timing")]
        let (playback, extra) = if let [_, _, _, sample] = extra {
            // Preserve the old shape for workers without this profile. In
            // particular, there is no page-supplied native admission count.
            #[cfg(feature = "web-request-profile")]
            let counts = if let Some(n @ (32..=35)) = sample.as_array().map(Vec::len) {
                let all = if n >= 33 {
                    let (sample, mask, headers, first) = refusal_sample(sample, n)?;
                    codec_refusals = mask;
                    header_refusals = headers;
                    first_header = first;
                    sample
                } else {
                    counters::<32>(sample)?
                };
                request_profile = Some(all[12..].try_into().map_err(|_| Fault::Message)?);
                all[..12].try_into().map_err(|_| Fault::Message)?
            } else {
                counters::<12>(sample)?
            };
            #[cfg(not(feature = "web-request-profile"))]
            let counts = counters::<12>(sample)?;
            (Some(counts), &extra[..3])
        } else {
            (None, extra)
        };
        let mut scripts = Vec::new();
        let extra = if let [_, _, started] = extra {
            for row in list(started, super::MAX_SCRIPTS)? {
                let [id, timing] = list(row, 2)? else {
                    return Err(Fault::Message);
                };
                let id = key(id)?;
                if id == 0 || scripts.iter().any(|&(k, _)| k == id) {
                    return Err(Fault::Message);
                }
                scripts.push((id, timing.as_bool().ok_or(Fault::Message)?));
            }
            &extra[..2]
        } else {
            extra
        };
        let mut notes = Vec::new();
        let extra = if let [state, lines] = extra {
            for line in list(lines, 16)? {
                let [level, message] = list(line, 2)? else {
                    return Err(Fault::Message);
                };
                let level = key(level)?;
                if level > 7 {
                    return Err(Fault::Message);
                }
                notes.push((level as u8, text(message, 1024)?));
            }
            if state.is_null() {
                &[][..]
            } else {
                &extra[..1]
            }
        } else {
            extra
        };
        let mut media = Vec::new();
        let mut video_watch = Vec::new();
        let mut capture = None;
        let mut source = None;
        let mut writes = Vec::new();
        let (watch_geometry, watch_scroll, scroll) = if let [state] = extra {
            let [watch, y, commands @ ..] = list(state, 8)? else {
                return Err(Fault::Message);
            };
            let watch = watch.as_bool().ok_or(Fault::Message)?;
            let mut watch_scroll = watch;
            if let [rows, tail @ ..] = commands {
                media = controls(rows)?;
                if let [scrolling, extra @ ..] = tail {
                    if let [rows, append @ ..] = extra {
                        writes = super::storage::decode(rows)?;
                        if let [op, ..] = append
                            && (!op.is_null() || append.len() == 1)
                        {
                            source = Some(source_command(op)?);
                        }
                        if let [_, _, request] = append {
                            capture = Some(camera_command(request)?);
                        }
                        if let [_, targets, ..] = append {
                            for id in list(targets, 8)? {
                                let id = key(id)?;
                                if id == 0 || video_watch.contains(&id) {
                                    return Err(Fault::Message);
                                }
                                video_watch.push(id);
                            }
                        }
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
        let mut splice = None;
        let tree = if let Some(rows) = nodes.get("splice") {
            if nodes.as_object().is_none_or(|v| v.len() != 1) {
                return Err(Fault::Message);
            }
            splice = Some(list(rows, super::super::dom::NODES)?.to_vec());
            None
        } else if nodes.is_object() {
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
        let mut sockets = Vec::new();
        // Up to sixteen new operations and cancellations of older requests.
        let mut admitted = 0;
        for row in list(requests, 32)? {
            let operation = list(row, 6)?;
            if let [id] = operation {
                fetch.push(Fetch::Abort(key(id)?));
                continue;
            }
            admitted += 1;
            if admitted > 16 {
                return Err(Fault::Message);
            }
            // The extended shape always has six fields and an explicit
            // policy. GET carries a null body, POST carries a UTF-8 string.
            let mut headers = None;
            let (id, url, body, range, cors) = match operation {
                [kind, id, code, data] if kind.as_str() == Some("ws") => {
                    sockets.push(super::super::sockets::Command::parse(key(id)?, key(code)?, data)
                        .ok_or(Fault::Message)?);
                    continue;
                }
                [id, read] if read.as_bool() == Some(false) => {
                    fetch.push(Fetch::Read(key(id)?));
                    continue;
                }
                [id, url] => (id, url, None, None, false),
                [id, url, interval, policy, tail @ ..]
                    if policy.is_boolean() || policy.is_null() =>
                {
                    let cors = match tail {
                        [] => policy.as_bool().ok_or(Fault::Message)?,
                        [cors, fields] if policy.is_null() => {
                            headers = Some(fetch_headers(fields)?);
                            cors.as_bool().ok_or(Fault::Message)?
                        }
                        _ => return Err(Fault::Message),
                    };
                    let range = if interval.is_null() {
                        None
                    } else {
                        Some(
                            orbita_web::ByteRange::parse(interval.as_str().ok_or(Fault::Message)?)
                                .ok_or(Fault::Message)?,
                        )
                    };
                    (id, url, None, range, cors)
                }
                [id, url, mime, data, flags @ ..] => {
                    let cors = match flags {
                        [] => false,
                        [enabled] if enabled.as_bool() == Some(true) => true,
                        [enabled, fields] => {
                            headers = Some(fetch_headers(fields)?);
                            enabled.as_bool().ok_or(Fault::Message)?
                        }
                        _ => return Err(Fault::Message),
                    };
                    let body = post_body(mime, data)?;
                    (id, url, Some(body), None, cors)
                }
                _ => return Err(Fault::Message),
            };
            fetch.push(Fetch::Request {
                id: key(id)?,
                path: text(url, LIMIT)?,
                body,
                headers,
                range,
                cors,
            });
        }
        let mut routes = Vec::new();
        let mut popup = None;
        let mut pip = None;
        let mut fullscreen = None;
        let go = if go.is_array() {
            let [ops, redirect, child @ ..] = list(go, 5)? else {
                return Err(Fault::Message);
            };
            match child {
                [] => {}
                [url] => {
                    popup = Some(text(url, LIMIT)?);
                }
                [blank, request] if blank.is_null() => {
                    pip = Some(presentation(request)?);
                }
                [child, overlay, request] if child.is_null() && overlay.is_null() => {
                    fullscreen = Some(presentation(request)?);
                }
                _ => return Err(Fault::Message),
            }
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
            notes,
            #[cfg(feature = "web-timing")]
            cost: Default::default(),
            #[cfg(feature = "web-timing")]
            playback,
            #[cfg(feature = "web-request-profile")]
            request_profile,
            #[cfg(feature = "web-request-profile")]
            codec_refusals,
            #[cfg(feature = "web-request-profile")]
            header_refusals,
            #[cfg(feature = "web-request-profile")]
            first_header,
            #[cfg(feature = "web-timing")]
            dom_sources,
            canvases: Vec::new(),
            scripts,
            source,
            writes,
            watch_geometry,
            watch_scroll,
            video_watch,
            capture,
            media,
            scroll,
            routes,
            tree,
            splice,
            edits,
            values,
            fetch,
            sockets,
            delay: if delay.is_null() {
                None
            } else {
                Some(key(delay)?)
            },
            popup,
            pip,
            fullscreen,
            prevented: prevented.as_bool().ok_or(Fault::Message)?,
            redirect: if go.is_null() {
                None
            } else {
                Some(text(go, LIMIT)?)
            },
            focus: if focus.is_null() {
                None
            } else if let Some(row) = focus.as_array() {
                let [target, Value::Bool(true)] = row.as_slice() else {
                    return Err(Fault::Message);
                };
                let id = key(target)?;
                if id == 0 {
                    return Err(Fault::Message);
                }
                Some((id, true))
            } else {
                Some((key(focus)?, false))
            },
            errors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_profile_requires_an_exact_negotiated_extension() {
        let packet = |n: usize, end: &str| {
            Change::decode(&alloc::format!(
                "[null,[],[],null,false,null,null,0,null,[],[],[{}{end}]]",
                "0,".repeat(n - 1)
            ))
        };
        let old = packet(12, "1");
        assert_eq!(old.is_ok(), cfg!(feature = "web-timing"));
        let extended = packet(32, "65535");
        assert_eq!(extended.is_ok(), cfg!(feature = "web-request-profile"));
        #[cfg(feature = "web-request-profile")]
        {
            assert!(old.unwrap().request_profile.is_none());
            let frame = extended.unwrap();
            assert_eq!(frame.playback, Some([0; 12]));
            assert_eq!(frame.request_profile.unwrap()[19], u16::MAX);
        }
        for n in [11, 13, 31, 33, 41] {
            assert!(packet(n, "1").is_err());
        }
        for value in ["65536", "-1", "1.5", "null", "false", "[]"] {
            assert!(packet(32, value).is_err());
        }
    }

    #[test]
    fn dom_sources_must_match_this_reply_and_require_a_playback_envelope() {
        let packet = |n: u32, sample: &str| {
            Change::decode(&alloc::format!(
                "[null,[],[],null,false,null,null,{n},null,[],[],[0,0,0,0,0,0,0,0,0,0,0,0],{sample}]"
            ))
        };
        let valid = packet(3, "[1,0,2,0,0,0,0]");
        #[cfg(feature = "web-timing")]
        assert_eq!(valid.unwrap().dom_sources, Some([1, 0, 2, 0, 0, 0, 0]));
        #[cfg(not(feature = "web-timing"))]
        assert!(valid.is_err());
        for (n, sample) in [
            (0, "[0,0,0,0,0,0,0]"),
            (3, "[1,0,2,0,0,0]"),
            (3, "[1,0,2,0,0,0,0,0]"),
            (3, "[0,0,0,0,0,0,2]"),
            (65536, "[1,0,0,0,0,0,65535]"),
            (65536, "[0,0,0,0,0,0,65536]"),
            (1, r#"[0,0,0,0,0,0,"private"]"#),
            (1, "[1.0,0,0,0,0,0,0]"),
            (1, "[1,0,0,0,0,0,0],[]"),
        ] {
            assert!(packet(n, sample).is_err());
        }
        assert!(
            Change::decode("[null,[],[],null,false,null,null,1,null,[],[],null,[1,0,0,0,0,0,0]]")
                .is_err()
        );
    }

    #[test]
    fn playback_diagnostics_are_numeric_bounded_and_opt_in() {
        let packet = |sample: &str| {
            Change::decode(&alloc::format!(
                "[null,[],[],null,false,null,null,0,null,[],[],{sample}]"
            ))
        };
        let valid = packet("[0,1,2,3,4,5,6,7,8,9,10,65535]");
        #[cfg(feature = "web-timing")]
        assert_eq!(valid.unwrap().playback.unwrap()[11], 65535);
        #[cfg(not(feature = "web-timing"))]
        assert!(valid.is_err());
        for bad in [
            "null",
            "[0,0,0,0,0,0,0,0,0,0,0]",
            "[0,0,0,0,0,0,0,0,0,0,0,65536]",
            "[0,0,0,0,0,0,0,0,0,0,0,0,0]",
            r#"[0,0,0,0,0,0,0,0,0,0,0,"private"]"#,
        ] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn preserving_the_viewport_requires_an_explicit_nonzero_target() {
        let read = |s: &str| {
            Change::decode(&alloc::format!("[null,[],[],null,false,null,{s},0]"))
                .map(|change| change.focus)
        };
        assert_eq!(read("null").unwrap(), None);
        assert_eq!(read("0").unwrap(), Some((0, false)));
        assert_eq!(read("17").unwrap(), Some((17, false)));
        assert_eq!(read("[17,true]").unwrap(), Some((17, true)));
        for value in ["[0,true]", "[17,false]", "[17]", "[17,1]", "[-3,true]", "[1,true,0]"] {
            assert!(read(value).is_err(), "{value}");
        }
    }
    #[test]
    fn source_appends_cannot_escape_shape_sequence_or_track_limits() {
        let row = |s: &str| source_command(&serde_json::from_str(s).unwrap());
        assert!(matches!(
            row("[3,5,1,0,0,false,null,null]").unwrap().action,
            Action::Open
        ));
        assert!(
            matches!(row(r#"[3,5,2,1,1,true,1200,"AAH/"]"#).unwrap().action,Action::Append(1,data) if data==[0,1,255])
        );
        let opus = row(r#"[3,5,3,1,1,"webm-paired",null,"GkXfow=="]"#).unwrap();
        assert!(matches!(opus.tracks, Tracks::WebmSeparate));
        assert!(matches!(opus.action,Action::Append(1,bytes) if bytes==[26,69,223,163]));
        let webm = row(r#"[3,5,2,1,0,"webm",1200,"GkXfow=="]"#).unwrap();
        assert!(matches!(webm.tracks, Tracks::Webm));
        assert!(matches!(webm.action, Action::Append(0, bytes) if bytes == [26,69,223,163]));
        for invalid in [
            r#"[3,5,2,1,2,"webm-paired",1200,"GkXfow=="]"#,
            r#"[3,5,2,1,1,"webm",1200,"GkXfow=="]"#,
            r#"[3,5,1,0,0,"webm",null,null]"#,
            r#"[3,5,2,1,0,"other",1200,"GkXfow=="]"#,
            "[0,5,1,0,0,false,null,null]",
            "[1,0,1,0,0,false,null,null]",
            "[1,5,2,0,0,false,null,null]",
            "[1,5,1,2,0,false,null,null]",
            r#"[1,5,2,1,1,false,1200,"AAH/"]"#,
            r#"[1,5,2,1,0,false,null,"*"]"#,
            r#"[1,5,2,1,0,false,0,""]"#,
            "[1,5,2,3,0,false,null,-1]",
        ] {
            assert!(row(invalid).is_err(), "{invalid}");
        }
        let invalid = alloc::format!(r#"[1,5,2,1,0,false,null,"{}"]"#, "A".repeat(349528));
        assert!(row(&invalid).is_err());
    }
    #[test]
    fn camera_requests_have_a_limited_wire_format() {
        use crate::apps::browser::capture::Command;
        let decode = |event: &str| {
            Change::decode(&alloc::format!(
                "[null,[],[],null,false,null,null,0,[false,null,[],false,[],null,[],{event}]]"
            ))
            .map(|change| change.capture)
        };
        assert_eq!(decode("[1,1,0,0]").unwrap(), Some(Command::Start(1)));
        assert_eq!(
            decode("[1,2,33,7]").unwrap(),
            Some(Command::State {
                request: 1,
                enabled: true,
                video: 33,
                photo: 7,
            })
        );
        assert_eq!(decode("[1,4,0,0]").unwrap(), Some(Command::Stop(1)));
        for bad in [
            "null",
            "[0,1,0,0]",
            "[2147483648,1,0,0]",
            "[1,1,1,0]",
            "[2,4,0,1]",
            "[2,2,0,2147483648]",
            "[1,2,-1,0]",
            "[2,0,0,0]",
            "[1,1,0,0,1]",
            "[1,2,0]",
            "[1,2,true,0]",
        ] {
            assert!(decode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn anonymous_post_is_an_explicit_typed_request_only() {
        let decode = |tail: &str| {
            Change::decode(&alloc::format!(
                r#"[null,[],[[1,"https://static.example.net/data",{tail}]],null,false,null,null,0]"#
            ))
        };
        let change = decode(r#""text/plain","hello",true"#).unwrap();
        assert!(matches!(
            change.fetch.as_slice(),
            [super::Fetch::Request { body: Some(post), cors: true, range: None, .. }]
                if post.bytes() == b"hello"
        ));
        for bad in [
            r#""text/plain","x",0"#,
            r#""text/plain","x",false"#,
            r#""text/plain","x",null"#,
            r#""text/plain","x",true,true"#,
            r#""text/html","x",true"#,
            r#""bytes=1-",true,true"#,
            r#""text/plain",false,true"#,
            r#"[1],{},true"#,
        ] {
            assert!(decode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn binary_post_requires_a_bounded_byte_tuple_and_preserves_type_and_flags() {
        let decode = |tail: &str| {
            Change::decode(&alloc::format!(
                r#"[null,[],[[1,"https://static.example.net/data",{tail}]],null,false,null,null,0]"#
            ))
        };
        let bytes =
            decode(r#""application/x-protobuf",["AP+A"],true,[["client-id","sample"]]"#).unwrap();
        assert!(matches!(
            bytes.fetch.as_slice(),
            [super::Fetch::Request {
                body: Some(post), headers: Some(fields), cors: true, range: None, ..
            }] if post.declared_type() == Some("application/x-protobuf")
                && post.bytes() == [0, 255, 128] && fields.get("client-id") == Some("sample")
        ));
        for (input, expected) in [("", &[][..]), ("/w==", &[255][..]), ("AAA=", &[0, 0][..])] {
            let change = decode(&alloc::format!(r#"null,["{input}"]"#)).unwrap();
            assert!(matches!(
                change.fetch.as_slice(),
                [super::Fetch::Request { body: Some(post), cors: false, range: None, .. }]
                    if post.declared_type().is_none() && post.bytes() == expected
            ));
        }
        let max = "A".repeat(orbita_web::POST_LIMIT.div_ceil(3) * 4);
        assert!(decode(&alloc::format!(r#"null,["{max}"]"#)).is_ok());
        assert!(decode(&alloc::format!(r#"null,["{max}AAAA"]"#)).is_err());
        for bad in [
            r#"null,"AAAA""#,
            r#"null,[]"#,
            r#"null,["",""]"#,
            r#"null,[123]"#,
            r#"null,["AA"]"#,
            r#"null,["AB=="]"#,
            r#"null,["A A="]"#,
            r#"null,["!%%%"]"#,
            r#"0,[""]"#,
            r#""text/html",[""]"#,
            r#""application/protobuf;foo",[""]"#,
            r#""bytes=1-",[""]"#,
            r#"null,[""],false"#,
            r#"null,[""],true,true"#,
        ] {
            assert!(decode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn fetch_headers_are_bounded_and_rechecked_after_script_dispatch() {
        let decode = |tail: &str| {
            Change::decode(&alloc::format!(
                r#"[null,[],[[1,"https://static.example.net/data",{tail}]],null,false,null,null,0]"#
            ))
        };
        let get = decode(r#""bytes=1-",null,true,[["client-id","sample"]]"#).unwrap();
        assert!(matches!(
            get.fetch.as_slice(),
            [super::Fetch::Request {
                body: None, cors: true, range: Some(_), headers: Some(fields), ..
            }] if fields.get("client-id") == Some("sample")
        ));
        let post = decode(r#""text/plain","body",false,[["accept-language","it"]]"#).unwrap();
        assert!(matches!(
            post.fetch.as_slice(),
            [super::Fetch::Request {
                body: Some(_), cors: false, range: None, headers: Some(fields), ..
            }] if fields.get("accept-language") == Some("it")
        ));
        for bad in [
            r#"null,null,true,[]"#,
            r#"null,null,true,[["client-id",1]]"#,
            r#"null,null,true,[["client-id","ok",true]]"#,
            r#"null,null,true,[["client-id","one"],["client-id","two"]]"#,
            r#"null,null,true,[["Client-Id","sample"]]"#,
            r#"null,null,true,[["client-id","bad\r\nHost: x"]]"#,
            r#"null,null,true,[["origin","https://example.net"]]"#,
            r#"null,null,true,[["client-id","ok"],["cookie","x"]]"#,
            r#"null,true,true,[["client-id","ok"]]"#,
            r#"null,null,1,[["client-id","ok"]]"#,
            r#""text/plain","hello",true,[["authorization","x"]]"#,
            r#""text/plain","hello",true,[["authorization",""]]"#,
            r#"null,null,true,[["authorization",""]]"#,
            r#"null,null,true,[["proxy-authorization",""]]"#,
            r#""text/plain","hello",true,[["content-length","5"]]"#,
            r#""text/plain","hello",true,[["client-id","ok"]],true"#,
        ] {
            assert!(decode(bad).is_err(), "{bad}");
        }
    }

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

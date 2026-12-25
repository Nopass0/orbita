//! Native form encoding for explicit GET and POST submissions. Keep passwords out
//! of the address, history, logs and bookmark store even on HTTPS.
use super::super::resources::same_origin;
use super::{Forms, Status, Tree, ancestor, location};
use alloc::string::String;
use orbita_web::{POST_LIMIT, Post};
use zeroize::Zeroizing;

fn encode(out: &mut String, s: &str, limit: usize) -> Result<(), Status> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in s.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => {
                out.push(byte as char)
            }
            _ => {
                out.push('%');
                out.push(HEX[usize::from(byte >> 4)] as char);
                out.push(HEX[usize::from(byte & 15)] as char);
            }
        }
        if out.len() > limit {
            return Err(Status::TooLong);
        }
    }
    Ok(())
}

impl Forms {
    pub(super) fn destination(
        &self,
        t: &Tree,
        index: usize,
        submitter: u32,
        page: &str,
    ) -> Result<(String, Option<Post>), Status> {
        let form = &t.nodes[index];
        let button = t
            .index(submitter)
            .filter(|i| {
                *i > index
                    && *i < form.end
                    && t.nodes[*i].scope == form.scope
                    && ancestor(t, *i, "form") == Some(index)
            })
            .map(|i| &t.nodes[i]);
        let method = button
            .and_then(|n| n.attr("formmethod"))
            .unwrap_or_else(|| form.get("method"));
        let post = method.eq_ignore_ascii_case("post");
        if post {
            let kind = button
                .and_then(|b| b.attr("formenctype"))
                .unwrap_or_else(|| form.get("enctype"));
            if !kind.is_empty() && !kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
                return Err(Status::Unsupported);
            }
        } else if !method.is_empty() && !method.eq_ignore_ascii_case("get") {
            return Err(Status::Unsupported);
        }
        let action = button
            .and_then(|n| n.attr("formaction"))
            .unwrap_or_else(|| form.get("action"));
        let mut dest = same_origin(&t.base(page), if action.is_empty() { page } else { action })
            .ok_or(Status::Offline)?;
        if !post && let Some(i) = dest.find('?') {
            dest.truncate(i);
        }
        let check = !form.has("novalidate") && !button.is_some_and(|btn| btn.has("formnovalidate"));
        let mut details = Zeroizing::new(String::new());
        let limit = if post { POST_LIMIT } else { location::LIMIT };
        let secure = post && dest.starts_with("https://");
        for i in index + 1..form.end {
            let n = &t.nodes[i];
            if !matches!(n.tag.as_str(), "input" | "select" | "button" | "textarea")
                || n.scope != form.scope
                || ancestor(t, i, "form") != Some(index)
                || n.has("disabled")
                || ancestor(t, i, "fieldset").is_some_and(|j| t.nodes[j].has("disabled"))
            {
                continue;
            }
            let kind = n.get("type").to_ascii_lowercase();
            if (n.tag == "button"
                || matches!(kind.as_str(), "submit" | "reset" | "button" | "image"))
                && n.key != submitter
            {
                continue;
            }
            if kind == "file" {
                return Err(Status::Unsupported);
            }
            let value = Zeroizing::new(self.value(t, i));
            if kind == "password" && !value.is_empty() && !secure {
                return Err(Status::Password);
            }
            if matches!(kind.as_str(), "checkbox" | "radio") && !self.checked(n) {
                if check
                    && n.has("required")
                    && (kind == "checkbox"
                        || !(index + 1..form.end).any(|j| {
                            let other = &t.nodes[j];
                            other.get("type") == "radio"
                                && other.get("name") == n.get("name")
                                && self.checked(other)
                        }))
                {
                    return Err(Status::Required);
                }
                continue;
            }
            if check && kind != "hidden" {
                if n.has("required") && value.is_empty() {
                    return Err(Status::Required);
                }
                if !value.is_empty() {
                    if kind == "email"
                        && value.split_once('@').is_none_or(|(a, b)| {
                            a.is_empty()
                                || b.is_empty()
                                || b.contains('@')
                                || value.contains(char::is_whitespace)
                        })
                    {
                        return Err(Status::Invalid);
                    }
                    if kind == "number" {
                        let number = value
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .ok_or(Status::Invalid)?;
                        if n.get("min").parse::<f64>().is_ok_and(|m| number < m)
                            || n.get("max").parse::<f64>().is_ok_and(|m| number > m)
                        {
                            return Err(Status::Invalid);
                        }
                    }
                    if n.get("minlength")
                        .parse::<usize>()
                        .is_ok_and(|m| value.chars().count() < m)
                    {
                        return Err(Status::Invalid);
                    }
                }
            }
            let name = n.get("name");
            if name.is_empty() {
                continue;
            }
            if !details.is_empty() {
                details.push('&');
            }
            encode(&mut details, name, limit)?;
            details.push('=');
            encode(&mut details, &value, limit)?;
            if details.len() > limit {
                return Err(Status::TooLong);
            }
        }
        if post {
            let body = Post::new(
                "application/x-www-form-urlencoded",
                core::mem::take(&mut *details),
            )
            .ok_or(Status::TooLong)?;
            Ok((dest, Some(body)))
        } else {
            if !details.is_empty() {
                dest.push('?');
                dest.push_str(&details);
            }
            Ok((same_origin(page, &dest).ok_or(Status::TooLong)?, None))
        }
    }
}

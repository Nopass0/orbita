//! Native form encoding for explicit GET submissions. Keep passwords out
//! of the address, history, logs and bookmark store even on HTTPS.
use super::super::resources::same_origin;
use super::{Forms, Status, Tree, ancestor, location};
use alloc::string::String;

fn encode(out: &mut String, s: &str) -> Result<(), Status> {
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
        if out.len() > location::LIMIT {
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
    ) -> Result<String, Status> {
        let form = &t.nodes[index];
        let button = t
            .index(submitter)
            .filter(|i| *i > index && *i < form.end)
            .map(|i| &t.nodes[i]);
        let method = button
            .and_then(|n| n.attr("formmethod"))
            .unwrap_or_else(|| form.get("method"));
        if !method.is_empty() && !method.eq_ignore_ascii_case("get") {
            return Err(Status::Unsupported);
        }
        let action = button
            .and_then(|n| n.attr("formaction"))
            .unwrap_or_else(|| form.get("action"));
        let mut dest = same_origin(page, if action.is_empty() { page } else { action })
            .ok_or(Status::Offline)?;
        if let Some(i) = dest.find('?') {
            dest.truncate(i);
        }
        let check = !form.has("novalidate") && !button.is_some_and(|btn| btn.has("formnovalidate"));
        let mut delimiter = '?';
        for i in index + 1..form.end {
            let n = &t.nodes[i];
            if !matches!(n.tag.as_str(), "input" | "select" | "button" | "textarea")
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
            let value = self.value(t, i);
            if kind == "password" && !value.is_empty() {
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
            dest.push(delimiter);
            delimiter = '&';
            encode(&mut dest, name)?;
            dest.push('=');
            encode(&mut dest, &value)?;
        }
        same_origin(page, &dest).ok_or(Status::TooLong)
    }
}

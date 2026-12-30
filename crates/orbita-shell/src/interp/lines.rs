//! Combine physical input before identifying block headers. A continuation
//! inside double quotes removes the newline, a quoted literal keeps it.
use alloc::{string::String, vec::Vec};

pub(super) fn collect(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut quote = None;
    let mut pending = false;
    for part in text.lines() {
        let mut escape = false;
        for ch in part.chars() {
            if escape {
                escape = false;
            } else if ch == '\\' && quote != Some('\'') {
                escape = true;
            } else if let Some(delimiter) = quote {
                if ch == delimiter {
                    quote = None;
                }
            } else if matches!(ch, '\'' | '"') {
                quote = Some(ch);
            } else if ch == '#' && (line.is_empty() || line.ends_with(char::is_whitespace)) {
                break;
            }
            line.push(ch);
        }
        pending = escape;
        if escape {
            line.pop();
        } else if quote.is_some() {
            line.push('\n');
        } else {
            out.extend(super::script_lines(&line));
            line.clear();
        }
    }
    (quote.is_none() && !pending).then_some(out)
}

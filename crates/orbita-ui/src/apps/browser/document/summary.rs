//! Bound the copy retained for the overview. These strings belong only
//! to layout, never to the DOM, form fields or downloadable source.
use super::Document;

const LINES: usize = 6;
const LABEL_BYTES: usize = 192;

fn label(content: &str) -> Option<&str> {
    let text = content.trim();
    // One byte of lookahead distinguishes a CRLF straddling the cutoff.
    // Do not scan a whole preformatted paragraph for a distant newline.
    let line = text[..text.floor_char_boundary(LABEL_BYTES + 1)]
        .lines()
        .next()?;
    Some(&line[..line.floor_char_boundary(LABEL_BYTES)])
}

impl Document {
    /// Reuse the exact label in a parked document. A second trim could
    /// otherwise change the end of a truncated line or a preformatted run.
    pub(in crate::apps::browser) fn overview_lines(&self) -> impl Iterator<Item = (&str, bool)> {
        self.spans
            .iter()
            .filter_map(|span| {
                let line = if self.preview_only {
                    span.content.as_str()
                } else {
                    label(&span.content)?
                };
                Some((line, span.style.link.is_some()))
            })
            .take(LINES)
    }

    pub(super) fn compact_preview(&mut self) {
        let mut count = 0;
        self.spans.retain_mut(|span| {
            if count == LINES {
                return false;
            }
            let Some(line) = label(&span.content) else {
                return false;
            };
            if line.len() != span.content.len() {
                span.content = line.into();
            } else {
                span.content.shrink_to_fit();
            }
            count += 1;
            true
        });
        self.spans.shrink_to_fit();
        self.preview_only = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::Span;
    use super::*;
    use alloc::{format, string::String, vec::Vec};

    fn span(content: String, link: Option<usize>) -> Span {
        let mut span = Span {
            content,
            style: Default::default(),
            break_before: None,
        };
        span.style.link = link;
        span
    }

    #[test]
    fn bounded_line_is_identical_to_the_full_scan_around_every_utf8_and_crlf_cut() {
        for prefix in 184..=198 {
            for edge in ["\r\n", "\r", "\n", "🌍", "雪", "ß", "   ", "\u{2003}"] {
                let text = format!("\t{}{}tail\r\nend  ", "x".repeat(prefix), edge);
                let full = text.trim().lines().next().unwrap();
                assert_eq!(label(&text), Some(&full[..full.floor_char_boundary(192)]));
            }
        }
        assert_eq!(label(" \r\n\t "), None);
    }

    #[test]
    fn cold_labels_keep_unicode_line_endings_and_link_indicators() {
        let mut doc = Document::default();
        doc.spans.push(span("   \n\t".into(), None));
        doc.spans.push(span("  Вход   \r\nDetails".into(), Some(1)));
        doc.spans.push(span(format!("{}🌍", "a".repeat(191)), None));
        doc.spans
            .push(span(format!("{}  next", "β".repeat(95)), None));
        for i in 0..5 {
            doc.spans.push(span(format!("строка {i}"), None));
        }
        let labels = |doc: &Document| {
            doc.overview_lines()
                .map(|(s, link)| (String::from(s), link))
                .collect::<Vec<_>>()
        };
        let before = labels(&doc);
        assert_eq!(before.len(), 6);
        assert_eq!(before[0], ("Вход   ".into(), true));
        assert_eq!(before[1].0.len(), 191);
        assert_eq!(before[2].0.len(), 192);
        doc.compact_preview();
        assert_eq!(labels(&doc), before);
        assert_eq!(doc.spans.len(), 6);
    }

    #[test]
    fn cold_labels_release_oversized_and_partially_empty_allocations() {
        let mut doc = Document::default();
        let mut small = String::with_capacity(128 * 1024);
        small.push_str("OK");
        doc.spans.push(span(small, None));
        for _ in 1..6 {
            doc.spans.push(span("page".repeat(32 * 1024), None));
        }
        let bytes = |doc: &Document| {
            doc.spans
                .iter()
                .map(|s| s.content.capacity())
                .sum::<usize>()
        };
        let before = bytes(&doc);
        doc.compact_preview();
        let after = bytes(&doc);
        assert_eq!(before, 6 * 128 * 1024);
        assert_eq!(after, 2 + 5 * LABEL_BYTES);
        assert_eq!(doc.overview_lines().next(), Some(("OK", false)));
    }
}

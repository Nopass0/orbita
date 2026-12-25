//! Guest fixture for Unicode grapheme boundaries and terminal column budgets.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Borrow a prefix of whole graphemes against a per-grapheme column budget.
///
/// `source` is the UTF-8 input; `columns` is the available non-CJK width.
/// Tabs, ANSI escapes, font shaping and line breaks are outside this fixture.
fn prefix_at_columns(source: &str, mut columns: usize) -> &str {
    for (offset, piece) in source.grapheme_indices(true) {
        let width = piece.width();
        if width > columns {
            return &source[..offset];
        }
        columns -= width;
    }
    source
}

/// Check exact UTF-8 offsets, non-CJK display widths and safe truncation.
///
/// Returns nothing; any mismatch aborts the test before its serial milestone.
pub fn verify() {
    let source = "Яe\u{301}界👩\u{200d}💻🇰🇿!".to_owned();
    let boundary: Vec<_> = source.grapheme_indices(true).collect();
    assert_eq!(
        boundary,
        [
            (0, "Я"), (2, "e\u{301}"), (5, "界"),
            (8, "👩\u{200d}💻"), (19, "🇰🇿"), (27, "!"),
        ],
    );
    assert_eq!(source.len(), 28);
    assert_eq!(source.width(), 9);
    assert_eq!(prefix_at_columns(&source, 0), "");
    assert_eq!(prefix_at_columns(&source, 1), "Я");
    assert_eq!(prefix_at_columns(&source, 2), "Яe\u{301}");
    assert_eq!(prefix_at_columns(&source, 3), "Яe\u{301}");
    assert_eq!(prefix_at_columns(&source, 4), "Яe\u{301}界");
    assert_eq!(prefix_at_columns(&source, 5), "Яe\u{301}界");
    assert_eq!(prefix_at_columns(&source, 6), "Яe\u{301}界👩\u{200d}💻");
    assert_eq!(prefix_at_columns(&source, 7), prefix_at_columns(&source, 6));
    assert_eq!(prefix_at_columns(&source, 8), "Яe\u{301}界👩\u{200d}💻🇰🇿");
    assert_eq!(prefix_at_columns(&source, 9), source.as_str());
    assert_eq!(prefix_at_columns(&source, usize::MAX), source.as_str());
    assert_eq!(prefix_at_columns("", 80), "");
    assert_eq!(prefix_at_columns("\u{301}x", 0), "\u{301}");
    println!("upstream std: Unicode grapheme offsets and terminal column clipping passed");
}

#[cfg(test)]
mod tests {
    /// Same Unicode cases as the QEMU fixture, with the host sysroot.
    #[test]
    fn unicode_text_cases() {
        super::verify();
    }
}

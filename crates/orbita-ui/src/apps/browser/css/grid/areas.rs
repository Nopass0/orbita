//! The area map is small and transactional. Invalid rows do not replace
//! an earlier, valid declaration in the cascade.
use super::TRACKS;
use alloc::{collections::BTreeMap, string::String};
use taffy::style::{GridTemplateArea, GridTemplateAreas};

const NAME_BYTES: usize = 64;

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

pub(super) fn ident(s: &str) -> Option<String> {
    if s.len() > NAME_BYTES
        || s.is_empty()
        || !s.chars().all(name_char)
        || matches!(
            s,
            "auto"
                | "span"
                | "initial"
                | "inherit"
                | "unset"
                | "revert"
                | "revert-layer"
                | "default"
                | "-"
        )
        || s.strip_prefix('-')
            .unwrap_or(s)
            .as_bytes()
            .first()?
            .is_ascii_digit()
    {
        return None;
    }
    Some(s.into())
}

#[derive(Default)]
struct Extent {
    top: u16,
    bottom: u16,
    left: u16,
    right: u16,
    cells: u16,
}

impl Extent {
    // Grid line numbers start at one. Every token covers exactly one
    // cell, so comparing the occupied cell count to the enclosing area
    // also catches gaps, separated runs and non-rectangular regions.
    fn add(&mut self, row: u16, column: u16) {
        if self.cells == 0 {
            self.top = row;
            self.left = column;
        }
        self.bottom = row + 1;
        self.left = self.left.min(column);
        self.right = self.right.max(column + 1);
        self.cells += 1;
    }

    fn region(self, name: &str) -> Option<GridTemplateArea<String>> {
        if self.cells != (self.bottom - self.top) * (self.right - self.left) {
            return None;
        }
        Some(GridTemplateArea {
            name: name.into(),
            row_start: self.top,
            row_end: self.bottom,
            column_start: self.left,
            column_end: self.right,
        })
    }
}

pub(super) fn parse(mut raw: &str) -> Option<GridTemplateAreas<String>> {
    let mut names: BTreeMap<&str, Extent> = BTreeMap::new();
    let mut row_count = 0;
    let mut column_count = 0;
    while !raw.is_empty() {
        let quote @ ('\'' | '"') = raw.chars().next()? else {
            return None;
        };
        let (mut row, rest) = raw[1..].split_once(quote)?;
        if row_count == TRACKS as u16 || row.contains(['\n', '\r', '\x0c']) {
            return None;
        }
        row_count += 1;
        let mut columns = 0;
        row = row.trim_ascii();
        while !row.is_empty() {
            if columns == TRACKS as u16 {
                return None;
            }
            columns += 1;
            if row.starts_with('.') {
                // A sequence of dots denotes a single anonymous cell.
                row = row.trim_start_matches('.');
            } else {
                let end = row.find(|c| !name_char(c)).unwrap_or(row.len());
                if end == 0 || end > NAME_BYTES {
                    return None;
                }
                names
                    .entry(&row[..end])
                    .or_default()
                    .add(row_count, columns);
                if names.len() > TRACKS {
                    return None;
                }
                row = &row[end..];
            }
            row = row.trim_ascii_start();
        }
        if columns == 0 || row_count != 1 && column_count != columns {
            return None;
        }
        column_count = columns;
        raw = rest.trim_ascii_start();
    }
    if row_count == 0 {
        return None;
    }
    Some(GridTemplateAreas {
        areas: names
            .into_iter()
            .map(|(name, bounds)| bounds.region(name))
            .collect::<Option<_>>()?,
        row_count,
        column_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_case_sensitive_and_dots_can_touch_other_tokens() {
        let grid = parse(r#""A ...a"'. ...a'"#).unwrap();
        assert_eq!(
            (grid.row_count, grid.column_count, grid.areas.len()),
            (2, 3, 2)
        );
        let right = grid.areas.iter().find(|cell| cell.name == "a").unwrap();
        assert_eq!((right.row_start, right.row_end), (1, 3));
        assert_eq!((right.column_start, right.column_end), (3, 4));
        let grid = parse(r#""шапка шапка" "меню текст""#).unwrap();
        let top = grid.areas.iter().find(|cell| cell.name == "шапка").unwrap();
        assert_eq!((top.column_start, top.column_end), (1, 3));
    }

    #[test]
    fn malformed_or_unbounded_regions_are_rejected() {
        for invalid in [
            "",
            "news",
            "'x",
            "''",
            "'a a' 'a b'",
            "'a a' 'a'",
            "'a . a'",
            "'x\ny'",
            "'x !'",
        ] {
            assert!(parse(invalid).is_none(), "{invalid}");
        }
        assert!(parse(&"'x'".repeat(TRACKS + 1)).is_none());
        assert!(parse(&alloc::format!("'{}'", "x ".repeat(TRACKS + 1))).is_none());
        assert!(parse(&alloc::format!("'{}'", "x".repeat(NAME_BYTES + 1))).is_none());
        let max = alloc::format!("'{}'", "x ".repeat(TRACKS)).repeat(TRACKS);
        assert_eq!(parse(&max).unwrap().areas[0].row_end, TRACKS as u16 + 1);
    }
}

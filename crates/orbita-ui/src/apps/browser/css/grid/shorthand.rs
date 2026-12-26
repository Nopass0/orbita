//! Expand grid and grid-template as a single declaration. Keep the old
//! computed values if any part of the shorthand is malformed.
use super::{TRACKS, Units, areas, boundary, template, terms, track, words};
use alloc::string::String;
use taffy::prelude::{GridAutoFlow, Style};

fn area_rows(out: &mut Style, rows: &str, u: Units) -> Option<()> {
    let mut regions = String::new();
    let mut sizes = String::new();
    let mut terms = terms(rows).peekable();
    let mut lines = 0;
    while let Some(term) = terms.next() {
        if term.starts_with('[') {
            sizes.push_str(term);
            sizes.push(' ');
            continue;
        }
        if !term.starts_with(['\'', '"']) || lines == TRACKS {
            return None;
        }
        regions.push_str(term);
        lines += 1;
        let size = terms
            .next_if(|s| !s.starts_with(['\'', '"', '[']))
            .unwrap_or("auto");
        // A quoted row is one track, never repeat().
        track(size, u)?;
        sizes.push_str(size);
        sizes.push(' ');
    }
    out.grid_template_areas = Some(areas::parse(&regions)?);
    template(out, false, &sizes, u)
}

fn implicit(out: &mut Style, columns: bool, raw: &str, u: Units) -> Option<bool> {
    let mut terms = words(raw).peekable();
    let mut dense = terms.next_if_eq(&"dense").is_some();
    if terms.next() != Some("auto-flow") {
        return Some(false);
    }
    if !dense {
        dense = terms.next_if_eq(&"dense").is_some();
    }
    out.grid_auto_flow = match (columns, dense) {
        (true, true) => GridAutoFlow::ColumnDense,
        (true, false) => GridAutoFlow::Column,
        (false, true) => GridAutoFlow::RowDense,
        (false, false) => GridAutoFlow::Row,
    };
    let target = if columns {
        &mut out.grid_auto_columns
    } else {
        &mut out.grid_auto_rows
    };
    for term in terms {
        if target.len() == TRACKS {
            return None;
        }
        target.push(track(term, u)?);
    }
    Some(true)
}

pub(super) fn apply(style: &mut Style, grid: bool, raw: &str, u: Units) -> Option<()> {
    let mut next = Style::default();
    if raw != "none" {
        let slash = boundary(raw, |c| c == b'/');
        let rows = raw[..slash].trim();
        let columns = raw.get(slash + 1..).map(str::trim);
        if rows.contains(['\'', '"']) {
            area_rows(&mut next, rows, u)?;
            if let Some(columns) = columns {
                if columns.contains("repeat(") {
                    return None;
                }
                template(&mut next, true, columns, u)?;
            }
        } else {
            let columns = columns?;
            let auto_rows = grid && implicit(&mut next, false, rows, u)?;
            let auto_columns = grid && implicit(&mut next, true, columns, u)?;
            if auto_rows && auto_columns {
                return None;
            }
            if !auto_rows {
                template(&mut next, false, rows, u)?;
            }
            if !auto_columns {
                template(&mut next, true, columns, u)?;
            }
        }
    }
    style.grid_template_columns = next.grid_template_columns;
    style.grid_template_rows = next.grid_template_rows;
    style.grid_template_areas = next.grid_template_areas;
    style.grid_template_column_names = next.grid_template_column_names;
    style.grid_template_row_names = next.grid_template_row_names;
    if grid {
        style.grid_auto_flow = next.grid_auto_flow;
        style.grid_auto_columns = next.grid_auto_columns;
        style.grid_auto_rows = next.grid_auto_rows;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use taffy::prelude::length;

    #[test]
    fn template_preserves_implicit_tracks_while_grid_clears_them() {
        let mut style = Style::default();
        let u = Units {
            em: 16.,
            root: 16.,
            view: Default::default(),
        };
        apply(&mut style, true, "30px 45px / dense auto-flow 5em 1fr", u).unwrap();
        assert_eq!(style.grid_auto_flow, GridAutoFlow::ColumnDense);
        assert_eq!(style.grid_auto_columns.len(), 2);
        assert_eq!(style.grid_auto_columns[0], length(80.));
        apply(&mut style, false, "[a]'hero'24px[b]'body'[c]/1fr", u).unwrap();
        assert_eq!(style.grid_template_rows.len(), 2);
        assert_eq!(style.grid_template_row_names[1], ["b"]);
        assert_eq!(style.grid_template_areas.as_ref().unwrap().row_count, 2);
        assert_eq!(style.grid_auto_flow, GridAutoFlow::ColumnDense);
        assert_eq!(style.grid_auto_columns.len(), 2);
        let original = style.clone();
        for bad in [
            "auto-flow / auto-flow",
            "'a a' 'a b' / 1fr 1fr",
            "'a' /",
            "1fr / 1fr / 1fr",
            "1fr",
            "auto / repeat(9001,1px)",
            "'a' repeat(2,1fr)",
        ] {
            assert!(apply(&mut style, true, bad, u).is_none(), "{bad}");
            assert_eq!(style, original);
        }
        apply(&mut style, true, "none", u).unwrap();
        assert_eq!(style, Style::default());
    }
}

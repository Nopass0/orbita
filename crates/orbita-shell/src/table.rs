//! Bounded monospace alignment for terminal columns. One scalar equals one
//! column, as in the Orbita renderer. This handles delimited text, not CSV
//! quoting or terminal escape sequences.
use alloc::{string::String, vec::Vec};

const MAX_ROWS: usize = 512;
const MAX_FIELDS: usize = 12;
const MAX_INPUT: usize = 128 * 1024;
const MAX_OUTPUT: usize = 256 * 1024;

/// Format separated rows without losing text. `None` chooses TSV or runs
/// of two or more ASCII spaces. An explicit separator preserves empty cells.
/// The first row is used as column names. Numeric values align right.
pub fn align<'a>(
    rows: impl IntoIterator<Item = &'a str>,
    separator: Option<char>,
) -> Result<Vec<String>, &'static str> {
    const LARGE: &str = "table: input exceeds 512 rows, 12 columns or 128 KiB";
    const SHAPE: &str = "table: expected two or more columns with a consistent delimiter";
    if separator.is_some_and(|s| s != '\t' && s.is_control()) {
        return Err("table: invalid separator");
    }
    let mut lines = Vec::new();
    let mut bytes = 0;
    let mut widths = [0usize; MAX_FIELDS];
    let mut numbers = [true; MAX_FIELDS];
    let mut fields = 0;
    let mut delimiter = separator;
    for row in rows {
        if lines.len() >= MAX_ROWS || row.len() > MAX_INPUT - bytes {
            return Err(LARGE);
        }
        bytes += row.len();
        if lines.is_empty() && delimiter.is_none() && row.contains('\t') {
            delimiter = Some('\t')
        }
        let cells: Vec<_> = if let Some(sep) = delimiter {
            row.split(sep).take(MAX_FIELDS + 1).collect()
        } else {
            row.split("  ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(MAX_FIELDS + 1)
                .collect()
        };
        if cells.len() > MAX_FIELDS {
            return Err(LARGE);
        }
        if cells.len() < 2 || fields != 0 && cells.len() != fields {
            return Err(SHAPE);
        }
        fields = cells.len();
        for (i, cell) in cells.iter().enumerate() {
            if cell.chars().any(char::is_control) {
                return Err("table: invalid control character");
            }
            widths[i] = widths[i].max(cell.chars().count());
            if !lines.is_empty() && !cell.is_empty() {
                numbers[i] &= cell.bytes().any(|c| c.is_ascii_digit())
                    && cell
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'%' | b','));
            }
        }
        lines.push(cells);
    }
    if lines.is_empty() {
        return Err(SHAPE);
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut remaining = MAX_OUTPUT;
    for cells in lines {
        let mut line = String::new();
        for (i, cell) in cells.into_iter().enumerate() {
            let pad = widths[i] - cell.chars().count();
            let gap = if i == 0 { 0 } else { 2 };
            let right = numbers[i] && i != 0;
            let add = gap + cell.len() + if right || i + 1 < fields { pad } else { 0 };
            remaining = remaining
                .checked_sub(add)
                .ok_or("table: result exceeds 256 KiB")?;
            line.extend(core::iter::repeat_n(' ', gap + if right { pad } else { 0 }));
            line.push_str(cell);
            if !right && i + 1 < fields {
                line.extend(core::iter::repeat_n(' ', pad));
            }
        }
        remaining = remaining
            .checked_sub(1)
            .ok_or("table: result exceeds 256 KiB")?;
        out.push(line);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unicode_and_empty_cells() {
        assert_eq!(
            align(["Имя\tГод", "Ель\t10", "Маяк\t1234"], None).unwrap(),
            ["Имя    Год", "Ель     10", "Маяк  1234"]
        );
        assert_eq!(
            align(["a,b,c", "x,,r"], Some(',')).unwrap(),
            ["a  b  c", "x     r"]
        );
        assert_eq!(
            align(["X  Y", "A  Синий лёд"], None).unwrap()[1],
            "A  Синий лёд"
        );
    }
    #[test]
    fn malformed_and_large_tables_are_rejected_before_padding() {
        assert!(align(["a,b", "c"], Some(',')).is_err());
        assert!(align(["a\tb", "\0\tc"], None).is_err());
        assert!(align(["a\tb"; MAX_ROWS + 1], None).is_err());
        let wide = "a\t".repeat(MAX_FIELDS);
        assert!(align([wide.as_str()], None).is_err());
        let big = alloc::format!("a\t{}\tb", "é".repeat(MAX_INPUT / 3));
        assert!(
            align(
                core::iter::once(big.as_str()).chain(core::iter::repeat_n("a\tü\tb", 10)),
                None
            )
            .is_err()
        );
    }
}

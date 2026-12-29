//! Text exchange. CSV contains values only, never executable expressions.
use super::*;

impl Sheet {
    /// Import a UTF-8 comma- or semicolon-separated table with quoted newlines.
    /// Formula-like input is a literal. Well-formed finite numbers stay numeric.
    pub fn from_csv(name: &str, text: &str, separator: char) -> Result<Self> {
        if !matches!(separator, ',' | ';' | '\t') {
            return Err(Error::Format);
        }
        if text.len() > MAX_TEXT {
            return Err(Error::Limit);
        }
        let mut sheet = Self::new(name);
        let mut data = text.trim_start_matches('\u{feff}').chars().peekable();
        let (mut row, mut column) = (1u32, 1u16);
        loop {
            let at = Address::new(row, column).ok_or(Error::Limit)?;
            let mut field = String::new();
            if data.peek() == Some(&'"') {
                data.next();
                loop {
                    let c = data.next().ok_or(Error::Format)?;
                    if c != '"' {
                        field.push(c);
                    } else if data.peek() == Some(&'"') {
                        data.next();
                        field.push('"');
                    } else {
                        break;
                    }
                }
            } else {
                while let Some(&c) = data.peek() {
                    if c == separator || matches!(c, '\n' | '\r') {
                        break;
                    }
                    if c == '"' {
                        return Err(Error::Format);
                    }
                    field.push(c);
                    data.next();
                }
            }
            if !field.is_empty() {
                let cell = match Cell::typed(&field) {
                    n @ Cell::Number(_) => n,
                    _ => Cell::Text(field),
                };
                cell.bytes()?;
                if sheet.cells.len() >= MAX_CELLS {
                    return Err(Error::Limit);
                }
                sheet.cells.insert(at, cell);
            }
            match data.next() {
                None => break,
                Some(c) if c == separator => column += 1,
                Some(c @ ('\n' | '\r')) => {
                    if c == '\r' && data.peek() == Some(&'\n') {
                        data.next();
                    }
                    row += 1;
                    column = 1;
                }
                _ => return Err(Error::Format),
            }
        }
        Ok(sheet)
    }

    /// Export displayed values, quoting fields as needed. Formula-like text
    /// is prefixed with an apostrophe to keep it inert in spreadsheet readers.
    pub fn csv(&self) -> Result<String> {
        let row = self.cells.keys().map(|a| a.row).max().unwrap_or(0);
        let column = self.cells.keys().map(|a| a.column).max().unwrap_or(0);
        if row.saturating_mul(u32::from(column)) > 32_768 {
            return Err(Error::Limit);
        }
        if row == 0 {
            return Ok(String::new());
        }
        let start = Address { row: 1, column: 1 };
        let range = CellRange::new(start, Address { row, column }).ok_or(Error::Format)?;
        self.delimited(range, ',', MAX_TEXT * 3)
    }

    /// Copy displayed values from a rectangular selection as tab-separated
    /// text with quoted fields. Formula-like text is made inert as in CSV.
    /// Reject the whole selection if it exceeds the byte budget or MAX_TEXT.
    pub fn tsv(&self, range: CellRange, byte_limit: usize) -> Result<String> {
        self.delimited(range, '\t', byte_limit.min(MAX_TEXT))
    }

    fn delimited(&self, range: CellRange, separator: char, limit: usize) -> Result<String> {
        // Even an empty rectangle needs a separator between positions.
        if range.area() - 1 > limit as u64 {
            return Err(Error::Limit);
        }
        let mut output = String::new();
        let mut view = self.calculate();
        for r in range.first().row..=range.last().row {
            for c in range.first().column..=range.last().column {
                if c > range.first().column {
                    output.push(separator);
                }
                let value = view.value(Address { row: r, column: c });
                if separator == '\t' && matches!(value, Value::Error(CalcError::Limit)) {
                    return Err(Error::Limit);
                }
                let mut field = value.to_string();
                if matches!(value, Value::Text(_) | Value::EscapedText(_))
                    && (field.starts_with(['\t', '\r', '\n'])
                        || field.trim_start().starts_with(['=', '+', '-', '@']))
                {
                    field.insert(0, '\'');
                }
                if field.contains(separator) || field.contains(['"', '\r', '\n']) {
                    output.push('"');
                    output.push_str(&field.replace('"', "\"\""));
                    output.push('"');
                } else {
                    output.push_str(&field);
                }
                if output.len() > limit {
                    return Err(Error::Limit);
                }
            }
            if separator == ',' || r != range.last().row {
                output.push_str("\r\n");
                if output.len() > limit {
                    return Err(Error::Limit);
                }
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_values_quote_tabs_newlines_and_untrusted_formulas() {
        let a = |name| Address::parse(name).unwrap();
        let mut s = Sheet::new("One");
        s.edit(a("A1"), "outside").unwrap();
        s.edit(a("B2"), "6").unwrap();
        s.edit(a("C2"), "=B2*7").unwrap();
        s.edit(a("D2"), "'=9+2").unwrap();
        s.edit(a("B3"), "A\tB\n\"Ж\"").unwrap();
        s.edit(a("C3"), r#"=IF(TRUE," +2","0")"#).unwrap();
        let r = CellRange::new(a("D3"), a("B2")).unwrap();
        let expected = "6\t42\t'=9+2\r\n\"A\tB\n\"\"Ж\"\"\"\t' +2\t";
        assert_eq!(s.tsv(r, expected.len()).unwrap(), expected);
        assert_eq!(s.tsv(r, expected.len() - 1), Err(Error::Limit));
        let s = Sheet::from_csv("Two", expected, '\t').unwrap();
        assert_eq!(s.cells[&a("A2")], Cell::Text("A\tB\n\"Ж\"".into()));
        assert_eq!(s.cells[&a("B1")], Cell::Number(42.));
        assert!(!s.cells.values().any(|c| matches!(c, Cell::Formula(_))));
        let all = CellRange::new(a("A1"), a("XFD1048576")).unwrap();
        assert_eq!(s.tsv(all, usize::MAX), Err(Error::Limit));
    }

    #[test]
    fn formula_results_remain_inert_even_with_escaped_quotes() {
        let mut s = Sheet::new("One");
        s.edit(
            Address::parse("A1").unwrap(),
            r#"=IF(TRUE,"=Север, ""утро""","нет")"#,
        )
        .unwrap();
        s.edit(Address::parse("B1").unwrap(), r#"=IF(0,1," @имя")"#)
            .unwrap();
        s.edit(Address::parse("C1").unwrap(), "=IF(TRUE,-1,0)")
            .unwrap();
        assert_eq!(s.csv().unwrap(), "\"'=Север, \"\"утро\"\"\",' @имя,-1\r\n");
    }

    #[test]
    fn quoted_newlines_external_strings_and_calculated_values() {
        let mut s = Sheet::from_csv(
            "Sheet",
            "Текст;12;=A1\r\n\"два\nслова\";\"a, \"\"b\"\"\"",
            ';',
        )
        .unwrap();
        s.edit(Address::parse("C2").unwrap(), "=B1*2").unwrap();
        assert_eq!(
            s.csv().unwrap(),
            "Текст,12,'=A1\r\n\"два\nслова\",\"a, \"\"b\"\"\",24\r\n"
        );
        assert!(Sheet::from_csv("S", "\"unfinished", ',').is_err());
    }
}

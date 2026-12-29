//! Transitional SpreadsheetML with both shared strings and inline text.
mod shared;

use super::*;
use crate::{
    Kind,
    package::{Input, Output, PART_BYTES},
    xml::{REL, child, esc, parse},
};
use roxmltree::Node;
use std::fmt::Write as _;

const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn literal(n: Node<'_, '_>) -> Result<String> {
    let mut text = String::new();
    for child in n.children() {
        if child.has_tag_name((S, "t")) {
            text.push_str(child.text().unwrap_or_default());
        }
        if child.has_tag_name((S, "r")) {
            for t in child.children().filter(|t| t.has_tag_name((S, "t"))) {
                text.push_str(t.text().unwrap_or_default());
            }
        }
        if text.len() > 8192 {
            return Err(Error::Limit);
        }
    }
    Ok(text)
}

fn strings(input: &Input<'_>, path: &str) -> Result<Vec<String>> {
    let raw = input.text(path)?;
    let document = parse(&raw)?;
    let root = document.root_element();
    if !root.has_tag_name((S, "sst")) {
        return Err(Error::Format);
    }
    let mut shared = vec![];
    let mut bytes = 0;
    for item in root.children().filter(|n| n.has_tag_name((S, "si"))) {
        let value = literal(item)?;
        bytes += value.len();
        if shared.len() >= MAX_CELLS || bytes > MAX_TEXT {
            return Err(Error::Limit);
        }
        shared.push(value);
    }
    Ok(shared)
}

fn cell<'a>(
    node: Node<'a, '_>,
    shared: &[String],
    at: Address,
    groups: &mut shared::Groups<'a>,
) -> Result<Option<Cell>> {
    let mut formulas = node.children().filter(|n| n.has_tag_name((S, "f")));
    if let Some(f) = formulas.next() {
        if formulas.next().is_some() || f.children().any(|n| !n.is_text()) {
            return Err(Error::Format);
        }
        let text = match f.attribute("t") {
            None | Some("normal") => {
                let text = f.text().ok_or(Error::Format)?;
                if !formula::permitted(text) {
                    return Err(Error::Unsupported);
                }
                text.to_owned()
            }
            Some("shared") => groups.expand(f, at)?,
            _ => return Err(Error::Unsupported),
        };
        return Ok(Some(Cell::Formula(text)));
    }
    if node.attribute("t") == Some("inlineStr") {
        return Ok(Some(Cell::Text(literal(
            child(node, S, "is").ok_or(Error::Format)?,
        )?)));
    }
    let Some(value) = child(node, S, "v").and_then(|v| v.text()) else {
        return Ok(None);
    };
    let data = match node.attribute("t").unwrap_or("n") {
        "s" => {
            let index: usize = value.trim().parse().map_err(|_| Error::Format)?;
            Cell::Text(shared.get(index).ok_or(Error::Format)?.clone())
        }
        "n" => Cell::Number(value.trim().parse().map_err(|_| Error::Format)?),
        "b" => Cell::Bool(match value {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => return Err(Error::Format),
        }),
        "str" | "d" | "e" => Cell::Text(value.into()),
        _ => return Err(Error::Unsupported),
    };
    Ok(Some(data))
}

#[derive(Default)]
struct Usage {
    cells: usize,
    bytes: usize,
}

impl Sheet {
    fn read(
        input: &Input<'_>,
        path: &str,
        name: &str,
        shared: &[String],
        usage: &mut Usage,
    ) -> Result<Self> {
        let data = input.text(path)?;
        let doc = parse(&data)?;
        let root = doc.root_element();
        if !root.has_tag_name((S, "worksheet")) {
            return Err(Error::Format);
        }
        let grid = child(root, S, "sheetData").ok_or(Error::Format)?;
        let mut sheet = Self::new(name);
        let mut groups = shared::Groups::default();
        let mut last_row = 0u32;
        for row in grid.children().filter(|n| n.has_tag_name((S, "row"))) {
            let r = match row.attribute("r") {
                Some(index) => index.parse().map_err(|_| Error::Format)?,
                None => last_row + 1,
            };
            if r <= last_row || r > 1_048_576 {
                return Err(Error::Format);
            }
            last_row = r;
            let mut last_column = 0;
            for c in row.children().filter(|n| n.has_tag_name((S, "c"))) {
                let at = match c.attribute("r") {
                    Some(address) => Address::parse(address),
                    None => Address::new(r, last_column + 1),
                }
                .ok_or(Error::Format)?;
                if at.row != r || at.column <= last_column {
                    return Err(Error::Format);
                }
                last_column = at.column;
                if let Some(value) = cell(c, shared, at, &mut groups)? {
                    usage.cells += 1;
                    usage.bytes += value.bytes()?;
                    if usage.cells > MAX_CELLS || usage.bytes > MAX_TEXT {
                        return Err(Error::Limit);
                    }
                    sheet.cells.insert(at, value);
                }
            }
        }
        Ok(sheet)
    }

    fn xml(&self) -> Result<String> {
        let mut data = format!(
            r#"<worksheet xmlns="{S}"><sheetFormatPr defaultColWidth="16" defaultRowHeight="18"/><sheetData>"#
        );
        let mut row = 0;
        let mut calc = self.calculate();
        for (addr, src) in &self.cells {
            if addr.row != row {
                if row != 0 {
                    data.push_str("</row>");
                }
                row = addr.row;
                write!(data, r#"<row r="{row}">"#).unwrap();
            }
            write!(data, r#"<c r="{addr}""#).unwrap();
            match src {
                Cell::Text(text) => write!(
                    data,
                    r#" t="inlineStr"><is><t xml:space="preserve">{}</t></is>"#,
                    esc(text)?
                )
                .unwrap(),
                Cell::Number(n) => write!(data, "><v>{n}</v>").unwrap(),
                Cell::Bool(b) => write!(data, r#" t="b"><v>{}</v>"#, u8::from(*b)).unwrap(),
                Cell::Formula(source) => {
                    let f = esc(source)?;
                    match calc.value(*addr) {
                        Value::Number(n) => write!(data, "><f>{f}</f><v>{n}</v>").unwrap(),
                        Value::Bool(b) => {
                            write!(data, r#" t="b"><f>{f}</f><v>{}</v>"#, u8::from(b)).unwrap();
                        }
                        v @ (Value::Text(_) | Value::EscapedText(_)) => {
                            let text = v.as_text().ok_or(Error::Format)?;
                            write!(data, r#" t="str"><f>{f}</f><v>{}</v>"#, esc(&text)?).unwrap();
                        }
                        Value::Error(e) => {
                            let message = match e {
                                CalcError::Cycle | CalcError::Limit => "#VALUE!",
                                _ => e.label(),
                            };
                            write!(data, r#" t="e"><f>{f}</f><v>{message}</v>"#).unwrap();
                        }
                        Value::Blank => return Err(Error::Format),
                    }
                }
            }
            data.push_str("</c>");
            // Many formulas can point to the same long text. Stop before
            // building a huge XML string that Output::part would reject.
            if data.len() > PART_BYTES {
                return Err(Error::Limit);
            }
        }
        if row != 0 {
            data.push_str("</row>");
        }
        data.push_str("</sheetData></worksheet>");
        Ok(data)
    }
}

impl Workbook {
    pub(crate) fn read(input: &Input<'_>, main: &str) -> Result<Self> {
        let links = input.links(main)?;
        let shared = if let Some(path) = links.single("sharedStrings")? {
            strings(input, path)?
        } else {
            Vec::new()
        };
        let data = input.text(main)?;
        let doc = parse(&data)?;
        let root = doc.root_element();
        if !root.has_tag_name((S, "workbook")) {
            return Err(Error::Format);
        }
        let tabs = child(root, S, "sheets").ok_or(Error::Format)?;
        let mut usage = Usage::default();
        let mut sheets = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for tab in tabs.children().filter(|n| n.has_tag_name((S, "sheet"))) {
            if sheets.len() >= MAX_SHEETS {
                return Err(Error::Limit);
            }
            let name = tab.attribute("name").ok_or(Error::Format)?;
            let id = tab.attribute((REL, "id")).ok_or(Error::Format)?;
            let target = links.target(id, "worksheet")?;
            if !seen.insert(target) || name.len() > 124 {
                return Err(Error::Format);
            }
            sheets.push(Sheet::read(input, target, name, &shared, &mut usage)?);
        }
        let book = Self { sheets };
        book.check()?;
        Ok(book)
    }

    pub(crate) fn write(&self, out: &mut Output) -> Result<()> {
        self.check()?;
        let mut body = format!(r#"<workbook xmlns="{S}" xmlns:r="{REL}"><sheets>"#);
        let mut paths = Vec::new();
        for (i, sheet) in self.sheets.iter().enumerate() {
            let id = i + 1;
            write!(
                body,
                r#"<sheet name="{}" sheetId="{id}" r:id="rId{id}"/>"#,
                esc(&sheet.name)?
            )
            .unwrap();
            let part = format!("worksheets/sheet{id}.xml");
            out.part(
                &format!("xl/{part}"),
                "spreadsheetml.worksheet+xml",
                &sheet.xml()?,
            )?;
            paths.push(part);
        }
        body.push_str(r#"</sheets><calcPr calcId="191029" fullCalcOnLoad="1"/></workbook>"#);
        let path = Kind::Book.main_part();
        out.part(path, Kind::Book.main_type(), &body)?;
        let refs = paths
            .iter()
            .map(|p| ("worksheet", p.as_str()))
            .collect::<Vec<_>>();
        out.links(path, &refs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::File;

    #[test]
    fn workbook_keeps_cell_types_coordinates_formula_results_and_order() {
        let mut book = Workbook::default();
        for (addr, src) in [
            ("A1", "  Яблоки & груши  "),
            ("A2", "6"),
            ("B2", "7"),
            ("C2", "=a2*b2"),
            ("D2", "=1/0"),
            ("Z7", "'=12"),
            ("F77", "TRUE"),
            ("AA123", "001"),
        ] {
            book.sheets[0]
                .edit(Address::parse(addr).unwrap(), src)
                .unwrap();
        }
        book.sheets.push(Sheet::new("Продажи"));
        let doc = File::Book(book);
        let bytes = doc.save().unwrap();
        assert_eq!(File::open(&bytes).unwrap(), doc);
        let zip = orbita_zip::Archive::open(&bytes).unwrap();
        let data = zip
            .extract("xl/worksheets/sheet1.xml", 32 * 1024)
            .unwrap()
            .unwrap();
        let text = String::from_utf8(data).unwrap();
        assert!(text.contains("<v>42</v>"));
        assert!(text.contains("<v>#DIV/0!</v>"));
        assert!(text.contains(r#"t="inlineStr"><is><t xml:space="preserve">=12"#));
    }

    #[test]
    fn typed_formula_caches_survive_xlsx_and_are_recomputed_when_sources_change() {
        let at = |name| Address::parse(name).unwrap();
        let mut book = Workbook::default();
        for (address, source) in [
            ("A1", "42"),
            ("B1", "=A1>=40"),
            ("C1", r#"=IF(B1,"=Север, ""утро"" & <море>","")"#),
            ("D1", r#"=COUNTIF(A1:A2,">=40")"#),
            ("E1", "=IF(B1,A1,1/0)"),
        ] {
            book.sheets[0].edit(at(address), source).unwrap();
        }
        let original = File::Book(book);
        let bytes = original.save().unwrap();
        let archive = orbita_zip::Archive::open(&bytes).unwrap();
        let data = archive
            .extract("xl/worksheets/sheet1.xml", 4096)
            .unwrap()
            .unwrap();
        let xml = parse(std::str::from_utf8(&data).unwrap()).unwrap();
        let cached = |address: &str| {
            let c = xml
                .descendants()
                .find(|n| n.has_tag_name((S, "c")) && n.attribute("r") == Some(address))
                .unwrap();
            (
                c.attribute("t").unwrap_or("n"),
                child(c, S, "v").unwrap().text().unwrap(),
            )
        };
        assert_eq!(cached("B1"), ("b", "1"));
        assert_eq!(cached("C1"), ("str", "=Север, \"утро\" & <море>"));
        assert_eq!(cached("D1"), ("n", "1"));
        assert_eq!(cached("E1"), ("n", "42"));

        let opened = File::open(&bytes).unwrap();
        assert_eq!(opened, original);
        let File::Book(mut book) = opened else {
            unreachable!()
        };
        book.sheets[0].edit(at("A1"), "5").unwrap();
        let mut c = book.sheets[0].calculate();
        assert_eq!(c.value(at("B1")), Value::Bool(false));
        assert_eq!(c.value(at("C1")), Value::Text(""));
        assert_eq!(c.value(at("D1")), Value::Number(0.));
        assert_eq!(c.value(at("E1")), Value::Error(CalcError::DivideByZero));
    }

    #[test]
    fn repeated_text_caches_obey_the_xml_part_limit() {
        let mut sheet = Sheet::new("One");
        sheet
            .edit(Address::new(1, 1).unwrap(), &"&".repeat(8192))
            .unwrap();
        for row in 2..=14 {
            sheet.edit(Address::new(row, 1).unwrap(), "=A1").unwrap();
        }
        assert_eq!(sheet.xml(), Err(Error::Limit));
    }

    #[test]
    fn failed_edits_leave_old_data_and_sheet_names_must_be_unique() {
        let mut book = Workbook::default();
        let at = Address::parse("A1").unwrap();
        let sheet = &mut book.sheets[0];
        sheet.edit(at, "12").unwrap();
        assert_eq!(sheet.edit(at, "=WEBSERVICE(A2)"), Err(Error::Unsupported));
        assert_eq!(sheet.cells.get(&at), Some(&Cell::Number(12.)));
        book.sheets.push(Sheet::new("sheet1"));
        assert_eq!(book.check(), Err(Error::Format));
    }

    #[test]
    fn rich_strings_and_untrusted_shared_string_indices() {
        let xml = format!(
            r#"<x xmlns="{S}"><si><r><t>Первый</t></r><r><t> текст</t></r></si><c t="s"><v>99</v></c></x>"#
        );
        let doc = parse(&xml).unwrap();
        let root = doc.root_element();
        let shared = vec![literal(child(root, S, "si").unwrap()).unwrap()];
        assert_eq!(shared[0], "Первый текст");
        assert_eq!(
            cell(
                child(root, S, "c").unwrap(),
                &shared,
                Address::new(1, 1).unwrap(),
                &mut shared::Groups::default()
            ),
            Err(Error::Format)
        );
    }
}

//! Exercise shared formulas through the real package reader and writer.
use super::mutate;
use crate::book::{Address, CalcError, Cell, MAX_CELLS, Value};
use crate::{Error, File, Result};

fn at(s: &str) -> Address {
    Address::parse(s).unwrap()
}

fn open(rows: &str) -> Result<File> {
    let bytes = mutate("xl/worksheets/sheet1.xml", |xml| {
        xml.replace("<sheetData>", &format!("<sheetData>{rows}"))
    });
    File::open(&bytes)
}

#[test]
fn two_axes_literals_and_editing_independent_cells() {
    let rows = r#"
        <row r="1"><c r="A1"><v>7</v></c></row>
        <row r="2">
          <c r="A2"><v>1</v></c>
          <c r="B2"><f t="shared" si="5" ref="B2:C3">IF($A2, a$1 + $A$1 + 1.2E2 + SUM(Z2:z$3), "A2 ""Z2""")</f><v>999</v></c>
          <c r="C2"><f t="shared" si="5"/></c>
        </row>
        <row r="3">
          <c r="A3"><v>0</v></c>
          <c r="B3"><f t="shared" si="5"/></c>
          <c r="C3"><f t="shared" si="5"/><v>999</v></c>
        </row>"#;
    let File::Book(mut book) = open(rows).unwrap() else {
        unreachable!()
    };
    let sheet = &mut book.sheets[0];
    assert_eq!(
        sheet.cells[&at("C3")],
        Cell::Formula(r#"IF($A3, b$1 + $A$1 + 1.2E2 + SUM(AA3:aa$3), "A2 ""Z2""")"#.into())
    );
    assert_eq!(sheet.calculate().value(at("B2")), Value::Number(134.));
    assert_eq!(
        sheet.calculate().value(at("C3")).as_text().as_deref(),
        Some("A2 \"Z2\"")
    );
    sheet.edit(at("B2"), "0").unwrap();
    sheet.edit(at("A3"), "1").unwrap();
    sheet.edit(at("AA3"), "2").unwrap();
    assert_eq!(sheet.calculate().value(at("C3")), Value::Number(129.));
    let edited = File::Book(book);
    assert_eq!(File::open(&edited.save().unwrap()).unwrap(), edited);
}

#[test]
fn empty_slots_and_overrides_stay_sparse() {
    let File::Book(book) = open(
        r#"
        <row><c><f t="shared" si="0" ref="A1:XFD1048576">$A$2+1</f></c></row>
        <row><c><v>42</v></c></row>
        <row r="1048576"><c r="XFD1048576"><f t="shared" si="0"/></c></row>"#,
    )
    .unwrap() else {
        unreachable!()
    };
    let sheet = &book.sheets[0];
    assert_eq!(sheet.cells.len(), 3);
    assert_eq!(
        sheet.calculate().value(at("XFD1048576")),
        Value::Number(43.)
    );
}

#[test]
fn cycles_still_report_an_error_and_can_be_edited() {
    let File::Book(mut book) = open(
        r#"
        <row><c><f t="shared" si="8" ref="A1:A2">$A$2</f><v>7</v></c></row>
        <row><c><f t="shared" si="8"/><v>7</v></c></row>"#,
    )
    .unwrap() else {
        unreachable!()
    };
    let sheet = &mut book.sheets[0];
    for cell in ["A1", "A2"] {
        assert_eq!(
            sheet.calculate().value(at(cell)),
            Value::Error(CalcError::Cycle)
        );
    }
    let copy = File::Book(book.clone());
    assert_eq!(File::open(&copy.save().unwrap()).unwrap(), copy);
    book.sheets[0].edit(at("A2"), "11").unwrap();
    assert_eq!(
        book.sheets[0].calculate().value(at("A1")),
        Value::Number(11.)
    );
}

#[test]
fn invalid_or_ambiguous_groups_fail_closed() {
    for f in [
        r#"<f t="shared" si="1"/>"#,
        r#"<f t="shared" ref="A1:A2">1</f>"#,
        r#"<f t="shared" si="-1" ref="A1:A2">1</f>"#,
        r#"<f t="shared" si="4294967296" ref="A1:A2">1</f>"#,
        r#"<f t="shared" si="1">1</f>"#,
        r#"<f t="shared" si="1" ref="A1:A2"/>"#,
        r#"<f t="shared" si="1" ref="B1:B2">1</f>"#,
        r#"<f t="shared" si="1" ref="A1:XFE2">1</f>"#,
        r#"<f t="shared" si="1" ref="A1:A2">1</f><f>2</f>"#,
        r#"<f t="shared" si="1" ref="A1:A2">1<extra/>+2</f>"#,
    ] {
        assert_eq!(
            open(&format!("<row><c>{f}<v>9</v></c></row>")),
            Err(Error::Format),
            "{f}"
        );
    }
    for follower in [
        r#"<c r="B2"><f t="shared" si="1" ref="B2:C2">7</f></c>"#,
        r#"<c r="B2"><f t="shared" si="1">8</f></c>"#,
        r#"<c r="B2"><f t="shared" si="2"/></c>"#,
        r#"<c r="A2"><f t="shared" si="1"/></c>"#,
        r#"<c r="D2"><f t="shared" si="1"/></c>"#,
    ] {
        let rows = format!(
            r#"<row><c r="B1"><f t="shared" si="1" ref="B1:C2">1</f></c></row><row>{follower}</row>"#
        );
        assert_eq!(open(&rows), Err(Error::Format), "{follower}");
    }
}

#[test]
fn disallowed_expressions_and_invalid_translations_are_rejected() {
    for formula in [
        "IF(TRUE,1,WEBSERVICE(A1))",
        "Sheet2!A1",
        "XFD1",
        "IF(TRUE,1,A1048576)",
        "SUM($A$1:A4096)",
    ] {
        let rows = format!(
            r#"<row><c><f t="shared" si="3" ref="A1:B2">{formula}</f><v>2</v></c></row>
            <row><c r="B2"><f t="shared" si="3"/><v>3</v></c></row>"#
        );
        assert_eq!(open(&rows), Err(Error::Unsupported), "{formula}");
    }
    for kind in ["array", "dataTable"] {
        let rows = format!(r#"<row><c><f t="{kind}" ref="A1:A2">1</f><v>2</v></c></row>"#);
        assert_eq!(open(&rows), Err(Error::Unsupported));
    }
}

#[test]
fn expanded_cells_count_towards_all_budgets() {
    fn repeated(formula: &str, n: usize) -> Result<File> {
        let mut rows =
            format!(r#"<row><c><f t="shared" si="7" ref="A1:A{n}">{formula}</f></c></row>"#);
        for _ in 1..n {
            rows.push_str(r#"<row><c><f t="shared" si="7"/></c></row>"#);
        }
        open(&rows)
    }
    assert_eq!(repeated("1", MAX_CELLS + 1), Err(Error::Limit));
    let literal = format!("\"{}\"", "я".repeat(250));
    assert!(repeated(&literal, 2).is_ok());
    assert_eq!(repeated(&literal, 140), Err(Error::Limit));
    let formula = format!("A9{}+1", " ".repeat(508));
    assert!(repeated(&formula, 1).is_ok());
    assert_eq!(repeated(&formula, 2), Err(Error::Limit));
}

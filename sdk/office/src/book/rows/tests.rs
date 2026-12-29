use super::*;
use crate::{File, book::MAX_TEXT};

fn at(address: &str) -> Address {
    Address::parse(address).unwrap()
}

fn rect(a: &str, b: &str) -> CellRange {
    CellRange::new(at(a), at(b)).unwrap()
}

fn edited(cells: &[(&str, &str)]) -> Workbook {
    let mut book = Workbook::default();
    for &(address, value) in cells {
        book.sheets[0].edit(at(address), value).unwrap();
    }
    book
}

fn contents(book: &Workbook, addr: &str) -> String {
    book.sheets[0]
        .cells
        .get(&at(addr))
        .map(Cell::source)
        .unwrap_or_default()
}

#[test]
fn reversed_rectangles_and_the_whole_sparse_grid() {
    let r = rect("XFD1", "A1048576");
    assert_eq!(r.to_string(), "A1:XFD1048576");
    assert_eq!(r.area(), 1u64 << 34);
    assert!(CellRange::new(at("A1"), Address { column: 0, row: 1 }).is_none());
    let mut b = edited(&[
        ("B1", "start"),
        ("B800000", "middle"),
        ("A1048575", "2"),
        ("A1048576", "1"),
    ]);
    b.sort_rows(0, r, 1, false).unwrap();
    assert_eq!(contents(&b, "A1"), "1");
    assert_eq!(contents(&b, "A2"), "2");
    assert_eq!(contents(&b, "B3"), "start");
    assert_eq!(contents(&b, "B800002"), "middle");
    assert_eq!(b.sheets[0].cells.len(), 4);
    let before = b.clone();
    b.sort_rows(0, r, 7, true).unwrap();
    assert_eq!(before, b);
}

#[test]
fn stable_numeric_text_boolean_and_empty_keys_in_both_directions() {
    let source = edited(&[
        ("A1", "Header"),
        ("B1", "Время"),
        ("C2", "outside"),
        ("A2", "early"),
        ("B2", "10"),
        ("A3", "first"),
        ("B3", "Север"),
        ("A4", "blank"),
        ("A5", "late"),
        ("B5", "2"),
        ("A6", "second"),
        ("B6", "сЕвЕр"),
        ("A7", "boolean"),
        ("B7", "TRUE"),
        ("A8", "last"),
        ("B8", "=IF(1,\"\",0)"),
        ("A9", "empty"),
        ("A10", "Total"),
        ("B10", "=SUM(B2:B9)"),
    ]);
    let range = rect("B9", "A2");
    for (descending, expected) in [
        (
            false,
            [
                "late", "early", "first", "second", "boolean", "blank", "last", "empty",
            ],
        ),
        (
            true,
            [
                "boolean", "first", "second", "early", "late", "blank", "last", "empty",
            ],
        ),
    ] {
        let mut b = source.clone();
        b.sort_rows(0, range, 2, descending).unwrap();
        for (row, text) in expected.into_iter().enumerate() {
            assert_eq!(contents(&b, &format!("A{}", row + 2)), text);
        }
        for name in ["A1", "B1", "C2", "A10", "B10"] {
            assert_eq!(contents(&b, name), contents(&source, name));
        }
    }
}

#[test]
fn move_true_references_only_and_reopen_sorted_xlsx() {
    let mut b = edited(&[
        ("A1", "7"),
        ("B1", "42"),
        ("A2", "10"),
        ("B2", "=A2*$A$1"),
        ("A3", "2"),
        ("B3", "=A3*$A$1"),
        (
            "C3",
            r#"=IF( b3 > 0 , SUM( $A3 : B$3 ) + 1.0E3 + .5e1 , "Ж A3 ""$A3"" B1" )"#,
        ),
        ("D3", r#"=COUNTIF(A$1:A3,"<A3")"#),
        ("E3", "=$A3+A$3+$A$3+A3"),
        ("F3", "'=A3"),
        ("G3", "=B3+A3"),
    ]);
    b.sort_rows(0, rect("A2", "F3"), 2, false).unwrap();
    assert_eq!(contents(&b, "A2"), "2");
    assert_eq!(contents(&b, "B3"), "=A3*$A$1");
    assert_eq!(contents(&b, "B2"), "=A2*$A$1");
    assert_eq!(
        contents(&b, "C2"),
        r#"=IF( b2 > 0 , SUM( $A2 : B$3 ) + 1.0E3 + .5e1 , "Ж A3 ""$A3"" B1" )"#
    );
    assert_eq!(contents(&b, "D2"), r#"=COUNTIF(A$1:A2,"<A3")"#);
    assert_eq!(contents(&b, "E2"), "=$A2+A$3+$A$3+A2");
    assert_eq!(contents(&b, "F2"), "'=A3");
    assert_eq!(contents(&b, "G3"), "=B3+A3");
    assert_eq!(b.sheets[0].calculate().value(at("B3")), Value::Number(70.));
    let sorted = File::Book(b);
    assert_eq!(File::open(&sorted.save().unwrap()).unwrap(), sorted);
}

#[test]
fn errors_and_invalid_destinations_leave_the_original_sheet() {
    let range = rect("A1", "B2");
    for cells in [
        [("A1", "2"), ("A2", "1"), ("B2", "=A1")],
        [("A1", "2"), ("A2", "1"), ("B1", "=A1048576")],
        [("A1", "2"), ("A2", "1"), ("B1", "=SUM($A$1:A4096)")],
        [("A1", "2"), ("A2", "=1/0"), ("B2", "text")],
        [("A1", "2"), ("A2", "=A2"), ("B2", "text")],
    ] {
        let mut b = edited(&cells);
        let before = b.clone();
        assert_eq!(b.sort_rows(0, range, 1, false), Err(Error::Unsupported));
        assert_eq!(before, b);
    }
    let mut b = edited(&[("A1", "2"), ("A2", "1")]);
    let before = b.clone();
    assert_eq!(b.sort_rows(0, range, 3, false), Err(Error::Format));
    assert_eq!(b.sort_rows(1, range, 1, false), Err(Error::Format));
    assert_eq!(before, b);
}

#[test]
fn a_new_digit_cannot_overrun_the_budget_with_a_second_sheet() {
    let mut b = edited(&[("A9", "2"), ("B9", "=A9"), ("A10", "1")]);
    let mut other = Sheet::new("Other");
    for row in 1..=8 {
        let len = MAX_TEXT / 8 - if row == 1 { 2 } else { 0 };
        other
            .cells
            .insert(Address::new(row, 1).unwrap(), Cell::Text("x".repeat(len)));
    }
    b.sheets.push(other);
    b.check().unwrap();
    let before = b.clone();
    assert_eq!(
        b.sort_rows(0, rect("A9", "B10"), 1, false),
        Err(Error::Limit)
    );
    assert_eq!(before, b);
}

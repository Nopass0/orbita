//! Comparisons and COUNTIF criteria are local data operations. A criterion
//! can be supplied by a cell but is never parsed as another formula.
use super::{CalcError, LITERAL_UNITS, Value};
use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) enum Comparison {
    Equal,
    Different,
    Less,
    AtMost,
    Greater,
    AtLeast,
}

impl Comparison {
    pub(super) fn parse(input: &str) -> Option<(Self, &str)> {
        if !input.starts_with(['<', '>', '=']) {
            return None;
        }
        [
            ("<>", Self::Different),
            ("<=", Self::AtMost),
            (">=", Self::AtLeast),
            ("=", Self::Equal),
            ("<", Self::Less),
            (">", Self::Greater),
        ]
        .into_iter()
        .find_map(|(prefix, op)| input.strip_prefix(prefix).map(|rest| (op, rest)))
    }

    fn test(self, order: Ordering) -> bool {
        match self {
            Self::Equal => order.is_eq(),
            Self::Different => order.is_ne(),
            Self::Less => order.is_lt(),
            Self::AtMost => order.is_le(),
            Self::Greater => order.is_gt(),
            Self::AtLeast => order.is_ge(),
        }
    }

    pub(super) fn compare(self, left: Value<'_>, right: Value<'_>) -> Result<bool, CalcError> {
        Ok(self.test(order(left, right)?))
    }
}

pub(in crate::book) fn order(left: Value<'_>, right: Value<'_>) -> Result<Ordering, CalcError> {
    use Value::*;
    // A blank reference takes the other operand's empty value. Otherwise
    // numbers sort before text and text before Booleans.
    let order = match (left, right) {
        (Error(e), _) | (_, Error(e)) => return Err(e),
        (Blank, Blank) => Ordering::Equal,
        (Bool(a), Bool(b)) => a.cmp(&b),
        (Bool(a), Blank) => a.cmp(&false),
        (Blank, Bool(b)) => false.cmp(&b),
        (Bool(_), _) => Ordering::Greater,
        (_, Bool(_)) => Ordering::Less,
        (Number(a), Number(b)) => a.partial_cmp(&b).ok_or(CalcError::Number)?,
        (Number(a), Blank) => a.partial_cmp(&0.).ok_or(CalcError::Number)?,
        (Blank, Number(b)) => 0f64.partial_cmp(&b).ok_or(CalcError::Number)?,
        (Number(_), _) => Ordering::Less,
        (_, Number(_)) => Ordering::Greater,
        _ => text_order(
            &left.as_text().unwrap_or_default(),
            &right.as_text().unwrap_or_default(),
        ),
    };
    Ok(order)
}

fn text_order(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

pub(super) enum Criterion {
    Empty(bool),
    Number(Comparison, f64),
    Bool(bool),
    Text(Comparison, String),
}

impl Criterion {
    pub(super) fn parse(value: Value<'_>) -> Result<Self, CalcError> {
        use Comparison::*;
        let text = match value {
            Value::Number(n) => return Ok(Self::Number(Equal, n)),
            Value::Blank => return Ok(Self::Number(Equal, 0.)),
            Value::Bool(b) => return Ok(Self::Bool(b)),
            Value::Error(e) => return Err(e),
            _ => value.as_text().ok_or(CalcError::Value)?,
        };
        if text.encode_utf16().count() > LITERAL_UNITS {
            return Err(CalcError::Limit);
        }
        let (op, target) = Comparison::parse(&text).unwrap_or((Equal, &text));
        if let Ok(n) = target.parse::<f64>()
            && n.is_finite()
        {
            return Ok(Self::Number(op, n));
        }
        if !matches!(op, Equal | Different) || target.contains(['*', '?', '~']) {
            return Err(CalcError::Value);
        }
        if target.is_empty() {
            return Ok(Self::Empty(matches!(op, Equal)));
        }
        Ok(Self::Text(op, target.into()))
    }

    pub(super) fn matches(&self, value: Value<'_>) -> Result<bool, CalcError> {
        if let Value::Error(e @ (CalcError::Cycle | CalcError::Limit)) = value {
            return Err(e);
        }
        Ok(match (self, value) {
            (Self::Empty(expected), v) => matches!(v, Value::Blank | Value::Text("")) == *expected,
            (Self::Number(op, target), Value::Number(n)) => {
                op.test(n.partial_cmp(target).ok_or(CalcError::Number)?)
            }
            (Self::Bool(target), Value::Bool(b)) => b == *target,
            (Self::Text(op, target), v) => {
                v.as_text().is_some_and(|s| op.test(text_order(&s, target)))
            }
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Address, CalcError, Sheet, Value, permitted};

    fn at(s: &str) -> Address {
        Address::parse(s).unwrap()
    }

    fn sheet(entries: &[(&str, &str)]) -> Sheet {
        let mut sheet = Sheet::new("Рейсы");
        for &(address, source) in entries {
            sheet.edit(at(address), source).unwrap();
        }
        sheet
    }

    #[test]
    fn arithmetic_binds_before_comparison_and_results_keep_their_types() {
        let s = sheet(&[
            ("A1", "Север"),
            ("A2", "TRUE"),
            ("B1", "=2+3*4=7+7"),
            ("B2", "=4<>2^2"),
            ("B3", "=10%<0.2"),
            ("B4", "=SUM(B1:B2)>0"),
            ("B5", "=ABS(-2)<=2"),
            ("B6", "=3>=4"),
            ("C1", r#"=A1="севЕР""#),
            ("C2", r#"=A9="""#),
            ("C3", "=A9=0"),
            ("C4", "=A9=FALSE()"),
            ("C5", "=A2"),
            ("C6", r#"="7"=7"#),
            ("D1", "=A1"),
            ("D2", "=A9"),
            ("D3", "=(2<3)+TRUE()"),
        ]);
        let mut c = s.calculate();
        for address in ["B1", "B3", "B5", "C1", "C2", "C3", "C4", "C5"] {
            assert_eq!(c.value(at(address)), Value::Bool(true), "{address}");
        }
        for address in ["B2", "B4", "B6", "C6"] {
            assert_eq!(c.value(at(address)), Value::Bool(false), "{address}");
        }
        assert_eq!(c.value(at("D1")), Value::Text("Север"));
        assert_eq!(c.value(at("D2")), Value::Number(0.));
        assert_eq!(c.value(at("D3")), Value::Number(2.));
    }

    #[test]
    fn nested_if_reads_only_the_selected_branch_and_recalculates_after_edit() {
        let mut s = sheet(&[
            ("A1", "5"),
            ("B1", "=if(A1>0,ROUND(A1/3,2),B1)"),
            ("B2", r#"=IF(A1<>0,15/A1,"Данных, ""нет""")"#),
            ("B3", r#"=IF(A1>0,IF(false,1/0,"ok"),SUM(B3:B3))"#),
            ("B4", r#"=IF(-1,B2,"нельзя"+2)"#),
            ("B5", "=IF(TRUE(),1/0,5)"),
            ("B6", "=IF(B5,1,2)"),
        ]);
        let mut c = s.calculate();
        assert_eq!(c.value(at("B1")), Value::Number(1.67));
        assert_eq!(c.value(at("B2")), Value::Number(3.));
        assert_eq!(c.value(at("B3")), Value::Text("ok"));
        assert_eq!(c.value(at("B4")), Value::Number(3.));
        assert_eq!(c.value(at("B6")), Value::Error(CalcError::DivideByZero));
        s.edit(at("A1"), "0").unwrap();
        let mut c = s.calculate();
        assert_eq!(c.value(at("B1")), Value::Error(CalcError::Cycle));
        assert_eq!(c.value(at("B3")), Value::Error(CalcError::Cycle));
        let message = c.value(at("B4"));
        assert_eq!(message.as_text().as_deref(), Some("Данных, \"нет\""));
        assert_eq!(message.to_string(), "Данных, \"нет\"");
    }

    #[test]
    fn countif_handles_rectangles_empty_cells_criteria_and_cell_types() {
        let mut s = sheet(&[
            ("A1", "0"),
            ("A2", "2"),
            ("A3", "-3"),
            ("A4", "TRUE"),
            ("A5", "'2"),
            ("A6", r#"="""#),
            ("A8", "=1/0"),
            ("B1", "4"),
            ("B2", "=A2"),
            ("B3", "Север, \"утро\""),
            ("B4", ">=2"),
            ("C1", "=COUNTIF(A1:A8,0)"),
            ("C2", r#"=COUNTIF(A1:A8,"")"#),
            ("C3", r#"=COUNTIF(A1:A8,"<>")"#),
            ("C4", "=COUNTIF(A1:A8,TRUE)"),
            ("C5", "=COUNTIF($B$2:$A$1,B4)"),
            ("C6", r#"=COUNTIF(B1:B4,"север, ""УТРО""")"#),
            ("C7", r#"=COUNTIF(A1:A8,"<-1e0")"#),
            ("C8", "=COUNTIF(A2,1+1)"),
            ("C9", "=COUNT(A1:A8)"),
            ("C10", r#"=COUNTIF(B1:B4,"север*")"#),
        ]);
        let mut c = s.calculate();
        for (address, count) in [
            ("C1", 1.),
            ("C2", 2.),
            ("C3", 6.),
            ("C4", 1.),
            ("C5", 3.),
            ("C6", 1.),
            ("C7", 1.),
            ("C8", 1.),
            ("C9", 3.),
        ] {
            assert_eq!(c.value(at(address)), Value::Number(count), "{address}");
        }
        assert_eq!(c.value(at("C10")), Value::Error(CalcError::Value));
        s.edit(at("B4"), ">2").unwrap();
        assert_eq!(s.calculate().value(at("C5")), Value::Number(1.));
        s.edit(at("B4"), &"а".repeat(256)).unwrap();
        assert_eq!(
            s.calculate().value(at("C5")),
            Value::Error(CalcError::Limit)
        );
    }

    #[test]
    fn unselected_ranges_cost_no_visits_and_counts_cannot_hide_limits_or_cycles() {
        let s = sheet(&[
            ("A1", "=IF(TRUE,7,COUNTIF(A1:A4096,0))"),
            ("A2", "=IF(FALSE,COUNT(B1:B4096),8)"),
            ("A3", "=COUNTIF(B1:B4096,0)"),
            ("A4", "=COUNT(B1:B4096)"),
            ("A5", "=COUNTIF(A5,A1)"),
            ("A6", "=COUNT(A6:A6)"),
        ]);
        let mut c = s.calculate();
        c.remaining = 2;
        assert_eq!(c.value(at("A1")), Value::Number(7.));
        assert_eq!(c.value(at("A2")), Value::Number(8.));
        for address in ["A3", "A4"] {
            let mut c = s.calculate();
            c.remaining = 3;
            assert_eq!(c.value(at(address)), Value::Error(CalcError::Limit));
        }
        for address in ["A5", "A6"] {
            assert_eq!(
                s.calculate().value(at(address)),
                Value::Error(CalcError::Cycle)
            );
        }
    }

    #[test]
    fn both_arms_must_be_local_well_formed_and_bounded() {
        for formula in [
            "IF(TRUE,1,WEBSERVICE(A2))",
            "IF(0,[book]S!A1,1)",
            "IF(TRUE,1,A0)",
            "IF(TRUE,1,COUNTIF(A1:A4097,1))",
            "IF(FALSE,SUM(A1:XFD1048576),1)",
            "IF(,1,2)",
            "IF(TRUE,,2)",
            "IF(TRUE,1)",
            "IF(1,2,3,4)",
            "IF(TRUE,1,)",
            "IF(TRUE,1,2+)",
            "IF(A1==1,2,3)",
            "TRUE(1)",
            "COUNTIF(A1+1,5)",
            "COUNTIF(A1:A3,)",
            "COUNTIF(A1:A3,1,2)",
            "IF(1,1,\"незакрытая)",
            "IF(1,1,\"a\tb\")",
            "IF(1,1,А1)",
            "IF(1,1,\"x\u{ffff}\")",
            "IF(1,1,1)\u{a0}",
        ] {
            assert!(!permitted(formula), "{formula}");
        }
        assert!(!permitted(&format!("IF(1,1,{}1)", "-".repeat(24))));
        assert!(permitted(&format!("\"{}\"", "я".repeat(255))));
        assert!(!permitted(&format!("\"{}\"", "x".repeat(256))));
        assert!(permitted(&format!("\"{}\"\"\"", "x".repeat(254))));
        assert!(!permitted(&format!("\"{}aa\"", "🧭".repeat(127))));
    }
}

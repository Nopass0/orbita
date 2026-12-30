//! Exact signatures only. References to builders never designate OS
//! objects and cannot be stored in application fields.
use super::STRING;

pub(super) const BUILDER: &str = "Ljava/lang/StringBuilder;";
const INT: &str = "Ljava/lang/Integer;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StringOp {
    Empty,
    Capacity,
    FromString,
    AppendString,
    AppendSequence,
    AppendInt,
    AppendLong,
    AppendBool,
    AppendChar,
    ToString,
    Length,
    ParseDecimal,
    ParseRadix,
    Substring,
    Suffix,
    Concat,
    Trim,
    StartsWith,
    EndsWith,
}

pub(super) fn resolve(owner: &str, name: &str, proto: &str) -> Option<(StringOp, bool)> {
    use StringOp::*;
    let op = match (owner, name, proto) {
        (BUILDER, "<init>", "()V") => Empty,
        (BUILDER, "<init>", "(I)V") => Capacity,
        (BUILDER, "<init>", "(Ljava/lang/String;)V") => FromString,
        (BUILDER, "append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;") => AppendString,
        (BUILDER, "append", "(Ljava/lang/CharSequence;)Ljava/lang/StringBuilder;") => {
            AppendSequence
        }
        (BUILDER, "append", "(I)Ljava/lang/StringBuilder;") => AppendInt,
        (BUILDER, "append", "(J)Ljava/lang/StringBuilder;") => AppendLong,
        (BUILDER, "append", "(Z)Ljava/lang/StringBuilder;") => AppendBool,
        (BUILDER, "append", "(C)Ljava/lang/StringBuilder;") => AppendChar,
        (BUILDER, "toString", "()Ljava/lang/String;") => ToString,
        (BUILDER, "length", "()I") => Length,
        (INT, "parseInt", "(Ljava/lang/String;)I") => ParseDecimal,
        (INT, "parseInt", "(Ljava/lang/String;I)I") => ParseRadix,
        (STRING, "substring", "(II)Ljava/lang/String;") => Substring,
        (STRING, "substring", "(I)Ljava/lang/String;") => Suffix,
        (STRING, "concat", "(Ljava/lang/String;)Ljava/lang/String;") => Concat,
        (STRING, "trim", "()Ljava/lang/String;") => Trim,
        (STRING, "startsWith", "(Ljava/lang/String;)Z") => StartsWith,
        (STRING, "endsWith", "(Ljava/lang/String;)Z") => EndsWith,
        _ => return None,
    };
    Some((op, matches!(op, ParseDecimal | ParseRadix)))
}

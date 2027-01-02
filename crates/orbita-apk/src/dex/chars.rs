//! Java char operations. A char is one unsigned UTF-16 code unit. Keep
//! character and integer overloads distinct when a malformed DEX supplies
//! an out-of-range register or invokes a constructor as a virtual method.
use super::*;

const CHARACTER: &str = "Ljava/lang/Character;";
const LOCALE: &str = "Ljava/util/Locale;";

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    match (owner, name, ty) {
        (LOCALE, "ROOT", LOCALE) => Some(Field::RootLocale),
        (LOCALE, "US", LOCALE) => Some(Field::UsLocale),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CharOp {
    Digit,
    DigitPoint,
    IsDigit,
    IsDigitPoint,
    ForDigit,
    Upper,
    UpperPoint,
    Count,
    ToChars,
    WriteChars,
    CodePointAt,
    IndexPoint,
    IndexPointFrom,
    IndexText,
    IndexTextFrom,
    LowerRoot,
    UpperRoot,
    ToArray,
    Init,
    InitRange,
    ValueOf,
    ValueRange,
}

impl CharOp {
    fn is_static(self) -> bool {
        !matches!(
            self,
            Self::Init
                | Self::InitRange
                | Self::ToArray
                | Self::CodePointAt
                | Self::IndexPoint
                | Self::IndexPointFrom
                | Self::IndexText
                | Self::IndexTextFrom
                | Self::LowerRoot
                | Self::UpperRoot
        )
    }

    pub(super) fn object(self) -> bool {
        matches!(
            self,
            Self::ToChars
                | Self::ToArray
                | Self::ValueOf
                | Self::ValueRange
                | Self::LowerRoot
                | Self::UpperRoot
        )
    }

    pub(super) fn accepts(self, code: u8) -> bool {
        match self {
            Self::Init | Self::InitRange => matches!(code, 0x70 | 0x76),
            op if !op.is_static() => matches!(code, 0x6e | 0x74),
            _ => matches!(code, 0x71 | 0x77),
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use CharOp::*;
    let (op, argc) = match (owner, name, p.descriptor.as_str()) {
        (CHARACTER, "digit", "(CI)I") => (Digit, 2),
        (CHARACTER, "digit", "(II)I") => (DigitPoint, 2),
        (CHARACTER, "isDigit", "(C)Z") => (IsDigit, 1),
        (CHARACTER, "isDigit", "(I)Z") => (IsDigitPoint, 1),
        (CHARACTER, "forDigit", "(II)C") => (ForDigit, 2),
        (CHARACTER, "toUpperCase", "(C)C") => (Upper, 1),
        (CHARACTER, "toUpperCase", "(I)I") => (UpperPoint, 1),
        (CHARACTER, "charCount", "(I)I") => (Count, 1),
        (CHARACTER, "toChars", "(I)[C") => (ToChars, 1),
        (CHARACTER, "toChars", "(I[CI)I") => (WriteChars, 3),
        (STRING, "codePointAt", "(I)I") => (CodePointAt, 1),
        (STRING, "indexOf", "(I)I") => (IndexPoint, 1),
        (STRING, "indexOf", "(II)I") => (IndexPointFrom, 2),
        (STRING, "indexOf", "(Ljava/lang/String;)I") => (IndexText, 1),
        (STRING, "indexOf", "(Ljava/lang/String;I)I") => (IndexTextFrom, 2),
        (STRING, "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;") => (LowerRoot, 1),
        (STRING, "toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;") => (UpperRoot, 1),
        (STRING, "toCharArray", "()[C") => (ToArray, 0),
        (STRING, "<init>", "([C)V") => (Init, 1),
        (STRING, "<init>", "([CII)V") => (InitRange, 3),
        (STRING, "valueOf" | "copyValueOf", "([C)Ljava/lang/String;") => (ValueOf, 1),
        (STRING, "valueOf" | "copyValueOf", "([CII)Ljava/lang/String;") => (ValueRange, 3),
        _ => return None,
    };
    (p.count == argc).then_some(Target {
        call: Call::Character(op),
        argc: argc + u8::from(!op.is_static()),
        is_static: op.is_static(),
        returns: !matches!(op, Init | InitRange),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_descriptors_and_invocation_modes_are_exact() {
        assert!(matches!(
            field(LOCALE, "ROOT", LOCALE),
            Some(Field::RootLocale)
        ));
        assert!(field(STRING, "ROOT", LOCALE).is_none());
        assert!(field(LOCALE, "ROOT", STRING).is_none());
        assert_eq!(field(LOCALE, "US", LOCALE), Some(Field::UsLocale));
        assert!(field(LOCALE, "UK", LOCALE).is_none());
        for (owner, name, desc, count, op, code) in [
            (CHARACTER, "digit", "(CI)I", 2, CharOp::Digit, 0x71),
            (CHARACTER, "isDigit", "(C)Z", 1, CharOp::IsDigit, 0x71),
            (CHARACTER, "isDigit", "(I)Z", 1, CharOp::IsDigitPoint, 0x71),
            (CHARACTER, "forDigit", "(II)C", 2, CharOp::ForDigit, 0x71),
            (CHARACTER, "toUpperCase", "(C)C", 1, CharOp::Upper, 0x71),
            (CHARACTER, "charCount", "(I)I", 1, CharOp::Count, 0x71),
            (CHARACTER, "toChars", "(I)[C", 1, CharOp::ToChars, 0x71),
            (STRING, "<init>", "([C)V", 1, CharOp::Init, 0x70),
            (STRING, "codePointAt", "(I)I", 1, CharOp::CodePointAt, 0x6e),
        ] {
            let p = Proto {
                descriptor: desc.into(),
                count,
            };
            let t = resolve(owner, name, &p).unwrap();
            assert_eq!(t.call, Call::Character(op));
            assert_eq!(t.argc, count + u8::from(code != 0x71));
            assert_eq!(t.is_static, code == 0x71);
            assert_eq!(t.returns, code != 0x70);
            for c in 0x6e..=0x78 {
                assert_eq!(op.accepts(c), c == code || c == code + 6);
            }
            assert!(resolve("Lmy/Character;", name, &p).is_none());
            assert!(
                resolve(
                    owner,
                    name,
                    &Proto {
                        count: count + 1,
                        ..p
                    }
                )
                .is_none()
            );
        }
        for desc in ["(C)[C", "(I)[B", "(I)C", "(II)[C"] {
            assert!(
                resolve(
                    CHARACTER,
                    "toChars",
                    &Proto {
                        descriptor: desc.into(),
                        count: 1
                    }
                )
                .is_none()
            );
        }
    }
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the original YouTubeLinkCopier 1.0 APK"]
fn original_youtube_link_copier_character_and_codepoint_imports_are_resolved() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_YOUTUBE_LINK_COPIER_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 45927);
    let report = crate::AndroidApi::inspect_java(&bytes).unwrap();
    for method in [
        "Ljava/lang/Character;->digit(CI)I",
        "Ljava/lang/Character;->forDigit(II)C",
        "Ljava/lang/Character;->toUpperCase(C)C",
        "Ljava/lang/Character;->toChars(I)[C",
        "Ljava/lang/Character;->charCount(I)I",
        "Ljava/lang/String;->codePointAt(I)I",
        "Ljava/lang/String;->indexOf(I)I",
        "Ljava/lang/String;->toLowerCase(Ljava/util/Locale;)Ljava/lang/String;",
        "Ljava/lang/String;-><init>([C)V",
    ] {
        assert_eq!(report.methods.get(method), Some(&true), "{method}");
    }
}

//! Only the public, erased Java regex signatures implemented in the
//! Activity runtime. No class loading, custom CharSequence or JNI callbacks.
use super::*;

pub(super) const PATTERN: &str = "Ljava/util/regex/Pattern;";
const MATCHER: &str = "Ljava/util/regex/Matcher;";
const STRING: &str = "Ljava/lang/String;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RegexOp {
    Compile,
    MatchInput,
    MatchStatic,
    MatchString,
    Find,
    FindAt,
    Full,
    LookingAt,
    Region,
    RegionStart,
    RegionEnd,
    Start,
    End,
    Group,
    Reset,
    ResetInput,
    SplitString,
    SplitPattern,
}

impl RegexOp {
    pub(super) fn accepts(self, code: u8) -> bool {
        if matches!(self, Self::Compile | Self::MatchStatic) {
            matches!(code, 0x71 | 0x77)
        } else {
            matches!(code, 0x6e | 0x74)
        }
    }

    pub(super) fn object(self) -> bool {
        matches!(
            self,
            Self::Compile
                | Self::MatchInput
                | Self::Group
                | Self::Reset
                | Self::ResetInput
                | Self::Region
                | Self::SplitString
                | Self::SplitPattern
        )
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use RegexOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (PATTERN, "compile", "(Ljava/lang/String;)Ljava/util/regex/Pattern;") => Compile,
        (PATTERN, "matcher", "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;") => MatchInput,
        (PATTERN, "matches", "(Ljava/lang/String;Ljava/lang/CharSequence;)Z") => MatchStatic,
        (STRING, "matches", "(Ljava/lang/String;)Z") => MatchString,
        (MATCHER, "find", "()Z") => Find,
        (MATCHER, "find", "(I)Z") => FindAt,
        (MATCHER, "matches", "()Z") => Full,
        (MATCHER, "lookingAt", "()Z") => LookingAt,
        (MATCHER, "region", "(II)Ljava/util/regex/Matcher;") => Region,
        (MATCHER, "regionStart", "()I") => RegionStart,
        (MATCHER, "regionEnd", "()I") => RegionEnd,
        (MATCHER, "start", "()I" | "(I)I") => Start,
        (MATCHER, "end", "()I" | "(I)I") => End,
        (MATCHER, "group", "()Ljava/lang/String;" | "(I)Ljava/lang/String;") => Group,
        (MATCHER, "reset", "()Ljava/util/regex/Matcher;") => Reset,
        (MATCHER, "reset", "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;") => ResetInput,
        (
            STRING,
            "split",
            "(Ljava/lang/String;)[Ljava/lang/String;" | "(Ljava/lang/String;I)[Ljava/lang/String;",
        ) => SplitString,
        (
            PATTERN,
            "split",
            "(Ljava/lang/CharSequence;)[Ljava/lang/String;"
            | "(Ljava/lang/CharSequence;I)[Ljava/lang/String;",
        ) => SplitPattern,
        _ => return None,
    };
    let count = match op {
        Compile | MatchInput | MatchString | FindAt | ResetInput => 1,
        MatchStatic | Region => 2,
        Find | Full | LookingAt | Reset | RegionStart | RegionEnd => 0,
        Start | End | Group => u8::from(p.descriptor.starts_with("(I")),
        SplitString | SplitPattern => 1 + u8::from(p.descriptor.contains(";I)")),
    };
    if p.count != count {
        return None;
    }
    let is_static = matches!(op, Compile | MatchStatic);
    Some(Target {
        call: Call::Regex(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_signatures_do_not_grant_other_classes_or_overloads() {
        let proto = |s: &str, n| Proto {
            descriptor: s.into(),
            count: n,
        };
        let method = proto("(Ljava/lang/String;)Ljava/util/regex/Pattern;", 1);
        let target = resolve(PATTERN, "compile", &method).unwrap();
        assert!(RegexOp::Compile.accepts(0x71) && RegexOp::Compile.accepts(0x77));
        assert!(!RegexOp::Compile.accepts(0x70));
        assert!(RegexOp::Group.accepts(0x6e) && RegexOp::Group.accepts(0x74));
        assert!(!RegexOp::Group.accepts(0x72));
        assert!(
            RegexOp::Compile.object() && RegexOp::Group.object() && RegexOp::SplitString.object()
        );
        assert!(!RegexOp::Start.object() && !RegexOp::Find.object());
        assert!(resolve(MATCHER, "find", &proto("(I)Z", 0)).is_none());
        let region = "(II)Ljava/util/regex/Matcher;";
        let range = resolve(MATCHER, "region", &proto(region, 2)).unwrap();
        assert!(!range.is_static && range.returns && range.argc == 3);
        assert!(RegexOp::Region.object() && RegexOp::ResetInput.object());
        assert!(!RegexOp::RegionStart.object() && !RegexOp::RegionEnd.object());
        assert!(resolve(MATCHER, "region", &proto(region, 1)).is_none());
        assert!(resolve(PATTERN, "region", &proto(region, 2)).is_none());
        assert!(resolve(MATCHER, "region", &proto("(II)I", 2)).is_none());
        assert!(resolve(MATCHER, "regionStart", &proto("()I", 1)).is_none());
        assert!(resolve(MATCHER, "regionEnd", &proto("()Z", 0)).is_none());
        assert!(target.is_static && target.returns && target.argc == 1);
        assert!(resolve(MATCHER, "compile", &method).is_none());
        assert!(
            resolve(
                PATTERN,
                "compile",
                &proto("(Ljava/lang/String;I)Ljava/util/regex/Pattern;", 2)
            )
            .is_none()
        );
        assert!(
            resolve(
                MATCHER,
                "group",
                &proto("(Ljava/lang/String;)Ljava/lang/String;", 1)
            )
            .is_none()
        );
        assert!(resolve(MATCHER, "find", &proto("()I", 0)).is_none());
        assert!(
            resolve(
                STRING,
                "split",
                &proto("(Ljava/lang/String;)[Ljava/lang/Object;", 1)
            )
            .is_none()
        );
    }
}

#[cfg(all(test, any(unix, windows)))]
fn check_imports(bytes: &[u8]) {
    let report = crate::AndroidApi::inspect_java(bytes).unwrap();
    assert_eq!(report.files, 1);
    let mut found = 0;
    for (method, supported) in report.methods {
        if method.starts_with("Ljava/util/regex/")
            || method.starts_with("Ljava/lang/String;->split(")
        {
            assert!(supported, "{method}");
            found += 1;
        }
    }
    assert_eq!(found, 6);
}

#[cfg(any(unix, windows))]
#[test]
fn signed_extract_resolves_all_regex_and_split_imports() {
    check_imports(include_bytes!("../../tests/extract/Extract.apk"));
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the original YouTubeLinkCopier 1.0 APK"]
fn youtube_link_copier_regex_imports_are_supported_without_running_the_application() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_YOUTUBE_LINK_COPIER_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 45927);
    check_imports(&bytes);
}

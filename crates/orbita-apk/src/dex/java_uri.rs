//! Only java.net.URI value operations. In particular no URL connections,
//! ContentResolver grants, native addresses, or callbacks into a URL handler.
use super::*;

pub(super) const CLASS: &str = "Ljava/net/URI;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JavaUriOp {
    Init,
    Create,
    IsAbsolute,
    IsOpaque,
    Port,
    Equals,
    Compare,
    Hash,
    ParseServer,
    Normalize,
    Resolve,
    ResolveText,
    Relativize,
    Text(Component, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Component {
    Full,
    Scheme,
    Host,
    Authority,
    UserInfo,
    Path,
    Query,
    Fragment,
    SchemeSpecific,
}

impl JavaUriOp {
    pub(super) fn accepts(self, code: u8) -> bool {
        match self {
            Self::Init => matches!(code, 0x70 | 0x76),
            Self::Create => matches!(code, 0x71 | 0x77),
            _ => matches!(code, 0x6e | 0x74),
        }
    }

    pub(super) fn object(self) -> bool {
        !matches!(
            self,
            Self::Init
                | Self::Port
                | Self::IsAbsolute
                | Self::IsOpaque
                | Self::Hash
                | Self::Compare
                | Self::Equals
        )
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use self::Component::*;
    use JavaUriOp::*;
    if owner != CLASS {
        return None;
    }
    let op = match (name, p.descriptor.as_str(), p.count) {
        ("<init>", "(Ljava/lang/String;)V", 1) => Init,
        ("create", "(Ljava/lang/String;)Ljava/net/URI;", 1) => Create,
        ("parseServerAuthority", "()Ljava/net/URI;", 0) => ParseServer,
        ("normalize", "()Ljava/net/URI;", 0) => Normalize,
        ("resolve", "(Ljava/net/URI;)Ljava/net/URI;", 1) => Resolve,
        ("resolve", "(Ljava/lang/String;)Ljava/net/URI;", 1) => ResolveText,
        ("relativize", "(Ljava/net/URI;)Ljava/net/URI;", 1) => Relativize,
        ("getPort", "()I", 0) => Port,
        ("hashCode", "()I", 0) => Hash,
        ("equals", "(Ljava/lang/Object;)Z", 1) => Equals,
        ("compareTo", "(Ljava/net/URI;)I" | "(Ljava/lang/Object;)I", 1) => Compare,
        ("isAbsolute", "()Z", 0) => IsAbsolute,
        ("isOpaque", "()Z", 0) => IsOpaque,
        (name, "()Ljava/lang/String;", 0) => match name {
            "toString" => Text(Full, false),
            "getScheme" => Text(Scheme, false),
            "getHost" => Text(Host, false),
            "getRawAuthority" => Text(Authority, false),
            "getAuthority" => Text(Authority, true),
            "getRawUserInfo" => Text(UserInfo, false),
            "getUserInfo" => Text(UserInfo, true),
            "getRawPath" => Text(Path, false),
            "getPath" => Text(Path, true),
            "getRawQuery" => Text(Query, false),
            "getQuery" => Text(Query, true),
            "getRawFragment" => Text(Fragment, false),
            "getFragment" => Text(Fragment, true),
            "getRawSchemeSpecificPart" => Text(SchemeSpecific, false),
            "getSchemeSpecificPart" => Text(SchemeSpecific, true),
            _ => return None,
        },
        _ => return None,
    };
    Some(Target {
        call: Call::JavaUri(op),
        argc: p.count + u8::from(op != Create),
        is_static: op == Create,
        returns: op != Init,
    })
}

#[cfg(test)]
mod tests {
    use super::Component;
    use super::*;
    use JavaUriOp::*;

    #[test]
    fn receiver_invocation_and_result_descriptors_are_exact() {
        let proto = |s: &str, n| Proto {
            descriptor: s.into(),
            count: n,
        };
        let init = proto("(Ljava/lang/String;)V", 1);
        let target = resolve(CLASS, "<init>", &init).unwrap();
        assert_eq!(target.call, Call::JavaUri(Init));
        assert!(!target.is_static && !target.returns && target.argc == 2);
        assert!(Init.accepts(0x70) && Init.accepts(0x76));
        assert!(!Init.accepts(0x6e) && !Init.accepts(0x71));
        assert!(Create.accepts(0x71) && Create.accepts(0x77));
        assert!(!Create.accepts(0x70));
        assert!(Port.accepts(0x6e) && Port.accepts(0x74));
        assert!(!Port.accepts(0x72));
        assert!(!IsAbsolute.object() && !Port.object());
        assert!(Text(Component::Scheme, false).object());
        assert!(!Equals.object() && !Hash.object() && !Compare.object());
        assert!(ResolveText.object() && Normalize.object() && Relativize.object());
        assert!(resolve(CLASS, "compareTo", &proto("(Ljava/net/URI;)I", 1)).is_some());
        assert!(resolve(CLASS, "equals", &proto("(Ljava/lang/Object;)Z", 1)).is_some());
        assert!(resolve(CLASS, "equals", &proto("(Ljava/net/URI;)Z", 1)).is_none());
        assert!(
            resolve(
                CLASS,
                "resolve",
                &proto("(Ljava/lang/String;)Ljava/net/URI;", 1)
            )
            .is_some()
        );
        assert!(
            resolve(
                CLASS,
                "resolve",
                &proto("(Ljava/lang/Object;)Ljava/net/URI;", 1)
            )
            .is_none()
        );
        assert!(resolve("Ljava/net/URL;", "<init>", &init).is_none());
        assert!(resolve("Landroid/net/Uri;", "<init>", &init).is_none());
        assert!(resolve(CLASS, "<init>", &proto("(Ljava/lang/Object;)V", 1)).is_none());
        assert!(resolve(CLASS, "getHost", &proto("()Ljava/lang/String;", 1)).is_none());
        assert!(resolve(CLASS, "getPort", &proto("()Z", 0)).is_none());
        assert!(resolve(CLASS, "toURL", &proto("()Ljava/net/URL;", 0)).is_none());
    }

    #[cfg(any(unix, windows))]
    fn imports(bytes: &[u8]) {
        let report = crate::AndroidApi::inspect_java(bytes).unwrap();
        assert_eq!(report.files, 1);
        let mut count = 0;
        for (method, supported) in report.methods {
            if method.starts_with("Ljava/net/URI;->") {
                assert!(supported, "{method}");
                count += 1;
            }
        }
        assert_eq!(count, 5);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn signed_address_resolves_every_used_uri_method() {
        imports(include_bytes!("../../tests/address/Address.apk"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    #[ignore = "requires the original YouTubeLinkCopier 1.0 APK"]
    fn youtube_link_copier_uri_methods_are_supported_without_app_execution() {
        extern crate std;
        let bytes =
            std::fs::read(std::env::var_os("ORBITA_YOUTUBE_LINK_COPIER_APK").unwrap()).unwrap();
        assert_eq!(bytes.len(), 45927);
        imports(&bytes);
    }
}

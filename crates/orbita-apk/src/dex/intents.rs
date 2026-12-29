//! Activity targets stay inside the same package. ACTION_VIEW and ACTION_SEND
//! can request a trusted dialog on a foreground tap. No component lookup or
//! system action runs here.
pub(super) mod bundle;
use super::{ACTIVITY, CONTEXT, LIST_ACTIVITY};

pub(crate) const OPEN_DOCUMENT: &str = "android.intent.action.OPEN_DOCUMENT";
pub(crate) const OPENABLE: &str = "android.intent.category.OPENABLE";
pub(super) const INTENT: &str = "Landroid/content/Intent;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UriPart {
    Scheme,
    Authority,
    Host,
    Path,
    EncodedPath,
    LastSegment,
    Query,
    Parameter,
    Fragment,
    Specific,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Navigation {
    Bundle(bundle::BundleOp),
    Init,
    BuildRoot,
    BuildDocument,
    Copy,
    AddFlags,
    SetPackage,
    SetClassName,
    Resolve,
    LaunchIntent,
    ParseUri,
    UriText,
    EncodeUri,
    DecodeUri,
    ReadUri(UriPart),
    ReadAction,
    ReadData,
    ReadType,
    InitView,
    InitEmpty,
    InitAction,
    CreateChooser,
    SetAction,
    SetType,
    AddCategory,
    StartForResult,
    SetData,
    SetDataType,
    Start,
    Finish,
    Current,
    PutText,
    PutSequence,
    PutInt,
    PutFlag,
    ReadText,
    ReadInt,
    ReadFlag,
    Contains,
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, descriptor: &str) -> Option<Navigation> {
    use Navigation::*;
    if let Some(op) = bundle::resolve(owner, name, descriptor) {
        return Some(Bundle(op));
    }
    let activity = own || matches!(owner, ACTIVITY | LIST_ACTIVITY);
    const DOCUMENTS: &str = "Landroid/provider/DocumentsContract;";
    const URI: &str = "(Ljava/lang/String;Ljava/lang/String;)Landroid/net/Uri;";
    Some(match (owner, name, descriptor) {
        (DOCUMENTS, "buildRootUri", URI) => BuildRoot,
        (DOCUMENTS, "buildDocumentUri", URI) => BuildDocument,
        (INTENT, "<init>", "(Landroid/content/Intent;)V") => Copy,
        (INTENT, "addFlags", "(I)Landroid/content/Intent;") => AddFlags,
        (INTENT, "setPackage", "(Ljava/lang/String;)Landroid/content/Intent;") => SetPackage,
        (
            INTENT,
            "resolveActivity",
            "(Landroid/content/pm/PackageManager;)Landroid/content/ComponentName;",
        ) => Resolve,
        (
            "Landroid/content/pm/PackageManager;",
            "getLaunchIntentForPackage",
            "(Ljava/lang/String;)Landroid/content/Intent;",
        ) => LaunchIntent,
        ("Landroid/net/Uri;", "parse", "(Ljava/lang/String;)Landroid/net/Uri;") => ParseUri,
        ("Landroid/net/Uri;", "toString", "()Ljava/lang/String;") => UriText,
        ("Landroid/net/Uri;", "encode", "(Ljava/lang/String;)Ljava/lang/String;") => EncodeUri,
        ("Landroid/net/Uri;", "decode", "(Ljava/lang/String;)Ljava/lang/String;") => DecodeUri,
        ("Landroid/net/Uri;", "getQueryParameter", "(Ljava/lang/String;)Ljava/lang/String;") => {
            ReadUri(UriPart::Parameter)
        }
        ("Landroid/net/Uri;", method, "()Ljava/lang/String;") => ReadUri(match method {
            "getScheme" => UriPart::Scheme,
            "getAuthority" => UriPart::Authority,
            "getHost" => UriPart::Host,
            "getPath" => UriPart::Path,
            "getEncodedPath" => UriPart::EncodedPath,
            "getLastPathSegment" => UriPart::LastSegment,
            "getQuery" => UriPart::Query,
            "getFragment" => UriPart::Fragment,
            "getSchemeSpecificPart" => UriPart::Specific,
            _ => return None,
        }),
        (
            INTENT,
            "setClassName",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
        ) => SetClassName,
        (INTENT, "getAction", "()Ljava/lang/String;") => ReadAction,
        (INTENT, "getData", "()Landroid/net/Uri;") => ReadData,
        (INTENT, "getType", "()Ljava/lang/String;") => ReadType,
        (INTENT, "<init>", "(Ljava/lang/String;Landroid/net/Uri;)V") => InitView,
        (INTENT, "<init>", "()V") => InitEmpty,
        (INTENT, "<init>", "(Ljava/lang/String;)V") => InitAction,
        (
            INTENT,
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
        ) => CreateChooser,
        (INTENT, "setType", "(Ljava/lang/String;)Landroid/content/Intent;") => SetType,
        (INTENT, "addCategory", "(Ljava/lang/String;)Landroid/content/Intent;") => AddCategory,
        (_, "startActivityForResult", "(Landroid/content/Intent;I)V") if activity => StartForResult,
        (INTENT, "setAction", "(Ljava/lang/String;)Landroid/content/Intent;") => SetAction,
        (INTENT, "setData", "(Landroid/net/Uri;)Landroid/content/Intent;") => SetData,
        (
            INTENT,
            "setDataAndType",
            "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
        ) => SetDataType,
        (INTENT, "<init>", "(Landroid/content/Context;Ljava/lang/Class;)V") => Init,
        (
            INTENT,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/CharSequence;)Landroid/content/Intent;",
        ) => PutSequence,
        (INTENT, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;") => {
            PutText
        }
        (INTENT, "putExtra", "(Ljava/lang/String;I)Landroid/content/Intent;") => PutInt,
        (INTENT, "putExtra", "(Ljava/lang/String;Z)Landroid/content/Intent;") => PutFlag,
        (INTENT, "getCharSequenceExtra", "(Ljava/lang/String;)Ljava/lang/CharSequence;")
        | (INTENT, "getStringExtra", "(Ljava/lang/String;)Ljava/lang/String;") => ReadText,
        (INTENT, "getIntExtra", "(Ljava/lang/String;I)I") => ReadInt,
        (INTENT, "getBooleanExtra", "(Ljava/lang/String;Z)Z") => ReadFlag,
        (INTENT, "hasExtra", "(Ljava/lang/String;)Z") => Contains,
        (_, "getIntent", "()Landroid/content/Intent;") if activity => Current,
        (_, "startActivity", "(Landroid/content/Intent;)V") if activity || owner == CONTEXT => {
            Start
        }
        (_, "finish", "()V") if activity => Finish,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{Call, Op, Proto, Ref, Target, WebCall, Widths, code::Compiler};

    #[test]
    fn create_chooser_requires_two_arguments_and_a_static_invoke() {
        let descriptor =
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;";
        let proto = Proto {
            descriptor: descriptor.into(),
            count: 2,
        };
        let target = Target::framework(INTENT, false, "createChooser", &proto).unwrap();
        assert!(target.is_static && target.returns && target.argc == 2);
        assert_eq!(target.call, Call::Navigate(Navigation::CreateChooser));
        assert!(resolve(ACTIVITY, true, "createChooser", descriptor).is_none());
        for invalid in [
            "(Landroid/content/Intent;Ljava/lang/String;)Landroid/content/Intent;",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)V",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;Landroid/content/IntentSender;)Landroid/content/Intent;",
        ] {
            assert!(resolve(INTENT, false, "createChooser", invalid).is_none());
            let invalid = Proto {
                descriptor: invalid.into(),
                count: 2,
            };
            assert!(Target::framework(INTENT, false, "createChooser", &invalid).is_err());
        }
        let compile = |op: u16, registers: u16, file_callback| {
            let words = [op, 0, registers, 0x020c, 0x000e]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<alloc::vec::Vec<_>>();
            Compiler {
                owner: 0,
                listeners: &Default::default(),
                instances: &Default::default(),
                method: 0,
                client: None,
                client_init: None,
                launcher: 0,
                file_callback,
                screens: &Default::default(),
                application: None,
                methods: &[Ref {
                    class: 1,
                    name: 0,
                    signature: 0,
                }],
                field_owners: &[],
                inherited: None,
                words: &words,
                registers: 3,
                outs: 2,
                types: &[],
                targets: &[target],
                fields: &[],
                strings: &[],
                returns: false,
                wide_return: false,
                widths: &[Widths::default()],
            }
            .compile(None)
            .map(|(ops, _)| ops)
        };
        for (opcode, registers) in [(0x2071, 0x10), (0x0277, 0)] {
            assert!(matches!(
                compile(opcode, registers, false).unwrap().as_slice(),
                [
                    Op::Invoke {
                        argc: 2,
                        target: Call::Navigate(Navigation::CreateChooser),
                        ..
                    },
                    Op::Result(2),
                    Op::Return(None)
                ]
            ));
            assert!(matches!(
                compile(opcode, registers, true).unwrap()[0],
                Op::Invoke {
                    target: Call::Web(WebCall::Denied),
                    argc: 2,
                    ..
                }
            ));
        }
        for (opcode, registers) in [(0x206e, 0x10), (0x0274, 0), (0x1071, 0), (0x0277, 2)] {
            assert_eq!(
                compile(opcode, registers, false).unwrap_err(),
                crate::Error::Dex
            );
        }
    }
}

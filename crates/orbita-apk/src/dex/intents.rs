//! Activity targets stay inside the same package. ACTION_VIEW can supply
//! untrusted URI text to a caller that handles foreground taps explicitly.
//! No component lookup or system action runs here.
pub(super) mod bundle;
use super::{ACTIVITY, CONTEXT, LIST_ACTIVITY};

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
        )
        | (INTENT, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;") => {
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

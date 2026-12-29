//! Android's drag receiver sees only the current event and its scoped clip.
use super::{Navigation, UriPart};

const EVENT: &str = "Landroid/view/DragEvent;";
const DESCRIPTION: &str = "Landroid/content/ClipDescription;";
const CLIP: &str = "Landroid/content/ClipData;";
const ITEM: &str = "Landroid/content/ClipData$Item;";
const RESOLVER: &str = "Landroid/content/ContentResolver;";
const CURSOR: &str = "Landroid/database/Cursor;";
pub(super) const CLOSEABLE: &str = "Ljava/io/Closeable;";
const STREAM: &str = "Ljava/io/InputStream;";
const ASSET: &str = "Landroid/content/res/AssetFileDescriptor;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CursorOp {
    First,
    Count,
    Column,
    Text,
    Int,
    Long,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DropOp {
    Action,
    Result,
    Local,
    Description,
    Data,
    Count,
    ItemAt,
    MimeCount,
    MimeAt,
    HasMime,
    Uri,
    Text,
    Coerce,
    Scheme,
    Path,
    String,
    Type,
    Query,
    Projection,
    Cursor(CursorOp),
    Open,
    OpenAsset,
    AssetLength,
    AssetInput,
    CloseAsset,
    Available,
    Read,
    ReadBlock,
    Close,
}

impl DropOp {
    // Uri methods resolve once in intents. Only opaque, system-issued
    // receivers can select these grant-specific implementations.
    pub(crate) fn granted_uri(op: Navigation) -> Option<Self> {
        Some(match op {
            Navigation::ReadUri(UriPart::Scheme) => Self::Scheme,
            Navigation::ReadUri(UriPart::Path) => Self::Path,
            Navigation::UriText => Self::String,
            _ => return None,
        })
    }
}

pub(super) fn resolve(owner: &str, name: &str, proto: &str) -> Option<DropOp> {
    use DropOp::*;
    Some(match (owner, name, proto) {
        (EVENT, "getAction", "()I") => Action,
        (EVENT, "getResult", "()Z") => Result,
        (EVENT, "getLocalState", "()Ljava/lang/Object;") => Local,
        (EVENT, "getClipDescription", "()Landroid/content/ClipDescription;") => Description,
        (CLIP, "getDescription", "()Landroid/content/ClipDescription;") => Description,
        (EVENT, "getClipData", "()Landroid/content/ClipData;") => Data,
        (DESCRIPTION, "getMimeTypeCount", "()I") => MimeCount,
        (DESCRIPTION, "getMimeType", "(I)Ljava/lang/String;") => MimeAt,
        (DESCRIPTION, "hasMimeType", "(Ljava/lang/String;)Z") => HasMime,
        (CLIP, "getItemCount", "()I") => Count,
        (CLIP, "getItemAt", "(I)Landroid/content/ClipData$Item;") => ItemAt,
        (ITEM, "getUri", "()Landroid/net/Uri;") => Uri,
        (ITEM, "getText", "()Ljava/lang/CharSequence;") => Text,
        (ITEM, "coerceToText", "(Landroid/content/Context;)Ljava/lang/CharSequence;") => Coerce,
        (RESOLVER, "getType", "(Landroid/net/Uri;)Ljava/lang/String;") => Type,
        (
            RESOLVER,
            "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
        ) => Query,
        (CURSOR, "moveToFirst", "()Z") => Cursor(CursorOp::First),
        (CURSOR, "getCount", "()I") => Cursor(CursorOp::Count),
        (CURSOR, "getColumnIndex", "(Ljava/lang/String;)I") => Cursor(CursorOp::Column),
        (CURSOR, "getString", "(I)Ljava/lang/String;") => Cursor(CursorOp::Text),
        (CURSOR, "getInt", "(I)I") => Cursor(CursorOp::Int),
        (CURSOR, "getLong", "(I)J") => Cursor(CursorOp::Long),
        (CURSOR, "close", "()V") => Cursor(CursorOp::Close),
        (RESOLVER, "openInputStream", "(Landroid/net/Uri;)Ljava/io/InputStream;") => Open,
        (
            RESOLVER,
            "openAssetFileDescriptor",
            "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/res/AssetFileDescriptor;",
        ) => OpenAsset,
        (ASSET, "getLength" | "getDeclaredLength", "()J") => AssetLength,
        (ASSET, "createInputStream", "()Ljava/io/FileInputStream;") => AssetInput,
        (ASSET, "close", "()V") => CloseAsset,
        (STREAM, "available", "()I") => Available,
        (STREAM, "read", "()I") => Read,
        (STREAM, "read", "([B)I" | "([BII)I") => ReadBlock,
        (STREAM | CLOSEABLE, "close", "()V") => Close,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{Call, Op, Proto, Target};
    use crate::{Activity, ExternalIntent, Package, Preferences};

    #[test]
    fn parsed_uri_accessors_follow_the_framework_resolver_in_a_click() {
        let address = "https://example.org/a/%D0%94.apk?tag=1";
        for (name, title) in [
            ("getScheme", "https"),
            ("getPath", "/a/Д.apk"),
            ("toString", address),
        ] {
            let package =
                Package::inspect(include_bytes!("../../tests/details/Details.apk").to_vec())
                    .unwrap();
            package.installable().unwrap();
            // Exercise the same D8 callback and Uri.parse for three other
            // zero-argument string accessors. Only the resolved getHost
            // call in the test program changes. The APK stays untouched.
            let mut program = package.program.unwrap();
            let click = program.screens[&program.entry].click.unwrap();
            let handler = program.methods[click].as_mut().unwrap();
            let host = Call::Navigate(Navigation::ReadUri(UriPart::Host));
            let slot = handler.ops.iter_mut().find_map(|op| match op {
                Op::Invoke {
                    target, argc: 1, ..
                } if *target == host => Some(target),
                _ => None,
            });
            let proto = Proto {
                descriptor: "()Ljava/lang/String;".into(),
                count: 0,
            };
            let resolved = Target::framework("Landroid/net/Uri;", false, name, &proto).unwrap();
            assert!(!resolved.is_static && resolved.returns && resolved.argc == 1);
            *slot.unwrap() = resolved.call;
            let mut app = Activity::new(program, Preferences::default()).unwrap();
            app.replace_text(2, address).unwrap();
            let Some(ExternalIntent::Download(request)) = app.click_for_handoff(3).unwrap() else {
                panic!("expected a download request");
            };
            assert_eq!(request.title.as_deref(), Some(title));
            assert_eq!(request.description.as_deref(), Some("Д.apk"));
            assert_eq!(&*request.url, address);
            assert!(!app.retains_archive());
        }
    }
}

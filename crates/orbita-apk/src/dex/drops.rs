//! Android's drag receiver sees only the current event and its scoped clip.
const EVENT: &str = "Landroid/view/DragEvent;";
const DESCRIPTION: &str = "Landroid/content/ClipDescription;";
const CLIP: &str = "Landroid/content/ClipData;";
const ITEM: &str = "Landroid/content/ClipData$Item;";
const URI: &str = "Landroid/net/Uri;";
const RESOLVER: &str = "Landroid/content/ContentResolver;";
const STREAM: &str = "Ljava/io/InputStream;";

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
    Open,
    Available,
    Read,
    ReadBlock,
    Close,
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
        (URI, "getPath", "()Ljava/lang/String;") => Path,
        (URI, "getScheme", "()Ljava/lang/String;") => Scheme,
        (URI, "toString", "()Ljava/lang/String;") => String,
        (RESOLVER, "getType", "(Landroid/net/Uri;)Ljava/lang/String;") => Type,
        (RESOLVER, "openInputStream", "(Landroid/net/Uri;)Ljava/io/InputStream;") => Open,
        (STREAM, "available", "()I") => Available,
        (STREAM, "read", "()I") => Read,
        (STREAM, "read", "([B)I" | "([BII)I") => ReadBlock,
        (STREAM, "close", "()V") => Close,
        _ => return None,
    })
}

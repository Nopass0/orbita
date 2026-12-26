//! Scalar Android Bundle operations. No parcels, binders, handles or files.
use super::INTENT;
pub(in crate::dex) const CLASS: &str = "Landroid/os/Bundle;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BundleOp {
    Init,
    Capacity,
    Copy,
    Size,
    Empty,
    Clear,
    Contains,
    Remove,
    Merge,
    PutInt,
    PutFlag,
    PutText,
    ReadInt,
    ReadFlag,
    ReadText,
    RemoveExtra,
    PutExtras,
    ReplaceExtras,
    ReadClip,
}

pub(super) fn resolve(owner: &str, name: &str, descriptor: &str) -> Option<BundleOp> {
    use BundleOp::*;
    Some(match (owner, name, descriptor) {
        (CLASS, "<init>", "()V") => Init,
        (CLASS, "<init>", "(I)V") => Capacity,
        (CLASS, "<init>", "(Landroid/os/Bundle;)V") => Copy,
        (CLASS, "size", "()I") => Size,
        (CLASS, "isEmpty", "()Z") => Empty,
        (CLASS, "clear", "()V") => Clear,
        (CLASS, "containsKey", "(Ljava/lang/String;)Z") => Contains,
        (CLASS, "remove", "(Ljava/lang/String;)V") => Remove,
        (CLASS, "putAll", "(Landroid/os/Bundle;)V") => Merge,
        (CLASS, "putInt", "(Ljava/lang/String;I)V") => PutInt,
        (CLASS, "putBoolean", "(Ljava/lang/String;Z)V") => PutFlag,
        (CLASS, "putString", "(Ljava/lang/String;Ljava/lang/String;)V")
        | (CLASS, "putCharSequence", "(Ljava/lang/String;Ljava/lang/CharSequence;)V") => PutText,
        (CLASS, "getInt", "(Ljava/lang/String;)I" | "(Ljava/lang/String;I)I") => ReadInt,
        (CLASS, "getBoolean", "(Ljava/lang/String;)Z" | "(Ljava/lang/String;Z)Z") => ReadFlag,
        (
            CLASS,
            "getString",
            "(Ljava/lang/String;)Ljava/lang/String;"
            | "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        )
        | (
            CLASS,
            "getCharSequence",
            "(Ljava/lang/String;)Ljava/lang/CharSequence;"
            | "(Ljava/lang/String;Ljava/lang/CharSequence;)Ljava/lang/CharSequence;",
        ) => ReadText,
        (INTENT, "removeExtra", "(Ljava/lang/String;)V") => RemoveExtra,
        (INTENT, "putExtras", "(Landroid/os/Bundle;)Landroid/content/Intent;") => PutExtras,
        (INTENT, "replaceExtras", "(Landroid/os/Bundle;)Landroid/content/Intent;") => ReplaceExtras,
        (INTENT, "getClipData", "()Landroid/content/ClipData;") => ReadClip,
        _ => return None,
    })
}

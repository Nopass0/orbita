//! The supported SharedPreferences signatures. No dynamic service lookup.
use super::*;
pub(super) const STORE: &str = "Landroid/content/SharedPreferences;";
const EDITOR: &str = "Landroid/content/SharedPreferences$Editor;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    Open,
    Int,
    Flag,
    Text,
    Contains,
    Edit,
    PutInt,
    PutFlag,
    PutText,
    Erase,
    Clear,
    Apply,
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, signature: &str) -> Option<Access> {
    use Access::*;
    Some(match (owner, name, signature) {
        (_, "getSharedPreferences", "(Ljava/lang/String;I)Landroid/content/SharedPreferences;")
            if own || matches!(owner, ACTIVITY | CONTEXT | LIST_ACTIVITY | APPLICATION) =>
        {
            Open
        }
        (STORE, "getInt", "(Ljava/lang/String;I)I") => Int,
        (STORE, "getBoolean", "(Ljava/lang/String;Z)Z") => Flag,
        (STORE, "getString", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;") => Text,
        (STORE, "contains", "(Ljava/lang/String;)Z") => Contains,
        (STORE, "edit", "()Landroid/content/SharedPreferences$Editor;") => Edit,
        (EDITOR, "putInt", "(Ljava/lang/String;I)Landroid/content/SharedPreferences$Editor;") => {
            PutInt
        }
        (
            EDITOR,
            "putBoolean",
            "(Ljava/lang/String;Z)Landroid/content/SharedPreferences$Editor;",
        ) => PutFlag,
        (
            EDITOR,
            "putString",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/SharedPreferences$Editor;",
        ) => PutText,
        (EDITOR, "remove", "(Ljava/lang/String;)Landroid/content/SharedPreferences$Editor;") => {
            Erase
        }
        (EDITOR, "clear", "()Landroid/content/SharedPreferences$Editor;") => Clear,
        (EDITOR, "apply", "()V") => Apply,
        _ => return None,
    })
}

//! The supported SharedPreferences signatures. No dynamic service lookup.
use super::*;
pub(super) const STORE: &str = "Landroid/content/SharedPreferences;";
const MANAGER: &str = "Landroid/preference/PreferenceManager;";
pub(super) const LISTENER: &str =
    "Landroid/content/SharedPreferences$OnSharedPreferenceChangeListener;";
pub(super) const CALLBACK: &str = "(Landroid/content/SharedPreferences;Ljava/lang/String;)V";
const OBSERVER: &str = "(Landroid/content/SharedPreferences$OnSharedPreferenceChangeListener;)V";
const EDITOR: &str = "Landroid/content/SharedPreferences$Editor;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    Open,
    DefaultStore,
    DefaultName,
    Register,
    Unregister,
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

impl Access {
    pub(super) fn accepts_invoke(self, opcode: u8) -> bool {
        match self {
            // A concrete Activity can also call the inherited Context method.
            Self::Open => matches!(opcode, 0x6e | 0x6f | 0x74 | 0x75),
            Self::DefaultStore | Self::DefaultName => matches!(opcode, 0x71 | 0x77),
            // Both SharedPreferences and its Editor are interfaces.
            _ => matches!(opcode, 0x72 | 0x78),
        }
    }
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, signature: &str) -> Option<Access> {
    use Access::*;
    Some(match (owner, name, signature) {
        (
            MANAGER,
            "getDefaultSharedPreferences",
            "(Landroid/content/Context;)Landroid/content/SharedPreferences;",
        ) => DefaultStore,
        (
            MANAGER,
            "getDefaultSharedPreferencesName",
            "(Landroid/content/Context;)Ljava/lang/String;",
        ) => DefaultName,
        (_, "getSharedPreferences", "(Ljava/lang/String;I)Landroid/content/SharedPreferences;")
            if context_owner(owner, own) =>
        {
            Open
        }
        (STORE, "registerOnSharedPreferenceChangeListener", OBSERVER) => Register,
        (STORE, "unregisterOnSharedPreferenceChangeListener", OBSERVER) => Unregister,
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

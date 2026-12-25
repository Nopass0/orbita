//! Narrow Android explicit Intent contract. Only a class literal from this
//! package can target a screen. No action strings, component names or URLs.
use super::{ACTIVITY, CONTEXT, LIST_ACTIVITY};

pub(super) const INTENT: &str = "Landroid/content/Intent;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Navigation {
    Init,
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
    let activity = own || matches!(owner, ACTIVITY | LIST_ACTIVITY);
    Some(match (owner, name, descriptor) {
        (INTENT, "<init>", "(Landroid/content/Context;Ljava/lang/Class;)V") => Init,
        (INTENT, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;") => {
            PutText
        }
        (INTENT, "putExtra", "(Ljava/lang/String;I)Landroid/content/Intent;") => PutInt,
        (INTENT, "putExtra", "(Ljava/lang/String;Z)Landroid/content/Intent;") => PutFlag,
        (INTENT, "getStringExtra", "(Ljava/lang/String;)Ljava/lang/String;") => ReadText,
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

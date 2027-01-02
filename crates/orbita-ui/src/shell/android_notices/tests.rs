use super::*;
use crate::system::DemoSystem;
use alloc::vec;

const OLD: FileSnapshot = FileSnapshot::new(23, 1, 480);
const NEW: FileSnapshot = FileSnapshot::new(23, 2, 480);

fn key(tag: Option<&str>, id: i32) -> NotificationKey {
    NotificationKey {
        tag: tag.map(Into::into),
        id,
    }
}

fn post(tag: Option<&str>, id: i32, silent: bool) -> NotificationChange {
    NotificationChange::Post {
        key: key(tag, id),
        title: "Summary".into(),
        body: "First line\nSecond line".into(),
        silent,
        auto_cancel: true,
        action: None,
    }
}

#[test]
fn tags_null_tags_sign_and_reinstallations_never_share_an_android_key() {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.deliver_android(
        1,
        "one".into(),
        OLD,
        vec![
            post(None, -1, false),
            post(Some(""), -1, false),
            post(None, 1, false),
        ],
    );
    d.deliver_android(2, "two".into(), OLD, vec![post(None, -1, false)]);
    d.deliver_android(1, "one".into(), NEW, vec![post(None, -1, false)]);
    assert_eq!(d.notices.len(), 5);
    d.deliver_android(
        1,
        "one".into(),
        OLD,
        vec![NotificationChange::Cancel(key(None, -1))],
    );
    assert_eq!(d.notices.len(), 4);
    assert!(
        d.notices
            .iter()
            .any(|n| n.android.as_ref().unwrap().key == key(Some(""), -1))
    );
    d.deliver_android(1, "one".into(), OLD, vec![NotificationChange::CancelAll]);
    assert_eq!(d.notices.len(), 2);
    assert!(d.notices.iter().any(|n| n.title == "two · Summary"));
    assert!(
        d.notices
            .iter()
            .any(|n| n.android.as_ref().unwrap().stamp == NEW)
    );
    assert!(
        d.toasts
            .iter()
            .all(|id| d.notices.iter().any(|n| n.id == *id))
    );
}

#[test]
fn android_replacement_keeps_the_shell_id_and_silent_updates_drop_the_toast() {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.deliver_android(6, "app".into(), NEW, vec![post(None, 0, false)]);
    let id = d.notices[0].id;
    assert_eq!(d.toasts, [id]);
    d.deliver_android(7, "app".into(), NEW, vec![post(None, 0, true)]);
    assert!(d.toasts.is_empty());
    assert_eq!(d.notices.len(), 1);
    assert_eq!(d.notices[0].id, id);
    assert_eq!(d.notices[0].android.as_ref().unwrap().window, 7);
    let focused = d.focused;
    d.focus_android_notice(id);
    assert_eq!(d.focused, focused);
    assert_eq!(d.notices.len(), 1);
    d.settings.dnd = true;
    d.deliver_android(7, "app".into(), NEW, vec![post(None, 1, false)]);
    assert!(d.toasts.is_empty());
    assert_eq!(d.notices.len(), 2);
}

#[test]
fn policy_rechecked_at_delivery_and_per_install_history_limit_excludes_other_apps() {
    let mut d = Desktop::new(DemoSystem::boxed());
    let mut invalid = post(None, 0, false);
    if let NotificationChange::Post { title, .. } = &mut invalid {
        *title = "A\u{202e}B".into();
    }
    d.deliver_android(1, "app".into(), NEW, vec![invalid]);
    assert!(d.notices.is_empty());
    for i in 0..20 {
        d.deliver_android(1, "app".into(), NEW, vec![post(None, i, false)]);
    }
    d.deliver_android(2, "other".into(), OLD, vec![post(None, 0, true)]);
    assert_eq!(d.notices.len(), 9);
    d.settings.blocked_notices = APK_NOTICES;
    d.deliver_android(1, "app".into(), NEW, vec![NotificationChange::CancelAll]);
    d.deliver_android(1, "app".into(), NEW, vec![post(None, 0, false)]);
    assert_eq!(d.notices.len(), 1);
    assert!(d.toasts.is_empty());
}

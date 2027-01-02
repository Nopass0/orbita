use super::*;
use crate::Package;

const APK: &[u8] = include_bytes!("../../../tests/notices/Notices.apk");

fn package() -> Package {
    let p = Package::inspect(APK.to_vec()).unwrap().with_language("en");
    p.installable().unwrap();
    p
}

fn key() -> NotificationKey {
    NotificationKey { tag: None, id: 52 }
}

fn parcel(body: &str) -> NotificationChange {
    NotificationChange::Post {
        key: key(),
        title: Arc::from("Parcel"),
        body: Arc::from(body),
        auto_cancel: false,
        action: None,
        silent: false,
    }
}

#[test]
fn ordinary_android_callbacks_use_a_temporary_grant_and_one_application_key() {
    let mut app = package().launch().unwrap();
    assert_eq!(app.views()[0].text, "Parcel delivery");
    assert!(app.notifications_declared());
    assert!(!app.notifications_enabled());
    assert!(app.take_notification_changes().is_empty());
    app.click(1).unwrap();
    assert_eq!(app.notification_request(), Some(13));
    assert!(app.camera_permission(true).is_err());
    assert!(app.click(1).is_err());
    app.notification_permission(true).unwrap();
    assert!(app.notifications_enabled());
    assert!(app.notification_permission(true).is_err());
    assert_eq!(app.views()[0].text, "Ready for pickup");
    assert_eq!(
        app.take_notification_changes(),
        [parcel("Ready for pickup")]
    );
    assert!(app.take_notification_changes().is_empty());
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "Parcel collected");
    assert_eq!(
        app.take_notification_changes(),
        [parcel("Parcel collected")]
    );
    app.click(3).unwrap();
    assert_eq!(
        app.take_notification_changes(),
        [NotificationChange::Cancel(key())]
    );
    app.click(4).unwrap();
    assert_eq!(
        app.take_notification_changes(),
        [NotificationChange::CancelAll]
    );
}

#[test]
fn denial_and_revocation_do_not_post_or_allow_a_stale_reply() {
    let mut app = package().launch().unwrap();
    assert!(app.notification_permission(true).is_err());
    app.click(1).unwrap();
    app.notification_permission(false).unwrap();
    assert_eq!(app.views()[0].text, "Denied");
    assert!(!app.notifications_enabled());
    assert!(app.take_notification_changes().is_empty());
    app.click(2).unwrap();
    assert_eq!(app.notification_request(), Some(14));
    app.revoke_notifications();
    assert!(app.notification_permission(true).is_err());
    app.click(2).unwrap();
    app.notification_permission(true).unwrap();
    assert_eq!(app.views()[0].text, "Parcel collected");
    app.revoke_notifications();
    assert!(!app.notifications_enabled());
    assert!(app.take_notification_changes().is_empty());
    app.click(1).unwrap();
    assert_eq!(app.notification_request(), Some(13));
}

#[test]
fn a_missing_manifest_permission_cannot_be_overridden_by_the_host() {
    let mut p = package();
    p.program.as_mut().unwrap().notices_declared = false;
    let mut app = p.launch().unwrap();
    app.click(1).unwrap();
    assert!(!app.notifications_declared());
    assert!(app.notification_permission(true).is_err());
    assert!(!app.notifications_enabled());
    assert!(app.take_notification_changes().is_empty());
    app.click(1).unwrap();
    app.notification_permission(false).unwrap();
    assert_eq!(app.views()[0].text, "Denied");
}

#[test]
fn notification_messages_and_channels_have_independent_quotas() {
    let mut state = Delivery::default();
    for i in 0..CHANNEL_LIMIT {
        state
            .register(&Channel {
                id: Arc::from(i.to_string()),
                importance: 1,
            })
            .unwrap();
    }
    state
        .register(&Channel {
            id: Arc::from("0"),
            importance: 5,
        })
        .unwrap();
    assert_eq!(state.channels[0].importance, 1);
    assert_eq!(
        state.register(&Channel {
            id: Arc::from("last"),
            importance: 5
        }),
        Err(Error::Budget)
    );
    for i in 0..CHANGE_LIMIT {
        state
            .enqueue(NotificationChange::Cancel(NotificationKey {
                tag: None,
                id: i as i32,
            }))
            .unwrap();
    }
    assert_eq!(state.enqueue(parcel("overflow")), Err(Error::Budget));
    let mut drafts = Drafts::default();
    for _ in 0..LOCAL_LIMIT {
        drafts.builder().unwrap();
    }
    assert_eq!(drafts.channel(), Err(Error::Budget));
}

#[test]
fn untrusted_notification_text_has_a_byte_limit_and_no_direction_controls() {
    assert!(safe(&"я".repeat(80), 160, false));
    assert!(!safe(&"я".repeat(81), 160, false));
    for c in [
        "\r", "\0", "\u{202e}", "\u{061c}", "\u{200e}", "\u{2066}", "\u{2029}",
    ] {
        assert!(!safe(c, 160, false));
        assert!(!safe(c, 1024, true));
    }
    assert!(safe("a\nb", 1024, true));
    assert!(!safe("a\nb", 160, false));
}

#[test]
fn posts_are_snapshots_and_never_alias_uninitialised_or_wrong_objects() {
    use NotificationOp::*;
    use Value::{Int, NotificationManager as Manager, Platform as Text};
    let mut app = package().launch().unwrap();
    let state = &mut app.state;
    let mut budget = Budget::new(state).unwrap();
    let builder = budget.notices.builder().unwrap();
    let channel = budget.notices.channel().unwrap();
    let mut call =
        |op, args: &[Value]| state.notification_call(&app.program, op, args, &mut budget);
    assert!(call(Build, &[builder]).is_err());
    assert!(call(InitBuilder, &[channel, Value::This, Text("parcels")]).is_err());
    assert!(call(CreateChannel, &[Manager, builder]).is_err());
    let init = [builder, Value::This, Text("parcels")];
    call(InitBuilder, &init).unwrap();
    assert!(call(InitBuilder, &init).is_err());
    assert!(call(SmallIcon, &[builder, Int(0)]).is_err());
    call(SmallIcon, &[builder, Int(7)]).unwrap();
    assert!(call(Build, &[builder]).is_err());
    call(Title, &[builder, Text("Parcel")]).unwrap();
    call(Body, &[builder, Text("Arriving")]).unwrap();
    call(AutoCancel, &[builder, Int(1)]).unwrap();
    let snapshot = call(Build, &[builder]).unwrap().unwrap();
    call(Body, &[builder, Text("Delivered")]).unwrap();
    assert!(call(Title, &[snapshot, Text("Changed")]).is_err());
    assert!(call(Notify, &[Manager, Int(52), builder]).is_err());
    call(Notify, &[Manager, Int(52), snapshot]).unwrap();
    assert!(state.notices.outbox.is_empty());
    state.notices.granted = true;
    let mut call =
        |op, args: &[Value]| state.notification_call(&app.program, op, args, &mut budget);
    call(Notify, &[Manager, Int(0), Int(52), snapshot]).unwrap();
    call(Notify, &[Manager, Text(""), Int(52), snapshot]).unwrap();
    call(Cancel, &[Manager, Text(""), Int(52)]).unwrap();
    assert_eq!(
        state.notices.outbox,
        [
            NotificationChange::Post {
                key: key(),
                title: Arc::from("Parcel"),
                body: Arc::from("Arriving"),
                auto_cancel: true,
                action: None,
                silent: false,
            },
            NotificationChange::Cancel(NotificationKey {
                tag: Some(Arc::from("")),
                id: 52
            })
        ]
    );
    state
        .notices
        .enqueue(NotificationChange::CancelAll)
        .unwrap();
    state.notices.enqueue(parcel("X")).unwrap();
    state.notices.enqueue(parcel("Y")).unwrap();
    assert_eq!(
        state.notices.outbox,
        [NotificationChange::CancelAll, parcel("Y")]
    );
}

#[test]
fn the_registered_importance_controls_posting_and_unknown_channels_fail_closed() {
    let mut app = package().launch().unwrap();
    let state = &mut app.state;
    state.notices.granted = true;
    for (importance, expected) in [
        (0, None),
        (1, Some(true)),
        (2, Some(true)),
        (3, Some(false)),
        (5, Some(false)),
    ] {
        let mut budget = Budget::new(state).unwrap();
        let slot = budget
            .notices
            .push(Local::Built(Builder {
                channel: Arc::from("low"),
                icon: true,
                title: Some(Arc::from("Notice")),
                body: None,
                auto_cancel: false,
                action: None,
            }))
            .unwrap();
        let args = [Value::NotificationManager, Value::Int(-1), slot];
        state.notices.channels.clear();
        assert!(
            state
                .notification_call(&app.program, NotificationOp::Notify, &args, &mut budget)
                .is_err()
        );
        state
            .notices
            .register(&Channel {
                id: Arc::from("low"),
                importance,
            })
            .unwrap();
        state
            .notification_call(&app.program, NotificationOp::Notify, &args, &mut budget)
            .unwrap();
        let silence = state.notices.outbox.pop().map(|value| match value {
            NotificationChange::Post { silent, .. } => silent,
            _ => panic!(),
        });
        assert_eq!(silence, expected);
    }
}

fn pending() -> (Activity, NotificationAction) {
    let bytes = include_bytes!("../../../tests/pending/Pending.apk");
    let package = Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let mut app = package.launch().unwrap();
    app.click(1).unwrap();
    app.notification_permission(true).unwrap();
    let changes = app.take_notification_changes();
    let [
        NotificationChange::Post {
            key,
            action: Some(action),
            auto_cancel: true,
            ..
        },
    ] = changes.as_slice()
    else {
        panic!("no tap action")
    };
    assert_eq!(key.tag.as_deref(), Some("order"));
    assert_eq!(key.id, 24);
    assert_eq!(app.depth(), 1);
    assert_eq!(app.views()[0].text, "Tap the notification");
    (app, action.clone())
}

#[test]
fn immutable_taps_are_bound_to_a_live_instance_and_commit_local_navigation_once() {
    let (mut app, action) = pending();
    let (mut other, foreign) = pending();
    assert_ne!(action, foreign);
    assert!(!other.accepts_notification(&action));
    assert_eq!(other.open_notification(&action), Err(Error::Changed));
    assert_eq!(other.depth(), 1);
    other.disable_notifications();
    assert_eq!(other.open_notification(&foreign), Err(Error::Changed));
    app.revoke_notifications();
    assert!(!app.notifications_enabled());
    assert!(app.accepts_notification(&action));
    app.open_notification(&action).unwrap();
    assert_eq!(app.depth(), 2);
    assert_eq!(app.views()[0].text, "Order 24 ready");
    assert_eq!(app.views()[1].text, "Collect at desk 6");
    assert!(!app.notifications_enabled());
    assert_eq!(app.open_notification(&action), Err(Error::Changed));
    assert!(app.back().unwrap());
    assert_eq!(app.depth(), 1);
    assert_eq!(app.open_notification(&action), Err(Error::Changed));
}

#[test]
fn a_tap_cannot_replace_a_permission_prompt_or_run_after_finish() {
    let (mut app, action) = pending();
    app.revoke_notifications();
    app.click(1).unwrap();
    assert_eq!(app.notification_request(), Some(35));
    assert_eq!(app.open_notification(&action), Err(Error::Changed));
    app.notification_permission(false).unwrap();
    assert_eq!(app.open_notification(&action), Err(Error::Changed));
    let (mut closing, action) = pending();
    let mut state = closing.state.clone();
    state.pending = Some(intents::Action::Finish);
    closing.publish(state).unwrap();
    assert_eq!(closing.depth(), 0);
    assert_eq!(closing.open_notification(&action), Err(Error::Changed));
}

#[test]
fn mutable_implicit_and_unknown_tap_destinations_fail_and_the_target_is_frozen() {
    use Value::{Int, Intent, This};
    let mut app = package().launch().unwrap();
    let state = &mut app.state;
    let mut budget = Budget::new(state).unwrap();
    let local = intents::Intent::new(app.program.entry);
    budget.intents.push(Some(intents::Draft::Local(local)));
    budget.intents.push(Some(intents::Draft::Capture));
    budget
        .intents
        .push(Some(intents::Draft::Local(intents::Intent::new(
            usize::MAX,
        ))));
    let mut call = |id, flags| {
        state.notification_call(
            &app.program,
            NotificationOp::GetActivity,
            &[This, Int(0), Intent(id), Int(flags)],
            &mut budget,
        )
    };
    for flags in [0, 0x0200_0000, 0x0600_0000, 0x4400_0000, 0x0c00_0000] {
        assert!(call(0, flags).is_err());
    }
    for id in [1, 2, 3] {
        assert!(call(id, 0x0400_0000).is_err());
    }
    let Some(Value::Notification(slot)) = call(0, 0x0400_0000).unwrap() else {
        panic!()
    };
    budget.intents[0] = Some(intents::Draft::Capture);
    let Local::Pending(action) = budget.notices.item(slot).unwrap() else {
        panic!()
    };
    assert!(app.accepts_notification(action));
}

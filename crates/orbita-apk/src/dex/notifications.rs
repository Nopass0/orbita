//! Exact public descriptors accepted by the notification bridge. In
//! particular, there are no imports for mutable PendingIntents, custom layouts,
//! delegation, full-screen intents, application-controlled sound or URIs.
use super::*;

pub(super) const MANAGER: &str = "Landroid/app/NotificationManager;";
pub(super) const CHANNEL: &str = "Landroid/app/NotificationChannel;";
pub(super) const BUILDER: &str = "Landroid/app/Notification$Builder;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationOp {
    InitChannel,
    CreateChannel,
    ChannelImportance,
    InitBuilder,
    SmallIcon,
    Title,
    Body,
    AutoCancel,
    GetActivity,
    ContentIntent,
    Build,
    Enabled,
    Notify,
    Cancel,
    CancelAll,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use NotificationOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (CHANNEL, "<init>", "(Ljava/lang/String;Ljava/lang/CharSequence;I)V") => InitChannel,
        (CHANNEL, "getImportance", "()I") => ChannelImportance,
        (MANAGER, "createNotificationChannel", "(Landroid/app/NotificationChannel;)V") => {
            CreateChannel
        }
        (MANAGER, "areNotificationsEnabled", "()Z") => Enabled,
        (MANAGER, "notify", "(ILandroid/app/Notification;)V")
        | (MANAGER, "notify", "(Ljava/lang/String;ILandroid/app/Notification;)V") => Notify,
        (MANAGER, "cancel", "(I)V") | (MANAGER, "cancel", "(Ljava/lang/String;I)V") => Cancel,
        (MANAGER, "cancelAll", "()V") => CancelAll,
        (BUILDER, "<init>", "(Landroid/content/Context;Ljava/lang/String;)V") => InitBuilder,
        (BUILDER, "setSmallIcon", "(I)Landroid/app/Notification$Builder;") => SmallIcon,
        (
            BUILDER,
            "setContentTitle",
            "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;",
        ) => Title,
        (
            BUILDER,
            "setContentText",
            "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;",
        ) => Body,
        (BUILDER, "setAutoCancel", "(Z)Landroid/app/Notification$Builder;") => AutoCancel,
        (
            "Landroid/app/PendingIntent;",
            "getActivity",
            "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
        ) => GetActivity,
        (
            BUILDER,
            "setContentIntent",
            "(Landroid/app/PendingIntent;)Landroid/app/Notification$Builder;",
        ) => ContentIntent,
        (BUILDER, "build", "()Landroid/app/Notification;") => Build,
        _ => return None,
    };
    Some(Target {
        call: Call::Notification(op),
        argc: p.count + u8::from(op != GetActivity),
        is_static: op == GetActivity,
        returns: !p.descriptor.ends_with(")V"),
    })
}

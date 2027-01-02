//! A full, single-APK PackageInstaller session. The bytecode can stage the
//! archive selected by the user. Only the trusted host can install it.
use super::*;

const MANAGER: &str = "Landroid/content/pm/PackageManager;";
const INSTALLER: &str = "Landroid/content/pm/PackageInstaller;";
const SESSION: &str = "Landroid/content/pm/PackageInstaller$Session;";
const PENDING: &str = "Landroid/app/PendingIntent;";
pub(super) const PARAMS: &str = "Landroid/content/pm/PackageInstaller$SessionParams;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallOp {
    Installer,
    Init,
    Name,
    RequireAction,
    Create,
    Open,
    Abandon,
    OpenWrite,
    Sync,
    Close,
    Commit,
    Broadcast,
    Sender,
}

impl InstallOp {
    pub(super) fn accepts(self, code: u8) -> bool {
        match self {
            Self::Init => matches!(code, 0x70 | 0x76),
            Self::Broadcast => matches!(code, 0x71 | 0x77),
            Self::OpenWrite => code == 0x74,
            _ => matches!(code, 0x6e | 0x74),
        }
    }

    pub(super) fn object_result(self) -> bool {
        matches!(
            self,
            Self::Installer | Self::Open | Self::OpenWrite | Self::Broadcast | Self::Sender
        )
    }
}

pub(super) fn resolve(owner: &str, name: &str, proto: &Proto) -> Option<Target> {
    use InstallOp::*;
    let op = match (owner, name, proto.descriptor.as_str()) {
        (MANAGER, "getPackageInstaller", "()Landroid/content/pm/PackageInstaller;") => Installer,
        (PARAMS, "<init>", "(I)V") => Init,
        (PARAMS, "setAppPackageName", "(Ljava/lang/String;)V") => Name,
        (PARAMS, "setRequireUserAction", "(I)V") => RequireAction,
        (INSTALLER, "createSession", "(Landroid/content/pm/PackageInstaller$SessionParams;)I") => {
            Create
        }
        (INSTALLER, "openSession", "(I)Landroid/content/pm/PackageInstaller$Session;") => Open,
        (INSTALLER, "abandonSession", "(I)V") => Abandon,
        (SESSION, "openWrite", "(Ljava/lang/String;JJ)Ljava/io/OutputStream;") => OpenWrite,
        (SESSION, "fsync", "(Ljava/io/OutputStream;)V") => Sync,
        (SESSION, "close", "()V") => Close,
        (SESSION, "commit", "(Landroid/content/IntentSender;)V") => Commit,
        (
            PENDING,
            "getBroadcast",
            "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
        ) => Broadcast,
        (PENDING, "getIntentSender", "()Landroid/content/IntentSender;") => Sender,
        _ => return None,
    };
    let is_static = op == Broadcast;
    Some(Target {
        call: Call::Install(op),
        argc: proto.count.checked_add(u8::from(!is_static))?,
        is_static,
        returns: op.object_result() || op == Create,
    })
}

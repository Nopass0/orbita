//! DownloadManager subset. Caller-supplied headers, destinations and
//! notification policies do not enter the system browser.
use super::*;

pub(super) const MANAGER: &str = "Landroid/app/DownloadManager;";
pub(super) const REQUEST: &str = "Landroid/app/DownloadManager$Request;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownloadOp {
    Init,
    Mime,
    Title,
    Description,
    Enqueue,
}

pub(super) fn resolve(owner: &str, name: &str, proto: &Proto) -> Option<Target> {
    use DownloadOp::*;
    let op = match (owner, name, proto.descriptor.as_str()) {
        (REQUEST, "<init>", "(Landroid/net/Uri;)V") => Init,
        (REQUEST, "setMimeType", "(Ljava/lang/String;)Landroid/app/DownloadManager$Request;") => {
            Mime
        }
        (
            REQUEST,
            "setTitle",
            "(Ljava/lang/CharSequence;)Landroid/app/DownloadManager$Request;",
        ) => Title,
        (
            REQUEST,
            "setDescription",
            "(Ljava/lang/CharSequence;)Landroid/app/DownloadManager$Request;",
        ) => Description,
        (MANAGER, "enqueue", "(Landroid/app/DownloadManager$Request;)J") => Enqueue,
        _ => return None,
    };
    Some(Target {
        call: Call::Download(op),
        argc: proto.count + 1,
        is_static: false,
        // Only ignored wide results work. A move-result-wide request for
        // an Android database ID is unsupported, never a fabricated ID.
        returns: matches!(op, Mime | Title | Description),
    })
}

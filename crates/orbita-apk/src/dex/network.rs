//! Exact signatures for read-only queries on the active default network.
use super::*;

pub(super) const MANAGER: &str = "Landroid/net/ConnectivityManager;";
const INFO: &str = "Landroid/net/NetworkInfo;";
const CAPS: &str = "Landroid/net/NetworkCapabilities;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetworkOp {
    Active,
    ActiveInfo,
    Info,
    Capabilities,
    Connected,
    Transport,
    Capability,
    Kind,
    Name,
}

pub(super) fn resolve(owner: &str, name: &str, proto: &Proto) -> Option<Target> {
    use NetworkOp::*;
    let op = match (owner, name, proto.descriptor.as_str()) {
        (MANAGER, "getActiveNetwork", "()Landroid/net/Network;") => Active,
        (MANAGER, "getActiveNetworkInfo", "()Landroid/net/NetworkInfo;") => ActiveInfo,
        (MANAGER, "getNetworkInfo", "(Landroid/net/Network;)Landroid/net/NetworkInfo;") => Info,
        (
            MANAGER,
            "getNetworkCapabilities",
            "(Landroid/net/Network;)Landroid/net/NetworkCapabilities;",
        ) => Capabilities,
        (INFO, "isConnected" | "isConnectedOrConnecting", "()Z") => Connected,
        (INFO, "getType", "()I") => Kind,
        (INFO, "getTypeName", "()Ljava/lang/String;") => Name,
        (CAPS, "hasTransport", "(I)Z") => Transport,
        (CAPS, "hasCapability", "(I)Z") => Capability,
        _ => return None,
    };
    Some(Target {
        call: Call::Network(op),
        argc: proto.count + 1,
        is_static: false,
        returns: true,
    })
}

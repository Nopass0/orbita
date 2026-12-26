//! Battery queries are serviced from a bounded snapshot. Only the
//! one-argument IntentFilter constructor and null-receiver query are known.
use super::*;

pub(super) const MANAGER: &str = "Landroid/os/BatteryManager;";
pub(super) const FILTER: &str = "Landroid/content/IntentFilter;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PowerOp {
    Service,
    Property,
    Charging,
    MakeFilter,
    Sticky,
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    use PowerOp::*;
    let context = own || matches!(owner, ACTIVITY | CONTEXT | LIST_ACTIVITY);
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "getSystemService", "(Ljava/lang/Class;)Ljava/lang/Object;") if context => Service,
        (MANAGER, "getIntProperty", "(I)I") => Property,
        (MANAGER, "isCharging", "()Z") => Charging,
        (FILTER, "<init>", "(Ljava/lang/String;)V") => MakeFilter,
        (
            _,
            "registerReceiver",
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;",
        ) if context => Sticky,
        _ => return None,
    };
    Some(Target {
        call: Call::Power(op),
        argc: p.count + 1,
        is_static: false,
        returns: op != MakeFilter,
    })
}

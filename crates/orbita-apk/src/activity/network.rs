//! The only network data exposed to DEX are an opaque default-network
//! reference and a snapshot of its public transport. No packet, address,
//! socket, resolver, bearer credentials or VPN controller is reachable.
use super::*;
use crate::dex::NetworkOp;

pub(crate) const PERMISSION: &str = "android.permission.ACCESS_NETWORK_STATE";

/// Public transport currently selected for the phone's default route.
/// A missing sample represents no available route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// A physical or virtual Ethernet connection.
    Ethernet,
    /// The active full IPv4 policy has completed its native VPN handshake.
    Vpn,
}

impl crate::Package {
    /// Update connection data before launching a reviewed package. A
    /// package without ACCESS_NETWORK_STATE cannot retain a sample.
    pub fn set_network(&mut self, sample: Option<Network>) {
        if let Ok(p) = &mut self.program {
            p.network = sample.filter(|_| p.network_access);
        }
    }
}

impl Activity {
    /// Refresh the source for subsequent explicit queries. Existing
    /// NetworkInfo and NetworkCapabilities values remain snapshots.
    pub fn set_network(&mut self, sample: Option<Network>) {
        self.program.network = sample.filter(|_| self.program.network_access);
    }
}

pub(super) fn query(p: &Program, op: NetworkOp, args: &[Value]) -> Result<Value> {
    use NetworkOp::*;
    use Value::{
        Capabilities as Caps, ConnectivityManager as Manager, Int, NetworkInfo as Details,
    };
    if !p.network_access {
        return Err(Error::Framework);
    }
    let active = p.network;
    Ok(match (op, args) {
        (Active, [Manager]) => active.map_or(Int(0), Value::Network),
        (ActiveInfo, [Manager]) => active.map_or(Int(0), Details),
        (Capabilities | Info, [Manager, Int(0)]) => Int(0),
        (Capabilities | Info, [Manager, Value::Network(n)]) => {
            if active != Some(*n) {
                Int(0)
            } else if op == Info {
                Details(*n)
            } else {
                Caps(*n)
            }
        }
        (Connected, [Details(_)]) => Int(1),
        (Kind, [Details(Network::Ethernet)]) => Int(9),
        (Kind, [Details(Network::Vpn)]) => Int(17),
        (Name, [Details(Network::Ethernet)]) => Value::Platform("ETHERNET"),
        (Name, [Details(Network::Vpn)]) => Value::Platform("VPN"),
        (Transport, [Caps(n), Int(t)]) => Int(i32::from(matches!(
            (n, *t),
            (Network::Ethernet, 3) | (Network::Vpn, 4)
        ))),
        // INTERNET describes a configured default route. Do not report
        // VALIDATED, NOT_METERED, an SSID or any unmeasured property.
        (Capability, [Caps(n), Int(c)]) => {
            Int(i32::from(*c == 12 || (*c == 15 && *n == Network::Ethernet)))
        }
        _ => return Err(Bad),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use NetworkOp::*;
    use Value::{Capabilities as Caps, ConnectivityManager as Manager, Int};
    const APK: &[u8] = include_bytes!("../../tests/route/Route.apk");

    #[test]
    fn refresh_resamples_the_default_network_without_granting_internet() {
        let mut pkg = crate::Package::inspect(APK.to_vec()).unwrap();
        assert_eq!(pkg.info().permissions, [PERMISSION]);
        pkg.installable().unwrap();
        pkg.set_network(Some(Network::Ethernet));
        let mut activity = pkg.launch().unwrap();
        assert_eq!(activity.views()[0].text, "Default route: Ethernet");
        for (sample, text) in [
            (None, "Offline"),
            (Some(Network::Vpn), "Default route: VPN"),
            (Some(Network::Ethernet), "Default route: Ethernet"),
        ] {
            let old = activity.views()[0].text.clone();
            activity.set_network(sample);
            assert_eq!(activity.views()[0].text, old);
            activity.click(1).unwrap();
            assert_eq!(activity.views()[0].text, text);
        }
    }

    #[test]
    fn access_is_manifest_bound_and_capabilities_never_claim_validation() {
        let mut pkg = crate::Package::inspect(APK.to_vec()).unwrap();
        pkg.set_network(Some(Network::Vpn));
        let p = pkg.program.as_mut().unwrap();
        let vpn = Caps(Network::Vpn);
        for (op, number, expected) in [
            (Capability, 12, 1),
            (Capability, 15, 0),
            (Capability, 16, 0),
            (Capability, 11, 0),
            (Transport, 4, 1),
            (Transport, 1, 0),
        ] {
            assert_eq!(query(p, op, &[vpn, Int(number)]), Ok(Int(expected)));
        }
        let n = query(p, Active, &[Manager]).unwrap();
        assert_eq!(query(p, Capabilities, &[Manager, n]), Ok(vpn));
        assert_eq!(query(p, Capabilities, &[Manager, Int(0)]), Ok(Int(0)));
        assert!(query(p, Capabilities, &[Manager, Int(1)]).is_err());
        p.network = Some(Network::Ethernet);
        assert_eq!(query(p, Info, &[Manager, n]), Ok(Int(0)));
        assert_eq!(query(p, Capabilities, &[Manager, n]), Ok(Int(0)));
        p.network_access = false;
        assert_eq!(query(p, Active, &[Manager]), Err(Error::Framework));
        pkg.set_network(Some(Network::Vpn));
        assert_eq!(pkg.program.as_ref().unwrap().network, None);
        assert_eq!(pkg.launch().unwrap().views()[0].text, "No permission");
    }
}

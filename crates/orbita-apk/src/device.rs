//! Public compatibility profile. It contains no guest- or host-specific
//! identifiers and never advertises an unimplemented Android API level.
use crate::{Package, dex::Field};

/// Device description supplied by the shell when opening an APK.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceProfile {
    /// No shell form factor was provided.
    #[default]
    Generic,
    /// Orbita's phone interface, on a device or in the emulator.
    Phone,
    /// Orbita's desktop interface.
    Desktop,
}

impl Package {
    /// Bind Android Build values to the selected shell without passing
    /// any hardware ID, network, account or device service to the program.
    pub fn with_device_profile(mut self, profile: DeviceProfile) -> Self {
        if let Ok(program) = &mut self.program {
            program.device = profile;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Property {
    Model,
    Device,
    Product,
}

impl Property {
    pub(crate) fn read(self, profile: DeviceProfile) -> &'static str {
        use DeviceProfile::*;
        match (self, profile) {
            (Self::Model, Generic) => "Orbita",
            (Self::Model, Phone) => "Orbita Phone",
            (Self::Model, Desktop) => "Orbita Desktop",
            (Self::Device, Generic) => "orbita",
            (Self::Device, Phone) => "orbita_phone",
            (Self::Device, Desktop) => "orbita_desktop",
            (Self::Product, Generic) => "orbita_os",
            (Self::Product, Phone) => "orbita_os_phone",
            (Self::Product, Desktop) => "orbita_os_desktop",
        }
    }
}

pub(crate) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    const BUILD: &str = "Landroid/os/Build;";
    const VERSION: &str = "Landroid/os/Build$VERSION;";
    const TEXT: &str = "Ljava/lang/String;";
    Some(match (owner, name, ty) {
        (VERSION, "SDK_INT", "I") => Field::Static(0),
        (VERSION, "RELEASE", TEXT) => Field::Label(concat!("Orbita ", env!("CARGO_PKG_VERSION"))),
        (BUILD, "SERIAL" | "UNKNOWN", TEXT) => Field::Label("unknown"),
        (BUILD, "MANUFACTURER" | "BRAND", TEXT) => Field::Label("Orbita"),
        (BUILD, "MODEL", TEXT) => Field::Device(Property::Model),
        (BUILD, "DEVICE", TEXT) => Field::Device(Property::Device),
        (BUILD, "PRODUCT", TEXT) => Field::Device(Property::Product),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn build_identifies_the_shell_without_reporting_hardware_or_an_android_level() {
        let apk = include_bytes!("../tests/profile/Profile.apk");
        for (device, model, code, product) in [
            (DeviceProfile::Generic, "Orbita", "orbita", "orbita_os"),
            (
                DeviceProfile::Phone,
                "Orbita Phone",
                "orbita_phone",
                "orbita_os_phone",
            ),
            (
                DeviceProfile::Desktop,
                "Orbita Desktop",
                "orbita_desktop",
                "orbita_os_desktop",
            ),
        ] {
            let activity = Package::inspect(apk.to_vec())
                .unwrap()
                .with_device_profile(device)
                .launch()
                .unwrap();
            let expected = format!(
                "{model}\nOrbita\nOrbita\n{code}\n{product}\nOrbita {}\n0\nunknown",
                env!("CARGO_PKG_VERSION")
            );
            assert_eq!(activity.views()[0].text, expected);
        }
    }

    #[test]
    fn mismatched_types_and_user_identifiers_are_not_exposed() {
        let owner = "Landroid/os/Build;";
        for name in ["MODEL", "PRODUCT", "SERIAL"] {
            assert_eq!(field(owner, name, "I"), None);
        }
        for name in ["FINGERPRINT", "HOST", "USER"] {
            assert_eq!(field(owner, name, "Ljava/lang/String;"), None);
        }
    }
}

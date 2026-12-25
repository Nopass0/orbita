//! Only verified battery readings are represented here. An absent or
//! invalid value is different from an exhausted battery.

/// Where a reading came from and whether it may change after boot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// Main battery as read once before UEFI ExitBootServices.
    Firmware,
    /// ACPI control-method battery.
    Acpi,
    /// Live battery reported by the external device.
    Modem,
    /// Live system power telemetry from the virtual machine.
    Simulated,
}

/// Charge direction, independent from connection to external power.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// The device reports current into the battery.
    Charging,
    /// Power is being drawn from the battery.
    Discharging,
    /// A battery is connected but neither charging nor discharging.
    Idle,
    /// The source did not report a direction.
    Unknown,
}

/// A valid battery telemetry sample, copied by value across the device boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Battery {
    /// State of charge, 0 through 100 inclusive.
    pub percent: u8,
    /// Battery current direction.
    pub direction: Direction,
    /// Voltage when provided by the battery controller.
    pub millivolts: Option<u16>,
    /// Rated capacity when provided in mAh by the source.
    pub capacity_mah: Option<u32>,
    /// Data source. In particular firmware measurements are not live.
    pub source: Source,
}

impl Battery {
    /// Convert a successful UEFI GetBatteryStatus result. UINT32_MAX marks
    /// an unspecified capacity, INT32_MIN an unsupported current sensor.
    pub fn from_firmware(level: u32, rated: u32, current: i32) -> Option<Self> {
        if level > 100 {
            return None;
        }
        Some(Self {
            percent: level as u8,
            direction: match current {
                i32::MIN => Direction::Unknown,
                0 => Direction::Idle,
                n if n > 0 => Direction::Charging,
                _ => Direction::Discharging,
            },
            millivolts: None,
            capacity_mah: (!matches!(rated, 0 | u32::MAX)).then_some(rated),
            source: Source::Firmware,
        })
    }

    /// Parse the payload of +CBC. Return None on absent battery, fault,
    /// unknown level, or invalid fields. Voltage is optional per modem.
    pub fn from_cbc(fields: &str, simulated: bool) -> Option<Self> {
        let mut fields = fields.trim().split(',').map(str::trim);
        let direction = match fields.next()? {
            "0" => Direction::Discharging,
            "1" => Direction::Charging,
            _ => return None,
        };
        let percent = fields.next()?.parse::<u8>().ok().filter(|&v| v <= 100)?;
        let millivolts = match fields.next() {
            Some("") | Some("0") | None => None,
            Some(s) => Some(s.parse::<u16>().ok()?),
        };
        if fields.next().is_some() {
            return None;
        }
        Some(Self {
            percent,
            direction,
            millivolts,
            capacity_mah: None,
            source: if simulated {
                Source::Simulated
            } else {
                Source::Modem
            },
        })
    }

    /// A charging cell should display the lightning glyph even at a low level.
    pub fn charging(self) -> bool {
        self.direction == Direction::Charging
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn telemetry_preserves_zero_without_inventing_capacity_or_charge() {
        assert!(Battery::from_firmware(u32::MAX, 48, 0).is_none());
        let b = Battery::from_firmware(0, u32::MAX, i32::MIN).unwrap();
        assert_eq!(b.percent, 0);
        assert_eq!(b.direction, Direction::Unknown);
        assert_eq!(b.capacity_mah, None);
        assert!(Battery::from_firmware(20, 890, 125).unwrap().charging());
        assert_eq!(
            Battery::from_firmware(84, 4200, -23).unwrap().direction,
            Direction::Discharging
        );
    }

    #[test]
    fn battery_fault_disconnection_or_unknown_value_are_not_zero() {
        for invalid in [
            "2,0",
            "3,0,7",
            "4,100",
            "0,101",
            "1,255",
            "1,-1",
            "1",
            "0,50,NaN",
            "0,50,3999,2",
        ] {
            assert!(Battery::from_cbc(invalid, true).is_none(), "{invalid}");
        }
        assert_eq!(Battery::from_cbc("0,0", false).unwrap().percent, 0);
        assert_eq!(
            Battery::from_cbc("1, 100, 4040", true).unwrap().millivolts,
            Some(4040)
        );
    }
}

//! The only power values visible to Android are presence, percentage and
//! direction. A sticky intent holds its own copy. No broadcast registration,
//! hardware access, device identifier, battery serial or history is exposed.
use super::*;
use crate::dex::{Navigation, PowerOp};

pub(super) const ACTION: &str = "android.intent.action.BATTERY_CHANGED";

/// Android battery status as measured by the shell. Full charge is not
/// inferred from a percentage alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BatteryStatus {
    /// No known direction.
    Unknown = 1,
    /// Current flowing into the battery.
    Charging = 2,
    /// Current flowing out of the battery.
    Discharging = 3,
    /// Present but idle.
    Idle = 4,
}

/// A public snapshot of a present battery, including a valid 0% reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    percent: u8,
    status: BatteryStatus,
}

impl Battery {
    /// Reject invalid firmware values instead of clamping them to 100%.
    pub fn new(percent: u8, status: BatteryStatus) -> Option<Self> {
        (percent <= 100).then_some(Self { percent, status })
    }
}

impl crate::Package {
    /// Assign the shell's current public power snapshot before launch.
    pub fn set_battery(&mut self, sample: Option<Battery>) {
        if let Ok(program) = &mut self.program {
            program.battery = sample;
        }
    }
}

impl Activity {
    /// Refresh only the source of the next explicit Android query.
    pub fn set_battery(&mut self, sample: Option<Battery>) {
        self.program.battery = sample;
    }
}

#[derive(Default)]
pub(super) struct Filters {
    count: u8,
    ready: u8,
}

impl Filters {
    pub(super) fn new_filter(&mut self) -> Result<Value> {
        if self.count >= 8 {
            return Err(Error::Budget);
        }
        let slot = self.count;
        self.count += 1;
        Ok(Value::BatteryFilter(slot))
    }

    fn initialize(&mut self, slot: u8, action: &str) -> Result<()> {
        if action != ACTION {
            return Err(Error::Framework);
        }
        if slot >= self.count || self.ready & (1 << slot) != 0 {
            return Err(Bad);
        }
        self.ready |= 1 << slot;
        Ok(())
    }

    fn snapshot(&self, slot: u8, receiver: Value, battery: Option<Battery>) -> Result<Value> {
        if receiver != Value::Int(0) || slot >= self.count || self.ready & (1 << slot) == 0 {
            return Err(Bad);
        }
        Ok(Value::BatterySnapshot(battery))
    }
}

fn property(sample: Option<Battery>, key: i32, legacy: bool) -> i32 {
    match (key, sample) {
        (4, Some(b)) => i32::from(b.percent), // BATTERY_PROPERTY_CAPACITY
        (6, Some(b)) => b.status as i32,      // BATTERY_PROPERTY_STATUS
        _ if legacy => 0,                     // targetSdkVersion < Android P
        _ => i32::MIN,
    }
}

impl State {
    pub(super) fn power_call(
        &self,
        p: &Program,
        op: PowerOp,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Option<Value>> {
        use PowerOp::*;
        use Value::{BatteryFilter, BatteryManager, Int, This};
        Ok(Some(match (op, args) {
            (Service, [This | Value::Application, Value::BatteryClass]) => BatteryManager,
            (Service, [This | Value::Application, Value::SensorClass]) => Value::SensorManager,
            (Service, [This | Value::Application, Value::HapticClass(k)]) => Value::Haptic(*k),
            (Service, [This | Value::Application, Value::ConnectivityClass]) => {
                Value::ConnectivityManager
            }
            (Service, [This | Value::Application, Value::DownloadClass]) => Value::DownloadManager,
            (Service, [This | Value::Application, Value::NotificationClass]) => Value::NotificationManager,
            (Property, [BatteryManager, Int(key)]) => {
                Int(property(p.battery, *key, p.target_before_28))
            }
            (Charging, [BatteryManager]) => Int(i32::from(
                p.battery
                    .is_some_and(|b| b.status == BatteryStatus::Charging),
            )),
            (MakeFilter, [BatteryFilter(slot), action]) => {
                let action = action.string_ref(p, self)?;
                budget.charge(action.len())?;
                budget.filters.initialize(*slot, &action)?;
                return Ok(None);
            }
            (Sticky, [This | Value::Application, receiver, BatteryFilter(slot)]) => {
                budget.filters.snapshot(*slot, *receiver, p.battery)?
            }
            _ => return Err(Bad),
        }))
    }
}

pub(super) fn extra(
    sample: Option<Battery>,
    op: Navigation,
    key: &str,
    default: Option<Value>,
) -> Result<Value> {
    use Navigation::*;
    let integer = match (key, sample) {
        ("status", Some(b)) => Some(b.status as i32),
        ("level", Some(b)) => Some(i32::from(b.percent)),
        ("scale", Some(_)) => Some(100),
        _ => None,
    };
    Ok(Value::Int(match (op, default) {
        (Contains, None) => i32::from(key == "present" || integer.is_some()),
        (ReadFlag, Some(Value::Int(fallback @ (0 | 1)))) => {
            if key == "present" {
                i32::from(sample.is_some())
            } else {
                fallback
            }
        }
        (ReadInt, Some(Value::Int(fallback))) => integer.unwrap_or(fallback),
        (ReadText, None) => 0,
        _ => return Err(Bad),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use BatteryStatus::*;
    use Navigation::*;

    #[test]
    fn battery_manager_and_sticky_snapshot_distinguish_zero_absence_and_charge() {
        let apk = include_bytes!("../../tests/charge/Charge.apk");
        let mut package = crate::Package::inspect(apk.to_vec()).unwrap();
        package.installable().unwrap();
        package.set_battery(Battery::new(0, Discharging));
        let mut activity = package.launch().unwrap();
        assert_eq!(activity.views()[0].text, "Battery 0%\nDischarging");
        for (sample, text) in [
            (None, "No battery"),
            (Battery::new(101, Charging), "No battery"),
            (Battery::new(62, Charging), "Battery 62%\nCharging"),
            (Battery::new(100, Idle), "Battery 100%\nIdle"),
            (Battery::new(47, Unknown), "Battery 47%\nUnknown"),
        ] {
            let old = activity.views()[0].text.clone();
            activity.set_battery(sample);
            assert_eq!(activity.views()[0].text, old);
            activity.click(1).unwrap();
            assert_eq!(activity.views()[0].text, text);
        }
    }

    #[test]
    fn battery_query_never_registers_an_observer_or_reads_a_private_property() {
        let mut filters = Filters::default();
        let sample = Battery::new(91, Charging);
        assert!(filters.snapshot(0, Value::Int(0), sample).is_err());
        filters.new_filter().unwrap();
        assert!(
            filters
                .initialize(0, "android.intent.action.PHONE_STATE")
                .is_err()
        );
        assert!(filters.snapshot(0, Value::Int(0), sample).is_err());
        filters.initialize(0, ACTION).unwrap();
        assert!(filters.initialize(0, ACTION).is_err());
        assert!(filters.snapshot(0, Value::This, sample).is_err());
        let Value::BatterySnapshot(copy) = filters.snapshot(0, Value::Int(0), sample).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            extra(copy, ReadInt, "level", Some(Value::Int(-1)))
                .unwrap()
                .int()
                .unwrap(),
            91
        );
        assert_eq!(
            extra(copy, ReadInt, "voltage", Some(Value::Int(-1)))
                .unwrap()
                .int()
                .unwrap(),
            -1
        );
        assert_eq!(
            extra(copy, Contains, "serial", None)
                .unwrap()
                .int()
                .unwrap(),
            0
        );
        assert_eq!(property(None, 4, false), i32::MIN);
        assert_eq!(property(None, 4, true), 0);
        assert_eq!(property(sample, 6, false), 2);
        assert_eq!(property(sample, 2, false), i32::MIN);
        for _ in 1..8 {
            filters.new_filter().unwrap();
        }
        assert!(filters.new_filter().is_err());
    }
}

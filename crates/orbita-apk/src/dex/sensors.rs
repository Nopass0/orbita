//! Verifier contract for Android's foreground SensorEventListener.
//! The event's fields are read-only. The only possible listener is the
//! Activity that declares the complete interface and both public callbacks.
use super::*;

pub(super) const MANAGER: &str = "Landroid/hardware/SensorManager;";
pub(super) const SENSOR: &str = "Landroid/hardware/Sensor;";
pub(super) const LISTENER: &str = "Landroid/hardware/SensorEventListener;";
const EVENT: &str = "Landroid/hardware/SensorEvent;";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SensorOp {
    Default,
    Type,
    Name,
    StringType,
    ReportingMode,
    Register,
    Unregister,
    UnregisterAll,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use SensorOp::*;
    let op = match (owner, name, p.descriptor.as_str(), p.count) {
        (MANAGER, "getDefaultSensor", "(I)Landroid/hardware/Sensor;", 1) => Default,
        (SENSOR, "getType", "()I", 0) => Type,
        (SENSOR, "getName", "()Ljava/lang/String;", 0) => Name,
        (SENSOR, "getStringType", "()Ljava/lang/String;", 0) => StringType,
        (SENSOR, "getReportingMode", "()I", 0) => ReportingMode,
        (
            MANAGER,
            "registerListener",
            "(Landroid/hardware/SensorEventListener;Landroid/hardware/Sensor;I)Z",
            3,
        ) => Register,
        (
            MANAGER,
            "unregisterListener",
            "(Landroid/hardware/SensorEventListener;Landroid/hardware/Sensor;)V",
            2,
        ) => Unregister,
        (MANAGER, "unregisterListener", "(Landroid/hardware/SensorEventListener;)V", 1) => {
            UnregisterAll
        }
        _ => return None,
    };
    Some(Target {
        call: Call::Sensor(op),
        argc: p.count + 1,
        is_static: false,
        returns: !matches!(op, Unregister | UnregisterAll),
    })
}

pub(super) fn callback(name: &str, descriptor: &str) -> Option<usize> {
    match (name, descriptor) {
        ("onSensorChanged", "(Landroid/hardware/SensorEvent;)V") => Some(0),
        ("onAccuracyChanged", "(Landroid/hardware/Sensor;I)V") => Some(1),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SensorField {
    Sensor,
    Values,
    Accuracy,
    Timestamp,
}

impl SensorField {
    pub(super) fn opcode(self) -> u8 {
        match self {
            Self::Sensor | Self::Values => 0x54,
            Self::Accuracy => 0x52,
            Self::Timestamp => 0x53,
        }
    }
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    Some(Field::SensorEvent(match (owner, name, ty) {
        (EVENT, "sensor", SENSOR) => SensorField::Sensor,
        (EVENT, "values", "[F") => SensorField::Values,
        (EVENT, "accuracy", "I") => SensorField::Accuracy,
        (EVENT, "timestamp", "J") => SensorField::Timestamp,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_contract_rejects_wrong_owner_width_or_mutable_event_fields() {
        let p = |descriptor: &str, count| Proto {
            descriptor: descriptor.into(),
            count,
        };
        let name = p("()Ljava/lang/String;", 0);
        let target = resolve(SENSOR, "getName", &name).unwrap();
        assert_eq!(target.call, Call::Sensor(SensorOp::Name));
        assert!(target.returns && target.argc == 1 && !target.is_static);
        assert!(resolve(MANAGER, "getName", &name).is_none());
        assert!(resolve(SENSOR, "getName", &p("()I", 0)).is_none());
        let signature = "(Landroid/hardware/SensorEventListener;Landroid/hardware/Sensor;I)Z";
        let register = resolve(MANAGER, "registerListener", &p(signature, 3)).unwrap();
        assert!(register.returns && !register.is_static && register.argc == 4);
        assert!(resolve(MANAGER, "registerListener", &p(signature, 2)).is_none());
        assert!(resolve(SENSOR, "registerListener", &p(signature, 3)).is_none());
        assert!(
            resolve(
                MANAGER,
                "getDefaultSensor",
                &p("(IZ)Landroid/hardware/Sensor;", 2)
            )
            .is_none()
        );
        assert!(callback("onSensorChanged", "(Ljava/lang/Object;)V").is_none());
        assert!(field(EVENT, "values", "[I").is_none());
        assert!(field(EVENT, "timestamp", "I").is_none());
        assert!(field(SENSOR, "sensor", SENSOR).is_none());
        for (name, ty, op) in [
            ("values", "[F", 0x54),
            ("sensor", SENSOR, 0x54),
            ("timestamp", "J", 0x53),
            ("accuracy", "I", 0x52),
        ] {
            let Field::SensorEvent(found) = field(EVENT, name, ty).unwrap() else {
                panic!()
            };
            assert_eq!(found.opcode(), op);
        }
    }
}

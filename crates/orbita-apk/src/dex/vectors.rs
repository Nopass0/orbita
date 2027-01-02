//! Exact descriptors for app-owned vectors. Pure geometry operations
//! neither request a sensor nor grant access to the current device.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VectorOp {
    Clone,
    Copy,
    Rotation,
    Orientation,
    Inclination,
}

impl VectorOp {
    pub(super) fn object(self) -> bool {
        matches!(self, Self::Clone | Self::Orientation)
    }

    pub(super) fn accepts(self, opcode: u8) -> bool {
        match self {
            Self::Clone => matches!(opcode, 0x6e | 0x74),
            _ => matches!(opcode, 0x71 | 0x77),
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use VectorOp::*;
    let op = match (owner, name, p.descriptor.as_str(), p.count) {
        ("[F", "clone", "()Ljava/lang/Object;", 0) => Clone,
        ("Ljava/lang/System;", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V", 5) => {
            Copy
        }
        (sensors::MANAGER, "getRotationMatrix", "([F[F[F[F)Z", 4) => Rotation,
        (sensors::MANAGER, "getOrientation", "([F[F)[F", 2) => Orientation,
        (sensors::MANAGER, "getInclination", "([F)F", 1) => Inclination,
        _ => return None,
    };
    let is_static = op != Clone;
    Some(Target {
        call: Call::Vector(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: op != Copy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_imports_check_owner_arity_receiver_and_return_kind() {
        let p = |s: &str, count| Proto {
            descriptor: s.into(),
            count,
        };
        let matrix = p("([F[F[F[F)Z", 4);
        let m = sensors::MANAGER;
        let t = resolve(m, "getRotationMatrix", &matrix).unwrap();
        assert!(t.is_static && t.returns && t.argc == 4);
        assert!(resolve(sensors::SENSOR, "getRotationMatrix", &matrix).is_none());
        assert!(resolve(m, "getRotationMatrix", &p("([F[F[F[F)Z", 3)).is_none());
        assert!(resolve(m, "getRotationMatrix", &p("([F[F[F[F)I", 4)).is_none());
        assert!(resolve("[D", "clone", &p("()Ljava/lang/Object;", 0)).is_none());
        assert!(VectorOp::Clone.accepts(0x6e));
        assert!(!VectorOp::Clone.accepts(0x71));
        assert!(!VectorOp::Orientation.accepts(0x6e));
        assert!(VectorOp::Orientation.accepts(0x77));
        assert!(VectorOp::Orientation.object() && !VectorOp::Rotation.object());
    }
}

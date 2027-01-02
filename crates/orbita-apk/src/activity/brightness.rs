//! Window-scoped Android brightness requests. The system applies them
//! to the active surface only. They never change the user's settings.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Request {
    draft: f32,
    applied: f32,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            draft: -1.,
            applied: -1.,
        }
    }
}

impl Request {
    fn set(&mut self, bits: i32) -> Result<()> {
        let value = f32::from_bits(bits as u32);
        if value != -1. && !(0.0..=1.0).contains(&value) {
            return Err(Bad);
        }
        self.draft = value;
        Ok(())
    }
}

impl State {
    pub(super) fn attributes(&mut self, call: Call, args: &[Value]) -> Result<Option<Value>> {
        use Value::{Window, WindowAttributes};
        if !self.attached {
            return Err(Bad);
        }
        match (call, args) {
            (Call::GetWindowAttributes, [Window]) => Ok(Some(WindowAttributes)),
            (Call::SetWindowAttributes, [Window, WindowAttributes]) => {
                self.brightness.applied = self.brightness.draft;
                Ok(None)
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn brightness_field(
        &mut self,
        frame: &mut Frame,
        actor: u8,
        reg: u8,
        store: bool,
    ) -> Result<()> {
        if !self.attached || frame.get(actor)? != Value::WindowAttributes {
            return Err(Bad);
        }
        if store {
            self.brightness.set(frame.get(reg)?.int()?)
        } else {
            frame.put(reg, Value::Int(self.brightness.draft.to_bits() as i32));
            Ok(())
        }
    }
}

impl Activity {
    /// Relative brightness for this Activity's surface while resumed.
    /// A negative Android override requests the system's normal level.
    pub fn window_brightness(&self) -> Option<f32> {
        let level = self.state.brightness.applied;
        (self.resumed() && level >= 0.).then_some(level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_attributes_require_the_attached_receiver_and_an_explicit_commit() {
        let mut app =
            crate::Package::inspect(include_bytes!("../../tests/sunset/Sunset.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap();
        let state = &mut app.state;
        use Call::{GetWindowAttributes as Get, SetWindowAttributes as Set};
        use Value::{Int, This, Window, WindowAttributes as Params};
        assert_eq!(state.attributes(Get, &[Window]), Ok(Some(Params)));
        state.brightness.set(0.25f32.to_bits() as i32).unwrap();
        for args in [[Window, Int(0)], [This, Params], [Window, Window]] {
            assert!(state.attributes(Set, &args).is_err());
        }
        assert_eq!(state.brightness.applied, -1.);
        assert_eq!(state.attributes(Set, &[Window, Params]), Ok(None));
        assert_eq!(state.brightness.applied, 0.25);
        state.attached = false;
        assert!(state.attributes(Get, &[Window]).is_err());
        assert!(state.attributes(Set, &[Window, Params]).is_err());
    }

    #[test]
    fn window_levels_require_a_finite_fraction_or_the_platform_default() {
        let mut request = Request::default();
        for level in [-1.0f32, 0., 0.01, 0.2, 1.] {
            request.set(level.to_bits() as i32).unwrap();
            assert_eq!(request.draft, level);
            assert_eq!(request.applied, -1.);
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2., -0.01, 1.01] {
            assert!(request.set(bad.to_bits() as i32).is_err());
            assert_eq!(request.draft, 1.);
        }
    }
}

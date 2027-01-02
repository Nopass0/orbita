//! Only the shell and the Activity stack can move a screen in or out of
//! the foreground. The guest cannot create a focus change by calling super.
use super::*;
use crate::dex::{Access, Navigation, Phase, WindowOp};

const KEEP_SCREEN_ON: i32 = 0x80;

impl State {
    pub(super) fn transition(&mut self, p: &Program, phase: Phase) -> Result<()> {
        let Some(method) = self.screen.phases[phase as usize] else {
            return Ok(());
        };
        let mut budget = Budget::new(self)?;
        budget.phase = Some((phase, false));
        let frame = Frame::new(p, method, &[Value::This])?;
        let result = self.run(p, frame, &mut budget)?;
        if result.is_some() || budget.phase != Some((phase, true)) {
            return Err(Error::Framework);
        }
        Ok(())
    }

    pub(super) fn foreground(&mut self, p: &Program, restart: bool) -> Result<()> {
        if self.resumed || !self.created {
            return Err(Bad);
        }
        if restart {
            self.transition(p, Phase::Restart)?;
        }
        self.transition(p, Phase::Start)?;
        self.transition(p, Phase::Resume)?;
        self.resumed = true;
        Ok(())
    }

    pub(super) fn background(&mut self, p: &Program, destroy: bool) -> Result<()> {
        self.release_pointer();
        if self.resumed {
            self.transition(p, Phase::Pause)?;
            self.resumed = false;
            self.transition(p, Phase::Stop)?;
        }
        if destroy {
            self.transition(p, Phase::Destroy)?;
        }
        // Even an Activity which forgot to unsubscribe loses its grant.
        // A subsequent focus change cannot recreate it from the launch snapshot.
        self.sensors = Default::default();
        self.vibration = None;
        self.keys = Default::default();
        Ok(())
    }

    pub(super) fn window(&mut self, op: WindowOp, args: &[Value]) -> Result<Option<Value>> {
        use Value::{Int, This, Window};
        if !self.attached {
            return Err(Bad);
        }
        let (flags, mask) = match (op, args) {
            (WindowOp::Get, [This]) => return Ok(Some(Window)),
            (WindowOp::Orientation, [This]) => {
                return Ok(Some(Int(self.screen.orientation.map_or(-1, |v| v as i32))));
            }
            (WindowOp::RequestOrientation, [This, Int(v)]) => {
                self.screen.orientation = match *v {
                    -1 => None,
                    0..=14 => Some(*v as u32),
                    _ => return Err(Error::Framework),
                };
                return Ok(None);
            }
            (WindowOp::Add, [Window, Int(v)]) => (*v, *v),
            (WindowOp::Clear, [Window, Int(v)]) => (0, *v),
            (WindowOp::Set, [Window, Int(flags), Int(mask)]) => (*flags, *mask),
            _ => return Err(Bad),
        };
        // Never accept flags that unlock, capture, wake up the device
        // or change focus. This bit only inhibits passive brightness decay.
        if mask & !KEEP_SCREEN_ON != 0 || flags & !KEEP_SCREEN_ON != 0 {
            return Err(Error::Framework);
        }
        if mask & KEEP_SCREEN_ON != 0 {
            self.keep_screen_on = flags & KEEP_SCREEN_ON != 0;
        }
        Ok(None)
    }
}

impl Budget {
    pub(super) fn super_phase(
        &mut self,
        entry: Option<usize>,
        method: usize,
        phase: Phase,
        args: &[Value],
    ) -> Result<()> {
        let valid = match phase {
            Phase::Save | Phase::Restore => args == [Value::This, Value::Bundle(0)]
                && self.bundles.first().is_some_and(Option::is_some),
            _ => args == [Value::This],
        };
        if entry != Some(method) || !valid || self.phase != Some((phase, false)) {
            return Err(Bad);
        }
        self.phase = Some((phase, true));
        Ok(())
    }

    // Focus changes are never user gestures. Apply the same restrictions
    // to nested helpers sharing this callback's budget. Local UI, observers
    // and sensor registration still use their normal permission checks.
    pub(super) fn check_phase(&self, target: Call) -> Result<()> {
        // A recreated onCreate may initialise the same private preferences
        // as the first onCreate. They stay in the draft until restoration and
        // resume succeed. Constructors, save/restore and focus events cannot
        // edit the store or cause an external action.
        if self.recreating == Some(saved::Step::Create)
            && self.phase.is_none()
            && matches!(target, Call::Preferences(_))
        {
            return Ok(());
        }
        if (self.phase.is_some() || self.recreating.is_some())
            && matches!(
                target,
                Call::File(_)
                    | Call::Drop(_)
                    | Call::Web(_)
                    | Call::Camera(_)
                    | Call::Notification(_)
                    | Call::Download(_)
                    | Call::Haptic(_)
                    | Call::GetClip
                    | Call::CopyText
                    | Call::NewClip
                    | Call::SetClip
                    | Call::Navigate(
                        Navigation::Start | Navigation::StartForResult | Navigation::Finish
                    )
                    | Call::Preferences(
                        Access::Edit
                            | Access::PutInt
                            | Access::PutFlag
                            | Access::PutText
                            | Access::Erase
                            | Access::Clear
                            | Access::Apply
                    )
            )
        {
            return Err(Error::Framework);
        }
        Ok(())
    }
}

impl Activity {
    /// True only while the visible Activity has a foreground display request.
    /// The shell retains control over locking and explicit power actions.
    pub fn keeps_screen_on(&self) -> bool {
        self.resumed() && self.state.keep_screen_on
    }

    /// Whether the current Activity can receive foreground events.
    pub fn resumed(&self) -> bool {
        !self.closed && self.state.resumed
    }

    /// True when the framework can enter guest code during a transition.
    pub fn has_lifecycle_callbacks(&self) -> bool {
        self.state.screen.phases.iter().any(Option::is_some)
    }

    /// Finish an explicitly dismissed screen, without delivering a new intent.
    /// Process termination or a stale installation may omit onDestroy.
    pub fn dismiss(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.revoke_sensors();
        self.state.revoke_archive();
        self.state.vibration = None;
        self.reset_keys();
        self.closed = true;
        self.history.clear();
        self.views.clear();
        self.title.clear();
        self.state.background(&self.program, true)
    }

    /// Suspend this screen once. Sensor access is revoked even on failure.
    /// Never run guest code from a timer in the background.
    pub fn pause(&mut self) -> Result<bool> {
        if !self.resumed() {
            return Ok(false);
        }
        self.revoke_sensors();
        self.state.release_pointer();
        self.state.vibration = None;
        self.reset_keys();
        if !self.has_lifecycle_callbacks() {
            self.state.resumed = false;
            return Ok(true);
        }
        let mut state = self.state.clone();
        self.state.resumed = false;
        state.background(&self.program, false)?;
        self.publish(state)?;
        Ok(true)
    }

    /// Dismiss the last screen after `back()` returns false. The shell
    /// revalidates the installation before calling this method. A close is
    /// final even if the guest exceeds its event budget or omits a super
    /// call. Consuming the Activity drops its Handler queue, listeners,
    /// grants and private state on every return path, without a clone.
    pub fn close_root(mut self) -> Result<()> {
        if self.depth() != 1 {
            return Err(Bad);
        }
        self.dismiss()
    }

    /// The caller must validate the installation again before resuming.
    /// Repeated foreground frames do not dispatch additional DEX events.
    pub fn resume_foreground(&mut self) -> Result<bool> {
        if self.closed || self.state.resumed {
            return Ok(false);
        }
        if !self.has_lifecycle_callbacks() {
            self.state.resumed = true;
            return Ok(true);
        }
        let mut state = self.state.clone();
        state.foreground(&self.program, true)?;
        self.publish(state)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Activity {
        let p = crate::Package::inspect(include_bytes!("../../tests/visits/Visits.apk").to_vec())
            .unwrap();
        p.launch().unwrap()
    }

    #[test]
    fn signed_visits_dispatches_only_on_transitions_and_keeps_flags_local() {
        let mut app = launch();
        assert!(app.resumed());
        assert!(app.keeps_screen_on());
        assert_eq!(app.views()[0].text, "Visits 1   Pauses 0");
        app.click(2).unwrap();
        assert!(!app.keeps_screen_on());
        app.click(3).unwrap();
        assert!(app.keeps_screen_on());
        assert!(app.pause().unwrap());
        assert!(!app.resumed());
        assert_eq!(app.views()[0].text, "Paused");
        assert!(!app.keeps_screen_on());
        assert!(!app.pause().unwrap());
        assert!(app.click(1).is_err());
        assert!(app.resume_foreground().unwrap());
        assert!(!app.resume_foreground().unwrap());
        assert_eq!(app.views()[0].text, "Visits 2   Pauses 1");
        assert!(app.keeps_screen_on());
        for visit in 3..=34 {
            app.click(1).unwrap();
            assert_eq!(app.depth(), 2);
            assert_eq!(app.views()[0].text, "Details");
            assert!(!app.keeps_screen_on());
            if visit % 2 == 0 {
                assert!(app.back().unwrap());
            } else {
                app.click(1).unwrap();
            }
            assert_eq!(
                app.views()[0].text,
                alloc::format!("Visits {visit}   Pauses {}", visit - 1)
            );
            assert!(app.keeps_screen_on());
        }
    }

    #[test]
    fn explicit_close_destroys_once_even_after_pause() {
        let mut app = launch();
        app.click(1).unwrap();
        let method = app.state.screen.phases[Phase::Destroy as usize].unwrap();
        assert!(app.pause().unwrap());
        app.program.methods[method].as_mut().unwrap().ops[0] = Op::Nop;
        assert_eq!(app.dismiss(), Err(Error::Framework));
        assert_eq!(app.depth(), 0);
        assert!(!app.resumed());
        assert!(!app.keeps_screen_on());
        assert!(app.views().is_empty());
        assert!(!app.resume_foreground().unwrap());
        assert!(app.dismiss().is_ok());
    }

    #[test]
    fn missing_or_wrong_super_cannot_publish_or_pop_a_transition() {
        for op in [
            Op::Nop,
            Op::Invoke {
                target: Call::BasePhase(Phase::Start),
                argc: 1,
                args: [0; 5],
            },
        ] {
            let mut app = launch();
            let method = app.state.screen.phases[Phase::Resume as usize].unwrap();
            let code = &mut app.program.methods[method].as_mut().unwrap().ops;
            assert!(matches!(
                code[0],
                Op::Invoke {
                    target: Call::BasePhase(Phase::Resume),
                    ..
                }
            ));
            code[0] = op;
            app.click(1).unwrap();
            assert!(app.back().is_err());
            assert_eq!(app.depth(), 2);
            assert_eq!(app.views()[0].text, "Details");
        }
    }

    #[test]
    fn close_root_finishes_only_the_last_screen_and_never_pauses_twice() {
        let mut app = launch();
        assert_eq!(app.back(), Ok(false));
        assert!(app.resumed());
        assert_eq!(app.close_root(), Ok(()));

        let mut app = launch();
        app.click(1).unwrap();
        assert_eq!(app.close_root(), Err(Bad));

        for stopped in [false, true] {
            let mut app = launch();
            if stopped {
                app.pause().unwrap();
            }
            let method = app.state.screen.phases[Phase::Stop as usize].unwrap();
            let code = &mut app.program.methods[method].as_mut().unwrap().ops;
            assert!(matches!(
                code[0],
                Op::Invoke { target: Call::BasePhase(Phase::Stop), .. }
            ));
            code[0] = Op::Nop;
            let expected = if stopped { Ok(()) } else { Err(Error::Framework) };
            assert_eq!(app.close_root(), expected);
        }
    }

    #[test]
    fn root_destroy_is_bounded_even_if_already_stopped() {
        for stopped in [false, true] {
            let mut app = launch();
            // Exercise the checked destroy method from the signed Details
            // screen as the only screen remaining in this test process.
            app.click(1).unwrap();
            app.history.clear();
            if stopped {
                app.pause().unwrap();
            }
            let method = app.state.screen.phases[Phase::Destroy as usize].unwrap();
            app.program.methods[method].as_mut().unwrap().ops[0] = Op::Goto(0);
            assert_eq!(app.close_root(), Err(Error::Budget));
        }
    }

    #[test]
    fn window_never_controls_locks_capture_or_focus() {
        let mut app = launch();
        for flag in [1, 0x2000, 0x80000, 0x200000, -1] {
            assert!(
                app.state
                    .window(
                        WindowOp::Set,
                        &[Value::Window, Value::Int(0), Value::Int(flag)]
                    )
                    .is_err()
            );
            assert!(
                app.state
                    .window(WindowOp::Add, &[Value::Window, Value::Int(flag)])
                    .is_err()
            );
        }
        assert!(
            app.state
                .window(WindowOp::Clear, &[Value::This, Value::Int(KEEP_SCREEN_ON)])
                .is_err()
        );
        assert!(app.keeps_screen_on());
    }

    #[test]
    fn foreground_calls_require_the_matching_frame_and_are_not_taps() {
        let app = launch();
        let mut b = Budget::new(&app.state).unwrap();
        let args = [Value::This];
        assert!(b.super_phase(Some(1), 1, Phase::Resume, &args).is_err());
        b.phase = Some((Phase::Resume, false));
        assert!(b.super_phase(Some(2), 1, Phase::Resume, &args).is_err());
        assert!(b.super_phase(Some(1), 1, Phase::Pause, &args).is_err());
        assert!(
            b.super_phase(Some(1), 1, Phase::Resume, &[Value::Int(0)])
                .is_err()
        );
        b.super_phase(Some(1), 1, Phase::Resume, &args).unwrap();
        assert!(b.super_phase(Some(1), 1, Phase::Resume, &args).is_err());
        for call in [
            Call::GetClip,
            Call::SetClip,
            Call::Preferences(Access::Edit),
            Call::Navigate(Navigation::Finish),
            Call::Navigate(Navigation::Start),
        ] {
            assert!(b.check_phase(call).is_err());
        }
    }
}

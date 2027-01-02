//! Configuration-driven Activity replacement. A Bundle crossing the boundary
//! is just the bounded map of scalar extras used by intents. Objects, virtual
//! addresses, callbacks, system grants and device handles cannot be stored.
use super::*;
use crate::dex::Phase;
use intents::Values;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Step {
    Constructor,
    Create,
    Bundle,
}

impl State {
    fn saved_call(&mut self, p: &Program, phase: Option<Phase>, values: Values) -> Result<Values> {
        let method = match phase {
            Some(event @ (Phase::Save | Phase::Restore)) => {
                let Some(id) = self.screen.phases[event as usize] else {
                    return Ok(values);
                };
                id
            }
            None => self.screen.create,
            _ => return Err(Bad),
        };
        let mut b = Budget::new(self)?;
        let bundle = b.allocate_bundle(Some(values))?;
        b.recreating = Some(if phase.is_none() { Step::Create } else { Step::Bundle });
        b.phase = phase.map(|event| (event, false));
        let frame = Frame::new(p, method, &[Value::This, bundle])?;
        if self.run(p, frame, &mut b)?.is_some()
            || b.phase != phase.map(|event| (event, true))
            || self.pending.is_some()
            || self.camera.pending.is_some()
            || self.notices.prompt.is_some()
            || self.media.is_some()
        {
            return Err(Error::Framework);
        }
        if phase.is_none() {
            if !self.created {
                return Err(Bad);
            }
            if let Some(plan) = p.fragment {
                self.fragment_events(p, plan, &mut b)?;
            }
        }
        // All other local Bundle objects disappear with this callback.
        b.bundles.first_mut().and_then(Option::take).ok_or(Bad)
    }

    fn freeze_window(&mut self, p: &Program) -> Result<Values> {
        if !self.resumed || self.screen.phases[Phase::Save as usize].is_none() {
            return Err(Bad);
        }
        self.transition(p, Phase::Pause)?;
        self.resumed = false;
        // Since API 28, onSaveInstanceState runs after onStop. For older
        // targets Orbita chooses the valid ordering pause, save, stop.
        if !p.target_before_28 {
            self.transition(p, Phase::Stop)?;
        }
        let saved = self.saved_call(p, Some(Phase::Save), Values::new())?;
        if p.target_before_28 {
            self.transition(p, Phase::Stop)?;
        }
        self.transition(p, Phase::Destroy)?;
        Ok(saved)
    }

    pub(super) fn restore_window(&mut self, p: &Program, saved: Values) -> Result<()> {
        let restored = self.saved_call(p, None, saved)?;
        self.select_initial(p)?;
        self.transition(p, Phase::Start)?;
        self.saved_call(p, Some(Phase::Restore), restored)?;
        self.transition(p, Phase::Resume)?;
        self.resumed = true;
        Ok(())
    }
}

impl Activity {
    /// Whether the next stable change will replace the visible Activity.
    /// The shell uses this to discard input focus and cached widget handles.
    pub fn configuration_recreates(&self) -> bool {
        self.configuration_target().is_some() && self.needs_replacement()
    }

    pub(super) fn needs_replacement(&self) -> bool {
        self.state.screen.phases[Phase::Save as usize].is_some()
            && self
                .program
                .viewport
                .zip(self.state.configured)
                .is_some_and(|(now, before)| now.changes(before) & !self.state.screen.changes != 0)
    }

    pub(super) fn replace_window(&mut self) -> Result<()> {
        // Run every callback on a draft. A malformed constructor, invalid
        // saved object or failed restore leaves the original screen live.
        let mut previous = self.state.clone();
        let saved = previous.freeze_window(&self.program)?;
        let next = State::begin_with_state(
            &self.program,
            previous.intent,
            previous.preferences,
            previous.private_clip,
            Some((previous.contexts, previous.numbers)),
            Some((saved, previous.screen.orientation)),
        )?;
        if next.pending.is_some() || !next.resumed {
            return Err(Bad);
        }
        self.publish(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(landscape: bool) -> Option<Viewport> {
        let [w, h] = if landscape {
            [800., 420.]
        } else {
            [420., 800.]
        };
        Viewport::from_window(w, h, 1., false)
    }

    fn launch() -> Activity {
        let mut p =
            crate::Package::inspect(include_bytes!("../../tests/rotation/Rotation.apk").to_vec())
                .unwrap();
        p.installable().unwrap();
        p.set_viewport(metrics(false));
        p.launch().unwrap()
    }

    #[test]
    fn orientation_is_per_screen_and_cannot_return_an_arbitrary_rotation() {
        let mut app = launch();
        for (constant, expected) in [
            (None, [0, 90, 180, 270]),
            (Some(0), [90; 4]),
            (Some(1), [0; 4]),
            (Some(5), [0; 4]),
            (Some(6), [90, 90, 90, 270]),
            (Some(7), [0, 0, 180, 0]),
            (Some(8), [270; 4]),
            (Some(9), [180; 4]),
            (Some(14), [270; 4]),
        ] {
            app.state.screen.orientation = constant;
            assert_eq!([0, 90, 180, 270].map(|v| app.preferred_rotation(v, 270)), expected);
            assert_eq!(app.preferred_rotation(23, 47) % 90, 0);
        }
        app.pause().unwrap();
        assert_eq!(app.preferred_rotation(270, 270), 0);
    }

    #[test]
    fn signed_adaptive_xml_follows_public_metrics_and_the_task_owns_its_request() {
        let apk = include_bytes!("../../tests/adaptive/Adaptive.apk");
        let mut package = crate::Package::inspect(apk.to_vec()).unwrap();
        package.installable().unwrap();
        let portrait = Viewport::from_window(360., 700., 1., false);
        let wide = Viewport::from_window(700., 360., 2., true);
        package.set_viewport(portrait);
        let mut app = package.launch().unwrap();
        assert_eq!(app.views()[0].text, "Upright");
        assert_eq!(app.views()[1].text, "Auto   Turns 0");
        app.click(2).unwrap();
        assert_eq!(app.preferred_rotation(0, 0), 90);
        app.set_viewport(wide);
        assert!(app.configuration_changed().unwrap());
        assert_eq!(app.views()[0].text, "Wide night");
        assert_eq!(app.views()[1].text, "Landscape   Turns 1");
        assert_eq!(app.preferred_rotation(270, 90), 90);
        app.click(2).unwrap();
        assert_eq!(app.preferred_rotation(90, 90), 0);
        app.set_viewport(portrait);
        assert!(app.configuration_changed().unwrap());
        assert_eq!(app.views()[0].text, "Upright");
        assert_eq!(app.views()[1].text, "Portrait   Turns 2");
        app.click(3).unwrap();
        assert_eq!(app.views()[1].text, "Auto   Turns 2");
        assert_eq!(app.preferred_rotation(270, 0), 270);
        for (metrics, expected) in [
            (Viewport::from_window(700., 360., 1., false), "Panorama"),
            (Viewport::from_window(420., 800., 2., true), "Reader"),
            (Viewport::from_window(600., 900., 1., true), "Tablet"),
            (Viewport::from_window(420., 799., 2., true), "Upright"),
        ] {
            app.set_viewport(metrics);
            assert!(app.configuration_changed().unwrap());
            assert_eq!(app.views()[0].text, expected);
        }
        let other = crate::Package::inspect(apk.to_vec()).unwrap().launch().unwrap();
        assert_eq!(other.views()[1].text, "Auto   Turns 0");
        assert_eq!(other.preferred_rotation(90, 0), 90);
    }

    #[test]
    fn rotation_carries_only_the_value_saved_by_the_running_dex() {
        let mut app = launch();
        assert_eq!(app.views()[0].text, "Count 0   Restores 0");
        app.click(1).unwrap();
        app.click(1).unwrap();
        for i in 1..=8 {
            let next = metrics(i % 2 != 0);
            app.set_viewport(next);
            app.set_viewport(next);
            assert_eq!(app.configuration_target(), next);
            assert!(app.configuration_recreates());
            assert_eq!(
                app.views()[0].text,
                alloc::format!("Count 2   Restores {}", i - 1)
            );
            assert!(app.configuration_changed().unwrap());
            assert_eq!(
                app.views()[0].text,
                alloc::format!("Count 2   Restores {}", i)
            );
            assert!(app.resumed());
            assert!(!app.configuration_changed().unwrap());
            assert!(!app.needs_save());
            assert_eq!(app.depth(), 1);
        }
        app.click(2).unwrap();
        assert_eq!(app.views()[0].text, "Count 0   Restores 8");
        assert_eq!(launch().views()[0].text, "Count 0   Restores 0");
    }

    #[test]
    fn no_replacement_for_a_paused_or_transiently_resized_window() {
        let mut app = launch();
        app.click(1).unwrap();
        app.set_viewport(metrics(true));
        app.set_viewport(metrics(false));
        assert!(!app.configuration_changed().unwrap());
        app.pause().unwrap();
        app.set_viewport(metrics(true));
        assert!(!app.configuration_recreates());
        assert!(!app.configuration_changed().unwrap());
        app.resume_foreground().unwrap();
        assert_eq!(app.views()[0].text, "Count 1   Restores 0");
        assert!(app.configuration_changed().unwrap());
        assert_eq!(app.views()[0].text, "Count 1   Restores 1");
    }

    #[test]
    fn save_and_restore_require_the_exact_super_call_and_commit_together() {
        for phase in [Phase::Save, Phase::Restore] {
            let mut app = launch();
            app.click(1).unwrap();
            app.set_viewport(metrics(true));
            let method = app.state.screen.phases[phase as usize].unwrap();
            let code = &mut app.program.methods[method].as_mut().unwrap().ops;
            let idx = code
                .iter()
                .position(|op| {
                    matches!(op, Op::Invoke {
                target: Call::BasePhase(p), ..
            } if *p == phase)
                })
                .unwrap();
            let original = core::mem::replace(&mut code[idx], Op::Nop);
            assert!(app.configuration_changed().is_err());
            assert!(app.resumed());
            assert_eq!(app.views()[0].text, "Count 1   Restores 0");
            assert_eq!(app.configuration_target(), metrics(true));
            app.program.methods[method].as_mut().unwrap().ops[idx] = original;
            assert!(app.configuration_changed().unwrap());
            assert_eq!(app.views()[0].text, "Count 1   Restores 1");
        }
    }

    #[test]
    fn only_restored_creation_can_edit_private_preferences_and_never_acquires_a_gesture() {
        use crate::dex::Access;
        let app = launch();
        for step in [Step::Constructor, Step::Create, Step::Bundle] {
            let mut b = Budget::new(&app.state).unwrap();
            b.recreating = Some(step);
            b.gesture = true;
            assert!(!b.has_foreground_gesture());
            for edit in [Access::Edit, Access::PutInt, Access::Apply] {
                let call = Call::Preferences(edit);
                assert_eq!(b.check_phase(call).is_ok(), step == Step::Create);
            }
            assert!(b.check_phase(Call::GetClip).is_err());
            b.phase = Some((Phase::Restore, false));
            assert!(b.check_phase(Call::Preferences(Access::Edit)).is_err());
        }
    }

    #[test]
    fn a_new_window_cannot_replace_the_framework_bundle_or_conjure_a_tap() {
        let a = launch();
        let mut budget = Budget::new(&a.state).unwrap();
        budget.recreating = Some(Step::Bundle);
        budget.gesture = true;
        assert!(!budget.has_foreground_gesture());
        assert!(budget.check_phase(Call::GetClip).is_err());
        assert!(budget.check_phase(Call::SetClip).is_err());
        budget.phase = Some((Phase::Save, false));
        let original = budget.allocate_bundle(Some(Values::new())).unwrap();
        let another = budget.allocate_bundle(Some(Values::new())).unwrap();
        for other in [another, Value::Int(0), Value::This] {
            assert!(
                budget
                    .super_phase(Some(2), 2, Phase::Save, &[Value::This, other])
                    .is_err()
            );
        }
        budget
            .super_phase(Some(2), 2, Phase::Save, &[Value::This, original])
            .unwrap();
    }
}

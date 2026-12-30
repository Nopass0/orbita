//! A package owns one field-free factory. Its framework parent resolves
//! the exact verified constructor and hands the reference back only after
//! its return. No DEX register carries a class loader or host pointer.
use super::*;
use crate::dex::Component;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Cold,
    Ready,
    Enter(Component),
    Building(Component),
    Returned(Component),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProviderPhase {
    Initializing,
    Pending,
    Constructed,
    Checking,
    Attached,
    Ready,
}

impl Component {
    fn callback(self, p: &Program) -> Result<Option<usize>> {
        Ok(match self {
            Self::Application => p.factory.as_ref().and_then(|f| f.application),
            Self::Provider => p.factory.as_ref().and_then(|f| f.provider),
            Self::Activity => p.factory.as_ref().and_then(|f| f.activity),
            _ => return Err(Error::Framework),
        })
    }

    fn receiver(self) -> Result<Value> {
        match self {
            Self::Activity => Ok(Value::This),
            Self::Application => Ok(Value::Application),
            Self::Provider => Ok(Value::Provider),
            _ => Err(Error::Framework),
        }
    }
}

impl State {
    pub(super) fn constructor(&self, p: &Program, kind: Component) -> Result<Option<usize>> {
        match kind {
            Component::Application => Ok(p.application.as_ref().map(|a| a.init)),
            Component::Provider => Ok(Some(p.provider.as_ref().ok_or(Bad)?.init)),
            Component::Activity
                if p.screens
                    .get(&self.intent.target)
                    .is_some_and(|s| s.init == self.screen.init) =>
            {
                Ok(Some(self.screen.init))
            }
            _ => Err(Bad),
        }
    }

    fn class_name(&self, p: &Program, kind: Component) -> Result<Value> {
        let class = self.class_of(p, kind.receiver()?)?;
        class.name(p)?;
        Ok(Value::ClassName(class))
    }

    // The inherited factory operation causes class initialization. An
    // override must enter its checked invoke-super first. The static frame
    // returns directly to the constructor without leaving the shared budget.
    fn constructor_frame(&self, p: &Program, kind: Component) -> Result<Option<Frame>> {
        if kind == Component::Application
            && let Some(id) = self.numbers.first(p)?
        {
            return Ok(Some(Frame::new(p, id, &[])?));
        }
        if kind == Component::Provider {
            let provider = p.provider.as_ref().ok_or(Bad)?;
            if let Some(id) = provider.clinit {
                if !self.initializing_provider(p, id) {
                    return Err(Bad);
                }
                return Ok(Some(Frame::new(p, id, &[])?));
            }
            if self.provider != Some(ProviderPhase::Pending) {
                return Err(Bad);
            }
        }
        self.constructor(p, kind)?
            .map(|id| Frame::new(p, id, &[kind.receiver()?]))
            .transpose()
    }

    pub(super) fn instantiate(
        &mut self,
        p: &Program,
        kind: Component,
        budget: &mut Budget,
    ) -> Result<()> {
        if self.attached
            || self.initialized
            || self.created
            || self.factory != p.factory.as_ref().map(|_| Phase::Ready)
        {
            return Err(Bad);
        }
        let receiver = kind.receiver()?;
        let Some(id) = kind.callback(p)? else {
            // No override. Use the inherited framework operation directly.
            if let Some(first) = self.constructor_frame(p, kind)?
                && self.run(p, first, budget)?.is_some()
            {
                return Err(Bad);
            }
            return Ok(());
        };
        let args = [
            Value::Factory,
            Value::PackageLoader,
            self.class_name(p, kind)?,
            Value::CurrentIntent,
        ];
        let n = if kind == Component::Activity { 4 } else { 3 };
        self.factory = Some(Phase::Enter(kind));
        let frame = Frame::new(p, id, &args[..n])?;
        if self.run(p, frame, budget)? != Some(receiver)
            || self.factory != Some(Phase::Returned(kind))
        {
            return Err(Bad);
        }
        self.factory = Some(Phase::Ready);
        Ok(())
    }

    // attachInfo inherits the framework implementation: establish the
    // Application context after successful construction, then enter the
    // verified callback exactly once. No IPC endpoint or URI is published.
    pub(super) fn start_provider(
        &mut self,
        p: &Program,
        budget: Budget,
        steps: usize,
    ) -> Result<Budget> {
        let provider = p.provider.as_ref().ok_or(Bad)?;
        let mut budget = budget.next_application_phase(self, steps)?;
        if !matches!(
            self.provider,
            Some(ProviderPhase::Pending | ProviderPhase::Initializing)
        ) {
            return Err(Bad);
        }
        self.instantiate(p, Component::Provider, &mut budget)?;
        if self.provider != Some(ProviderPhase::Constructed) {
            return Err(Bad);
        }
        let mut budget = budget.next_application_phase(self, steps)?;
        if let Some(attach) = provider.attach {
            if !self.application_bound || provider.authority.is_none() {
                return Err(Bad);
            }
            self.provider = Some(ProviderPhase::Checking);
            let callback = Frame::new(
                p,
                attach,
                &[Value::Provider, Value::Application, Value::ProviderInfo],
            )?;
            if self.run(p, callback, &mut budget)?.is_some()
                || self.provider != Some(ProviderPhase::Ready)
            {
                return Err(Bad);
            }
            return Ok(budget);
        }
        self.provider = Some(ProviderPhase::Attached);
        let callback = Frame::new(p, provider.create, &[Value::Provider])?;
        if self.run(p, callback, &mut budget)? != Some(Value::Int(1)) {
            return Err(Bad);
        }
        self.provider = Some(ProviderPhase::Ready);
        Ok(budget)
    }

    pub(super) fn checking_provider(&self) -> bool {
        self.provider == Some(ProviderPhase::Checking)
            && self.application_bound
            && !self.attached
            && !self.created
            && !self.initialized
    }

    pub(super) fn attach_provider(
        &mut self,
        p: &Program,
        method: usize,
        args: &[Value],
    ) -> Result<Frame> {
        let provider = p.provider.as_ref().ok_or(Bad)?;
        if !self.checking_provider()
            || provider.attach != Some(method)
            || provider.authority.is_none()
            || args != [Value::Provider, Value::Application, Value::ProviderInfo]
        {
            return Err(Bad);
        }
        self.provider = Some(ProviderPhase::Attached);
        Frame::new(p, provider.create, &[Value::Provider])
    }

    pub(super) fn initializing_provider(&self, p: &Program, method: usize) -> bool {
        self.provider == Some(ProviderPhase::Initializing)
            && self.application_bound
            && !self.attached
            && !self.initialized
            && !self.created
            && p.provider
                .as_ref()
                .is_some_and(|plan| plan.clinit == Some(method))
    }

    pub(super) fn finish_provider_static(&mut self, p: &Program, frame: &mut Frame) -> Result<()> {
        if !self.initializing_provider(p, frame.method)
            || frame.member.is_some()
            || frame.component.is_some_and(|c| c != Component::Provider)
        {
            return Err(Bad);
        }
        let id = p.provider.as_ref().ok_or(Bad)?.init;
        let mut next = Frame::new(p, id, &[Value::Provider])?;
        next.component = frame.component;
        self.provider = Some(ProviderPhase::Pending);
        *frame = next;
        Ok(())
    }

    pub(super) fn provider_call(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        target: Call,
        args: &[Value],
    ) -> Result<()> {
        let provider = p.provider.as_ref().ok_or(Bad)?;
        if self.initialized || self.attached || self.created || args != [Value::Provider] {
            return Err(Bad);
        }
        match (target, self.provider) {
            (Call::ProviderInit, Some(ProviderPhase::Pending))
                if frame.method == provider.init && frame.ip == 1 =>
            {
                self.provider = Some(ProviderPhase::Constructed)
            }
            (Call::ProviderContext, Some(ProviderPhase::Attached))
                if frame.method == provider.create =>
            {
                frame.result = Some(Value::Application)
            }
            _ => return Err(Bad),
        }
        Ok(())
    }

    pub(super) fn factory_call(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        target: Call,
        args: &[Value],
    ) -> Result<Option<Frame>> {
        let factory = p.factory.as_ref().ok_or(Bad)?;
        match target {
            Call::FactoryInit
                if self.factory == Some(Phase::Cold)
                    && frame.method == factory.init
                    && frame.ip == 1
                    && args == [Value::Factory] =>
            {
                self.factory = Some(Phase::Ready);
                Ok(None)
            }
            Call::FactorySuper(kind)
                if self.factory == Some(Phase::Enter(kind))
                    && kind.callback(p)? == Some(frame.method)
                    && frame.ip == 1 =>
            {
                let [Value::Factory, Value::PackageLoader, name, tail @ ..] = args else {
                    return Err(Bad);
                };
                if *name != self.class_name(p, kind)?
                    || if kind == Component::Activity {
                        tail != [Value::CurrentIntent]
                    } else {
                        !tail.is_empty()
                    }
                {
                    return Err(Bad);
                }
                self.factory = Some(Phase::Building(kind));
                if let Some(mut next) = self.constructor_frame(p, kind)? {
                    next.component = Some(kind);
                    Ok(Some(next))
                } else {
                    // The platform owns the default android.app.Application.
                    frame.result = Some(self.component_created(kind)?);
                    Ok(None)
                }
            }
            Call::FactoryHelper(id) if factory.helper == Some(id) && frame.ip == 3 => {
                let Some(Phase::Returned(kind)) = self.factory else {
                    return Err(Bad);
                };
                if kind.callback(p)? != Some(frame.method) || args != [kind.receiver()?] {
                    return Err(Bad);
                }
                Ok(Some(Frame::new(p, id, args)?))
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn component_created(&mut self, kind: Component) -> Result<Value> {
        if self.factory != Some(Phase::Building(kind))
            || self.attached
            || self.created
            || self.initialized != (kind == Component::Activity)
        {
            return Err(Bad);
        }
        let result = kind.receiver()?;
        self.factory = Some(Phase::Returned(kind));
        Ok(result)
    }

    pub(super) fn check_component(
        &self,
        p: &Program,
        frame: &Frame,
        kind: Component,
        value: Value,
    ) -> Result<()> {
        if self.factory != Some(Phase::Returned(kind))
            || frame.ip != 5
            || kind.callback(p)? != Some(frame.method)
            || kind.receiver()? != value
        {
            return Err(Bad);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Activity {
        crate::Package::inspect(include_bytes!("../../tests/application/Application.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    fn before_start(app: &Activity) -> State {
        let mut s = app.state.clone();
        s.initialized = false;
        s.attached = false;
        s.created = false;
        s
    }

    #[test]
    fn short_factory_and_application_use_one_executor_before_the_two_activity_events() {
        use core::sync::atomic::Ordering;
        let mut app = app();
        let starts = |a: &Activity| {
            a.program
                .image
                .as_ref()
                .unwrap()
                .starts
                .load(Ordering::Relaxed)
        };
        assert_eq!(starts(&app), 3);
        let mut expected = 3;
        for delta in [3, 1] {
            app.click(3).unwrap();
            expected += delta;
            assert_eq!(starts(&app), expected);
        }
    }

    #[test]
    fn factory_shares_the_native_step_budget_with_the_real_constructor_and_helper() {
        let app = app();
        let p = &app.program;
        for kind in [Component::Application, Component::Activity] {
            for steps in [8, 9] {
                let mut state = before_start(&app);
                let mut budget = Budget::new(&state).unwrap();
                budget.steps = steps;
                let result = state.instantiate(p, kind, &mut budget);
                assert_eq!(budget.steps, 0);
                if steps == 8 {
                    assert_eq!(result, Err(Error::Budget));
                } else {
                    result.unwrap();
                    assert_eq!(state.initialized, kind == Component::Activity);
                    assert_eq!(state.factory, Some(Phase::Ready));
                }
            }
        }
        let s = before_start(&app);
        let mut budget = Budget::new(&s).unwrap();
        assert_eq!(
            s.clone().instantiate(p, Component::Service, &mut budget),
            Err(Error::Framework)
        );
    }

    #[test]
    fn default_application_and_inherited_factory_callbacks_have_distinct_costs() {
        let mut plain = app();
        let mut state = before_start(&plain);
        // Exercise the framework defaults in isolation. No unverified class
        // or string can supply an alternative to the installed launcher.
        plain.program.application = None;
        assert_eq!(
            state.class_name(&plain.program, Component::Application),
            Ok(Value::ClassName(ClassId::FrameworkApplication))
        );
        let mut b = Budget::new(&state).unwrap();
        state
            .instantiate(&plain.program, Component::Application, &mut b)
            .unwrap();
        assert_eq!(STEPS - b.steps, 7);
        let mut app = app();
        let mut state = before_start(&app);
        let factory = app.program.factory.as_mut().unwrap();
        factory.application = None;
        factory.activity = None;
        for kind in [Component::Application, Component::Activity] {
            let mut b = Budget::new(&state).unwrap();
            state.instantiate(&app.program, kind, &mut b).unwrap();
            assert_eq!(STEPS - b.steps, 2);
        }
        assert!(state.initialized);
    }

    #[test]
    fn factory_checks_the_current_intent_class_loader_and_typed_return() {
        use Value::*;
        let app = app();
        let p = &app.program;
        let f = p.factory.as_ref().unwrap();
        let mut s = before_start(&app);
        let k = Component::Activity;
        s.factory = Some(Phase::Enter(k));
        let name = ClassName(ClassId::Activity(p.entry));
        let args = [Factory, PackageLoader, name, CurrentIntent];
        let mut frame = Frame::new(p, f.activity.unwrap(), &args).unwrap();
        frame.ip = 1;
        let other = *p.screens.keys().find(|&&id| id != p.entry).unwrap();
        for (slot, value) in [
            (0, This),
            (1, Application),
            (2, ClassName(ClassId::Activity(other))),
            (2, ClassName(ClassId::Application)),
            (3, Intent(0)),
            (3, Int(0)),
        ] {
            let mut wrong = args;
            wrong[slot] = value;
            assert!(
                s.factory_call(p, &mut frame, Call::FactorySuper(k), &wrong)
                    .is_err()
            );
            assert_eq!(s.factory, Some(Phase::Enter(k)));
        }
        let next = s
            .factory_call(p, &mut frame, Call::FactorySuper(k), &args)
            .unwrap()
            .unwrap();
        assert_eq!(next.method, p.screens[&p.entry].init);
        assert_eq!(next.component, Some(k));
        assert!(
            s.factory_call(p, &mut frame, Call::FactorySuper(k), &args)
                .is_err()
        );
        assert_eq!(s.component_created(k), Err(Bad));
        s.initialized = true;
        assert_eq!(s.component_created(k), Ok(This));
        frame.ip = 5;
        assert_eq!(s.check_component(p, &frame, k, This), Ok(()));
        assert_eq!(s.check_component(p, &frame, k, Application), Err(Bad));
        assert_eq!(
            s.check_component(p, &frame, Component::Application, This),
            Err(Bad)
        );
    }

    #[test]
    fn nested_intents_run_the_activity_factory_only_and_abort_transactionally() {
        let mut app = app();
        let f = app.program.factory.as_ref().unwrap();
        let provider = app.program.provider.as_ref().unwrap();
        for id in [
            f.init,
            f.application.unwrap(),
            f.provider.unwrap(),
            provider.init,
            provider.create,
        ] {
            app.program.methods[id].as_mut().unwrap().ops.clear();
        }
        app.click(3).unwrap();
        assert_eq!(app.views()[0].text, "Second screen");
        app.click(3).unwrap();
        let f = app.program.factory.as_ref().unwrap();
        app.program.methods[f.activity.unwrap()]
            .as_mut()
            .unwrap()
            .ops
            .clear();
        assert!(app.click(3).is_err());
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[0].text, "Application launches");
        assert_eq!(app.views()[2].text, "1");
    }

    #[test]
    fn provider_callbacks_cannot_escape_the_cold_start_or_reset_its_budget() {
        let app = app();
        let p = &app.program;
        let provider = p.provider.as_ref().unwrap();
        let state = || {
            let mut s = before_start(&app);
            s.provider = Some(ProviderPhase::Pending);
            s
        };
        let mut s = state();
        let mut frame = Frame::new(p, provider.create, &[Value::Provider]).unwrap();
        for phase in [
            None,
            Some(ProviderPhase::Pending),
            Some(ProviderPhase::Constructed),
            Some(ProviderPhase::Ready),
        ] {
            s.provider = phase;
            assert!(
                s.provider_call(p, &mut frame, Call::ProviderContext, &[Value::Provider])
                    .is_err()
            );
        }
        s.provider = Some(ProviderPhase::Attached);
        assert!(
            s.provider_call(p, &mut frame, Call::ProviderContext, &[Value::Application])
                .is_err()
        );
        assert!(
            s.provider_call(p, &mut frame, Call::ProviderContext, &[Value::This])
                .is_err()
        );
        s.provider_call(p, &mut frame, Call::ProviderContext, &[Value::Provider])
            .unwrap();
        assert_eq!(frame.result, Some(Value::Application));
        for fuel in [24, 25] {
            let mut s = state();
            let mut b = Budget::new(&s).unwrap();
            b.steps = fuel;
            let result = s.start_provider(p, b, p.application.as_ref().unwrap().steps);
            if fuel == 24 {
                assert!(matches!(result, Err(Error::Budget)));
            } else {
                let b = result.unwrap();
                assert_eq!(b.steps, 0);
                assert_eq!(s.provider, Some(ProviderPhase::Ready));
                assert!(s.start_provider(p, Budget::new(&s).unwrap(), 0).is_err());
            }
        }
    }

    #[test]
    fn provider_failure_after_apply_does_not_publish_a_screen_or_private_record() {
        let mut package = crate::Package::inspect(
            include_bytes!("../../tests/application/Application.apk").to_vec(),
        )
        .unwrap();
        let p = package.program.as_mut().unwrap();
        let id = p.provider.as_ref().unwrap().create;
        let body = &mut p.methods[id].as_mut().unwrap().ops;
        let [.., Op::Const(_, value), Op::Return(Some(_))] = body.as_mut_slice() else {
            panic!()
        };
        assert_eq!(*value, 1);
        *value = 0;
        assert!(matches!(package.launch(), Err(Error::State)));
    }

    #[test]
    fn cold_start_never_skips_a_declared_method_or_retries_the_default() {
        for i in 0..9 {
            let mut package = crate::Package::inspect(
                include_bytes!("../../tests/application/Application.apk").to_vec(),
            )
            .unwrap();
            let p = package.program.as_mut().unwrap();
            let f = p.factory.as_ref().unwrap();
            let id = [
                f.init,
                f.application.unwrap(),
                f.helper.unwrap(),
                p.application.as_ref().unwrap().init,
                f.provider.unwrap(),
                p.provider.as_ref().unwrap().init,
                p.provider.as_ref().unwrap().create,
                f.activity.unwrap(),
                p.screens[&p.entry].init,
            ][i];
            p.methods[id].as_mut().unwrap().ops.clear();
            assert!(package.launch().is_err(), "method {id}");
        }
    }
}

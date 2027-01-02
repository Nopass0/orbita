//! Continue the existing native event. A verified class declaration is
//! not permission to enter it before providers, or on a detached source.
use super::*;

impl Event<'_> {
    pub(super) fn after_attach(&mut self) -> Result<StreamStop> {
        if self.phase != Phase::Attached {
            return Err(Bad);
        }
        let context = self.checked_context()?;
        match early::installed(self.plan) {
            Ok(()) => (),
            Err(Error::Storage) => return Ok(StreamStop::Attached),
            Err(error) => return Err(error),
        }
        let attach = self.plan.attach.as_ref().ok_or(Bad)?;
        let lifecycle = attach.lifecycle.as_ref().ok_or(Bad)?;
        if !lifecycle.providers.is_empty() {
            let count = lifecycle.providers.len();
            #[cfg(feature = "stream-launch")]
            let count = if self
                .installed_contract
                .or(attach.contract)
                .is_some_and(|contract| contract.construct_provider)
            {
                let target = self.plan.provider_target()?.ok_or(Bad)?;
                self.construct_provider(target)?;
                let state = self.provider.as_ref().ok_or(Bad)?;
                if self.installed_contract.is_some() || state.completed() == count {
                    // Validate the same returns and XML cursor as the console
                    // without building a transcript or inflating a second XML.
                    let at = state.report(target, &mut provider::Validate)?;
                    if state.initialized()
                        && (at != "after" || !self.provider_xml.as_ref().ok_or(Bad)?.finished())
                    {
                        return Err(Bad);
                    }
                }
                count.checked_sub(state.completed()).ok_or(Bad)?
            } else {
                count
            };
            self.phase = Phase::ProvidersChecked;
            if count == 0 {
                #[cfg(feature = "stream-launch")]
                if let Some(stop) = self.start_application()? {
                    return Ok(stop);
                }
                return Ok(StreamStop::ProvidersComplete {
                    count: lifecycle.providers.len(),
                });
            }
            return Ok(StreamStop::Providers { count });
        }
        // An attach contract alone never grants authority to enter
        // an Application callback or an Activity at that API level.
        if self.installed_contract.is_some() || attach.contract.is_some() {
            return Ok(StreamStop::Attached);
        }
        let Some(create) = &lifecycle.callback else {
            return Ok(StreamStop::Attached);
        };
        context
            .loader
            .primary_class(&create.owner, create.owner_type)?;
        if !create.linked {
            self.phase = Phase::CreationPending;
            return Ok(StreamStop::Dependency {
                method: create.id,
                owner: create.owner.clone(),
                name: "onCreate".into(),
            });
        }
        if !self.plan.bindings.iter().any(|row| {
            row.id == create.id
                && row.owner == create.owner
                && row.owner_type == create.owner_type
                && row.name == "onCreate"
        }) {
            return Err(Bad);
        }
        self.phase = Phase::Creating;
        self.void(create.id, &[Value::Application], 0)?;
        if self.phase != Phase::SuperCreated {
            return Err(Bad);
        }
        self.checked_context()?;
        self.phase = Phase::Created;
        Ok(StreamStop::Created)
    }

    pub(super) fn create_service(
        &mut self,
        id: usize,
        target: Call,
        args: &[Value],
    ) -> Result<Option<Value>> {
        let lifecycle = self
            .plan
            .attach
            .as_ref()
            .and_then(|a| a.lifecycle.as_ref())
            .ok_or(Bad)?;
        if !lifecycle.providers.is_empty()
            || !lifecycle
                .callback
                .as_ref()
                .is_some_and(|c| c.linked && c.id == id)
            || (self.phase == Phase::Creating && target != Call::AppCreate)
        {
            return Err(Bad);
        }
        self.framework_creation(target, args)
    }
    // Only a caller with a verified body and a bound context can dispatch
    // here. An inherited callback can fetch its context before calling super.
    pub(super) fn framework_creation(
        &mut self,
        target: Call,
        args: &[Value],
    ) -> Result<Option<Value>> {
        if args != [Value::Application] {
            return Err(Bad);
        }
        self.checked_context()?;
        match (&self.phase, target) {
            (Phase::Creating, Call::AppCreate) => {
                self.phase = Phase::SuperCreated;
                Ok(None)
            }
            (Phase::Creating | Phase::SuperCreated, Call::ApplicationContext) => {
                Ok(Some(Value::Application))
            }
            (Phase::SuperCreated, Call::GetClassLoader) => Ok(Some(Value::PackageLoader)),
            (Phase::SuperCreated, Call::GetClass) => {
                self.plan.application_class()?;
                Ok(Some(Value::Class(ClassId::Application)))
            }
            _ => Err(Bad),
        }
    }
}

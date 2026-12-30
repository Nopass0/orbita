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
            #[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
            if let Some(target) = self.plan.provider_target()? {
                self.construct_provider(target)?;
            }
            self.phase = Phase::ProvidersPending;
            return Ok(StreamStop::Providers {
                count: lifecycle.providers.len(),
            });
        }
        // A scoped attach diagnostic grants no authority to start any
        // provider, Application callback or Activity under its API input.
        #[cfg(any(test, feature = "startup-probe"))]
        if attach.contract.is_some() {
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
            || args != [Value::Application]
        {
            return Err(Bad);
        }
        self.checked_context()?;
        match (&self.phase, target) {
            (Phase::Creating, Call::AppCreate) => {
                self.phase = Phase::SuperCreated;
                Ok(None)
            }
            (Phase::SuperCreated, Call::ApplicationContext) => Ok(Some(Value::Application)),
            (Phase::SuperCreated, Call::GetClassLoader) => Ok(Some(Value::PackageLoader)),
            (Phase::SuperCreated, Call::GetClass) => {
                self.plan.application_class()?;
                Ok(Some(Value::Class(ClassId::Application)))
            }
            _ => Err(Bad),
        }
    }
}

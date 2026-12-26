//! A no-field Application has a distinct context and runs before the first
//! Activity. Validate an acyclic bootstrap, never an implicit service entry.
use super::*;

pub(crate) struct Application {
    pub name: String,
    pub init: usize,
    pub create: Option<usize>,
}

#[derive(Default)]
pub(super) struct Methods {
    init: Option<usize>,
    create: Option<usize>,
}

pub(super) fn context(name: &str, proto: &Proto) -> Result<Target> {
    // D8 may emit the concrete subclass as the owner of inherited methods.
    let target = Target::framework(APPLICATION, false, name, proto)?;
    if matches!(
        target.call,
        Call::Preferences(Access::Open) | Call::ApplicationContext | Call::GetPackageName
    ) {
        Ok(target)
    } else {
        Err(Error::Framework)
    }
}

impl Methods {
    pub fn declare(&mut self, id: usize, name: &str, proto: &Proto) -> Result<Target> {
        let slot = match name {
            "<init>" => &mut self.init,
            "onCreate" => &mut self.create,
            _ => return Err(Error::Framework),
        };
        if proto.descriptor != "()V" || slot.replace(id).is_some() {
            return Err(Error::Framework);
        }
        // Only the trusted package entry may dispatch these two methods.
        Ok(Target {
            call: Call::Initializer,
            argc: 1,
            is_static: false,
            returns: false,
        })
    }

    pub fn finish(self, descriptor: &str, base: usize) -> Result<Application> {
        let name = descriptor
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .ok_or(Bad)?;
        if name.contains('.') || name.starts_with("android/") || name.starts_with("java/") {
            return Err(Error::Framework);
        }
        Ok(Application {
            name: name.replace('/', "."),
            init: base + self.init.ok_or(Bad)?,
            create: self.create.map(|id| base + id),
        })
    }

    pub fn validate(&self, id: usize, registers: usize, ops: &[Op]) -> Result<()> {
        use Call::*;
        let expected = if Some(id) == self.init {
            AppInit
        } else if Some(id) == self.create {
            AppCreate
        } else {
            if ops.iter().any(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: AppInit | AppCreate,
                        ..
                    }
                )
            }) {
                return Err(Error::Framework);
            }
            return Ok(());
        };
        // The first instruction is the corresponding invoke-direct/super
        // on the unmodified receiver. No DEX callback can repeat it later.
        let [
            Op::Invoke {
                target,
                argc: 1,
                args,
            },
            body @ ..,
            Op::Return(None),
        ] = ops
        else {
            return Err(Error::Framework);
        };
        if *target != expected
            || usize::from(args[0]) + 1 != registers
            || (expected == AppInit && !body.is_empty())
        {
            return Err(Error::Framework);
        }
        for op in body {
            match op {
                Op::Const(..)
                | Op::Label(..)
                | Op::Move(..)
                | Op::Result(..)
                | Op::Literal { .. }
                | Op::Math { .. }
                | Op::Nop
                | Op::Invoke {
                    target: Preferences(_) | ApplicationContext | GetPackageName,
                    ..
                } => {}
                _ => return Err(Error::Framework),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(target: Call, receiver: u8) -> Op {
        Op::Invoke {
            target,
            argc: 1,
            args: [receiver, 0, 0, 0, 0],
        }
    }

    #[test]
    fn application_rejects_forged_callbacks_or_startup_side_effects() {
        let app = Methods {
            init: Some(1),
            create: Some(4),
        };
        let end = || Op::Return(None);
        assert!(app.validate(1, 1, &[call(Call::AppInit, 0), end()]).is_ok());
        assert!(
            app.validate(4, 3, &[call(Call::AppCreate, 2), end()])
                .is_ok()
        );
        for (method, receiver, target) in [
            (1, 1, Call::AppCreate),
            (4, 1, Call::AppInit),
            (2, 1, Call::AppCreate),
            (4, 0, Call::AppCreate),
        ] {
            assert!(
                app.validate(method, 2, &[call(target, receiver), end()])
                    .is_err()
            );
        }
        for side_effect in [
            call(Call::AppCreate, 0),
            Op::Goto(0),
            call(Call::GetService, 0),
            call(Call::Local(3), 0),
            call(Call::SetContent, 0),
        ] {
            assert_eq!(
                app.validate(4, 1, &[call(Call::AppCreate, 0), side_effect, end()]),
                Err(Error::Framework)
            );
        }
        assert!(app.finish("Ldev/orbita/app.Bad;", 0).is_err());
    }
}

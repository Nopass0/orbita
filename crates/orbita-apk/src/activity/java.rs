//! Closed set of class identities for registered APK and framework values.
//! Looking up an identity never initializes a class or loads another file.
use super::*;

impl ClassId {
    pub(super) fn name(self, program: &Program) -> Result<&str> {
        Ok(match self {
            Self::Activity(index) => program
                .screen_names
                .as_ref()
                .and_then(|names| names.get(&index))
                .ok_or(Bad)?,
            Self::Application => &program.application.as_ref().ok_or(Bad)?.name,
            Self::Provider => &program.provider.as_ref().ok_or(Bad)?.name,
            Self::FrameworkApplication => "android.app.Application",
            Self::String => "java.lang.String",
            Self::Integer => "java.lang.Integer",
            Self::Class => "java.lang.Class",
        })
    }
}

impl State {
    pub(super) fn class_of(&self, p: &Program, receiver: Value) -> Result<ClassId> {
        match receiver {
            Value::This => {
                let target = self.intent.target;
                if p.screens.get(&target).ok_or(Bad)?.init != self.screen.init {
                    return Err(Bad);
                }
                Ok(ClassId::Activity(target))
            }
            Value::Provider if p.provider.is_some() => Ok(ClassId::Provider),
            Value::Class(ClassId::Provider) if p.provider.is_none() => Err(Bad),
            Value::Application if p.application.is_some() => Ok(ClassId::Application),
            Value::Application => Ok(ClassId::FrameworkApplication),
            Value::Class(ClassId::Activity(id)) if !p.screens.contains_key(&id) => Err(Bad),
            Value::Class(ClassId::Application) if p.application.is_none() => Err(Bad),
            Value::Class(_) => Ok(ClassId::Class),
            Value::Integer(_) => Ok(ClassId::Integer),
            // Null also matches string fields. A discarded getClass
            // result must still fail on a null or primitive receiver.
            Value::Int(_) => Err(Bad),
            Value::String(i) if p.strings.get(usize::from(i)).is_none() => Err(Bad),
            Value::Input(i) if self.inputs.get(usize::from(i)).is_none() => Err(Bad),
            Value::ClassName(id) => {
                id.name(p)?;
                Ok(ClassId::String)
            }
            value if value.matches(Field::String) => Ok(ClassId::String),
            _ => Err(Error::Framework),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;

    #[test]
    fn class_lookup_validates_identity_and_never_promotes_null_or_an_integer() {
        let bytes = include_bytes!("../../tests/sessionowner/SessionOwner.apk");
        let mut app = Package::inspect(bytes.to_vec()).unwrap().launch().unwrap();
        assert!(app.program.screen_names.is_none());
        for button in [0, 1, 2] {
            if button != 0 {
                app.click(button).unwrap();
            }
            let p = &app.program;
            let s = &mut app.state;
            let mut budget = Budget::new(s).unwrap();
            let id = s.class_of(p, Value::This).unwrap();
            assert_eq!(id, ClassId::Activity(s.intent.target));
            assert_eq!(id == ClassId::Activity(p.entry), button != 1);
            assert_eq!(
                s.class_of(p, Value::ClassName(ClassId::Application)),
                Ok(ClassId::String)
            );
            assert_eq!(s.class_of(p, Value::Class(id)), Ok(ClassId::Class));
            assert_eq!(s.class_of(p, Value::Integer(0)), Ok(ClassId::Integer));
            assert_eq!(s.class_of(p, Value::Application), Ok(ClassId::Application));
            assert_ne!(id, ClassId::Application);
            for bad in [
                Value::Int(0),
                Value::Int(1),
                Value::Int(-1),
                Value::BaseContext,
                Value::String(u16::MAX),
                Value::Input(u16::MAX),
                Value::Class(ClassId::Activity(usize::MAX)),
            ] {
                assert!(s.platform(p, Call::GetClass, &[bad], &mut budget).is_err());
                assert!(s.platform(p, Call::ClassName, &[bad], &mut budget).is_err());
            }
            assert!(
                s.platform(p, Call::ClassName, &[Value::This], &mut budget)
                    .is_err()
            );
            assert!(s.platform(p, Call::GetClass, &[], &mut budget).is_err());
        }
    }

    #[test]
    fn application_without_custom_class_reports_only_the_framework_name() {
        let bytes = include_bytes!("../../tests/counter/Counter.apk");
        let app = Package::inspect(bytes.to_vec()).unwrap().launch().unwrap();
        assert_eq!(
            app.state.class_of(&app.program, Value::Application),
            Ok(ClassId::FrameworkApplication)
        );
        assert_eq!(
            ClassId::FrameworkApplication.name(&app.program),
            Ok("android.app.Application")
        );
        assert_eq!(ClassId::Application.name(&app.program), Err(Bad));
    }
}

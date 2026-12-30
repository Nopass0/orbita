//! Closed set of class identities for registered APK and framework values.
//! Looking up an identity never initializes a class or loads another file.
use super::*;

use crate::dex::LoaderClass;

// A resolver is an opaque, scoped handle. Do not let a scalar, another
// object or an invalid register be mistaken for a loader or a null.
pub(super) fn loader_test(class: LoaderClass, object: Value) -> Result<Value> {
    let matches = match object {
        Value::PackageLoader => class == LoaderClass::Java,
        Value::Int(0) => false,
        _ => return Err(Bad),
    };
    Ok(Value::Int(i32::from(matches)))
}

impl ClassId {
    pub(super) fn name(self, program: &Program) -> Result<&str> {
        Ok(match self {
            Self::Activity(index) => program
                .screen_names
                .as_ref()
                .and_then(|names| names.get(&index))
                .ok_or(Bad)?,
            Self::Defined(index) => program
                .loader_names
                .as_ref()
                .and_then(|names| names.get(usize::from(index)))
                .ok_or(Bad)?,
            Self::Application => &program.application.as_ref().ok_or(Bad)?.name,
            Self::Provider => &program.provider.as_ref().ok_or(Bad)?.name,
            Self::Fragment => program.fragment_name.as_deref().ok_or(Bad)?,
            Self::FrameworkApplication => "android.app.Application",
            Self::String => "java.lang.String",
            Self::Integer => "java.lang.Integer",
            Self::Class => "java.lang.Class",
        })
    }
}

impl Program {
    // Only exact binary names from this already linked APK can produce
    // identities. ClassLoader.loadClass does not initialize the class.
    pub(super) fn load_class(&self, name: &str) -> Result<ClassId> {
        let slot = self
            .loader_names
            .as_ref()
            .ok_or(Error::Framework)?
            .binary_search_by(|candidate| candidate.as_str().cmp(name))
            .map_err(|_| Error::Framework)?;
        if self
            .application
            .as_ref()
            .is_some_and(|app| app.name == name)
        {
            return Ok(ClassId::Application);
        }
        if self.provider.as_ref().is_some_and(|item| item.name == name) {
            return Ok(ClassId::Provider);
        }
        if self.fragment_name.as_deref() == Some(name) {
            return Ok(ClassId::Fragment);
        }
        let names = self.screen_names.as_ref().ok_or(Bad)?;
        if let Some((&id, _)) = names.iter().find(|(_, owner)| owner.as_str() == name) {
            self.screens.get(&id).ok_or(Bad)?;
            return Ok(ClassId::Activity(id));
        }
        Ok(ClassId::Defined(u8::try_from(slot).map_err(|_| Bad)?))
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
            Value::Fragment
                if self.attached
                    && self.created
                    && p.fragment.is_some()
                    && p.fragment_name.is_some()
                    && self.fragments.mounted(self.display_root()?) =>
            {
                Ok(ClassId::Fragment)
            }
            Value::Provider if p.provider.is_some() => Ok(ClassId::Provider),
            Value::Class(ClassId::Provider) if p.provider.is_none() => Err(Bad),
            Value::Application if p.application.is_some() => Ok(ClassId::Application),
            Value::Application => Ok(ClassId::FrameworkApplication),
            Value::Class(ClassId::Activity(id)) if !p.screens.contains_key(&id) => Err(Bad),
            Value::Class(ClassId::Application) if p.application.is_none() => Err(Bad),
            Value::Class(id) => {
                if matches!(id, ClassId::Defined(_) | ClassId::Fragment) {
                    id.name(p)?;
                }
                Ok(ClassId::Class)
            }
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
    fn a_package_resolver_is_not_a_dalvik_path_editor() {
        use LoaderClass::{BaseDex, Dex, Java, Path};
        for class in [Java, BaseDex, Dex, Path] {
            assert_eq!(loader_test(class, Value::Int(0)), Ok(Value::Int(0)));
            assert_eq!(
                loader_test(class, Value::PackageLoader),
                Ok(Value::Int(i32::from(class == Java)))
            );
            for invalid in [
                Value::Int(1),
                Value::BaseContext,
                Value::Application,
                Value::String(0),
            ] {
                assert!(loader_test(class, invalid).is_err());
            }
        }
    }

    #[test]
    fn signed_class_path_binds_names_and_compiles_both_loader_callbacks_without_running_them() {
        const APK: &[u8] = include_bytes!("../../tests/classpath/ClassPath.apk");
        let package = Package::inspect(APK.to_vec()).unwrap();
        package.installable().unwrap();
        let p = package.program.as_ref().unwrap();
        let activity = "dev.orbita.classpath.LookupActivity";
        let helper = "dev.orbita.classpath.Helper";
        assert!(p.image.is_some());
        assert_eq!(p.load_class(activity), Ok(ClassId::Activity(p.entry)));
        let other = p.load_class(helper).unwrap();
        assert!(matches!(other, ClassId::Defined(_)));
        assert_eq!(other.name(p), Ok(helper));
        for wrong in [
            "dev.orbita.classpath.Missing",
            "dev.orbita.classpath.helper",
            "Ldev/orbita/classpath/Helper;",
            "dev/orbita/classpath/Helper",
            "java.lang.String",
            "android.app.Activity",
            "[Ldev.orbita.classpath.Helper;",
        ] {
            assert_eq!(p.load_class(wrong), Err(Error::Framework));
        }
        let count = |call| {
            p.methods
                .iter()
                .flatten()
                .flat_map(|method| &method.ops)
                .filter(|op| matches!(op, Op::Invoke { target, .. } if *target == call))
                .count()
        };
        assert_eq!(count(Call::GetClassLoader), 2);
        assert_eq!(count(Call::LoadClass), 2);
        assert_eq!(count(Call::ClassName), 2);
        let index = crate::SignedClassPath::read_at(APK.len(), |at, dst| {
            dst.copy_from_slice(APK.get(at..at + dst.len())?);
            Some(dst.len())
        })
        .unwrap();
        assert_eq!(index.files, 2);
        assert_eq!(index.lookup(activity).unwrap().unwrap().file, 1);
        assert_eq!(index.lookup(helper).unwrap().unwrap().file, 2);
        assert_eq!(
            package.signature(),
            crate::Signature::V2(index.verified.certificate_sha256)
        );
    }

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

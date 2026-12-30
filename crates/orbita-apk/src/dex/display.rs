//! Exact read-only descriptors for window-local resource configuration.
use super::*;

pub(super) const CALLBACK: &str = "(Landroid/content/res/Configuration;)V";
const METRICS: &str = "Landroid/util/DisplayMetrics;";
const CONFIG: &str = "Landroid/content/res/Configuration;";
const LOCALE: &str = "Ljava/util/Locale;";
pub(super) const TYPED: &str = "Landroid/util/TypedValue;";
const THEME: &str = "Landroid/content/res/Resources$Theme;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attribute {
    WidthPx,
    HeightPx,
    Density,
    DensityDpi,
    WidthDp,
    HeightDp,
    SmallestWidthDp,
    ConfigDpi,
    FontScale,
    Orientation,
    UiMode,
    Locale,
    ResourceId,
}

impl Attribute {
    pub(super) fn opcode(self) -> u8 {
        // iget-object for Locale, iget for all 32-bit scalars.
        if self == Self::Locale { 0x54 } else { 0x52 }
    }
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    use Attribute::*;
    Some(Field::Configuration(match (owner, name, ty) {
        (METRICS, "widthPixels", "I") => WidthPx,
        (METRICS, "heightPixels", "I") => HeightPx,
        (METRICS, "density" | "scaledDensity", "F") => Density,
        (METRICS, "densityDpi", "I") => DensityDpi,
        (CONFIG, "screenWidthDp", "I") => WidthDp,
        (CONFIG, "screenHeightDp", "I") => HeightDp,
        (CONFIG, "smallestScreenWidthDp", "I") => SmallestWidthDp,
        (CONFIG, "densityDpi", "I") => ConfigDpi,
        (CONFIG, "fontScale", "F") => FontScale,
        (CONFIG, "orientation", "I") => Orientation,
        (CONFIG, "uiMode", "I") => UiMode,
        (CONFIG, "locale", LOCALE) => Locale,
        (TYPED, "resourceId", "I") => ResourceId,
        _ => return None,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayOp {
    Theme,
    ResolveAttribute,
    Metrics,
    Config,
    Dimension,
    PixelOffset,
    PixelSize,
    DefaultLocale,
    Language,
    Script,
    Country,
    Tag,
    Round,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use DisplayOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (
            CONTEXT | ACTIVITY | LIST_ACTIVITY,
            "getTheme",
            "()Landroid/content/res/Resources$Theme;",
        ) => Theme,
        (THEME, "resolveAttribute", "(ILandroid/util/TypedValue;Z)Z") => ResolveAttribute,
        (TYPED, "<init>", "()V") => {
            return Some(Target {
                call: Call::TypedInit,
                argc: 1,
                is_static: false,
                returns: false,
            });
        }
        (RESOURCES, "getDisplayMetrics", "()Landroid/util/DisplayMetrics;") => Metrics,
        (RESOURCES, "getConfiguration", "()Landroid/content/res/Configuration;") => Config,
        (RESOURCES, "getDimension", "(I)F") => Dimension,
        (RESOURCES, "getDimensionPixelOffset", "(I)I") => PixelOffset,
        (RESOURCES, "getDimensionPixelSize", "(I)I") => PixelSize,
        (LOCALE, "getDefault", "()Ljava/util/Locale;") => DefaultLocale,
        (LOCALE, "getLanguage", "()Ljava/lang/String;") => Language,
        (LOCALE, "getScript", "()Ljava/lang/String;") => Script,
        (LOCALE, "getCountry", "()Ljava/lang/String;") => Country,
        (LOCALE, "toLanguageTag", "()Ljava/lang/String;") => Tag,
        ("Ljava/lang/Math;", "round", "(F)I") => Round,
        _ => return None,
    };
    let is_static = matches!(op, Round | DefaultLocale);
    Some(Target {
        call: Call::Display(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimension_symbols_require_the_platform_owner_and_exact_signature() {
        for (name, signature, op) in [
            ("getDimension", "(I)F", DisplayOp::Dimension),
            ("getDimensionPixelSize", "(I)I", DisplayOp::PixelSize),
            ("getDimensionPixelOffset", "(I)I", DisplayOp::PixelOffset),
        ] {
            let proto = |raw| Proto {
                descriptor: String::from(raw),
                count: 1,
            };
            let result = resolve(RESOURCES, name, &proto(signature)).unwrap();
            assert_eq!(result.call, Call::Display(op));
            assert_eq!(
                (result.argc, result.is_static, result.returns),
                (2, false, true)
            );
            assert!(resolve(ACTIVITY, name, &proto(signature)).is_none());
            assert!(resolve(RESOURCES, name, &proto("(I)J")).is_none());
        }
    }

    #[test]
    fn window_request_requires_activity_dispatch_and_boolean_result() {
        let request = |owner, own, descriptor| {
            Target::framework(
                owner,
                own,
                "requestWindowFeature",
                &Proto {
                    descriptor: String::from(descriptor),
                    count: 1,
                },
            )
        };
        for (owner, own) in [
            (ACTIVITY, false),
            (LIST_ACTIVITY, false),
            ("Ldev/test/Main;", true),
        ] {
            let target = request(owner, own, "(I)Z").unwrap();
            assert_eq!(target.call, Call::RequestWindowFeature);
            assert!(target.returns && !target.is_static && target.argc == 2);
            for bad in ["()Z", "(I)V", "(Z)Z", "(I)I"] {
                assert!(request(owner, own, bad).is_err());
            }
        }
        for owner in [
            APPLICATION,
            CONTEXT,
            "Landroid/view/Window;",
            "Ldev/test/Other;",
        ] {
            assert!(request(owner, false, "(I)Z").is_err());
        }
    }

    #[test]
    fn display_fields_bind_the_exact_type_and_owner() {
        assert!(field(CONFIG, "locale", LOCALE).is_some());
        assert!(field(CONFIG, "locale", STRING).is_none());
        assert!(field(METRICS, "density", "I").is_none());
        assert!(field(METRICS, "density", "F").is_some());
        assert!(field(CONFIG, "widthPixels", "I").is_none());
        assert!(field(METRICS, "orientation", "I").is_none());
        assert!(field(CONFIG, "serial", STRING).is_none());
    }
}

#[cfg(test)]
#[test]
fn window_theme_requires_exact_instance_receiver_and_void_signature() {
    let resolve = |owner, own, descriptor| {
        Target::framework(
            owner,
            own,
            "setTheme",
            &Proto {
                descriptor: String::from(descriptor),
                count: 1,
            },
        )
    };
    for (owner, own) in [
        (ACTIVITY, false),
        (LIST_ACTIVITY, false),
        (CONTEXT, false),
        ("Ltest/Main;", true),
    ] {
        let target = resolve(owner, own, "(I)V").unwrap();
        assert_eq!(target.call, Call::SetTheme);
        assert!(!target.is_static && !target.returns && target.argc == 2);
        for bad in ["()V", "(I)Z", "(J)V", "(Z)V", "(II)V"] {
            assert!(resolve(owner, own, bad).is_err());
        }
    }
    for owner in [APPLICATION, "Ltest/Other;", "Landroid/view/Window;"] {
        assert!(resolve(owner, false, "(I)V").is_err());
    }
}

//! Public values for this Android window. DEX receives no handle to
//! the compositor, the desktop bounds or the host's location settings.
use super::*;
use crate::dex::{Attribute, DisplayOp};

/// Size and visual mode of the content area assigned to an Activity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pixels: [i32; 2],
    dp: [i32; 2],
    density: f32,
    dark: bool,
}

impl Viewport {
    /// Construct from logical window units and the active compositor scale.
    /// Zero, non-finite or excessively large dimensions leave it unavailable.
    pub fn from_window(width: f32, height: f32, density: f32, dark: bool) -> Option<Self> {
        if !(0.5..=8.).contains(&density)
            || ![width, height].iter().all(|n| (1.0..=32768.).contains(n))
        {
            return None;
        }
        let dp = [width, height];
        Some(Self {
            pixels: dp.map(|n| round(n * density).max(1)),
            dp: dp.map(round),
            density,
            dark,
        })
    }

    pub(super) fn read(self, actor: Value, member: Attribute) -> Result<Value> {
        use Attribute::*;
        use Value::{Configuration, Metrics};
        let dpi = round(self.density * 160.);
        Ok(Value::Int(match (actor, member) {
            (Metrics, WidthPx) => self.pixels[0],
            (Metrics, HeightPx) => self.pixels[1],
            (Metrics, Density) => self.density.to_bits() as i32,
            (Metrics, DensityDpi) | (Configuration, ConfigDpi) => dpi,
            (Configuration, WidthDp) => self.dp[0],
            (Configuration, HeightDp) => self.dp[1],
            (Configuration, SmallestWidthDp) => self.dp[0].min(self.dp[1]),
            (Configuration, FontScale) => 1.0f32.to_bits() as i32,
            (Configuration, Orientation) => {
                if self.dp[0] > self.dp[1] {
                    2
                } else {
                    1
                }
            }
            // UI_MODE_TYPE_NORMAL plus NIGHT_YES or NIGHT_NO.
            (Configuration, UiMode) => {
                if self.dark {
                    0x21
                } else {
                    0x11
                }
            }
            (Configuration, Locale) => return Ok(Value::Locale),
            _ => return Err(Bad),
        }))
    }
}

impl crate::Package {
    /// Set the Activity's public viewport before launch, without running DEX.
    pub fn set_viewport(&mut self, viewport: Option<Viewport>) {
        if let Ok(program) = &mut self.program {
            program.viewport = viewport;
        }
    }
}

impl Activity {
    /// Publish live metrics for subsequent callbacks without running any code.
    pub fn set_viewport(&mut self, viewport: Option<Viewport>) {
        self.program.viewport = viewport;
    }
}

// Java Math.round(float) sends exact ties toward positive infinity.
// Compute the half-step at higher precision so the predecessor of 0.5f
// cannot round up. Integer casts saturate, including NaN -> 0.
fn round(number: f32) -> i32 {
    let value = f64::from(number) + 0.5;
    let integral = value as i32;
    if f64::from(integral) > value {
        integral.saturating_sub(1)
    } else {
        integral
    }
}

impl State {
    pub(super) fn display_call(
        &mut self,
        p: &Program,
        op: DisplayOp,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Value> {
        use DisplayOp::*;
        match (op, args) {
            (Metrics, [Value::Resources]) if p.viewport.is_some() => Ok(Value::Metrics),
            (Config, [Value::Resources]) if p.viewport.is_some() => Ok(Value::Configuration),
            (Round, [Value::Int(bits)]) => Ok(Value::Int(round(f32::from_bits(*bits as u32)))),
            (DefaultLocale, []) => Ok(Value::Locale),
            (Language | Country | Script | Tag, [Value::Locale]) => {
                let (language, script, country) = p.resources.locale_parts();
                let text = match op {
                    Language => language.into(),
                    Country => country.into(),
                    Script => script.into(),
                    _ => {
                        let mut tag =
                            String::from(if language.is_empty() { "und" } else { language });
                        for part in [script, country] {
                            if !part.is_empty() {
                                tag.push('-');
                                tag.push_str(part);
                            }
                        }
                        tag
                    }
                };
                budget.charge(text.len())?;
                self.keep_text(&text, &mut budget.live)
            }
            _ => Err(Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_metrics_follow_the_content_viewport_on_the_next_callback() {
        let apk = include_bytes!("../../tests/viewport/Viewport.apk");
        let mut package = crate::Package::inspect(apk.to_vec())
            .unwrap()
            .with_language("sr-Latn-RS");
        package.installable().unwrap();
        package.set_viewport(Viewport::from_window(333., 685., 1.5, true));
        let mut app = package.launch().unwrap();
        assert_eq!(
            app.views()[0].text,
            "500 × 1028 px\n333 × 685 dp\n240 dpi\n48 dp = 72 px\nPortrait · Dark\nsr-Latn-RS"
        );
        let before = app.views()[0].text.clone();
        app.set_viewport(None);
        assert!(app.click(1).is_err());
        assert_eq!(app.views()[0].text, before);
        app.set_viewport(Viewport::from_window(720., 360., 2., false));
        assert_eq!(app.views()[0].text, before);
        app.click(1).unwrap();
        assert_eq!(
            app.views()[0].text,
            "1440 × 720 px\n720 × 360 dp\n320 dpi\n48 dp = 96 px\nLandscape · Light\nsr-Latn-RS"
        );
    }

    #[test]
    fn android_display_rejects_missing_bounds_invalid_receivers_and_bad_scales() {
        let apk = include_bytes!("../../tests/viewport/Viewport.apk");
        let package = crate::Package::inspect(apk.to_vec()).unwrap();
        assert!(package.launch().is_err());
        for n in [f32::INFINITY, f32::NAN, -1., 0., 65535.] {
            assert!(Viewport::from_window(n, 1., 1., true).is_none());
            assert!(Viewport::from_window(1., n, 1., true).is_none());
            assert!(Viewport::from_window(1., 1., n, true).is_none());
        }
        let v = Viewport::from_window(320., 440., 1.25, true).unwrap();
        assert!(v.read(Value::Configuration, Attribute::Density).is_err());
        assert!(v.read(Value::Metrics, Attribute::Locale).is_err());
        assert!(v.read(Value::This, Attribute::UiMode).is_err());
        assert_eq!(
            v.read(Value::Configuration, Attribute::SmallestWidthDp)
                .unwrap()
                .int()
                .unwrap(),
            320
        );
    }

    #[test]
    fn locale_is_limited_to_the_public_tag_and_never_uses_the_host_environment() {
        let apk = include_bytes!("../../tests/viewport/Viewport.apk");
        for (language, expected) in [
            ("ru", "ru"),
            ("es-MX", "es-MX"),
            ("sr-Latn-RS", "sr-Latn-RS"),
            ("zh-Hans", "zh-Hans"),
            ("bad invalid private value", "und"),
        ] {
            let mut package = crate::Package::inspect(apk.to_vec())
                .unwrap()
                .with_language(language);
            package.set_viewport(Viewport::from_window(480., 800., 1., false));
            let app = package.launch().unwrap();
            assert_eq!(app.views()[0].text.lines().last(), Some(expected));
        }
    }

    #[test]
    fn android_java_round_and_density_arithmetic_obey_float32_rules() {
        assert_eq!(round(-1.51), -2);
        assert_eq!(round(-1.5), -1);
        assert_eq!(round(-0.5), 0);
        assert_eq!(round(f32::from_bits(0.5f32.to_bits() - 1)), 0);
        assert_eq!(round(0.5), 1);
        assert_eq!(round(f32::NAN), 0);
        assert_eq!(round(f32::INFINITY), i32::MAX);
        assert_eq!(round(f32::NEG_INFINITY), i32::MIN);
        let bits = |f: f32| f.to_bits() as i32;
        assert_eq!(arithmetic(24, bits(48.), bits(1.5)), Ok(bits(72.)));
        assert_eq!(arithmetic(25, bits(1.), bits(0.)), Ok(bits(f32::INFINITY)));
    }
}

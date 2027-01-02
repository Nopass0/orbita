//! Public values for this Android window. DEX receives no handle to
//! the compositor, the desktop bounds or the host's location settings.
use super::*;
use crate::dex::{Attribute, DisplayOp};

// Resource identities and qualifiers from android.jar 4.1.1.4, pinned in
// docs/apk.md. Only Holo, Holo.Light and its DarkActionBar child (and the
// checked local color overrides) can reach State::theme. This does not
// advertise window decor, an API level or an ActionBar instance.
const ACTION_BAR_SIZE: i32 = 0x0101_02eb;
const ACTION_BAR_HEIGHT: i32 = 0x0105_0038;
const TYPED_LIMIT: usize = 8;

impl Budget {
    pub(super) fn new_typed(&mut self) -> Result<Value> {
        if self.typed.len() >= TYPED_LIMIT {
            return Err(Error::Budget);
        }
        let slot = self.typed.len();
        self.typed.push(None);
        Ok(Value::Typed(slot as u8))
    }

    pub(super) fn init_typed(&mut self, actor: Value) -> Result<()> {
        let Value::Typed(index) = actor else {
            return Err(Bad);
        };
        let slot = self.typed.get_mut(usize::from(index)).ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(0);
        Ok(())
    }

    pub(super) fn typed_resource(&self, actor: Value) -> Result<Value> {
        let Value::Typed(index) = actor else {
            return Err(Bad);
        };
        self.typed
            .get(usize::from(index))
            .copied()
            .flatten()
            .map(Value::Int)
            .ok_or(Bad)
    }
}

/// Size and visual mode of the content area assigned to an Activity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pixels: [i32; 2],
    dp: [i32; 2],
    density: f32,
    dark: bool,
    drawing_inset: i32,
}

impl Viewport {
    pub(crate) fn layout_configuration(self) -> ([i32; 2], bool) {
        (self.dp, self.dark)
    }

    pub(super) fn logical_inset(self, pixels: i32) -> Result<u16> {
        // The shell sums opposite insets in a u16. Keep both sides
        // representable even when an untrusted APK supplies i32::MAX.
        let units = round(pixels as f32 / self.density);
        if !(0..=i32::from(u16::MAX / 2)).contains(&units) || pixels < 0 {
            return Err(Error::Framework);
        }
        Ok(units as u16)
    }

    /// Exclude shell-owned padding from custom View coordinates without
    /// changing Resources, orientation or the application's window metrics.
    pub fn with_drawing_inset(mut self, inset: f32) -> Self {
        if (0.0..=32768.).contains(&inset) {
            self.drawing_inset = round(2. * inset);
        }
        self
    }

    pub(super) fn drawing_height(self) -> u16 {
        (self.dp[1] - self.drawing_inset).clamp(1, 2048) as u16
    }

    // Custom Views observe Android pixel coordinates even if the backing
    // store is reduced to fit the bounded native drawing surface.
    pub(super) fn drawing_size(self, inset: i32, height: u16) -> Result<[i32; 2]> {
        let width = (self.dp[0] - self.drawing_inset).saturating_sub(inset).max(1);
        let size = [width, i32::from(height)].map(|n| round(n as f32 * self.density).max(1));
        if size.iter().any(|v| *v > 16384) {
            return Err(Error::Budget);
        }
        Ok(size)
    }

    fn action_bar_height(self) -> f32 {
        // sw600dp takes precedence over the landscape qualifier.
        let dp = if self.dp[0].min(self.dp[1]) >= 600 {
            56.
        } else if self.dp[0] > self.dp[1] {
            40.
        } else {
            48.
        };
        dp * self.density
    }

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
            drawing_inset: 0,
        })
    }

    // Android ActivityInfo.CONFIG_* values. The profile only tracks
    // configuration data which is actually exposed through Resources.
    pub(super) fn changes(self, previous: Self) -> u32 {
        let mut changed = 0;
        if self.dp != previous.dp {
            changed |= 0x0400;
        }
        if self.dp[0].min(self.dp[1]) != previous.dp[0].min(previous.dp[1]) {
            changed |= 0x0800;
        }
        if (self.dp[0] > self.dp[1]) != (previous.dp[0] > previous.dp[1]) {
            changed |= 0x0080;
        }
        if self.density != previous.density {
            changed |= 0x1000;
        }
        if self.dark != previous.dark {
            changed |= 0x0200;
        }
        changed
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
    /// Map a stable sensor orientation to the current screen's manifest policy.
    /// The shell decides whether rotation is allowed at all. No raw samples
    /// or sensor privileges are given to the Activity.
    pub fn preferred_rotation(&self, sensed: u16, current: u16) -> u16 {
        let valid = |v| match v { 0 | 90 | 180 | 270 => v, _ => 0 };
        if self.closed || !self.state.resumed {
            return 0;
        }
        match self.state.screen.orientation {
            Some(0) => 90,         // landscape
            Some(1 | 5) => 0,      // portrait / noSensor
            Some(3 | 14) => valid(current), // behind / locked
            Some(6 | 11) => if sensed == 270 { 270 } else { 90 },
            Some(7 | 12) => if sensed == 180 { 180 } else { 0 },
            Some(8) => 270,
            Some(9) => 180,
            _ => valid(sensed), // unspecified, user, sensor, fullSensor, fullUser
        }
    }

    /// Publish live metrics for subsequent callbacks without running any code.
    pub fn set_viewport(&mut self, viewport: Option<Viewport>) {
        self.program.viewport = viewport;
        if let Some(current) = viewport {
            let before = self.state.configured.unwrap_or(current);
            let changes = current.changes(before);
            if changes == 0
                || (changes & !self.state.screen.changes != 0 && !self.needs_replacement())
            {
                // An undeclared change without a save hook is metrics-only.
                // Never discard unsaved widget state to manufacture a relaunch.
                self.state.configured = Some(current);
            }
        }
    }

    fn handles_geometry(&self, target: Viewport) -> bool {
        self.state.screen.configuration.is_some() && self.state.configured.is_some_and(|before| {
            let changes = target.changes(before);
            changes != 0 && changes & !self.state.screen.changes == 0
        })
    }

    /// Stable size awaiting a declared callback, replacement or drawable resize.
    /// Measurement and layout alone never execute DEX.
    pub fn configuration_target(&self) -> Option<Viewport> {
        let current = self.program.viewport?;
        (!self.closed
            && self.state.resumed
            && (self.needs_replacement() || self.handles_geometry(current) || self.drawing_pending())
            && self.notification_request().is_none()
            && self.state.pending.is_none()
            && self.camera_request().is_none()
            && self.web_request().is_none()
            && self.media_request().is_none())
        .then_some(current)
    }

    /// Deliver one foreground-only callback after the shell checks that the
    /// package is still installed. A resize is never a camera or file grant.
    pub fn configuration_changed(&mut self) -> Result<bool> {
        let Some(target) = self.configuration_target() else {
            return Ok(false);
        };
        if self.needs_replacement() {
            self.replace_window()?;
            return Ok(true);
        }
        let mut state = self.state.clone();
        if !self.handles_geometry(target) {
            // No Activity callback was declared. Only dispatch the checked
            // View.onDraw on a draft. All grant and foreground guards above,
            // including the host's installation check, remain mandatory.
            let mut budget = Budget::new(&state)?;
            state.flush_view(&self.program, &mut budget)?;
            state.configured = Some(target);
            self.publish(state)?;
            return Ok(true);
        }
        let callback = state.screen.configuration.ok_or(Bad)?;
        let frame = Frame::new(
            &self.program,
            callback,
            &[Value::This, Value::Configuration],
        )?;
        let mut budget = Budget::new(&state)?;
        budget.configuration = Some(false);
        let reply = state.run(&self.program, frame, &mut budget)?;
        if reply.is_some()
            || budget.configuration != Some(true)
            || state.pending.is_some()
            || state.camera.pending.is_some()
            || state.media.is_some()
        {
            return Err(Bad);
        }
        state.configured = Some(target);
        self.publish(state)?;
        Ok(true)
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

// TypedValue dimension size rounds to the nearest pixel, preserving the
// sign of a non-zero length below half a pixel. Offset truncates instead.
fn pixel_size(px: f32) -> i32 {
    if px > 0. {
        ((px + 0.5) as i32).max(1)
    } else if px < 0. {
        ((px - 0.5) as i32).min(-1)
    } else {
        0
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
            (Theme, [Value::This]) if self.attached && self.initialized && self.theme.is_some() => {
                Ok(Value::Theme)
            }
            (
                ResolveAttribute,
                [
                    Value::Theme,
                    Value::Int(ACTION_BAR_SIZE),
                    Value::Typed(index),
                    Value::Int(1),
                ],
            ) if self.attached
                && self.initialized
                && self.theme.is_some()
                && p.viewport.is_some() =>
            {
                let id = budget
                    .typed
                    .get_mut(usize::from(*index))
                    .and_then(Option::as_mut)
                    .ok_or(Bad)?;
                *id = ACTION_BAR_HEIGHT;
                Ok(Value::Int(1))
            }
            (Metrics, [Value::Resources]) if p.viewport.is_some() => Ok(Value::Metrics),
            (Config, [Value::Resources]) if p.viewport.is_some() => Ok(Value::Configuration),
            (Round, [Value::Int(bits)]) => Ok(Value::Int(round(f32::from_bits(*bits as u32)))),
            (Dimension | PixelOffset | PixelSize, [Value::Resources, Value::Int(id)]) => {
                let viewport = p.viewport.ok_or(Bad)?;
                let px = if *id == ACTION_BAR_HEIGHT
                    && self.theme.is_some()
                    && budget.typed.contains(&Some(ACTION_BAR_HEIGHT))
                {
                    viewport.action_bar_height()
                } else {
                    p.resources.dimension(*id as u32)?.pixels(viewport.density)
                };
                Ok(Value::Int(match op {
                    Dimension => px.to_bits() as i32,
                    PixelOffset => px as i32,
                    PixelSize => pixel_size(px),
                    _ => return Err(Bad),
                }))
            }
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
    fn dimension_size_preserves_small_nonzero_lengths() {
        for (px, expected) in [
            (0., 0),
            (0.2, 1),
            (-0.2, -1),
            (1.49, 1),
            (-1.49, -1),
            (1.5, 2),
            (-1.5, -2),
            (72., 72),
        ] {
            assert_eq!(pixel_size(px), expected);
        }
    }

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
    fn display_changes_are_declarative_coalesced_and_bound_to_this_activity() {
        let apk = include_bytes!("../../tests/viewport/Viewport.apk");
        let mut package = crate::Package::inspect(apk.to_vec())
            .unwrap()
            .with_language("ru");
        assert_eq!(package.info().activity_changes, &[0x0e80]);
        let portrait = Viewport::from_window(420., 910., 1., true);
        let landscape = Viewport::from_window(910., 420., 1., true);
        let light = Viewport::from_window(420., 910., 1., false);
        package.set_viewport(portrait);
        let mut app = package.launch().unwrap();
        let text = app.views()[0].text.clone();
        assert!(!app.configuration_changed().unwrap());
        app.set_viewport(landscape);
        assert_eq!(app.configuration_target(), landscape);
        app.set_viewport(portrait);
        assert!(!app.configuration_changed().unwrap());
        app.set_viewport(landscape);
        assert_eq!(app.views()[0].text, text);
        assert!(app.configuration_changed().unwrap());
        assert!(app.views()[0].text.contains("Landscape · Dark"));
        assert!(!app.configuration_changed().unwrap());

        // A declaration limited to uiMode cannot receive a simultaneous
        // rotation. The subsequent isolated appearance change is eligible.
        app.state.screen.changes = 0x0200;
        app.set_viewport(portrait);
        assert_eq!(app.configuration_target(), None);
        assert!(!app.configuration_changed().unwrap());
        app.set_viewport(light);
        assert!(app.configuration_changed().unwrap());
        assert!(app.views()[0].text.contains("Portrait · Light"));
        app.state.screen.changes = 0;
        app.set_viewport(portrait);
        assert!(!app.configuration_changed().unwrap());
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

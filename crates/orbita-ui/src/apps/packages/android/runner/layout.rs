//! Continuous density adjustment for short windows and the phone keyboard.
//! Preserve Android padding and native hit areas. Anything taller scrolls.
use super::*;
use crate::apps::packages::design::Design;

#[derive(Clone, Copy)]
pub(super) struct Metrics<'a> {
    captions: Option<&'a paragraphs::Cache>,
    pub gap: f32,
    pub inset: f32,
    key: f32,
    button: f32,
    input: f32,
    toggle: f32,
    list: f32,
    leading: f32,
    extra_per_weight: f32,
}

/// Minimize travel while maintaining a little context above/below the field.
/// Ui::scroll supplies the content clamp and the animation.
pub(super) fn reveal(target: &mut f32, top: f32, height: f32, viewport: f32) {
    let margin = ((viewport - height) * 0.5).clamp(0., 8.);
    let upper = (top - margin).max(0.);
    let lower = top + height + margin - viewport;
    *target = (*target).max(lower).min(upper);
}

impl<'a> Metrics<'a> {
    fn from_style(s: Design, amount: f32, captions: Option<&'a paragraphs::Cache>) -> Self {
        let shrink = |regular: f32, compact: f32| regular - (regular - compact).max(0.) * amount;
        Self {
            captions,
            gap: shrink(s.gap, s.compact_gap),
            inset: shrink(s.inset, s.compact_inset),
            key: shrink(s.key_height, s.compact_height),
            button: shrink(s.button, s.compact_height),
            input: shrink(s.edit_height, s.compact_height),
            list: s.list_row_height,
            toggle: shrink(s.control, s.compact_height),
            leading: shrink(10., s.compact_gap * 0.5),
            extra_per_weight: 0.,
        }
    }

    #[cfg(test)]
    fn fit(s: Design, app: &Activity, available: f32) -> (Self, f32) {
        Self::measure(s, app, available, None)
    }

    pub(super) fn measure(
        s: Design,
        app: &Activity,
        available: f32,
        captions: Option<&'a paragraphs::Cache>,
    ) -> (Self, f32) {
        let mut full = Self::from_style(s, 0., captions);
        if app.has_frame_layout() {
            // Overlapping layers are measured independently. Summing them
            // here could compress a fixed button above a long scroll view.
            return (full, available);
        }
        let h = full.total(app);
        if h <= available {
            // Only share spare vertical space. Minimum touch sizes and
            // multiline text survive rotation or opening the keyboard.
            let weight = app.views().iter().map(|v| v.weight).sum::<f32>();
            if weight > 0. && available.is_finite() {
                full.extra_per_weight = (available - h) / weight;
                return (full, full.total(app));
            }
            return (full, h);
        }
        let small = Self::from_style(s, 1., captions);
        let min = small.total(app);
        if min >= available {
            return (small, min);
        }
        let target = Self::from_style(s, ((h - available) / (h - min)).clamp(0., 1.), captions);
        (target, target.total(app))
    }

    pub(super) fn text_height(&self, view: &View) -> f32 {
        if let Some(spans) = self.captions.and_then(|c| c.spans(view)) {
            let gaps = spans.len().saturating_sub(1);
            return line_height(view) * (1. + view.spacing * gaps as f32);
        }
        text_height(view)
    }

    pub(super) fn row(&self, row: &[View]) -> f32 {
        row.iter()
            .map(|view| {
                let base = match view.kind {
                    Widget::Spacer => 0.,
                    Widget::Text => (self.text_height(view) + self.leading)
                        .max(if view.long_press { 44. } else { 0. }),
                    Widget::ListRow | Widget::ChoiceRow | Widget::GridCell => self.list,
                    Widget::WebView | Widget::Spinner => self.input,
                    Widget::ImageView => f32::from(view.image_height),
                    Widget::SeekBar => self.toggle.max(44.),
                    Widget::ProgressBar => self.toggle * 0.5,
                    Widget::Edit => self.input,
                    Widget::CheckBox
                    | Widget::Switch
                    | Widget::RadioButton
                    | Widget::ToggleButton => self.toggle,
                    Widget::Button => {
                        let h = if row.len() > 1 { self.key } else { self.button };
                        h.max(text_height(view) + 8.)
                    }
                };
                base + f32::from(view.margin_top)
                    + f32::from(view.padding[1] + view.padding[3])
                    + self.extra_per_weight * view.weight
            })
            .fold(0., f32::max)
    }

    // Retain the label and current editor/selector above their scrolling
    // choices. If two actual touch targets won't fit below, scroll as a whole.
    pub(super) fn frozen_rows(app: &Activity) -> usize {
        let n = app
            .views()
            .iter()
            .position(|v| {
                matches!(
                    v.kind,
                    Widget::ListRow | Widget::ChoiceRow | Widget::GridCell
                )
            })
            .unwrap_or(0);
        if n > 4
            || !app.views()[..n]
                .iter()
                .all(|v| matches!(v.kind, Widget::Text | Widget::Edit | Widget::Spinner))
        {
            return 0;
        }
        n
    }

    pub(super) fn header(&self, app: &Activity, available: f32) -> f32 {
        let rows = Self::frozen_rows(app);
        if rows == 0 {
            return 0.;
        }
        let area = self.inset
            + f32::from(app.insets()[1])
            + app.views()[..rows]
                .iter()
                .map(|v| self.row(core::slice::from_ref(v)) + self.gap)
                .sum::<f32>();
        if available - area >= 2. * self.list {
            area
        } else {
            0.
        }
    }

    fn total(&self, app: &Activity) -> f32 {
        let [_, top, _, bottom] = app.insets();
        app.rows().map(|row| self.row(row) + self.gap).sum::<f32>()
            + 2. * self.inset
            + f32::from(top + bottom)
            - self.gap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../../../assets/apps/packages/v1/layout.html");
    const CSS: &str = include_str!("../../../../../../../assets/apps/packages/v1/style.css");

    #[test]
    fn android_gauge_spacers_yield_to_content_and_preserve_empty_touch_regions() {
        let design = Design::parse(HTML, CSS).unwrap();
        let sample = include_bytes!("../../../../../../orbita-apk/tests/gauge/Gauge.apk");
        let mut app = Package::inspect(sample.to_vec()).unwrap().launch().unwrap();
        let mut fonts = crate::gfx::text::Fonts::new();
        let mut cache = paragraphs::Cache::default();
        for pass in 0..2 {
            for width in [136., 228., 360., 420.] {
                cache.prepare(&mut fonts, &app, width);
                let views = app.views();
                assert_eq!(label_style(&views[1]).face, text::DISPLAY_XL.face);
                assert_eq!(label_style(&views[1]).size, 72.);
                assert_eq!(label_style(&views[2]).face, text::BODY_LG.face);
                for height in [96., 220., 400., 780., 1040.] {
                    let (m, total) = Metrics::measure(design, &app, height, Some(&cache));
                    let top = m.row(&views[0..1]);
                    let bottom = m.row(&views[4..5]);
                    assert!(total.is_finite() && top >= 0. && bottom >= 0.);
                    assert!((2. * top - bottom).abs() < 0.01);
                    assert!(m.row(&views[5..6]) >= design.compact_height);
                    assert!(m.row(&views[1..2]) >= 72.);
                    assert!(m.row(&views[6..7]) >= 12. + 13.);
                    if height <= 220. {
                        assert_eq!((top, bottom), (0., 0.));
                        assert!(total > height);
                    }
                    if height >= 780. {
                        assert!((total - height).abs() < 0.01);
                        assert!(top > 0.);
                    }
                }
            }
            if pass == 0 {
                app.click(5).unwrap();
            }
        }
    }

    #[test]
    fn android_drawable_has_a_margin_outside_the_graph_and_touch_rows() {
        let design = Design::parse(HTML, CSS).unwrap();
        let sample = include_bytes!("../../../../../../orbita-apk/tests/sketch/Sketch.apk");
        for width in [192., 320., 780.] {
            let mut apk = Package::inspect(sample.to_vec()).unwrap();
            apk.set_viewport(orbita_apk::Viewport::from_window(width, 640., 2., true));
            apk.set_drawing_font(crate::gfx::text::ONEST_TTF);
            let app = apk.launch().unwrap();
            let views = app.views();
            assert!(app.is_custom_view(views[2].identity()));
            for height in [120., 320., 580., 1040.] {
                let (metrics, total) = Metrics::measure(design, &app, height, None);
                assert_eq!(metrics.row(&views[2..3]), 162.);
                assert_eq!(views[2].margin_top, 12);
                assert!(metrics.row(&views[3..4]) >= design.compact_height);
                assert!(total >= 162. + 3. * design.compact_height);
            }
        }
    }

    #[test]
    fn android_weighted_buttons_split_only_the_extra_space() {
        let design = Design::parse(HTML, CSS).unwrap();
        let sample = include_bytes!("../../../../../../orbita-apk/tests/relay/Relay.apk");
        let app = Package::inspect(sample.to_vec())
            .unwrap()
            .launch_text("Hello")
            .unwrap();
        let tall = Metrics::fit(design, &app, 690.);
        let wider = Metrics::fit(design, &app, 390.);
        let short = Metrics::fit(design, &app, 92.);
        assert!((tall.1 - 690.).abs() < 0.01);
        assert!((wider.1 - 390.).abs() < 0.01);
        assert!(short.1 > 92.);
        for (index, extra) in [(0, 0.), (1, 225.), (2, 75.)] {
            let row = &app.views()[index..=index];
            let delta = tall.0.row(row) - wider.0.row(row);
            assert!((delta - extra).abs() < 0.01);
            assert!(short.0.row(row) >= design.compact_height);
        }
    }

    #[test]
    fn android_keyboard_reveals_a_low_field_but_keeps_manual_scroll_when_visible() {
        let mut target = 0.;
        reveal(&mut target, 302., 44., 470.);
        assert_eq!(target, 0.);
        reveal(&mut target, 302., 44., 180.);
        assert_eq!(target, 174.);
        target += 40.;
        reveal(&mut target, 302., 44., 180.);
        assert_eq!(target, 214.);
        reveal(&mut target, 4., 44., 180.);
        assert_eq!(target, 0.);
        reveal(&mut target, 302., 44., 28.);
        assert_eq!(target, 302.);
    }

    #[test]
    fn android_list_header_stays_visible_only_when_two_rows_fit_below_it() {
        let design = Design::parse(HTML, CSS).unwrap();
        let sample = include_bytes!("../../../../../../orbita-apk/tests/transit/Transit.apk");
        let app = Package::inspect(sample.to_vec()).unwrap().launch().unwrap();
        for size in [92., 360., 810.] {
            let (plan, height) = Metrics::fit(design, &app, size);
            assert!(height > size);
            assert_eq!(plan.row(&app.views()[1..2]), 50.);
            let header = plan.header(&app, size);
            if size < 100. {
                assert_eq!(header, 0.);
            } else {
                assert!(header >= 30. && header < 65.);
            }
        }
    }

    #[test]
    fn android_rows_fit_the_normal_desktop_without_shrinking_button_hit_areas() {
        let design = Design::parse(HTML, CSS).unwrap();
        let samples: [&[u8]; 2] = [
            include_bytes!("../../../../../../orbita-apk/tests/calculator/Integer.apk"),
            include_bytes!("../../../../../../orbita-apk/tests/words/Words.apk"),
        ];
        for sample in samples {
            let app = Package::inspect(sample.to_vec()).unwrap().launch().unwrap();
            let mut previous = 0.;
            for available in [200., 358., 390., 420., 540., 802.] {
                let (plan, height) = Metrics::fit(design, &app, available);
                if available >= 358. {
                    assert!(height <= available + 0.01, "{height} > {available}");
                } else {
                    assert!(height > available);
                }
                assert!(height + 0.01 >= previous);
                previous = height;
                for row in app.rows() {
                    if row.iter().any(|v| v.interactive || v.input.is_some()) {
                        assert!(plan.row(row) >= 44.);
                    }
                }
            }
        }
    }
}

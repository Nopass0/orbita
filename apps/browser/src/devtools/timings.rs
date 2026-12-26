//! Durations of the initial HTML load. Store no document data and perform
//! no clock reads on subsequent script ticks, resizes or inspector opens.
use super::{Instant, Language};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Decode,
    Policy,
    Scripts,
    Inspect,
    Tree,
    Styles,
    Layout,
}

#[derive(Default)]
pub(crate) struct Timings {
    last: Option<Instant>,
    phases: [u64; 7],
    complete: bool,
}

impl Timings {
    pub(crate) fn start(&mut self) {
        *self = Self {
            last: Some(Instant::now()),
            ..Self::default()
        };
    }

    pub(crate) fn finish(&mut self, phase: Phase) {
        let Some(last) = self.last else { return };
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(last).as_micros();
        self.phases[phase as usize] = u64::try_from(elapsed).unwrap_or(u64::MAX);
        self.complete = phase == Phase::Layout;
        self.last = (!self.complete).then_some(now);
    }

    pub(super) fn report(&self, lang: Language, rows: &mut impl FnMut(&str)) {
        if !self.complete {
            return;
        }
        let unit = lang.text("мс", "ms");
        let time = |us: u64| match us {
            0 => format!("<1 {unit}"),
            1..1000 => format!("{us} {}", lang.text("мкс", "µs")),
            _ => format!("{} {unit}", us / 1000),
        };
        let total = self.phases.iter().copied().fold(0u64, u64::saturating_add);
        let [decode, policy, scripts, inspect, tree, styles, layout] = self.phases.map(time);
        rows(&format!(
            "{}   ·   {}",
            lang.text("HTML · Первая загрузка", "HTML · Initial load"),
            time(total)
        ));
        rows(&format!(
            "  {} {decode}   ·   CSP {policy}   ·   JS {scripts}",
            lang.text("Декодирование", "Decode")
        ));
        rows(&format!(
            "  {} {inspect}   ·   DOM {tree}   ·   CSS {styles}",
            lang.text("Теги", "Tags")
        ));
        rows(&format!("  {} {layout}", lang.text("Вёрстка", "Layout")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_load_finishes_once_and_is_reset_on_navigation() {
        let mut load = Timings::default();
        load.report(Language::English, &mut |_| panic!("not an HTML page"));
        load.start();
        load.finish(Phase::Decode);
        load.report(Language::English, &mut |_| panic!("incomplete"));
        load.finish(Phase::Layout);
        load.phases = [750, 0, 500, 250, 2500, 6400, 600];
        load.finish(Phase::Tree);
        let mut lines = Vec::new();
        load.report(Language::English, &mut |s| lines.push(s.to_owned()));
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("11 ms"));
        assert!(lines[1].contains("750 µs"));
        assert!(lines[1].contains("CSP <1 ms"));
        assert!(lines[2].contains("DOM 2 ms"));
        load.start();
        assert_eq!(load.phases, [0; 7]);
        load.report(Language::Russian, &mut |_| panic!("stale timings"));
    }
}

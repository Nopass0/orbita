//! Resolve adaptive tracks before Taffy allocates its grid. A first
//! estimate uses the viewport. If the actual content box (including flex
//! or nested grid sizing) changes the count, update just those styles.
use crate::apps::browser::css::GRID_TRACKS;
use alloc::string::String;
use taffy::{
    prelude::{GridTemplateComponent, LengthPercentage, Style, TrackSizingFunction},
    style::RepetitionCount,
    util::ResolveOrZero,
};

#[derive(Clone, Copy, PartialEq, Debug)]
struct Count {
    index: usize,
    repeats: u16,
}

fn definite(track: &TrackSizingFunction, extent: f32) -> f32 {
    let min = track
        .min
        .definite_value(Some(extent), |_, _| 0.)
        .unwrap_or(0.);
    let max = track
        .max
        .definite_value(Some(extent), |_, _| 0.)
        .unwrap_or(0.);
    min.max(max)
}

fn resolve(
    tracks: &[GridTemplateComponent<String>],
    gap: LengthPercentage,
    extent: Option<f32>,
    children: usize,
) -> Option<Count> {
    let index = tracks
        .iter()
        .position(|t| matches!(t, GridTemplateComponent::Repeat(_)))?;
    let GridTemplateComponent::Repeat(group) = &tracks[index] else {
        return None;
    };
    let Some(extent) = extent.filter(|v| v.is_finite() && *v > 0.) else {
        return Some(Count { index, repeats: 1 });
    };
    let gap = gap.resolve_or_zero(Some(extent), |_, _| 0.);
    let fixed = tracks.len() - 1;
    let span = group.tracks.len().max(1);
    let cap = GRID_TRACKS.saturating_sub(fixed) / span;
    // One trailing gap per track simplifies the arithmetic. Give the
    // final one back and floor adaptive tracks to a CSS pixel.
    let mut available = extent + gap;
    for part in tracks {
        if let GridTemplateComponent::Single(track) = part {
            available -= definite(track, extent) + gap;
        }
    }
    let step = group
        .tracks
        .iter()
        .map(|track| definite(track, extent).max(1.) + gap)
        .sum::<f32>();
    let mut repeats = ((available / step.max(1.)) as usize).min(cap);
    if group.count == RepetitionCount::AutoFit {
        repeats = repeats.min(children.saturating_sub(fixed).div_ceil(span));
    }
    Some(Count {
        index,
        repeats: repeats.max(1) as u16,
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Plan {
    columns: Option<Count>,
    rows: Option<Count>,
}

impl Plan {
    pub fn for_box(style: &Style, children: usize, width: f32, height: f32) -> Self {
        let height =
            (!style.size.height.is_auto() || !style.max_size.height.is_auto()).then_some(height);
        Self {
            columns: resolve(
                &style.grid_template_columns,
                style.gap.width,
                Some(width),
                children,
            ),
            rows: resolve(
                &style.grid_template_rows,
                style.gap.height,
                height,
                children,
            ),
        }
    }

    pub fn adaptive(self) -> bool {
        self.columns.is_some() || self.rows.is_some()
    }

    pub fn apply(self, style: &mut Style) {
        for (count, template) in [
            (self.columns, &mut style.grid_template_columns),
            (self.rows, &mut style.grid_template_rows),
        ] {
            if let Some(count) = count
                && let GridTemplateComponent::Repeat(group) = &mut template[count.index]
            {
                group.count = RepetitionCount::Count(count.repeats);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use taffy::prelude::{fr, length, minmax, percent, repeat};

    #[test]
    fn gaps_non_repeated_tracks_and_track_groups_consume_space() {
        let template = [
            GridTemplateComponent::Single(length(40.)),
            repeat(
                RepetitionCount::AutoFill,
                vec![length(60.), minmax(length(30.), fr(1.))],
            ),
            GridTemplateComponent::Single(length(10.)),
        ];
        // Two groups take 180 px plus two outer columns and five 10 px gaps.
        for (width, expected) in [(279., 1), (280., 2), (390., 3), (100_000., 15)] {
            let count = resolve(&template, length(10.), Some(width), 2).unwrap();
            assert_eq!(
                count,
                Count {
                    index: 1,
                    repeats: expected
                }
            );
        }
    }

    #[test]
    fn very_small_sizes_are_capped_and_fit_collapses_only_unused_tracks() {
        let mut style = Style::default();
        for (kind, expected) in [
            (RepetitionCount::AutoFit, 2),
            (RepetitionCount::AutoFill, 32),
        ] {
            style.grid_template_columns = vec![repeat(kind, vec![length(0.)])];
            style.grid_template_rows = vec![repeat(kind, vec![percent(0.1)])];
            let plan = Plan::for_box(&style, 2, 1_000_000., 1000.);
            assert_eq!(plan.columns.unwrap().repeats, expected);
            assert_eq!(plan.rows.unwrap().repeats, 1);
            plan.apply(&mut style);
            for item in [
                &style.grid_template_columns[0],
                &style.grid_template_rows[0],
            ] {
                let GridTemplateComponent::Repeat(group) = item else {
                    panic!()
                };
                assert!(matches!(group.count, RepetitionCount::Count(1..=32)));
            }
        }
    }
}

//! A view of the next few milliseconds already available to the mixer.
//! The optional cursor used for peaks owns no backend and cannot issue
//! decode requests. Silence and pending packets produce a quiet baseline.
use super::super::{Player, controls::Bar, pcm::AudioTrack};
use crate::{
    anim::Ease,
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::{TextStyle, text},
    ui::{Ui, id2},
};
use alloc::format;

fn peaks(mut cursor: Option<AudioTrack>, out: &mut [f32]) {
    let Some(ref mut track) = cursor else {
        out.fill(0.);
        return;
    };
    // Eight decoded samples per column, spaced four output samples
    // apart. The default 48 columns cover 32 ms at the mixer's 48 kHz.
    track.coarsen();
    for value in out {
        let mut peak = 0u16;
        for _ in 0..8 {
            let Some([a, b]) = track.next_sample() else {
                break;
            };
            peak = peak.max(a.unsigned_abs()).max(b.unsigned_abs());
        }
        *value = libm::sqrtf((f32::from(peak) / 8_192.).min(1.));
    }
}

impl Player {
    fn waveform(&self, ui: &mut Ui, scope: u64, r: Rect, ink: Color) {
        let design = ui.views.video;
        if !design.waveform || r.w < 24. || r.h < 5. {
            return;
        }
        let count = design.bars.min((r.w / 4.) as usize);
        let mut levels = [0f32; 80];
        if !self.pipeline.waiting && !self.suspended {
            peaks(self.movie.track(self.position, 1.), &mut levels[..count]);
        }
        let step = r.w / count as f32;
        let width = (step * 0.62).clamp(2., 8.);
        let center = r.center().y;
        for (i, &sample) in levels[..count].iter().enumerate() {
            let level = if ui.look.animations {
                ui.anim(id2(scope, 0x1400 + i as u64), sample, 0.095, Ease::Out)
            } else {
                sample
            };
            let h = width + (r.h - width) * level;
            let x = r.x + step * (i as f32 + 0.5) - width * 0.5;
            let fill = ink.fade(0.50 + 0.50 * level);
            ui.p.rect(
                Rect::new(x, center - h * 0.5, width, h),
                width * 0.5,
                Paint::Solid(fill),
            );
        }
    }

    pub(in crate::apps::video) fn recording(
        &self,
        ui: &mut Ui,
        scope: u64,
        body: Rect,
        native: Option<(&str, &Bar)>,
    ) {
        let Some(info) = self.movie.audio_only else {
            return;
        };
        let t = ui.theme;
        let d = ui.views.video;
        let surface = d.surface.color(t);
        let tint = d.tint;
        let accent = t.accent.mix(t.amb_indigo, 0.24).with_alpha(1.);
        let shade = t.amb_cyan.mix(t.accent, 0.28).with_alpha(1.);
        ui.p.rect(
            body,
            0.,
            Paint::Linear {
                angle: 146.,
                c0: surface.mix(shade, tint * 0.65),
                c1: surface.mix(accent, tint),
                c2: surface.mix(t.amb_rose.with_alpha(1.), tint * 0.48),
                mid: 0.52,
            },
        );
        if self.playing && !self.suspended {
            ui.anims.mark_active();
        }

        let Some((name, bar)) = native else {
            // The browser owns its own timeline and controls below this row.
            let h = body.h - ui.views.browser.media_height - 9.;
            if h < 12. || body.w < 76. {
                return;
            }
            let row = body.split_top(h).0.inset_xy(12., 1.);
            let (label, wave) = row.split_left(52f32.min(row.w));
            ui.p.text_in(label, &text::LABEL_SM, info.container, t.ink, 0.);
            self.waveform(ui, scope, wave.center_box(wave.w, wave.h.min(48.)), t.ink);
            return;
        };

        let band = bar.recording_area(body);
        if band.h < 27. {
            return;
        }
        let center = band.center();
        let width = band.w.min(d.audio_width);
        let title_style = TextStyle {
            size: (width * 0.071).clamp(17., 32.),
            line: 39.,
            tracking: -0.6,
            ..text::TITLE_LG
        };
        let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let title = ui.p.ellipsize(&title_style, name, width);
        let title_h = title_style.line.min(band.h);
        let details_h = if band.h >= 94. { 26. } else { 0. };
        let gap = (band.h * 0.06).clamp(3., 25.);
        let wave_h = if d.waveform {
            (band.h - title_h - details_h - gap * 2.).clamp(0., 174.)
        } else {
            0.
        };
        let wave_h = if wave_h >= 46. { wave_h } else { 0. };
        let total = title_h + details_h + wave_h + if wave_h > 0. { gap } else { 0. };
        let block = Rect::new(center.x - width / 2., center.y - total / 2., width, total);
        let (panel, remainder) = block.split_top(wave_h);
        if wave_h > 0. {
            let radius = (wave_h * 0.38).min(d.radius + 5.);
            let fill = t.surface_raised.fade(0.34);
            if d.glass {
                ui.p.fresh_lenses();
                ui.lens(panel, radius, fill);
            } else {
                ui.p.rect(panel, radius, Paint::Solid(fill));
            }
            let graph = panel.inset_xy((width * 0.06).min(27.), (wave_h * 0.14).min(17.));
            self.waveform(ui, scope, graph, t.ink);
        }
        let (heading, caption) = remainder.split_bottom(details_h);
        let label = heading.split_bottom(title_h).1;
        ui.p.text_in(label, &title_style, &title, t.ink, 0.5);
        if details_h > 0. {
            let description = format!(
                "{}   ·   {} Hz   ·   {}",
                info.container,
                info.rate,
                if info.channels == 1 { "Mono" } else { "Stereo" }
            );
            let size = ui.p.measure(&text::LABEL_13, &description);
            let icon = width >= size + 26.;
            let line =
                caption.center_box((size + if icon { 24. } else { 0. }).min(width), details_h);
            let (speaker, text_area) = line.split_left(if icon { 24. } else { 0. });
            if icon {
                ui.icon_w(
                    Icon::IVolume,
                    speaker.center_box(16., 16.),
                    t.ink_muted,
                    1.4,
                );
            }
            let label = ui.p.ellipsize(&text::LABEL_13, &description, text_area.w);
            ui.p.text_in(text_area, &text::LABEL_13, &label, t.ink_muted, 0.5);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::borrow::Cow;
    #[test]
    fn no_packet_means_silence_and_sampling_never_advances_the_real_cursor() {
        let movie = crate::apps::video::Movie::parse(Cow::Borrowed(include_bytes!(
            "../fixtures/spiral.wav"
        )))
        .unwrap();
        // The first 32 ms of this fixture fade in from near silence.
        let mut output = movie.track(0.080, 1.).unwrap();
        let before = output.clone();
        let mut levels = [0.; 48];
        peaks(Some(output.clone()), &mut levels);
        assert!(levels.iter().any(|&a| a > 0.05));
        assert!(levels.iter().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(before, output);
        assert!(output.next_sample().is_some());
        peaks(None, &mut levels);
        assert_eq!(levels, [0.; 48]);
    }
}

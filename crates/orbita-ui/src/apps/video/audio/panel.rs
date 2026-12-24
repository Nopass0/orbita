//! A view of the next few milliseconds already available to the mixer.
//! The optional cursor used for peaks owns no backend and cannot issue
//! decode requests. Silence and pending packets produce a quiet baseline.
use super::super::{Player, controls::Bar, pcm::AudioTrack};
use crate::{
    anim::Ease,
    color::Color,
    geom::Rect,
    gfx::{Paint, Shadow},
    tokens::{DARK, TextStyle, text},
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

/// A short envelope of the decoded signal. The cursor is read-only and
/// can never enqueue work or change the mixer's playback position.
pub(in crate::apps::video) fn level(track: Option<AudioTrack>) -> f32 {
    let mut values = [0.; 12];
    peaks(track, &mut values);
    values.iter().sum::<f32>() / values.len() as f32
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
        native: Option<(&str, &Bar, &mut Option<(Color, Color)>, super::Language)>,
    ) -> Option<Rect> {
        let Some(info) = self.movie.audio_only else {
            return None;
        };
        let d = ui.views.video;
        let black = native.is_some() && d.black;
        let t = if black { DARK } else { ui.theme };
        let surface = if black {
            Color::BLACK
        } else {
            d.surface.color(t)
        };
        let tint = if black { 0. } else { d.tint };
        let heading = t.amb_cyan.mix(t.accent, 0.28).with_alpha(1.);
        let footing = t.accent.mix(t.amb_indigo, 0.24).with_alpha(1.);
        let tags = self
            .pipeline
            .tags
            .as_ref()
            .and_then(|tags| tags.palette)
            .filter(|_| !black && d.artwork && d.palette);
        let target = if let Some([sky, base]) = tags {
            [
                heading.mix(sky.saturate(1.18), 0.92),
                footing.mix(base.saturate(1.24), 0.91),
            ]
        } else {
            [heading, footing]
        };
        let [shade, accent] = if native.is_some() {
            let enabled = !black && ui.look.animations;
            super::super::playback::palette(ui, scope, target, enabled)
        } else {
            target
        };
        let energy = if !black && native.is_some() && ui.look.animations && d.glow > 0. {
            ui.anim(id2(scope, 0x1397), self.envelope(), 0.18, Ease::Out)
        } else {
            0.
        };
        let light = d.glow * energy;
        let top = surface.mix(shade, tint * (0.65 + light * 0.41));
        // Let the bottom edge follow the lower half of the cover. Without
        // artwork the secondary system colour prevents a monochrome panel.
        let artwork = native.is_some() && tags.is_some();
        let influence = if native.is_some() {
            ui.anim(
                id2(scope, 0x1391),
                if artwork { 1. } else { 0. },
                0.42,
                Ease::Out,
            )
        } else {
            0.
        };
        let foot = t.amb_rose.with_alpha(1.).mix(accent, influence * 0.90);
        let bottom = surface.mix(foot, tint * (0.48 + influence * 0.24 + light * 0.32));
        ui.p.rect(
            body,
            0.,
            if black {
                Paint::Solid(Color::BLACK)
            } else {
                Paint::Linear {
                    angle: 180.,
                    c0: top,
                    c1: surface.mix(accent, tint * (1. + light * 0.62)),
                    c2: bottom,
                    mid: 0.52 - light * 0.35,
                }
            },
        );
        if self.playing && !self.suspended {
            ui.anims.mark_active();
        }

        let Some((name, bar, edges, lang)) = native else {
            // The browser owns its own timeline and controls below this row.
            let h = body.h - ui.views.browser.media_height - 9.;
            if h < 12. || body.w < 76. {
                return None;
            }
            let row = body.split_top(h).0.inset_xy(12., 1.);
            let (label, wave) = row.split_left(52f32.min(row.w));
            ui.p.text_in(label, &text::LABEL_SM, info.container, t.ink, 0.);
            self.waveform(ui, scope, wave.center_box(wave.w, wave.h.min(48.)), t.ink);
            return None;
        };

        // The shell chooses a contrasting foreground. Share the same
        // interpolated colors even during a palette transition or pause.
        *edges = Some((top, bottom));
        let band = bar.recording_area(body);
        if band.h < 27. || band.w < 40. {
            return None;
        }
        let details = self.pipeline.tags.as_deref();
        let cover = details.and_then(|m| m.cover.as_ref()).filter(|_| d.artwork);
        let tags = details.filter(|_| d.metadata);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let title = tags.map_or(stem, |m| m.name(stem));
        let byline = tags
            .map(|m| match (m.artist.is_empty(), m.album.is_empty()) {
                (false, false) if m.artist != m.album => format!("{}  ·  {}", m.artist, m.album),
                (false, _) => m.artist.clone(),
                _ => m.album.clone(),
            })
            .unwrap_or_default();
        let horizontal = band.w >= 430. && band.w > band.h * 1.55 && band.h >= 90.;
        let with_art = cover.is_some() && band.h >= if horizontal { 90. } else { 207. };
        let has_credit = !byline.is_empty() && band.h >= 66.;
        let has_format = band.h >= if has_credit { 94. } else { 67. };
        let gap = (band.w * 0.063).clamp(11., 36.);
        let available = band.w.min(d.audio_width);
        let line_h = if band.h >= 86. { 39. } else { 27. };
        let lines = line_h + if has_credit { 26. } else { 0. } + if has_format { 25. } else { 0. };
        let (panel, labels) = if horizontal && with_art {
            let side = (band.w * 0.42).min(band.h - 6.).min(d.cover_size);
            let width = (band.w - side - gap)
                .min(available)
                .min((side * 1.36).max(218.));
            let group = band.center_box(side + gap + width, side);
            (group.split_left(side).0, group.split_right(width).1)
        } else {
            let h = (band.h - lines - gap).max(0.);
            let (w, h) = if with_art {
                let side = available.min(d.cover_size).min(h);
                (side, side)
            } else if d.waveform && h >= 46. {
                (available, h.min(available * 0.57).min(222.))
            } else {
                (0., 0.)
            };
            let width = if with_art {
                w.max(available.min(296.)).min(available)
            } else {
                available
            };
            let space = if h > 0. { gap.min(24.) } else { 0. };
            let group = band.center_box(width, h + space + lines);
            let panel = group.split_top(h).0.center_box(w, h);
            (panel, group.split_bottom(lines).1)
        };
        let active = if ui.look.animations {
            ui.anim(
                id2(scope, 0x1390),
                if self.playing && !self.suspended {
                    1.
                } else {
                    0.
                },
                0.30,
                Ease::Out,
            )
        } else {
            1.
        };
        let mut artwork = None;
        if panel.h > 0. {
            let amount = if with_art { 0.935 + 0.065 * active } else { 1. };
            let card = panel.center_box(panel.w * amount, panel.h * amount);
            let rad = if with_art {
                (card.h * 0.075).min(d.radius + 4.)
            } else {
                (card.h * 0.34).min(d.radius + 8.)
            };
            if let Some(art) = cover.filter(|_| with_art) {
                artwork = Some(card);
                let opacity = if ui.look.animations {
                    ui.anim(id2(scope, 0x1392), 1., 0.21, Ease::Out)
                } else {
                    1.
                };
                ui.p.push_opacity(opacity);
                if !black && ui.look.animations && d.palette && d.glow > 0. {
                    // Keep the bitmap pixel-stable. The ambient reflection
                    // under the cover follows the actual packet envelope.
                    let strength = active * d.glow * (0.46 + energy * 0.54);
                    if strength > 0.003 {
                        let hue = accent.mix(shade, 0.22 + 0.46 * energy).saturate(1.38);
                        ui.p.shadow(
                            card,
                            rad,
                            Shadow::new(
                                0.,
                                11.,
                                25. + energy * 10.,
                                1. + energy * 7.,
                                hue.fade(strength),
                            ),
                        );
                    }
                }
                if !black {
                    ui.p.shadow(
                        card,
                        rad,
                        Shadow::new(0., 8. + active * 5., 30., -6., Color::BLACK.fade(0.28)),
                    );
                }
                ui.p.bitmap_card(card, rad, t.surface_sunken, || Some(art.clone()));
                ui.p.stroke_rect(card, rad, 1., Color::WHITE.fade(0.22));
                ui.p.pop_opacity();
            } else {
                // Even without artwork this area remains a live view of
                // the recording. Silence always renders a quiet baseline.
                ui.p.rect(
                    card,
                    rad,
                    Paint::Radial {
                        cx: 0.19,
                        cy: 0.03,
                        rx: 0.94,
                        ry: 1.38,
                        c0: shade.fade(tint * 0.70),
                        c1: accent.fade(tint * 0.40),
                        c2: t.amb_rose.fade(tint * 0.28),
                        mid: 0.58,
                        end: 1.,
                    },
                );
                if d.glass {
                    ui.p.fresh_lenses();
                    ui.lens(card, rad, t.surface_raised.fade(0.23));
                } else {
                    ui.p.stroke_rect(card, rad, 1., t.ink.fade(0.12));
                }
                let graph = card.inset_xy((card.w * 0.07).min(32.), (card.h * 0.18).min(33.));
                self.waveform(ui, scope, graph, t.ink);
            }
        }

        // Split landscape keeps its waveform below the text. Portrait
        // uses a small meter beside the label, away from the artwork.
        let under = with_art && horizontal && d.waveform && labels.h >= lines + 64.;
        let meter = with_art && d.waveform && !under && labels.w >= 230.;
        let meter_w = if meter {
            (labels.w * 0.23).min(78.)
        } else {
            0.
        };
        let row_h = if under {
            (labels.h - lines - 16.).clamp(38., 78.)
        } else {
            0.
        };
        let group = labels.center_box(labels.w, lines + if under { row_h + 16. } else { 0. });
        let row = group.split_top(lines).0;
        let align = if with_art { 0. } else { 0.5 };
        let words = row
            .split_left((row.w - meter_w - if meter { 12. } else { 0. }).max(18.))
            .0;
        let style = TextStyle {
            size: (labels.w * 0.076).clamp(17., if line_h < 30. { 21. } else { 31. }),
            line: line_h,
            tracking: -0.55,
            ..text::TITLE_LG
        };
        let title = ui.p.ellipsize(&style, title, words.w);
        let (heading, lower) = words.split_top(line_h);
        ui.p.text_in(heading, &style, &title, t.ink, align);
        if has_credit {
            let style = TextStyle {
                size: 17.,
                line: 24.,
                ..text::LABEL_MD
            };
            let credit = ui.p.ellipsize(&style, &byline, words.w);
            ui.p.text_in(
                lower.split_top(26.).0,
                &style,
                &credit,
                t.ink.fade(0.83),
                align,
            );
        }
        if has_format {
            let description = format!(
                "{}   ·   {}   ·   {}",
                info.container,
                super::sample_rate(lang, info.rate),
                super::layout(lang, info.channels)
            );
            let caption = row.split_bottom(25.).1;
            let details = ui.p.ellipsize(&text::LABEL_13, &description, caption.w);
            ui.p.text_in(caption, &text::LABEL_13, &details, t.ink_muted, align);
        }
        if under || meter {
            let slot = if under {
                group.split_bottom(row_h).1
            } else {
                let top = if has_format {
                    row.split_bottom(25.).0
                } else {
                    row
                };
                top.split_right(meter_w)
                    .1
                    .center_box(meter_w, top.h.min(41.))
            };
            let rad = (slot.h / 2.).min(22.);
            if d.glass {
                ui.p.fresh_lenses();
                ui.lens(slot, rad, t.surface_raised.fade(0.24));
            } else {
                ui.p.rect(slot, rad, Paint::Solid(t.surface_raised.fade(0.50)));
            }
            self.waveform(ui, scope, slot.inset_xy(11., 5.), t.ink);
        }
        artwork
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
        assert_eq!(level(None), 0.);
        let energy = level(Some(output.clone()));
        assert!(energy > 0. && energy <= 1.);
        assert_eq!(before, output);
        assert!(output.next_sample().is_some());
        peaks(None, &mut levels);
        assert_eq!(levels, [0.; 48]);
    }
}

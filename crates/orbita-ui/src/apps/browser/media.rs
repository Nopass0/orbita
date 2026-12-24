//! Same paint and input paths on a desktop or a touch screen. The decoder
//! owns only the bytes received for this element, never a path or a URL.
use super::resources::{Resources, Surface};
use crate::{
    Color,
    apps::video::Embedded,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{CursorKind, Ui, id2},
};
use alloc::format;

impl Resources {
    pub fn freeze(&mut self) {
        for surface in self.surfaces.values_mut() {
            if let Surface::Movie(movie) = surface {
                movie.freeze();
            }
        }
    }

    pub fn draw_media(
        &mut self,
        cx: &mut crate::apps::AppCx,
        scope: u64,
        key: u32,
        area: Rect,
        radius: f32,
        cover: bool,
        controls: bool,
        looping: bool,
    ) {
        if area.is_empty() {
            self.freeze();
            return;
        }
        let ui = &mut *cx.ui;
        let id = id2(id2(scope, 0x4d44), key as u64);
        let t = ui.theme;
        let Some(surface) = self.surfaces.get_mut(&key) else {
            ui.p.rect(area, radius, Paint::Solid(t.surface_sunken));
            let size = 26f32.min(area.w).min(area.h);
            let slot = area.center_box(size, size);
            if self.busy() {
                ui.activity(slot, t.accent_text);
            } else {
                ui.icon(Icon::IImage, slot, t.ink_faint);
            }
            return;
        };
        match surface {
            Surface::Picture(photo) => {
                let (w, h) = photo.dimensions();
                let r = if cover {
                    area
                } else {
                    let scale = (area.w / w as f32).min(area.h / h as f32);
                    area.center_box(w as f32 * scale, h as f32 * scale)
                };
                let picture = photo.frame(ui);
                ui.p.bitmap_card(r, radius, t.surface_raised, || Some(picture));
            }
            Surface::Movie(clip) => {
                clip.set_loop(looping);
                ui.p.rect(area, radius, Paint::Solid(Color::BLACK));
                ui.push_clip(area, radius);
                if clip.draw_attached(cx, id, area) {
                    if controls {
                        transport(cx.ui, id, area, clip);
                    } else if clip.playing() {
                        cx.ui.anims.mark_active();
                    }
                } else {
                    cx.ui
                        .icon(Icon::IFilmstrip, area.center_box(24., 24.), Color::WHITE);
                }
                cx.ui.pop_clip();
            }
        }
    }
}

// Timeline and play button share the page's gesture arbitration. A vertical
// scroll which started on the track must neither seek nor toggle playback.
fn transport(ui: &mut Ui, id: u64, area: Rect, movie: &mut Embedded) {
    let duration = movie.duration();
    let playing = movie.playing();
    if playing {
        ui.anims.mark_active();
    }
    let d = ui.views.browser;
    let height = d.media_height;
    let radius = d.media_radius.min(height * 0.5);
    let large = area.w >= 118. && area.h >= height + 20. && duration > 0.;
    let visible =
        movie.audio_only() || !playing || movie.buffering() || ui.touch || ui.hovering(area);
    let alpha = ui.hover_t(id, visible);
    let mut toggle = false;
    if large && alpha > 0.01 {
        let margin = 6f32.min(area.w * 0.025);
        let bar = area.inset(margin).split_bottom(height).1;
        ui.p.push_opacity(alpha);
        if d.media_glass {
            ui.p.fresh_lenses();
            ui.lens(bar, radius, Color::BLACK.fade(0.64));
        } else {
            ui.p.rect(bar, radius, Paint::Solid(Color::BLACK.fade(0.84)));
        }
        let size = height.min(40.);
        let mut row = bar.inset_xy(3., 0.);
        let mut widths = [size, 0., 65., size, 84.];
        if !movie.has_audio() {
            widths[3] = 0.;
            widths[4] = 0.;
        }
        // Reduce secondary controls before sacrificing a usable seek rail.
        for optional in [4, 2, 3] {
            let occupied = d.media().map(|i| widths[i]).sum::<f32>();
            if row.w - occupied < 56. {
                widths[optional] = 0.;
            }
        }
        widths[1] = (row.w - d.media().map(|i| widths[i]).sum::<f32>()).max(0.);
        for action in d.media() {
            let width = widths[action];
            if width <= 0. {
                continue;
            }
            let (slot, rest) = row.split_left(width);
            row = rest;
            let owner = id2(id, 10 + action as u64);
            match action {
                0 | 3 => {
                    let click = ui.interact(owner, slot);
                    if click.hovered {
                        ui.cursor = CursorKind::Hand;
                    }
                    if click.clicked {
                        if action == 0 {
                            toggle = true;
                        } else {
                            if movie.muted() && movie.volume() == 0 {
                                movie.set_volume(70);
                            }
                            movie.set_muted(!movie.muted());
                        }
                    }
                    let icon = match action {
                        0 if playing => Icon::IPause,
                        0 => Icon::IPlay,
                        _ if movie.muted() => Icon::IMute,
                        _ => Icon::IVolume,
                    };
                    let size = 15. + 2. * ui.hover_t(owner, click.hovered && !click.down);
                    ui.icon(icon, slot.center_box(size, size), Color::WHITE);
                }
                1 => {
                    let mut progress = (movie.position() / duration).clamp(0., 1.) as f32;
                    let track = slot.center_box(width - 20., 6.);
                    if ui.slider(owner, track, &mut progress) {
                        movie.seek(duration * progress as f64);
                    }
                    if movie.loading() {
                        let buffered = (movie.buffered() / duration).clamp(0., 1.) as f32;
                        let width = (buffered * track.w).max(2.);
                        let line = Rect::new(track.x, slot.bottom() - 6., track.w, 2.);
                        ui.p.rect(line, 1., Paint::Solid(Color::WHITE.fade(0.21)));
                        ui.p.rect(
                            line.split_left(width).0,
                            1.,
                            Paint::Solid(Color::WHITE.fade(0.90)),
                        );
                    }
                }
                2 => {
                    let seconds = movie.position() as usize;
                    ui.p.text_in(
                        slot,
                        &text::LABEL_SM,
                        &format!("{}:{:02}", seconds / 60, seconds % 60),
                        Color::WHITE,
                        0.5,
                    );
                }
                _ => {
                    let mut fraction = if movie.muted() {
                        0.
                    } else {
                        movie.volume() as f32 / 100.
                    };
                    if ui.slider(owner, slot.center_box(width - 16., 6.), &mut fraction) {
                        let pct = (fraction * 100. + 0.5) as u8;
                        movie.set_volume(pct);
                        movie.set_muted(pct == 0);
                    }
                }
            }
        }
        ui.p.pop_opacity();
    }
    let region = if large && alpha > 0.01 {
        area.split_bottom(height + 6.).0
    } else {
        area
    };
    let click = ui.interact(id2(id, 3), region);
    if click.hovered {
        ui.cursor = CursorKind::Hand;
    }
    if !large && visible {
        let size = area.w.min(area.h).min(36.);
        ui.p.rect(
            area.center_box(size, size),
            size / 2.,
            Paint::Solid(Color::BLACK.fade(0.48)),
        );
        ui.icon(
            if playing { Icon::IPause } else { Icon::IPlay },
            area.center_box(size * 0.48, size * 0.48),
            Color::WHITE,
        );
    }
    if toggle || click.clicked {
        if playing {
            movie.pause();
        } else {
            movie.play();
        }
        ui.anims.mark_active();
    }
}

//! A passive pointer overlay. It never registers a hit area, so moving the
//! preview above the next folder cannot steal that folder's drop target.
use super::*;
use crate::shell::design::ShellDesign;

pub(super) enum Destination<'a> {
    Arrange,
    Offer,
    Ineligible,
    Media,
    Folder(&'a str),
    Blocked,
}

impl<'a> Destination<'a> {
    pub(super) fn new(target: Option<&'a Target>, rearrange: bool, valid: bool) -> Self {
        match target {
            Some(_) if valid && rearrange => Self::Arrange,
            Some(target) if valid => Self::Folder(&target.path),
            _ => Self::Blocked,
        }
    }

    fn description(&self, lang: Language) -> String {
        match self {
            Self::Arrange => lang
                .text("Разместить на рабочем столе", "Arrange on desktop")
                .into(),
            Self::Offer => lang
                .text(
                    "Передать копию после подтверждения",
                    "Share a copy after confirmation",
                )
                .into(),
            Self::Ineligible => lang
                .text(
                    "Нужен один поддерживаемый файл",
                    "One supported file required",
                )
                .into(),
            Self::Media => lang
                .text("Нужен получатель файла", "Drop over a file receiver")
                .into(),
            Self::Blocked => lang
                .text("Сюда переместить нельзя", "Cannot move here")
                .into(),
            Self::Folder(path) => {
                let folder = if *path == HOME {
                    lang.text("Рабочий стол", "Desktop")
                } else {
                    path.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/")
                };
                format!("{} {folder}", lang.text("Переместить в", "Move to"))
            }
        }
    }
}

fn bounds(screen: Rect, at: Vec2, width: f32, height: f32, gap: f32) -> Rect {
    // Prefer the bottom-right quadrant. Near an edge, flip around the
    // hotspot before clamping, instead of drawing under the pointer.
    fn place(start: f32, size: f32, mouse: f32, extent: f32, gap: f32) -> f32 {
        let last = (start + size - extent).max(start);
        let offset = if mouse + gap <= last {
            mouse + gap
        } else {
            mouse - gap - extent
        };
        offset.clamp(start, last)
    }
    let width = width.min(screen.w);
    let height = height.min(screen.h);
    Rect::new(
        place(screen.x, screen.w, at.x, width, gap),
        place(screen.y, screen.h, at.y, height, gap),
        width,
        height,
    )
}

#[derive(Default)]
pub(super) struct Motion {
    duration: Option<f32>,
}

impl Motion {
    // One entrance per drag, even when switching from a folder to an app.
    pub(super) fn prepare(&mut self, look: &Look, duration: f32) {
        if self.duration.is_none() || !look.animations {
            self.duration = Some(duration * look.motion_factor());
        }
    }

    fn lift(&self, ui: &mut Ui, started: f64) -> f32 {
        let duration = self.duration.unwrap_or_default();
        if duration <= 0. {
            return 0.;
        }
        let remaining = 1. - ((ui.now - started) as f32 / duration).clamp(0., 1.);
        if remaining > 0. {
            ui.anims.mark_active();
        }
        remaining * remaining * remaining
    }
}

pub(super) fn paint(
    ui: &mut Ui,
    style: &ShellDesign,
    selection: &Selection,
    lang: Language,
    target: Destination<'_>,
    started: f64,
) {
    let theme = ui.theme;
    let valid = !matches!(
        target,
        Destination::Blocked | Destination::Ineligible | Destination::Media
    );
    let accent = if valid {
        theme.accent_text
    } else {
        theme.danger
    };
    let count = selection.names.len();
    let name = &selection.names[selection.primary];
    let detail = target.description(lang);
    let pad = style.drag_padding.min(style.drag_height * 0.25);
    let height = style.drag_height;
    let show = style.drag_preview && height >= 48.;
    let image = if show {
        style.drag_image.min(height - 2. * pad)
    } else {
        0.
    };
    let gap = if show { pad } else { 0. };
    let badge = (count > 1).then(|| format!("{count}"));
    let badge_w = badge
        .as_ref()
        .map_or(0., |v| (ui.p.measure(&text::LABEL_SM, v) + pad).max(22.));
    let right = if badge.is_some() { badge_w + pad } else { 0. };
    let title = if show {
        None
    } else {
        Some(format!("{name} · {detail}"))
    };
    let measured = if let Some(line) = &title {
        ui.p.measure(&text::LABEL_13, line)
    } else {
        ui.p.measure(&text::LABEL_MD, name)
            .max(ui.p.measure(&text::LABEL_SM, &detail))
    };
    let width = (measured + 2. * pad + image + gap + right).clamp(160., style.drag_width);
    let panel = bounds(ui.screen(), ui.mouse, width, height, pad * 2.);
    if panel.w < 2. * pad + image + gap + right || panel.h < height {
        return;
    }

    let lift = selection.preview.lift(ui, started);
    ui.p.push_transform(panel.center(), 1. - 0.06 * lift, Vec2::new(0., pad * lift));
    ui.p.push_opacity(1. - 0.25 * lift);
    let corners = style.drag_radius.min(height * 0.5);
    let shadow = ui.menu_shadow()[0];
    ui.p.shadow(panel, corners, shadow);
    ui.p.rect_ex(
        panel,
        Radii::all(corners),
        Paint::Solid(theme.surface_raised),
        1.,
        theme.stroke_subtle,
    );
    let inside = panel.inset_xy(pad, 0.);
    if show {
        let n = if style.drag_stack {
            count.saturating_sub(1).min(2)
        } else {
            0
        };
        let depth = style.drag_gap.min(image / 8.);
        let side = image - n as f32 * depth;
        let radius = style.drag_image_radius.min(side / 2.);
        let front = Rect::new(inside.x, inside.center().y + image / 2. - side, side, side);
        for layer in (1..=n).rev() {
            let shift = layer as f32 * depth;
            let back = Rect::new(front.x + shift, front.y - shift, side, side);
            ui.p.rect_ex(
                back,
                Radii::all(radius),
                Paint::Solid(theme.surface_sunken),
                1.,
                theme.stroke_subtle,
            );
        }
        if let Some(photo) = &selection.thumbnail {
            ui.p.bitmap_card(front, radius, theme.surface_sunken, || Some(photo.clone()));
        } else {
            if n > 0 {
                ui.p.rect(front, radius, Paint::Solid(theme.surface_base));
            }
            ui.icon(selection.icon, front, theme.ink);
        }
    }
    if let Some(badge) = badge {
        let h = 22f32.min(inside.h);
        let bubble = Rect::new(
            inside.right() - badge_w,
            inside.center().y - h / 2.,
            badge_w,
            h,
        );
        ui.p.rect(bubble, h / 2., Paint::Solid(theme.accent));
        ui.p.text_in(bubble, &text::LABEL_SM, &badge, theme.on_accent, 0.5);
    }
    let (_, after) = inside.split_left(image + gap);
    let (label, _) = after.split_right(right);
    if let Some(line) = title {
        let line = ui.p.ellipsize(&text::LABEL_13, &line, label.w);
        ui.p.text_in(label, &text::LABEL_13, &line, accent, 0.);
    } else {
        let (top, bottom) = label.center_box(label.w, 40.).split_top(21.);
        let label = ui.p.ellipsize(&text::LABEL_MD, name, top.w);
        let detail = ui.p.ellipsize(&text::LABEL_SM, &detail, bottom.w);
        ui.p.text_in(top, &text::LABEL_MD, &label, theme.ink, 0.);
        ui.p.text_in(bottom, &text::LABEL_SM, &detail, accent, 0.);
    }
    ui.p.pop_opacity();
    ui.p.pop_transform();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lift_scales_once_and_stops_requesting_frames() {
        use crate::ui::MotionPace;

        let mut ui = Ui::new();
        for (pace, seconds) in [
            (MotionPace::Fast, 0.7),
            (MotionPace::Standard, 1.),
            (MotionPace::Calm, 1.4),
        ] {
            let mut preview = Motion::default();
            ui.look.motion_pace = pace;
            preview.prepare(&ui.look, 1.);
            ui.now = 2. + seconds / 2.;
            assert_eq!(preview.lift(&mut ui, 2.), 0.125);
            assert!(ui.anims.take_active());
            ui.look.motion_pace = MotionPace::Calm;
            preview.prepare(&ui.look, 1.);
            ui.now = 2. + seconds;
            assert_eq!(preview.lift(&mut ui, 2.), 0.);
            assert!(!ui.anims.take_active());
        }
    }

    #[test]
    fn reenabling_motion_mid_drag_never_replays_the_preview() {
        let mut ui = Ui::new();
        let mut preview = Motion::default();
        preview.prepare(&ui.look, 1.);
        ui.now = 0.1;
        assert!(preview.lift(&mut ui, 0.) > 0.);
        assert!(ui.anims.take_active());
        ui.look.animations = false;
        preview.prepare(&ui.look, 1.);
        assert_eq!(preview.lift(&mut ui, 0.), 0.);
        ui.look.animations = true;
        preview.prepare(&ui.look, 1.);
        assert_eq!(preview.lift(&mut ui, 0.), 0.);
        assert!(!ui.anims.take_active());
    }

    #[test]
    fn preview_flips_at_edges_and_clips_to_small_screens() {
        let screen = Rect::new(0., 0., 800., 600.);
        for p in [
            Vec2::ZERO,
            Vec2::new(799., 599.),
            Vec2::new(742., 18.),
            Vec2::new(86., 560.),
        ] {
            let rect = bounds(screen, p, 320., 64., 18.);
            assert_eq!(rect.intersect(&screen), rect);
            assert!(!rect.contains(p));
        }
        let tiny = Rect::new(4., 7., 14., 12.);
        assert_eq!(bounds(tiny, Vec2::ZERO, 360., 64., 20.), tiny);
    }

    #[test]
    fn folder_and_forbidden_descriptions_never_claim_an_invalid_move() {
        let target = Target {
            rect: Rect::default(),
            layer: 0,
            path: "/home/user/Фото".into(),
            owner: None,
        };
        assert_eq!(
            Destination::new(Some(&target), false, true).description(Language::Russian),
            "Переместить в Фото"
        );
        assert_eq!(
            Destination::new(None, false, true).description(Language::English),
            "Cannot move here"
        );
        assert_eq!(
            Destination::new(Some(&target), false, false).description(Language::English),
            "Cannot move here"
        );
        assert_eq!(
            Destination::new(Some(&target), true, true).description(Language::English),
            "Arrange on desktop"
        );
    }
}

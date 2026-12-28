//! Per-application tracks. Layout cells stay still for hit testing while
//! the displaced tile moves toward the free slot under the finger.
use super::*;

pub(super) fn preview(index: usize, from: Option<usize>, to: Option<usize>) -> usize {
    if to == Some(index) {
        from.unwrap_or(index)
    } else {
        index
    }
}

fn place(ui: &mut Ui, key: u64, target: Rect, duration: f32) -> Rect {
    let center = target.center();
    let x = ui.anim(id2(key, 681), center.x, duration, Ease::Out);
    let y = ui.anim(id2(key, 682), center.y, duration, Ease::Out);
    let side = ui.anim(id2(key, 683), target.w, duration, Ease::Out);
    Rect::new(x - side * 0.5, y - side * 0.5, side, side)
}

/// Follow the pointer immediately. A short lift animates size and vertical
/// clearance only. Direct manipulation must never trail a moving finger.
pub(super) fn lift(ui: &mut Ui, key: u64, origin: Rect, at: Vec2) -> Rect {
    let amount = ui.anim(id2(key, 684), 1., 0.17, Ease::Out);
    let n = origin.w * (1. + 0.21 * amount);
    // Ease away the initial grab offset without scaling the finger's travel.
    let center = ui.mouse.add(origin.center().sub(at).scale(1. - amount));
    let rect = Rect::new(
        center.x - n * 0.5,
        center.y - n * (0.5 + 0.21 * amount),
        n,
        n,
    );
    place(ui, key, rect, 0.)
}

pub(super) fn settle(ui: &mut Ui, key: u64, target: Rect, editing: bool) -> Rect {
    ui.anim(id2(key, 684), 0., 0., Ease::Out);
    let tile = place(ui, key, target, 0.24);
    if !editing || !ui.look.animations {
        return tile;
    }
    // Stagger slight breathing and lateral motion while arranging. This
    // is intentionally independent of the user's touch target.
    ui.anims.mark_active();
    let phase = (ui.now % 3600.) as f32 * 14. + (key % 359) as f32 * 0.017453292;
    let wobble = libm::sinf(phase);
    let depth = libm::cosf(phase) * 0.48;
    tile.inset(depth)
        .translate(Vec2::new(wobble * 0.93, depth * 0.42))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_held_tile_does_not_wait_for_its_lift_animation() {
        use crate::ui::MotionPace;
        let slot = Rect::new(30., 130., 64., 64.);
        let at = slot.center();
        for pace in [MotionPace::Fast, MotionPace::Standard, MotionPace::Calm] {
            let mut ui = Ui::new();
            ui.look.motion_pace = pace;
            ui.begin(&FrameInput { width: 480, height: 1040, scale: 1., ..Default::default() });
            settle(&mut ui, 22, slot, false);
            ui.mouse = at;
            lift(&mut ui, 22, slot, at);
            ui.now += 0.02;
            ui.mouse.x += 100.;
            let tile = lift(&mut ui, 22, slot, at);
            assert!((tile.center().x - ui.mouse.x).abs() < 0.001);
            assert!(tile.w > slot.w && tile.w < 1.21 * slot.w);
        }
    }

    #[test]
    fn the_drop_preview_displaces_only_its_occupant() {
        assert_eq!(preview(2, Some(7), Some(2)), 7);
        assert_eq!(preview(3, Some(7), Some(2)), 3);
        assert_eq!(preview(3, Some(7), None), 3);
        assert_eq!(preview(1, None, Some(1)), 1);
    }

    #[test]
    fn reversals_continue_from_the_previous_frame_and_stop_drawing_at_rest() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let ui = &mut desktop.ui;
        let key = 22;
        let slot = Rect::new(30., 130., 64., 64.);
        let dock = Rect::new(140., 510., 54., 54.);
        ui.now = 5.;
        assert_eq!(settle(ui, key, slot, false), slot);
        assert_eq!(settle(ui, key, dock, false), slot);
        ui.now += 0.06;
        let at = settle(ui, key, dock, false);
        assert!(at.y > slot.y && at.y < dock.y);
        assert_eq!(settle(ui, key, slot, false), at);
        ui.now += 1.;
        assert_eq!(settle(ui, key, slot, false), slot);
        ui.look.animations = false;
        ui.anims.speed = 0.;
        assert_eq!(settle(ui, key, dock, true), dock);
    }
}

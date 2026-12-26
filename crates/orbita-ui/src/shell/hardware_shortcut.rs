//! A shell command, never a filesystem path. It cannot enter a drag,
//! overwrite a user file or acquire a file's delete/tag context menu.
use super::*;

pub(super) fn paint(d: &mut Desktop, rows: usize, capacity: usize) {
    let Some(slot) =
        (0..capacity).find(|slot| !d.icon_positions.values().any(|occupied| occupied == slot))
    else {
        return;
    };
    let r = d.icon_rect(slot, rows);
    let key = id("test-kit-devices");
    let response = d.ui.interact(key, r);
    let hover = d.ui.hover_t(key, response.hovered);
    let size = d.skin.style.desktop_icon;
    let face = Rect::new(r.center().x - size * 0.5, r.y + 10., size, size);
    let raised = face.inset(-size * hover * 0.022);
    let tile = crate::apps::icon_pack::pressed(&mut d.ui, key, raised, response.down);
    crate::apps::draw_app_icon(&mut d.ui, AppKind::Hardware, tile, false);
    let label = AppKind::Hardware.title_in(d.settings.language);
    let caption = Rect::new(r.x, face.bottom() + 4., r.w, 20.);
    chrome::wallpaper_label(&mut d.ui, caption, &text::LABEL_13, label);
    if response.pressed && response.double_clicked && !d.ui.input.mods.ctrl {
        d.open(AppKind::Hardware, None);
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::{input::MouseButtons, system::DemoSystem};

    #[test]
    fn lab_is_a_real_folder_and_double_click_opens_one_non_file_device_window() {
        let mut sys = DemoSystem::boxed();
        sys.mkdir("/home/user/Lab").unwrap();
        let mut desktop = Desktop::new(sys);
        let mut frame = FrameInput {
            width: 1280,
            height: 800,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        desktop.frame(&frame);
        assert!(
            desktop
                .icons
                .iter()
                .any(|i| i.path == "/home/user/Lab" && i.is_dir)
        );
        assert!(
            !desktop
                .icons
                .iter()
                .any(|i| matches!(i.name.as_str(), "readme.md" | "hello.sh"))
        );
        let (rows, capacity) = desktop.grid();
        let position = (0..capacity)
            .find(|slot| !desktop.icon_positions.values().any(|i| i == slot))
            .unwrap();
        frame.mouse = Some(desktop.icon_rect(position, rows).center());
        for down in [false, true, false, true, false] {
            frame.buttons = MouseButtons(if down { MouseButtons::LEFT } else { 0 });
            frame.time += 0.064;
            desktop.frame(&frame);
        }
        assert_eq!(desktop.windows.len(), 1);
        assert_eq!(desktop.windows[0].kind(), AppKind::Hardware);
        assert_eq!(
            desktop
                .skin
                .launcher
                .iter()
                .filter(|&&i| chrome::LAUNCH[i].kind == AppKind::Hardware)
                .count(),
            1
        );
        assert!(
            desktop
                .icons
                .iter()
                .all(|i| i.path.starts_with("/home/user/"))
        );
    }
}

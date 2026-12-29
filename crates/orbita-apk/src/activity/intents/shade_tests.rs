//! Exercise the resource model and Activity services only. No application
//! instructions, constructors or event handlers are executed on the host.
use super::*;
use crate::{Package, WindowTheme, dex::DisplayOp};
use Value::{Int, Resources, This};

const APK: &[u8] = include_bytes!("../../../tests/shade/Shade.apk");
const MENU: u32 = 0x7f05_0000;
const DAY: i32 = 0x7f07_0000;
const NIGHT: i32 = DAY + 1;
const EDGE: i32 = 0x7f02_0000;
const HEAD: i32 = EDGE + 1;

#[test]
fn shade_inflates_independent_localized_menus_from_a_signed_package() {
    for (language, expected) in [("en", ["Light", "Dark"]), ("ja-JP", ["ライト", "ダーク"])] {
        let app = Package::inspect(APK.to_vec())
            .unwrap()
            .with_language(language);
        app.installable().unwrap();
        assert!(app.options_menu(MENU + 1).is_err());
        let mut menu = app.options_menu(MENU).unwrap();
        assert_eq!(
            menu.visible_items()
                .map(|item| item.title())
                .collect::<Vec<_>>(),
            expected
        );
        let day = menu.find_item(0x7f03_0000).unwrap();
        assert!(day.show_if_room() && day.icon_id().is_none());
        day.set_visible(false);
        assert_eq!(menu.visible_items().count(), 1);
        let night = menu.visible_items().next().unwrap();
        assert_eq!(night.title(), expected[1]);
        assert_eq!(night.id(), 0x7f03_0002);
        assert!(!night.show_if_room());
        assert_eq!(app.options_menu(MENU).unwrap().visible_items().count(), 2);
    }
}

#[test]
fn shade_applies_themes_and_measures_real_resources_at_display_density() {
    for (theme, expected) in [(DAY, WindowTheme::White), (NIGHT, WindowTheme::Black)] {
        let pkg = Package::inspect(APK.to_vec()).unwrap();
        pkg.installable().unwrap();
        let mut p = pkg.program.unwrap();
        let mut s =
            State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None)
                .unwrap();
        let mut b = Budget::new(&s).unwrap();
        s.framework(&p, Call::BaseInit, &[This], &mut 0).unwrap();
        s.attached = true;
        s.framework(&p, Call::SetTheme, &[This, Int(theme)], &mut 0)
            .unwrap();
        assert_eq!(s.theme, Some(expected));
        s.framework(&p, Call::BaseCreate, &[This, Int(0)], &mut 0)
            .unwrap();
        s.framework(&p, Call::Inflate, &[This, Int(0x7f04_0000)], &mut 0)
            .unwrap();
        assert_eq!(s.objects[s.content.unwrap()].padding, [16, 32, 16, 16]);
        assert_eq!(s.visible(&p).unwrap().0.len(), 4);
        assert!(
            s.display_call(&p, DisplayOp::PixelSize, &[Resources, Int(EDGE)], &mut b)
                .is_err()
        );
        // 16dp = 20.8px, 32dp = 41.6px. Size rounds, offset truncates.
        p.viewport = Viewport::from_window(360., 680., 1.3, false);
        for (op, id, expected) in [
            (DisplayOp::Dimension, EDGE, 20.8f32.to_bits() as i32),
            (DisplayOp::PixelSize, EDGE, 21),
            (DisplayOp::PixelOffset, EDGE, 20),
            (DisplayOp::PixelOffset, HEAD, 41),
        ] {
            assert_eq!(
                s.display_call(&p, op, &[Resources, Int(id)], &mut b),
                Ok(Int(expected))
            );
            for bad in [
                [This, Int(id)],
                [Resources, Int(DAY)],
                [Resources, Int(0x0105_0000)],
                [Resources, Resources],
            ] {
                assert!(s.display_call(&p, op, &bad, &mut b).is_err());
            }
        }
    }
}

use super::*;

#[test]
fn attached_headers_preserve_toolbars_and_support_old_styles() {
    let stock = ShellDesign::bundled();
    assert_eq!(stock.header(true, false, false), (true, 0.));
    assert_eq!(stock.header(true, false, true), (true, 44.));
    assert_eq!(stock.header(true, true, true), (false, 46.));
    assert_eq!(stock.header(false, false, true), (false, 46.));
    assert_eq!(stock.panel_surface, PanelSurface::Base);
    let css = STYLE.replace("var(--surface-base)", "var(--surface-raised)");
    let raised = ShellDesign::parse(LAYOUT, &css).unwrap();
    assert_eq!(raised.panel_surface, PanelSurface::Raised);
    for invalid in [
        STYLE.replace("44px", "35px"),
        STYLE.replace("44px", "65px"),
        STYLE.replace("var(--surface-base)", "url(example)"),
        STYLE.replace("display: none", "display: unknown"),
    ] {
        assert!(ShellDesign::parse(LAYOUT, &invalid).is_none());
    }
    let old = STYLE.lines().filter(|line| !line.contains(":fullscreen")).collect::<String>();
    let legacy = ShellDesign::parse(LAYOUT, &old).unwrap();
    assert_eq!(legacy.header(true, false, true), (false, legacy.title_height));
}

#[test]
fn popup_fill_and_geometry_are_validated_without_breaking_old_designs() {
    let css = STYLE.replace("opacity: 96%", "opacity: 100%");
    let surface = ShellDesign::parse(LAYOUT, &css).unwrap().popup_surface;
    assert_eq!((surface.radius, surface.opacity), (14., 1.));
    for value in ["0%", "91%", "101%", "-1%", "0.5"] {
        assert!(ShellDesign::parse(LAYOUT, &css.replace("opacity: 100%", &format!("opacity: {value}"))).is_none());
    }
    let old = STYLE.lines().filter(|line| !line.starts_with("#popup")).collect::<String>();
    assert_eq!(ShellDesign::parse(LAYOUT, &old).unwrap().popup_surface, crate::ui::PopupSurface::default());
}

#[test]
fn menus_are_localized_customizable_and_do_not_turn_markup_into_commands() {
    let stock = ShellDesign::bundled();
    assert_eq!(stock.menus.len(), 5);
    assert_eq!(stock.menus[0].title(Language::English), "File");
    let custom = LAYOUT.replace("data-en=\"File\"", "data-en=\"Project\"");
    let next = ShellDesign::parse(&custom, &STYLE.replace("264px", "315px")).unwrap();
    assert_eq!(next.menus[0].title(Language::English), "Project");
    assert_eq!(next.menu_width, 315.);
    for bad in [
        LAYOUT.replace("action=\"new-window\"", "action=\"run\""),
        LAYOUT.replace("action=\"new-window\"", "action=\"save\""),
        LAYOUT.replace("menu id=\"view\"", "menu id=\"file\""),
        LAYOUT.replace("data-ru=\"Вид\"", "data-ru=\"<script>\""),
        LAYOUT.replace("</menu>", ""),
    ] {
        assert!(ShellDesign::parse(&bad, STYLE).is_none());
    }
    let (banner, rest) = LAYOUT.split_once("<header").unwrap();
    let (_, tail) = rest.split_once("</header>").unwrap();
    let legacy = format!("{banner}<header id=\"panel\"></header>{tail}");
    let old = ShellDesign::parse(&legacy, STYLE).unwrap();
    assert_eq!(old.menus.len(), stock.menus.len());
    assert!(ShellDesign::parse(LAYOUT, &STYLE.replace("264px", "721px")).is_none());
}

#[test]
fn stock_resources_match_registered_actions_and_window_sizes() {
    let d = ShellDesign::bundled();
    assert_eq!(d.shortcuts.len(), 13);
    assert_eq!(d.shortcuts[12].action.arg, Some("telegram"));
    assert!(d.shortcuts[12].matches("telegram"));
    assert_eq!(d.shortcuts[11].action.arg, Some("office"));
    assert!(d.shortcuts[11].matches("office"));
    assert_eq!(d.shortcuts[10].action.arg, Some("paint"));
    assert_eq!(d.shortcuts[8].action.kind, AppKind::Browser);
    assert_eq!(d.shortcuts[7].action.kind, AppKind::Photos);
    assert_eq!(d.shortcuts[7].action.arg, Some("camera"));
    let keys: Vec<_> = d.shortcuts.iter().map(|s| s.action.name).collect();
    assert!(keys.contains(&"camera"));
    assert_eq!(d.shortcuts.iter().filter(|e| e.matches("camera")).count(), 1);
    for retired in ["contacts", "network", "display", "appearance", "security"] {
        assert!(!keys.contains(&retired), "stock launcher still exposes {retired}");
    }
    let legacy = LAYOUT.replace("data-action=\"camera\"", "data-action=\"video\"");
    assert_eq!(ShellDesign::parse(&legacy, STYLE).unwrap().shortcuts[7].action.kind, AppKind::Video);
    // The optional SDK workspace has its own, smaller launcher.
    assert_eq!(d.pins, [AppKind::About,AppKind::Files,AppKind::Terminal,
        AppKind::Editor,AppKind::Browser,AppKind::Settings]);
    assert_eq!(d.panel_height, super::super::TOPBAR_H);
    assert_eq!(d.title_height, super::super::WINDOW_BAR_H);
    assert_eq!(d.window_radius, 18.);
    assert!(d.dock && d.panel && d.icons);
    assert_eq!(d.shortcuts[5].action.kind, AppKind::Calculator);
    assert_eq!(d.shortcuts[6].localized(Language::English), "Media");
    assert!(d.shortcuts[6].matches("фото"));
    assert!(d.shortcuts[6].matches("photos"));
    for alias in ["фото","видео","аудио","photos","images","audio","video"] {
        assert_eq!(d.shortcuts.iter().filter(|e|e.matches(alias)).count(),1, "alias {alias}");
    }
}

#[test]
fn opening_is_visible_immediately_and_three_window_actions_are_independent() {
    let stock = ShellDesign::bundled();
    assert_eq!((stock.window_initial, stock.window_close, stock.window_minimize), (0.84, 0.135, 0.225));
    let old = STYLE.lines().filter(|s| !["#window:opening", "#window:closing", "#window:minimized"]
        .iter().any(|name| s.starts_with(name))).collect::<String>()
        .replace("animation-duration: 155ms", "animation-duration: 308ms");
    let legacy = ShellDesign::parse(LAYOUT, &old).unwrap();
    assert_eq!((legacy.window_initial, legacy.window_minimize, legacy.window_close), (0., 0.308, 0.22));
    let custom = format!("{old}\n#window:opening {{ opacity: 100%; }}
        #window:minimized {{ transition-duration: 31ms; }}
        #window:closing {{ transition-duration: 0ms; }}");
    let next = ShellDesign::parse(LAYOUT, &custom).unwrap();
    assert_eq!((next.window_initial, next.window_minimize, next.window_close), (1., 0.031, 0.));
    assert_eq!((next.window_open, next.window_transition), (0.308, 0.22));
    for bad in ["101%", "24", "-10%", "nan%", "0.9"] {
        assert!(ShellDesign::parse(LAYOUT, &custom.replace("opacity: 100%", &format!("opacity: {bad}"))).is_none());
    }
    assert!(ShellDesign::parse(LAYOUT, &custom.replace("31ms", "1001ms")).is_none());
    assert!(ShellDesign::parse(LAYOUT, &custom.replace("#window:closing", "#window:minimized")).is_none());
}

#[test]
fn shell_motion_customizes_controls_and_accepts_old_sheets() {
    let d = ShellDesign::bundled();
    assert_eq!((d.window_open, d.window_transition), (0.155, 0.22));
    assert_eq!(d.panel_duration, 0.135);
    let no_motion = STYLE.replace("135ms", "0ms");
    assert_eq!(ShellDesign::parse(LAYOUT, &no_motion).unwrap().panel_duration, 0.);
    assert_eq!((d.indicator, d.active_indicator), (4., 14.));
    assert_eq!((d.controls.padding, d.controls.pressed), (2., 4.));
    let instant = STYLE.replace("animation-duration: 155ms", "animation-duration: 0ms");
    assert_eq!(ShellDesign::parse(LAYOUT, &instant).unwrap().window_open, 0.);
    for invalid in [
        STYLE.replace("animation-duration: 155ms", "animation-duration: 1001ms"),
        STYLE.replace("135ms", "1001ms"),
        format!("{STYLE}\n#panel button {{ transition-duration: 40ms; }}"),
        STYLE.replace("165ms", "1s"),
        STYLE.replace("padding: 4px", "padding: 1px"),
        STYLE.replace("width: 14px", "width: 3px"),
        STYLE.replace("margin-bottom: 7px", "margin-bottom: 17px"),
        format!("{STYLE}\n#dock button {{ transition-duration: 1ms; }}"),
    ] {
        assert!(ShellDesign::parse(LAYOUT, &invalid).is_none());
    }
    let legacy = STYLE.lines().filter(|line| !line.contains(".indicator")
            && !line.contains("button:hover") && !line.contains("header button") && !line.contains("#panel button"))
        .collect::<String>()
        .replace(" transition-duration: 165ms;", "")
        .replace(" animation-duration: 155ms; transition-duration: 220ms;", "");
    let d = ShellDesign::parse(LAYOUT, &legacy).unwrap();
    assert_eq!((d.window_open, d.window_transition), (0.42, 0.24));
    assert_eq!(d.panel_duration, 0.140);
    assert_eq!((d.indicator, d.active_indicator), (4., 4.));
    assert_eq!((d.controls.padding, d.controls.pressed), (1., 1.));
}

#[test]
fn window_grain_is_an_optional_bounded_css_percentage() {
    assert_eq!(ShellDesign::bundled().window_grain, 0.);
    let legacy = STYLE.lines().filter(|line| !line.starts_with("#window .grain")).collect::<String>();
    assert_eq!(ShellDesign::parse(LAYOUT, &legacy).unwrap().window_grain, 1.);
    let custom = STYLE.replace("opacity: 0%", "opacity: 35%");
    assert_eq!(ShellDesign::parse(LAYOUT, &custom).unwrap().window_grain, 0.35);
    for invalid in ["1", "101%", "-10%", "20px", "80.5%", ""] {
        assert!(ShellDesign::parse(LAYOUT, &custom.replace("35%", invalid)).is_none());
    }
}

#[test]
fn drag_rule_is_optional_and_validated_for_live_overrides() {
    let css = STYLE.replace("max-width: 350px", "max-width: 284px");
    assert_eq!(ShellDesign::parse(LAYOUT, &css).unwrap().drag_width, 284.);
    assert!(ShellDesign::parse(LAYOUT, &css.replace("284px", "20px")).is_none());
    let old = STYLE.lines().filter(|line| !line.starts_with("#drag")).collect::<String>();
    assert_eq!(ShellDesign::parse(LAYOUT, &old).unwrap().drag_width, 350.);
    assert!(!ShellDesign::parse(LAYOUT, &old).unwrap().drag_preview);
    let design = ShellDesign::bundled();
    assert!(design.drag_preview && design.drag_stack);
    assert_eq!((design.drag_height, design.drag_image), (64., 44.));
    for (from, to) in [
        ("width: 44px", "width: 197px"),
        ("gap: 3px", "gap: 7px"),
        ("140ms", "1001ms"),
    ] {
        assert!(ShellDesign::parse(LAYOUT, &STYLE.replace(from, to)).is_none());
    }
}

#[test]
fn desktop_labels_keep_contrast_on_light_and_dark_wallpapers() {
    let stock = ShellDesign::bundled();
    assert_eq!(stock.label_ink, Color::WHITE);
    assert!(stock.label_background.a > 0.65 && stock.label_background.b < 0.15);
    let css = STYLE.replace("#ffffffff", "#112233ff");
    assert_eq!(
        ShellDesign::parse(LAYOUT, &css).unwrap().label_ink,
        Color::hex(0x112233ff)
    );
    for invalid in ["#ffffff", "112233ff", "#1234567g", "#+1122334"] {
        assert!(ShellDesign::parse(LAYOUT, &STYLE.replace("#ffffffff", invalid)).is_none());
    }
}

#[test]
fn unknown_actions_markup_and_invalid_rules_reject_the_candidate() {
    for bad in [
        LAYOUT.replace("version=\"1\"", "version=\"2\""),
        LAYOUT.replace("action=\"files\"", "action=\"run bad\""),
        LAYOUT.replace("action=\"photos\"", "action=\"editor\""),
        LAYOUT.replace("action=\"photos\"", "action=\"native\""),
        LAYOUT.replace("Orbita</button>", "<script></button>"),
        LAYOUT.replace("</nav>", ""),
        "x".repeat(8193),
    ] {
        assert!(ShellDesign::parse(&bad, STYLE).is_none());
    }
    for bad in [
        STYLE.replace("40px", "-40px"),
        STYLE.replace("44px", "1024px"),
        STYLE.replace("46px", "auto"),
        STYLE.replace("flex", "unknown"),
        STYLE.replace("gap:", "oops:"),
        format!("{STYLE}\n#panel {{ height: 40px; }}"),
        format!("{STYLE}\n#foo {{ display: flex; }}"),
        "x".repeat(8193),
    ] {
        assert!(ShellDesign::parse(LAYOUT, &bad).is_none());
    }
}

#[cfg(feature = "system")]
mod desktop {
    use super::*;
    use crate::{
        FrameInput, Key, KeyEvent, Modifiers, Vec2, input::MouseButtons, system::DemoSystem,
    };

    fn frame(d: &mut Desktop, time: f64, mouse: (f32, f32), buttons: u8, key: Option<Key>) {
        d.frame(&FrameInput {
            width: 800,
            height: 600,
            scale: 1.,
            time,
            mouse: Some(Vec2::new(mouse.0, mouse.1)),
            buttons: MouseButtons(buttons),
            keys: key
                .into_iter()
                .map(|key| KeyEvent {
                    key,
                    down: true,
                    mods: Modifiers::default(),
                })
                .collect(),
            ..Default::default()
        });
    }

    #[test]
    fn live_swap_preserves_window_and_search_and_rolls_back_both_files_on_error() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let editor = d.open(AppKind::Editor, None);
        d.toggle_launcher();
        d.launcher.search.text = "ред".into();
        let html = LAYOUT.replace(">Редактор</button>", ">Текст</button>");
        let css = STYLE.replace("40px", "50px");
        assert!(d.replace_shell_design(&html, &css));
        assert!(!d.replace_shell_design(LAYOUT, "invalid"));
        assert!(!d.replace_shell_design("invalid", STYLE));
        assert_eq!(d.design.panel_height, 50.);
        assert_eq!(d.design.shortcuts[4].localized(Language::Russian), "Текст");
        assert_eq!(d.focused, Some(editor));
        assert_eq!(d.launcher.search.text, "ред");
        assert!(d.replace_shell_design(LAYOUT, STYLE));
        assert_eq!(d.design.panel_height, 40.);
    }

    #[test]
    fn dock_design_updates_defaults_but_not_saved_pins() {
        let html = LAYOUT.replace("<button data-action=\"files\"></button>", "");
        let mut d = Desktop::new(DemoSystem::boxed());
        assert!(d.replace_shell_design(&html, STYLE));
        assert!(!d.dock.pins().contains(&AppKind::Files));
        let mut port = DemoSystem::boxed();
        port.write_file(
            "/home/user/.orbita-dock",
            b"orbita-dock-v1\nfiles\ncalculator\n",
        )
        .unwrap();
        let mut d = Desktop::new(port);
        assert!(d.replace_shell_design(&html, STYLE));
        assert_eq!(
            d.dock.pins(),
            &[AppKind::About, AppKind::Files, AppKind::Calculator]
        );
    }

    #[test]
    fn restore_in_top_panel_works_in_both_themes_and_after_opening_the_launcher() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.settings.look.animations = false;
        let editor = d.open(AppKind::Editor, None);
        for (n, mode) in [crate::tokens::ThemeMode::Dark, crate::tokens::ThemeMode::Light].into_iter().enumerate() {
            d.settings.mode = mode;
            let t = (n * 10 + 1) as f64;
            let restore = (727., 20.);
            frame(&mut d, t, restore, 0, Some(Key::F(11)));
            assert_eq!(d.focused, Some(editor));
            assert!(d.windows[0].maximized);
            frame(&mut d, t + 1., restore, 0, Some(Key::Super));
            assert!(d.launcher.open);
            frame(&mut d, t + 2., restore, 0, Some(Key::Super));
            assert!(!d.launcher.open);
            frame(&mut d, t + 3., restore, 0, None);
            frame(&mut d, t + 4., restore, MouseButtons::LEFT, None);
            frame(&mut d, t + 5., restore, 0, None);
            assert!(!d.windows[0].maximized);
        }
    }

    #[test]
    fn hidden_panel_keeps_maximized_window_controls_reachable() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.settings.look.animations = false;
        let editor = d.open(AppKind::Editor, None);
        d.toggle_maximize(editor);
        assert!(d.replace_shell_design(LAYOUT, &STYLE.replace("display: flex", "display: none")));
        assert!(!d.design.icons && !d.design.dock && !d.design.panel);
        let restore = (736., 22.);
        frame(&mut d, 1., restore, 0, None);
        assert_eq!(d.work_area(), d.ui.screen());
        frame(&mut d, 2., restore, MouseButtons::LEFT, None);
        frame(&mut d, 3., restore, 0, None);
        assert!(!d.windows[0].maximized);
        frame(&mut d, 4., restore, 0, Some(Key::Super));
        assert!(d.launcher.open);
    }

    #[test]
    fn keyboard_launch_uses_resource_order_and_paging_on_narrow_panels() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.settings.look.animations = false;
        let terminal = LAYOUT
            .lines()
            .find(|l| l.contains("data-action=\"terminal\" data-en"))
            .unwrap();
        let html = LAYOUT.replace(terminal, "").replace(
            "<nav id=\"launcher\">",
            &format!("<nav id=\"launcher\">\n{terminal}"),
        );
        let css = STYLE.replace("814px", "360px");
        assert!(d.replace_shell_design(&html, &css));
        d.toggle_launcher();
        frame(&mut d, 1., (0., 0.), 0, None);
        frame(&mut d, 2., (0., 0.), 0, Some(Key::PageDown));
        assert!(d.launcher_scroll > 0.);
        frame(&mut d, 3., (0., 0.), 0, Some(Key::PageUp));
        assert_eq!(d.launcher_scroll, 0.);
        frame(&mut d, 4., (0., 0.), 0, Some(Key::Enter));
        assert!(!d.launcher.open);
        assert_eq!(d.windows.last().unwrap().kind(), AppKind::Terminal);
    }
}

#[test]
fn custom_application_symbol_keeps_its_registered_action() {
    let html = LAYOUT.replace(r#"data-en="Browser""#, r#"data-en="Browser" icon="i-folder""#);
    let design = ShellDesign::parse(&html, STYLE).unwrap();
    assert_eq!(design.glyph(AppKind::Browser), Icon::IFolder);
    assert_eq!(design.shortcuts[8].action.kind, AppKind::Browser);
    assert_eq!(design.shortcuts[8].localized(Language::English), "Browser");
    assert_ne!(ShellDesign::bundled().glyph(AppKind::Browser), Icon::IFolder);
    for invalid in ["unknown", "../file", "i-folder\" onclick=\"foo", ""] {
        assert!(ShellDesign::parse(&html.replace("i-folder", invalid), STYLE).is_none());
    }
    for (source, invalid) in [
        ("padding: 22%", "padding: 88%"),
        ("var(--accent-text)", "url(bad)"),
        ("border-radius: 50%", "border-radius: 51%"),
    ] {
        assert!(ShellDesign::parse(LAYOUT, &STYLE.replace(source, invalid)).is_none());
    }
}

#[test]
fn settings_replaces_retired_tools_in_the_dock_and_in_sessions() {
    let old = LAYOUT.replace(r#"data-action="browser"></button>"#, r#"data-action="monitor"></button>"#);
    let design = ShellDesign::parse(&old, STYLE).unwrap();
    assert!(!design.pins.contains(&AppKind::Monitor));
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.restore_session("win=monitor|10|20|540|420|0|0|\nwin=about|9|8|512|456|0|1|\n");
    assert_eq!(d.windows.len(), 2);
    for (w, key) in d.windows.iter().zip(["display", "about"]) {
        assert_eq!(w.app.kind(), AppKind::Settings);
        assert_eq!(w.app.session_arg().as_deref(), Some(key));
    }
    assert!(d.windows[1].minimized);
}

#[test]
fn desktop_commands_change_only_checked_volume_and_icon_values() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    Desktop::shell_command(&mut d.settings, "icons mono").unwrap();
    Desktop::shell_command(&mut d.settings, "volume 23").unwrap();
    assert_eq!(d.settings.icon_style.key(), "mono");
    assert_eq!(d.settings.volume, 0.23);
    for command in ["icons color extra", "icons custom", "volume 99 more", "volume 101", "volume -1", "volume", "icons"] {
        Desktop::shell_command(&mut d.settings, command).unwrap();
        assert_eq!(d.settings.volume, 0.23);
        assert_eq!(d.settings.icon_style.key(), "mono");
    }
    let mut restored = Desktop::new(crate::system::DemoSystem::boxed());
    restored.restore_session(&d.save_session());
    restored.restore_session("icons=unknown\n");
    assert_eq!(restored.settings.icon_style.key(), "mono");
}

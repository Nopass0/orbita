use super::*;
use crate::{FrameInput, MouseButtons, Vec2, shell::Settings, system::NullSystem, tokens::ThemeMode, ui::Ui};
use alloc::{string::String, vec::Vec};

struct Harness {
    app: SettingsApp,
    settings: Settings,
    ui: Ui,
    requests: Vec<crate::apps::Request>,
}

impl Harness {
    fn new(section: &str) -> Self {
        let mut ui = Ui::new();
        ui.look.animations = false;
        Self {
            app: SettingsApp::new(Some(section)),
            settings: Settings::default(),
            ui,
            requests: Vec::new(),
        }
    }

    fn draw(&mut self, input: FrameInput) {
        self.ui.begin(&FrameInput {
            width: 900,
            height: 560,
            scale: 1.,
            ..input
        });
        let rect = self.ui.screen();
        self.app.ui(
            &mut AppCx {
                ui: &mut self.ui,
                sys: &mut NullSystem,
                settings: &mut self.settings,
                stats: &Default::default(),
                requests: &mut self.requests,
                focused: true,
                wid: 99,
            },
            rect,
        );
        self.ui.end();
    }

    fn click(&mut self, x: f32, y: f32) {
        for buttons in [0, MouseButtons::LEFT, 0] {
            self.draw(FrameInput {
                mouse: Some(Vec2::new(x, y)),
                buttons: MouseButtons(buttons),
                ..Default::default()
            });
        }
    }
}

#[test]
fn process_approves_only_the_clicked_setting_and_does_not_restore_a_stale_snapshot() {
    let mut d = Harness::new("appearance");
    let Some(crate::apps::App::Preferences(app)) = crate::apps::App::remote(
        "preferences", Some("appearance"), &mut NullSystem) else { panic!() };
    d.app = app;
    let exchange = |d: &mut Harness, expected: &str, reply: &str| {
        let endpoint = d.app.remote.as_mut().unwrap();
        assert_eq!(endpoint.take().unwrap(), expected.as_bytes());
        endpoint.reply(reply.as_bytes().to_vec());
        d.draw(Default::default());
    };
    exchange(&mut d, "page\nappearance", "show\nappearance\nwallpapers theme");
    d.click(800., 478.);
    assert_eq!(d.settings.mode, ThemeMode::Dark);
    d.settings.wifi = false;
    exchange(&mut d, "change\nmode 1", "apply\nwifi 1");
    assert_eq!(d.settings.mode, ThemeMode::Light);
    assert!(!d.settings.wifi);
    d.click(108., 336.);
    assert_eq!(d.app.section, Section::Appearance);
    exchange(&mut d, "page\nlanguage", "show\nlanguage\nlocale shortcut");
    assert_eq!(d.app.section, Section::Language);
}

#[test]
fn process_rejects_foreign_controls_and_does_not_poll_the_network_on_redraw() {
    let mut d = Harness::new("appearance");
    let Some(crate::apps::App::Preferences(app)) = crate::apps::App::remote(
        "preferences", Some("appearance"), &mut NullSystem) else { panic!() };
    d.app = app;
    let reply = |d: &mut Harness, answer: &str| {
        let e = d.app.remote.as_mut().unwrap();
        e.take().unwrap();
        e.reply(answer.as_bytes().to_vec());
        d.draw(Default::default());
    };
    reply(&mut d, "show\nappearance\nwallpapers theme");
    d.click(108., 145.);
    reply(&mut d, "show\nnetwork\nwifi language");
    assert_eq!(d.app.section, Section::Appearance);
    d.click(108., 145.);
    reply(&mut d, "show\nnetwork\nwifi wired\ne1000");
    assert_eq!(d.app.section, Section::Network);
    assert_eq!(d.app.state.network.as_deref(), Some("e1000"));
    for _ in 0..30 { d.draw(Default::default()); }
    assert!(d.app.remote.as_ref().unwrap().idle());
}

#[test]
fn settings_sections_mount_in_both_languages_and_keep_control_bindings() {
    let mut d = Harness::new("unknown");
    assert_eq!(d.app.section, Section::Appearance);
    for section in Section::ALL {
        d.app = SettingsApp::new(Some(section.key()));
        for language in [Language::English, Language::Russian] {
            d.settings.language = language;
            d.draw(Default::default());
            assert_eq!(d.app.section_key(), section.key());
            assert!(!d.ui.p.frame().instances.is_empty());
        }
    }
    let (html, css) = d.app.panel.original_design();
    let (html, css) = (String::from(html), String::from(css));
    assert!(
        !d.app
            .panel
            .replace_design(&html.replace("id=\"theme\"", "id=\"unknown\""), &css)
    );
    assert!(!d.app.panel.replace_design(&html.replace("</column>", ""), &css));
    assert!(!d.app.panel.replace_design(&html, "#wallpaper { height: 721px; }"));
    assert!(d.app.panel.replace_design(&html, &css));
}

#[test]
fn layout_moves_real_settings_widgets_without_losing_search_or_the_active_section() {
    let mut d = Harness::new("appearance");
    d.click(800., 478.);
    assert_eq!(d.settings.mode, ThemeMode::Light);
    let (html, css) = d.app.panel.original_design();
    let (html, css) = (
        String::from(html),
        alloc::format!("{css}\n#wallpapers {{ display: none; }}"),
    );
    assert!(d.app.panel.replace_design(&html, &css));
    d.click(680., 92.);
    assert_eq!(d.settings.mode, ThemeMode::Dark);
    d.click(108., 336.);
    assert_eq!(d.app.section, Section::Language);
    d.click(800., 92.);
    assert_eq!(d.settings.language, Language::English);
    d.click(110., 28.);
    d.draw(FrameInput {
        text: "net".into(),
        ..Default::default()
    });
    assert_eq!(d.app.search.text, "net");
    assert!(d.app.panel.replace_design(&html, &css));
    assert_eq!(d.app.section, Section::Language);
    d.click(105., 70.);
    assert_eq!(d.app.section, Section::Network);
    d.click(832., 92.);
    assert!(!d.settings.wifi);
}

#[test]
fn notification_test_delivers_four_real_requests_and_preserves_dnd() {
    let mut d = Harness::new("notifications");
    d.click(832., 92.);
    assert!(d.settings.dnd);
    d.click(792., 164.);
    assert_eq!(d.requests.len(), 4);
    assert!(
        d.requests
            .iter()
            .all(|r| matches!(r, crate::apps::Request::Notify(_)))
    );
}

#[test]
fn preferences_use_real_profile_and_refresh_without_a_simulated_wifi_connection() {
    let mut d = Harness::new("account");
    d.click(792., 234.);
    assert_eq!(d.requests, [crate::apps::Request::Open(
        crate::apps::AppKind::Files, Some(String::from("/home/user")),
    )]);
    let mut d = Harness::new("network");
    assert_eq!(d.app.state.network, None);
    d.click(792., 330.);
    assert!(d.app.state.network.is_some());
    assert!(!d.settings.wifi);
    let mut d = Harness::new("security");
    d.click(832., 99.);
    assert!(d.settings.redact);
    assert!(d.settings.camera_allowed() && d.settings.microphone_allowed());
    d.click(832., 178.);
    assert!(!d.settings.camera_allowed() && d.settings.microphone_allowed());
    d.click(832., 250.);
    assert!(!d.settings.camera_allowed() && !d.settings.microphone_allowed());
    d.click(832., 178.);
    assert!(d.settings.camera_allowed() && !d.settings.microphone_allowed());
    assert!(!d.settings.dnd);
}

#[test]
fn process_slider_and_icon_changes_apply_to_only_the_original_click() {
    let mut d = Harness::new("appearance");
    let Some(crate::apps::App::Preferences(app)) = crate::apps::App::remote(
        "preferences", Some("appearance"), &mut NullSystem) else { panic!() };
    d.app = app;
    let e = d.app.remote.as_mut().unwrap();
    assert_eq!(e.take().unwrap(), b"page\nappearance");
    e.reply(b"show\nappearance\nicons pointer-size volume".to_vec());
    d.draw(Default::default());
    d.click(804., 104.);
    assert_eq!(d.settings.icon_style.key(), "color");
    let e = d.app.remote.as_mut().unwrap();
    assert_eq!(e.take().unwrap(), b"change\nicon_style 2");
    e.reply(b"apply".to_vec());
    d.draw(Default::default());
    assert_eq!(d.settings.icon_style.key(), "mono");
    for (y, key) in [(193., "cursor_size"), (283., "volume")] {
        let before = d.settings;
        d.click(812., y);
        assert_eq!(d.settings, before);
        let endpoint = d.app.remote.as_mut().unwrap();
        let request = String::from_utf8(endpoint.take().unwrap()).unwrap();
        assert!(request.starts_with(&alloc::format!("change\n{key} ")), "{request}");
        endpoint.reply(b"apply\nmode 1".to_vec());
        d.draw(Default::default());
        assert_eq!(d.settings.mode, ThemeMode::Dark);
        assert_ne!(d.settings, before);
    }
    assert!(d.settings.cursor_size > 28. && d.settings.cursor_size <= 64.);
    assert!(d.settings.volume > 0.62 && d.settings.volume <= 1.);
}

#[test]
fn time_slider_moves_in_quarter_hours_and_is_included_in_saved_preferences() {
    let mut d = Harness::new("language");
    d.click(804., 176.);
    assert!(d.settings.utc_offset > 0 && d.settings.utc_offset <= 840);
    assert_eq!(d.settings.utc_offset % 15, 0);
    assert_eq!(Settings::from_portable(&d.settings.portable_bytes()), Some(d.settings));
}

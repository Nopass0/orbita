//! Controls produce a draft. Only a response for the specific original
//! gesture can change system settings. Unrelated settings remain untouched.
use super::{AppCx, Language, Section, SettingsApp, State};
use crate::{
    apps::workspace::Endpoint, input::layout_shortcut::LayoutShortcut,
    shell::{Settings, Wallpaper}, tokens::{AccentChoice, ThemeMode},
};
use alloc::format;
use orbita_sdk::view::workspace::split;

const SHORTCUTS: [LayoutShortcut; 3] = [
    LayoutShortcut::LeftAltShift, LayoutShortcut::CtrlShiftSpace, LayoutShortcut::Disabled,
];

pub(super) fn send_changes(
    remote: &mut Endpoint, before: Settings, settings: &mut Settings,
) {
    let after = core::mem::replace(settings, before);
    let mut change = |key: &str, value: u32| {
        remote.latest(&format!("change\n{key} "), format!("change\n{key} {value}"));
    };
    if before != after {
        macro_rules! changed {
            ($field:ident, $value:expr) => {
                if before.$field != after.$field { change(stringify!($field), $value); }
            };
        }
        changed!(mode, u32::from(after.mode == ThemeMode::Light));
        changed!(accent, after.accent.index() as u32);
        changed!(wallpaper, after.wallpaper.index() as u32);
        changed!(language, u32::from(after.language == Language::English));
        changed!(layout_shortcut, SHORTCUTS.iter().position(|s| *s == after.layout_shortcut).unwrap_or(0) as u32);
        changed!(bottom, after.bottom as u32);
        changed!(list_launcher, after.list_launcher as u32);
        changed!(sounds, after.sounds as u32);
        changed!(dnd, after.dnd as u32);
        changed!(show_fps, after.show_fps as u32);
        changed!(vsync, after.vsync as u32);
        changed!(redact, after.redact as u32);
        if before.camera_allowed() != after.camera_allowed() {
            change("camera_requests", after.camera_allowed() as u32);
        }
        if before.microphone_allowed() != after.microphone_allowed() {
            change("microphone_requests", after.microphone_allowed() as u32);
        }
        changed!(volume, after.volume.to_bits());
        changed!(cursor_size, after.cursor_size as u32);
        changed!(utc_offset, (i32::from(after.utc_offset) + 720) as u32);
        changed!(icon_style, after.icon_style as u32);
        if before.look.blur != after.look.blur { change("blur", after.look.blur.to_bits()); }
        if before.look.noise != after.look.noise { change("noise", after.look.noise as u32); }
        if before.look.animations != after.look.animations { change("animations", after.look.animations as u32); }
        if before.look.accent_cursor != after.look.accent_cursor { change("accent_cursor", after.look.accent_cursor as u32); }
    }
}

impl SettingsApp {
    pub(super) fn apply_reply(&mut self, cx: &mut AppCx, request: &str, reply: &str) {
        let (op, body) = split(request);
        let (kind, data) = split(reply);
        match (op, kind) {
            ("page" | "find", "show") => {
                let (key, fields) = split(data);
                if (op == "page" && body != key)
                    || (op == "find" && split(body) != (cx.settings.language.key(), &self.search.text)) {
                    return;
                }
                let Some(section) = Section::ALL.into_iter().find(|s| s.key() == key) else { return };
                let (names, network) = split(fields);
                if network.len() > 512 || network.chars().any(char::is_control)
                    || (!network.is_empty() && section != Section::Network) { return; }
                let mut mask = 0u64;
                for name in names.split_ascii_whitespace() {
                    let Some((_, super::Action::Field(page, control))) =
                        super::BINDINGS.iter().find(|(binding, _)| *binding == name) else { return };
                    if *page != section { return; }
                    mask |= 1 << *control as u32;
                }
                if mask == 0 { return; }
                self.fields = mask;
                self.state.network = if section == Section::Network && cx.sys.ethernet_up().is_some() {
                    // Remote processes can receive the launch snapshot. Take
                    // one current reading on entry or an explicit refresh.
                    Some(cx.sys.network())
                } else {
                    (!network.is_empty()).then(|| network.into())
                };
                self.section = section;
                self.scroll = 0.;
            }
            ("query", "mask") if split(body) == (cx.settings.language.key(), &self.search.text) => {
                self.visible = data.parse().unwrap_or(u8::MAX);
            }
            ("change", "apply") => {
                let Some((key, text)) = body.split_once(' ') else { return };
                let Ok(value) = text.parse::<u32>() else { return };
                let yes = value == 1;
                let s = &mut cx.settings;
                match key {
                    "mode" => s.mode = if yes { ThemeMode::Light } else { ThemeMode::Dark },
                    "language" => s.language = if yes { Language::English } else { Language::Russian },
                    "accent" => s.accent = AccentChoice::from_index(value as usize),
                    "wallpaper" => s.wallpaper = Wallpaper::from_index(value as usize),
                    "layout_shortcut" => if let Some(v) = SHORTCUTS.get(value as usize) { s.layout_shortcut = *v; },
                    "bottom" => s.bottom = yes,
                    "list_launcher" => s.list_launcher = yes,
                    "sounds" => s.sounds = yes,
                    "show_fps" => s.show_fps = yes,
                    "vsync" => s.vsync = yes,
                    "redact" if value <= 1 => s.redact = yes,
                    "camera_requests" if value <= 1 => s.allow_camera_requests(yes),
                    "microphone_requests" if value <= 1 => s.allow_microphone_requests(yes),
                    "volume" if (0.0..=1.0).contains(&f32::from_bits(value)) => s.volume = f32::from_bits(value),
                    "cursor_size" if (16..=64).contains(&value) => s.cursor_size = value as f32,
                    "utc_offset" if value <= 1560 && value.is_multiple_of(15) => s.utc_offset = value as i16 - 720,
                    "icon_style" => if let Some(style) = crate::shell::IconStyle::from_index(value) { s.icon_style = style; },
                    "dnd" => s.dnd = yes,
                    "blur" if (0.0..=1.5).contains(&f32::from_bits(value)) => s.look.blur = f32::from_bits(value),
                    "noise" => s.look.noise = yes,
                    "animations" => s.look.animations = yes,
                    "accent_cursor" => s.look.accent_cursor = yes,
                    "open_home" if yes && self.section == Section::Account => State::open_home(cx),
                    "notify" if yes && self.section == Section::Notifications => State::notify(cx),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

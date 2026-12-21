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
    profile: (bool, bool, bool), state: &mut State,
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
        changed!(wifi, after.wifi as u32);
        if before.look.blur != after.look.blur { change("blur", after.look.blur.to_bits()); }
        if before.look.noise != after.look.noise { change("noise", after.look.noise as u32); }
        if before.look.animations != after.look.animations { change("animations", after.look.animations as u32); }
        if before.look.accent_cursor != after.look.accent_cursor { change("accent_cursor", after.look.accent_cursor as u32); }
    }
    if state.auto_login != profile.0 { change("auto_login", state.auto_login as u32); }
    if state.sync != profile.1 { change("sync", state.sync as u32); }
    if state.remote != profile.2 { change("remote", state.remote as u32); }
    (state.auto_login, state.sync, state.remote) = profile;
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
                let mut mask = 0u32;
                for name in names.split_ascii_whitespace() {
                    let Some((_, super::Action::Field(page, control))) =
                        super::BINDINGS.iter().find(|(binding, _)| *binding == name) else { return };
                    if *page != section { return; }
                    mask |= 1 << *control as u32;
                }
                if mask == 0 { return; }
                self.fields = mask;
                self.state.network = (!network.is_empty()).then(|| network.into());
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
                    "wifi" => s.wifi = yes,
                    "dnd" => s.dnd = yes,
                    "blur" => s.look.blur = f32::from_bits(value),
                    "noise" => s.look.noise = yes,
                    "animations" => s.look.animations = yes,
                    "accent_cursor" => s.look.accent_cursor = yes,
                    "auto_login" => self.state.auto_login = yes,
                    "sync" => self.state.sync = yes,
                    "remote" => self.state.remote = yes,
                    "notify" => State::notify(cx),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

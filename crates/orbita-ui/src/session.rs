//! Сохранение и восстановление сессии рабочего стола.
//!
//! Используется горячей перезагрузкой эмулятора: перед заменой DLL
//! оболочки состояние (настройки + окна) сериализуется в текст, после
//! загрузки новой версии — восстанавливается. Формат — строки `ключ=значение`,
//! устойчив к добавлению новых полей.

extern crate alloc;

use alloc::format;
use alloc::string::String;

use crate::apps::AppKind;
use crate::geom::Rect;
use crate::shell::{Desktop, Wallpaper, profile};
use crate::tokens::{AccentChoice, ThemeMode};

/// Сериализует сессию.
///
/// ```
/// use orbita_ui::{Desktop, apps::AppKind};
/// let mut d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
/// d.settings.mode = orbita_ui::tokens::ThemeMode::Light;
/// d.open(AppKind::Files, Some("/etc"));
/// let s = d.save_session();
/// let mut d2 = Desktop::new(orbita_ui::system::DemoSystem::boxed());
/// d2.restore_session(&s);
/// assert_eq!(d2.settings.mode, orbita_ui::tokens::ThemeMode::Light);
/// assert_eq!(d2.windows.len(), 1);
/// ```
pub fn save(d: &Desktop) -> String {
    let s = &d.settings;
    let mut out = String::new();
    let b = |v: bool| if v { 1 } else { 0 };
    out.push_str(&format!("mode={}\n", if s.mode == ThemeMode::Dark { "dark" } else { "light" }));
    out.push_str(&format!("lang={}\n", s.language.key()));
    out.push_str(&format!("accent={}\n", s.accent.index()));
    out.push_str(&format!("wallpaper={}\n", s.wallpaper.index()));
    out.push_str(&format!("blur={}\n", s.look.blur));
    out.push_str(&format!("noise={}\n", b(s.look.noise)));
    out.push_str(&format!("anim={}\n", b(s.look.animations)));
    out.push_str(&format!("cursor={}\n", b(s.look.accent_cursor)));
    out.push_str(&format!("icons={}\n", s.icon_style.key()));
    out.push_str(&format!("redact={}\n", b(s.redact)));
    out.push_str(&format!("volume={}\n", s.volume));
    out.push_str(&format!("sounds={}\n", b(s.sounds)));
    out.push_str(&format!("pointer={}\n", s.cursor_size));
    out.push_str(&format!("offset={}\n", s.utc_offset));
    out.push_str(&format!("fps={}\n", b(s.show_fps)));
    out.push_str(&format!("vsync={}\n", b(s.vsync)));
    out.push_str(&format!("dnd={}\n", b(s.dnd)));
    out.push_str("profile=");
    for byte in profile::encode(s) {
        use core::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out.push('\n');
    for w in &d.windows {
        if w.closing {
            continue;
        }
        let arg = w.app.session_arg().unwrap_or_default().replace('|', "/");
        out.push_str(&format!(
            "win={}|{}|{}|{}|{}|{}|{}|{}\n",
            w.app.kind().key(),
            w.rect.x,
            w.rect.y,
            w.rect.w,
            w.rect.h,
            b(w.maximized),
            b(w.minimized),
            arg
        ));
    }
    out
}

/// Восстанавливает сессию (неизвестные ключи игнорируются).
pub fn restore(d: &mut Desktop, text: &str) {
    // The previous SDK shell represented Info and Display as pages in
    // Settings. Newer native sessions carry a complete appearance profile.
    let legacy = !text.lines().any(|line| line.starts_with("profile="));
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let s = &mut d.settings;
        match k {
            "mode" => s.mode = if v == "light" { ThemeMode::Light } else { ThemeMode::Dark },
            "lang" => {
                if let Some(language) = orbita_abi::appearance::Language::from_key(v) {
                    s.language = language;
                }
            }
            "accent" => s.accent = AccentChoice::from_index(v.parse().unwrap_or(0)),
            "wallpaper" => s.wallpaper = Wallpaper::from_index(v.parse().unwrap_or(0)),
            "blur" => s.look.blur = v.parse().unwrap_or(1.0),
            "noise" => s.look.noise = v == "1",
            "anim" => s.look.animations = v == "1",
            "cursor" => s.look.accent_cursor = v == "1",
            "redact" => s.redact = v == "1",
            "sounds" => s.sounds = v == "1",
            "volume" => if let Some(n) = v.parse::<f32>().ok().filter(|n| (0.0..=1.0).contains(n)) { s.volume = n; },
            "pointer" => if let Some(n) = v.parse::<f32>().ok().filter(|n| (16.0..=64.0).contains(n)) { s.cursor_size = n; },
            "offset" => if let Ok(n @ -840..=840) = v.parse() { s.utc_offset = n; },
            "icons" => if let Some(style) = crate::shell::IconStyle::parse(v) { s.icon_style = style; },
            "fps" => s.show_fps = v == "1",
            "vsync" => s.vsync = v == "1",
            "dnd" => s.dnd = v == "1",
            "profile" if matches!(v.len(), 48 | 56 | 128 | 136) || v.len() == profile::SIZE * 2 => {
                if !v.is_ascii() { continue; }
                let mut bytes = [0; profile::SIZE];
                let section = &mut bytes[..v.len()/2];
                if section.iter_mut().enumerate().all(|(i, byte)| {
                    let Ok(n) = u8::from_str_radix(&v[2*i..2*i+2],16) else { return false; };
                    *byte = n;
                    true
                }) {
                    profile::restore(s,section);
                }
            }
            "win" => {
                let f: alloc::vec::Vec<&str> = v.split('|').collect();
                if f.len() < 8 {
                    continue;
                }
                let Some(kind) = AppKind::from_key(f[0]) else { continue };
                let num = |i: usize| f[i].parse::<f32>().unwrap_or(100.0);
                let rect = Rect::new(num(1), num(2), num(3), num(4));
                let arg = if f[7].is_empty() { None } else { Some(f[7]) };
                let (kind,arg)=match (legacy,kind,arg) {
                    (true,AppKind::Monitor,None)=>(AppKind::Settings,Some("display")),
                    (true,AppKind::About,None)=>(AppKind::Settings,Some("about")),
                    _=>(kind,arg),
                };
                // Session windows open before Ui::begin has seen the restored
                // preferences, including older sessions with only anim=0/1.
                d.ui.anims.set_speed(s.look.motion_factor());
                let id = d.open_at(kind, arg, rect, f[5] == "1");
                if f[6] == "1" {
                    d.set_minimized(id, true);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;
    use orbita_abi::appearance::{Appearance, Language, Theme};

    #[test]
    fn hot_reload_restores_desktop_controls_and_ignores_bad_profile() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.dock_size = 61;
        d.settings.warmth = 42;
        d.settings.utc_offset = 330;
        let session = save(&d);
        let mut fresh = Desktop::new(crate::system::DemoSystem::boxed());
        restore(&mut fresh,&session);
        assert_eq!(profile::encode(&fresh.settings),profile::encode(&d.settings));
        restore(&mut fresh,"profile=ошибка");
        assert_eq!(fresh.settings.warmth,42);
    }

    #[test]
    fn session_round_trip_preserves_language_theme_and_open_document() {
        let mut original = Desktop::new(crate::system::DemoSystem::boxed());
        let expected = Appearance { theme: Theme::Light, language: Language::English };
        original.settings.set_appearance(expected);
        original.open(AppKind::Editor, Some("/home/user/test.txt"));
        let saved = save(&original);
        let mut next = Desktop::new(crate::system::DemoSystem::boxed());
        restore(&mut next, &saved);
        assert_eq!(next.settings.appearance(), expected);
        assert_eq!(next.windows[0].app.session_arg().as_deref(), Some("/home/user/test.txt"));
        restore(&mut next, "lang=unknown\n");
        assert_eq!(next.settings.language, Language::English);
    }

    #[test]
    fn shell_language_commands_change_only_the_language_and_reject_invalid_arguments() {
        let mut settings = crate::shell::Settings::default();
        Desktop::shell_command(&mut settings, "lang en");
        assert_eq!(settings.language, Language::English);
        assert_eq!(settings.mode, ThemeMode::Dark);
        Desktop::shell_command(&mut settings, "lang ru extra");
        assert_eq!(settings.language, Language::English);
        Desktop::shell_command(&mut settings, "lang ru");
        assert_eq!(settings.language, Language::Russian);
    }
}

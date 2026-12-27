//! Desktop translations. Validate once on selection or an explicit editor save.
use super::{App, AppKind, Desktop, Notice, Status, SystemPort};
use alloc::{format, rc::Rc, string::String, vec::Vec};
use core::fmt::Write;
use orbita_abi::{
    appearance::Language,
    localization::{Catalog, HEADER, valid_tag},
};

const DIR: &str = "/home/user/Locales";
const MAX_BYTES: usize = 8192;
const ACTIVE: &str = "/home/user/Locales/.active-v1";
const HELP: &str =
    "locale new|edit|load de-DE · locale import /home/user/de-DE.orblang · locale use builtin";

// One sorted allowlist for the generated template and the runtime index.
// Keys after app. and settings. match AppKind::key and Section::key.
const LABELS: &[(&str, &str)] = &[
    ("app.about", "Orbita"),
    ("app.browser", "Browser"),
    ("app.calculator", "Calculator"),
    ("app.editor", "Editor"),
    ("app.files", "Files"),
    ("app.monitor", "Monitor"),
    ("app.packages", "Packages"),
    ("app.phone", "Phone"),
    ("app.photos", "Media"),
    ("app.settings", "Settings"),
    ("app.terminal", "Terminal"),
    ("app.video", "Video"),
    ("center.clear", "Clear"),
    ("center.title", "Control center"),
    ("launcher.camera", "Camera"),
    ("launcher.contacts", "Contacts"),
    ("launcher.downloads", "Downloads"),
    ("launcher.office", "Office"),
    ("launcher.paint", "Paint"),
    ("launcher.photos", "Media"),
    ("launcher.search", "Search apps"),
    ("launcher.title", "Applications"),
    ("settings.about", "About"),
    ("settings.account", "Account"),
    ("settings.appearance", "Appearance"),
    ("settings.desktop", "Desktop"),
    ("settings.display", "Display"),
    ("settings.language", "Language"),
    ("settings.network", "Network"),
    ("settings.notifications", "Notifications"),
    ("settings.security", "Security"),
    ("settings.sound", "Sound"),
];

pub(crate) fn available(sys: &mut dyn SystemPort) -> Vec<String> {
    let mut tags: Vec<String> = sys
        .list_dir(DIR)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| !entry.is_dir && entry.size <= MAX_BYTES as u64)
        .filter_map(|entry| {
            entry
                .name
                .strip_suffix(".orblang")
                .filter(|tag| valid_tag(tag))
                .map(String::from)
        })
        .collect();
    tags.sort_unstable();
    tags
}

struct Pack {
    tag: String,
    path: String,
    labels: Vec<(&'static str, String)>,
}

impl Pack {
    fn parse(bytes: &[u8], tag: &str, path: String) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Каталог больше 8 КиБ".into());
        }
        let catalog = Catalog::parse(bytes).map_err(|err| format!("Ошибка каталога: {err:?}"))?;
        if catalog.locale() != tag {
            return Err("Язык не совпадает с именем файла".into());
        }
        let mut labels = Vec::new();
        for (key, value) in catalog.entries() {
            let pos = LABELS
                .binary_search_by_key(&key, |e| e.0)
                .map_err(|_| format!("Неизвестный ключ: {key}"))?;
            if value.chars().count() > 48 || value.chars().any(|c| matches!(c,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')) {
                return Err(format!("Проверьте текст {key} (до 48 символов)"));
            }
            labels.push((LABELS[pos].0, value.into()));
        }
        Ok(Self {
            tag: tag.into(),
            path,
            labels,
        })
    }
}

/// At most one pack is active. Short-lived snapshots permit a mutable UI
/// borrow during painting without copying strings or touching the filesystem.
#[derive(Clone, Default)]
pub(crate) struct Locale(Option<Rc<Pack>>);

impl Locale {
    pub(crate) fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        let Some(pack) = &self.0 else {
            return fallback;
        };
        pack.labels
            .binary_search_by_key(&key, |e| e.0)
            .ok()
            .map_or(fallback, |i| pack.labels[i].1.as_str())
    }

    fn named<'a>(&'a self, prefix: &str, name: &str, fallback: &'a str) -> &'a str {
        let Some(pack) = &self.0 else {
            return fallback;
        };
        let index = pack.labels.binary_search_by(|(key, _)| {
            let (group, item) = key.split_once('.').unwrap_or_default();
            (group, item).cmp(&(prefix, name))
        });
        index.map_or(fallback, |i| pack.labels[i].1.as_str())
    }

    pub(crate) fn app(&self, kind: AppKind, lang: Language) -> &str {
        let fallback = if kind == AppKind::Photos {
            self.get("launcher.photos", kind.title_in(lang))
        } else {
            kind.title_in(lang)
        };
        self.named("app", kind.key(), fallback)
    }

    pub(crate) fn section<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.named("settings", key, fallback)
    }

    pub(crate) fn window(&self, app: &App, lang: Language) -> String {
        match app {
            App::Terminal(_) | App::Editor(_) | App::Native(_) | App::Video(_) | App::Photos(_) => app.title_in(lang),
            _ => self.app(app.kind(), lang).into(),
        }
    }

    pub(crate) fn active_tag(&self) -> Option<&str> {
        self.0.as_deref().map(|p| p.tag.as_str())
    }

    fn read_pack(bytes: &[u8]) -> Result<Pack, String> {
        let text = core::str::from_utf8(bytes).map_err(|_| "UTF-8")?;
        let tag = text
            .lines()
            .nth(1)
            .filter(|tag| valid_tag(tag))
            .ok_or("Проверьте языковой тег")?;
        Pack::parse(bytes, tag, format!("{DIR}/{tag}.orblang"))
    }

    pub(super) fn restore(&mut self, sys: &mut dyn SystemPort) {
        let Some(record) = sys.read_limited(ACTIVE, MAX_BYTES + 4) else {
            return;
        };
        let Some((bytes, checksum)) = record.split_at_checked(record.len().saturating_sub(4))
        else {
            return;
        };
        if checksum == crate::gfx::bitmap::crc32(bytes).to_le_bytes()
            && let Ok(pack) = Self::read_pack(bytes)
        {
            self.0 = Some(Rc::new(pack));
        }
    }

    fn activate(
        &mut self,
        mut source: Vec<u8>,
        pack: Pack,
        sys: &mut dyn SystemPort,
    ) -> Result<Option<String>, String> {
        source.extend_from_slice(&crate::gfx::bitmap::crc32(&source).to_le_bytes());
        sys.write_file(ACTIVE, &source)?;
        self.0 = Some(Rc::new(pack));
        Ok(None)
    }

    fn command(&mut self, args: &str, sys: &mut dyn SystemPort) -> Result<Option<String>, String> {
        let (action, tag) = args.trim().split_once(char::is_whitespace).ok_or(HELP)?;
        let tag = tag.trim();
        if action == "import" {
            if !tag.starts_with('/')
                || !tag.ends_with(".orblang")
                || tag.split('/').any(|part| matches!(part, "." | ".."))
            {
                return Err("Укажите полный путь к .orblang".into());
            }
            let bytes = sys
                .read_limited(tag, MAX_BYTES)
                .ok_or("Нужен файл до 8 КиБ")?;
            let pack = Self::read_pack(&bytes)?;
            sys.mkdir(DIR)?;
            if tag != pack.path {
                let name = format!("{}.orblang", pack.tag);
                if sys.list_dir(DIR)?.iter().any(|entry| entry.name == name) {
                    return Err(format!("Уже установлен пакет {}", pack.tag));
                }
                sys.write_file(&pack.path, &bytes)?;
            }
            return self.activate(bytes, pack, sys);
        }
        if action == "use" && tag == "builtin" {
            if self.0.is_some() {
                sys.write_file(ACTIVE, b"default")?;
            }
            self.0 = None;
            return Ok(None);
        }
        if !matches!(action, "new" | "edit" | "load") {
            return Err(HELP.into());
        }
        if !valid_tag(tag) {
            return Err("Нужен языковой тег, например de-DE".into());
        }
        let name = format!("{tag}.orblang");
        let path = format!("{DIR}/{name}");
        if action == "new" {
            sys.mkdir(DIR)?;
        }
        let entry = sys.list_dir(DIR)?.into_iter().find(|f| f.name == name);
        if action == "new" {
            if entry.is_some() {
                return Err("Каталог уже есть. Используйте locale edit".into());
            }
            let mut source = format!("{HEADER}\n{tag}\n");
            for (key, value) in LABELS {
                let _ = writeln!(source, "{key}={value}");
            }
            sys.write_file(&path, source.as_bytes())?;
            return Ok(Some(path));
        }
        let entry = entry.ok_or("Каталог не найден")?;
        if entry.is_dir || entry.size > MAX_BYTES as u64 {
            return Err("Нужен файл до 8 КиБ".into());
        }
        if action == "edit" {
            return Ok(Some(path));
        }
        let bytes = sys.read_file(&path)?;
        if bytes.len() != entry.size as usize {
            return Err("Файл изменился, повторите загрузку".into());
        }
        let pack = Pack::parse(&bytes, tag, path)?;
        self.activate(bytes, pack, sys)
    }
}

impl Desktop {
    pub(super) fn apply_locale_command(&mut self, args: &str) {
        let title = self
            .settings
            .language
            .text("Язык интерфейса", "Interface language");
        match self.ui.locale.command(args, self.sys.as_mut()) {
            Ok(Some(path)) => {
                self.open(AppKind::Editor, Some(&path));
            }
            Ok(None) => {
                let tag = self.ui.locale.0.as_ref().map_or(
                    self.settings.language.text("Русский", "English"),
                    |p| p.tag.as_str(),
                );
                self.notify(Notice::new(title, tag, Status::Success));
            }
            Err(error) => self.notify(Notice::new(title, &error, Status::Warning)),
        }
    }

    pub(super) fn reload_locale(&mut self, path: &str) {
        if let Some(pack) = &self.ui.locale.0
            && path == pack.path
        {
            self.apply_locale_command(&format!("load {}", pack.tag));
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::apps::Request;
    use crate::input::{FrameInput, Key, KeyEvent};
    use crate::system::{DemoSystem, ShellPort};

    #[test]
    fn template_is_valid_and_cannot_overwrite_an_existing_pack() {
        let mut sys = ShellPort::demo("test", "test");
        let mut locale = Locale::default();
        for args in [
            "new ../en",
            "new EN",
            "edit de_DE",
            "load de-DE/secret",
            "new a",
            "use ru",
        ] {
            assert!(locale.command(args, &mut sys).is_err());
        }
        let path = locale.command("new de-DE", &mut sys).unwrap().unwrap();
        assert_eq!(path, "/home/user/Locales/de-DE.orblang");
        assert_eq!(Some(path), locale.command("edit de-DE", &mut sys).unwrap());
        assert!(locale.command("new de-DE", &mut sys).is_err());
        assert!(locale.0.is_none());
        locale.command("load de-DE", &mut sys).unwrap();
        assert_eq!(locale.0.as_ref().unwrap().labels.len(), LABELS.len());
        for kind in AppKind::ALL {
            assert_eq!(
                locale.app(kind, Language::Russian),
                kind.title_in(Language::English)
            );
        }
    }

    #[test]
    fn editor_save_reloads_only_selected_valid_labels_without_changing_input() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let physical = d.settings.keyboard_layout;
        let lang = d.settings.language;
        d.apply_locale_command("new es");
        let path = d.windows.last().unwrap().app.session_arg().unwrap();
        d.sys
            .write_file(
                &path,
                b"orbita-language-v1\nes\napp.files=Archivos\nsettings.desktop=Escritorio\n",
            )
            .unwrap();
        d.apply_locale_command("load es");
        assert_eq!(d.ui.locale.app(AppKind::Files, lang), "Archivos");
        assert_eq!(d.ui.locale.section("desktop", "Desktop"), "Escritorio");
        assert_eq!(
            d.ui.locale.app(AppKind::Browser, lang),
            AppKind::Browser.title_in(lang)
        );
        let valid = b"orbita-language-v1\nes\napp.files=Carpetas\n";
        d.sys.write_file(&path, valid).unwrap();
        d.reload_saved("/home/user/Locales/it.orblang");
        assert_eq!(d.ui.locale.app(AppKind::Files, lang), "Archivos");
        d.requests.push(Request::Saved(path.clone()));
        d.frame(&FrameInput {
            width: 1024,
            height: 700,
            scale: 1.,
            time: 1.,
            ..Default::default()
        });
        for text in [
            "de\napp.files=Falsche Sprache",
            "es\napp.files=Uno\napp.files=Dos",
            "es\napp.missing=Unknown",
            "es\napp.files=Fake\u{202e}label",
            &format!("es\napp.files={}", "a".repeat(49)),
            &"x".repeat(MAX_BYTES + 1),
        ] {
            d.sys
                .write_file(&path, format!("{HEADER}\n{text}").as_bytes())
                .unwrap();
            d.reload_saved(&path);
            assert_eq!(d.ui.locale.app(AppKind::Files, lang), "Carpetas");
        }
        d.apply_locale_command("use builtin");
        assert_eq!(
            d.ui.locale.app(AppKind::Files, lang),
            AppKind::Files.title_in(lang)
        );
        assert_eq!(d.settings.language, lang);
        assert_eq!(d.settings.keyboard_layout, physical);
    }

    #[test]
    fn importing_by_path_keeps_the_last_good_catalog_across_restarts() {
        let mut sys = ShellPort::demo("test", "test");
        let mut locale = Locale::default();
        let input = "/home/user/My pack.orblang";
        let cmd = format!("import {input}");
        let source = b"orbita-language-v1\nes-MX\napp.files=Archivos\n";
        sys.write_file(input, source).unwrap();
        assert!(locale.command(&cmd, &mut sys).unwrap().is_none());
        assert_eq!(locale.active_tag(), Some("es-MX"));
        assert_eq!(available(&mut sys), ["es-MX"]);
        let path = "/home/user/Locales/es-MX.orblang";
        assert_eq!(sys.read_file(path).unwrap(), source);
        sys.write_file(input, b"orbita-language-v1\nes-MX\napp.files=Otro\n")
            .unwrap();
        assert!(locale.command(&cmd, &mut sys).is_err());
        assert_eq!(sys.read_file(path).unwrap(), source);
        sys.write_file(path, b"bad").unwrap();
        assert!(locale.command("load es-MX", &mut sys).is_err());
        let mut reboot = Locale::default();
        reboot.restore(&mut sys);
        assert_eq!(reboot.app(AppKind::Files, Language::Russian), "Archivos");
        reboot.command("use builtin", &mut sys).unwrap();
        let mut fresh = Locale::default();
        fresh.restore(&mut sys);
        assert!(fresh.0.is_none());
        sys.write_file(input, b"orbita-language-v1\n../../escape\napp.files=No\n")
            .unwrap();
        assert!(fresh.command(&cmd, &mut sys).is_err());
        assert!(
            fresh
                .command("import /home/user/../bad.orblang", &mut sys)
                .is_err()
        );
        assert!(fresh.0.is_none());
    }

    #[test]
    fn translated_launcher_search_opens_the_stable_app() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let mut input = FrameInput {
            width: 1024,
            height: 700,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        d.sys.mkdir(DIR).unwrap();
        d.sys
            .write_file(
                "/home/user/Locales/de.orblang",
                b"orbita-language-v1\nde\napp.files=Dateien\n",
            )
            .unwrap();
        d.requests.push(Request::Locale("load de".into()));
        d.frame(&input);
        d.toggle_launcher();
        input.time = 1.3;
        d.frame(&input);
        input.text = "dateien".into();
        input.time = 1.6;
        d.frame(&input);
        input.text.clear();
        input.time = 1.9;
        input.keys.push(KeyEvent {
            key: Key::Enter,
            down: true,
            mods: Default::default(),
        });
        d.frame(&input);
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Files);
    }
}

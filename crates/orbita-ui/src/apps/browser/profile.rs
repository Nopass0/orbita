//! Per-user preferences, recent pages and the index of saved copies.
//! Navigation stacks and unsubmitted text stay local to the tab.
use super::{DOWNLOADS, MAX_ITEMS, PREFS, Tab, location};
use crate::system::SystemPort;
use alloc::{string::String, vec::Vec};

pub(super) const VISITS: &str = "/home/user/.orbita-visited";
pub(super) const SAVED: &str = "/home/user/.orbita-downloads";
pub(super) const ENGINES: [&str; 3] = ["DuckDuckGo", "Яндекс", "Google"];
pub(super) const LEVELS: [u16; 5] = [80, 100, 125, 150, 200];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Preferences {
    pub zoom: u16,
    pub css: bool,
    pub engine: usize,
    pub record: bool,
    pub shortcuts: bool,
    pub scripts: bool,
    pub images: bool,
    pub external: bool,
    pub regional: bool,
    pub hints: bool,
    pub palette: u8,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            zoom: 100,
            css: true,
            engine: 0,
            record: true,
            shortcuts: true,
            scripts: true,
            images: true,
            external: true,
            regional: false,
            hints: true,
            palette: 0,
        }
    }
}

impl Preferences {
    pub(super) fn private(mut self) -> Self {
        self.record = false;
        self.hints = false;
        self.regional = false;
        self
    }

    pub fn read(sys: &mut dyn SystemPort) -> Self {
        let Some(bytes) = sys.read_limited(PREFS, 7) else {
            return Self::default();
        };
        match bytes[..] {
            [1, zoom @ (80 | 100 | 125 | 150), css @ 0..=1] => Self {
                zoom: zoom.into(),
                css: css != 0,
                external: false,
                ..Self::default()
            },
            [
                version @ 2..=6,
                zoom,
                css @ 0..=1,
                engine @ 0..=3,
                record @ 0..=1,
                shortcuts @ 0..=1,
                ref options @ ..,
            ] if LEVELS.contains(&(zoom as u16))
                && matches!(
                    (version, options),
                    (2, []) | (3, [0..=3]) | (4, [0..=7]) | (5, [0..=31]) | (6, [0..=159])
                ) =>
            {
                Self {
                    zoom: zoom.into(),
                    css: css != 0,
                    engine: engine.into(),
                    record: record != 0,
                    shortcuts: shortcuts != 0,
                    scripts: options.first().is_none_or(|v| v & 1 != 0),
                    images: options.first().is_none_or(|v| v & 2 != 0),
                    external: version >= 4 && options.first().is_some_and(|v| v & 4 != 0),
                    regional: version >= 5 && options.first().is_some_and(|v| v & 8 != 0),
                    palette: options.first().map_or(0, |flags| flags >> 5),
                    hints: version < 5 || options.first().is_some_and(|v| v & 16 != 0),
                }
            }
            _ => Self::default(),
        }
    }

    pub fn save(self, sys: &mut dyn SystemPort) -> Result<(), String> {
        sys.write_file(
            PREFS,
            &[
                6,
                self.zoom as u8,
                self.css as u8,
                self.engine as u8,
                self.record as u8,
                self.shortcuts as u8,
                self.scripts as u8
                    | ((self.images as u8) << 1)
                    | ((self.external as u8) << 2)
                    | ((self.regional as u8) << 3)
                    | ((self.hints as u8) << 4)
                    | (self.palette.min(4) << 5),
            ],
        )
    }

    /// Only an explicit address-bar submission can become a search.
    /// File paths, credentials, unsupported schemes and malformed URLs
    /// do not become queries on an external service.
    pub fn submission(&self, raw: &str) -> String {
        let input = raw.trim();
        if self.engine >= ENGINES.len()
            || input.is_empty()
            || input.len() > location::LIMIT
            || input.contains(char::is_control)
            || input.contains(['@', ':', '\\', '/'])
            || input.starts_with(['.', '~'])
            || location::typed(input).is_ok()
            || input
                .split_whitespace()
                .next()
                .is_some_and(|s| s.contains('.'))
        {
            return input.into();
        }
        let base = match self.engine {
            0 => "https://html.duckduckgo.com/html/?q=",
            1 => "https://yandex.ru/search/?text=",
            _ => "https://www.google.com/search?q=",
        };
        let mut out = String::from(base);
        for b in input.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'~' | b'_' | b'-') {
                out.push(b as char);
            } else {
                let hex = b"0123456789ABCDEF";
                out.push('%');
                out.push(hex[(b >> 4) as usize] as char);
                out.push(hex[(b & 15) as usize] as char);
            }
        }
        out
    }
}

pub(super) fn entries(sys: &mut dyn SystemPort, path: &str) -> Vec<String> {
    let Some(bytes) = sys.read_limited(path, MAX_ITEMS * (location::LIMIT + 1)) else {
        return Vec::new();
    };
    parse_entries(&bytes, path)
}

fn parse_entries(bytes: &[u8], path: &str) -> Vec<String> {
    let mut result = Vec::new();
    if let Ok(text) = core::str::from_utf8(bytes) {
        for raw in text.lines().take(MAX_ITEMS) {
            let Ok(url) = location::display(raw) else {
                continue;
            };
            if url == location::HOME || result.contains(&url) {
                continue;
            }
            if path == SAVED && crate::system::parent_path(&url) != DOWNLOADS {
                continue;
            }
            result.push(url);
        }
    }
    result
}

pub(super) fn remember(
    sys: &mut dyn SystemPort,
    file: &str,
    value: &str,
) -> Result<Vec<String>, String> {
    let mut list = entries(sys, file);
    if list.last().is_some_and(|s| s == value) {
        return Ok(list);
    }
    list.retain(|url| url != value);
    if list.len() >= MAX_ITEMS {
        list.remove(0);
    }
    list.push(value.into());
    sys.write_file(file, list.join("\n").as_bytes())?;
    Ok(list)
}

impl Tab {
    pub(super) fn visit(&mut self, sys: &mut dyn SystemPort) {
        if self.private
            || !self.prefs.record
            || self.panel != super::Panel::Page
            || self.url() == location::HOME
            || self.problem.is_some()
            || self.pending.is_some()
        {
            return;
        }
        if let Ok(list) = remember(sys, VISITS, self.url()) {
            self.visited = list;
        }
    }

    pub(super) fn clear_visits(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        if !self.private {
            sys.write_file(VISITS, b"")?;
        }
        self.visited.clear();
        self.history = alloc::vec![self.url().into()];
        self.current = 0;
        self.routes.reset(0, false);
        Ok(())
    }

    pub(super) fn save_preferences(
        &mut self,
        sys: &mut dyn SystemPort,
        next: Preferences,
    ) -> Result<(), String> {
        if !self.private {
            next.save(sys)?;
        }
        self.apply_preferences(next);
        Ok(())
    }

    pub(super) fn apply_preferences(&mut self, next: Preferences) {
        let next = if self.private { next.private() } else { next };
        let previous = self.prefs;
        let reflow = self.prefs.css != next.css
            || self.prefs.scripts != next.scripts
            || self.prefs.images != next.images
            || self.prefs.external != next.external;
        self.prefs = next;
        if reflow
            && self
                .source
                .as_ref()
                .is_some_and(|s| matches!(s.kind, super::Media::Html | super::Media::Preview(_)))
        {
            self.retune.get_or_insert(previous);
        }
    }

    pub(super) fn remove_item(
        &mut self,
        sys: &mut dyn SystemPort,
        file: &str,
        item: &str,
    ) -> Result<(), String> {
        if self.private {
            let list = match file {
                VISITS => &mut self.visited,
                SAVED => &mut self.downloads,
                _ => &mut self.bookmarks,
            };
            list.retain(|s| s != item);
            return Ok(());
        }
        let mut values = entries(sys, file);
        values.retain(|s| s != item);
        sys.write_file(file, values.join("\n").as_bytes())?;
        match file {
            VISITS => self.visited = values,
            SAVED => self.downloads = values,
            _ => self.bookmarks = values,
        }
        Ok(())
    }
}

pub(super) fn short_title(url: &str) -> &str {
    if url.starts_with('/') {
        url.rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(url)
    } else {
        let host = url.split_once("://").map_or(url, |(_, part)| {
            part.split(['/', '?', '#']).next().unwrap_or(url)
        });
        host.strip_prefix("www.").unwrap_or(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "system")]
    use crate::system::DemoSystem;
    use alloc::format;

    #[test]
    fn sends_only_search_text_and_can_disable_search() {
        let mut p = Preferences::default();
        assert_eq!(
            p.submission("я & ты"),
            "https://html.duckduckgo.com/html/?q=%D1%8F%20%26%20%D1%82%D1%8B"
        );
        for url in [
            "пример.рф",
            "/home/user/имя файла",
            "file:///secret",
            "a:b",
            "x@y",
            "../private",
            "https://bad..x",
            "localhost",
        ] {
            assert_eq!(p.submission(url), url);
        }
        p.engine = 1;
        assert!(p.submission("hello").starts_with("https://yandex.ru/"));
        p.engine = 3;
        assert_eq!(p.submission("текст"), "текст");
    }

    #[test]
    fn profiles_without_storage_are_read_only_and_start_with_defaults() {
        let mut sys = crate::system::NullSystem;
        let mut tab = Tab::new(None, &mut sys);
        let original = tab.prefs;
        assert_eq!(original, Preferences::default());
        let new = Preferences {
            engine: 2,
            ..original
        };
        assert!(tab.save_preferences(&mut sys, new).is_err());
        assert_eq!(tab.prefs, original);
        assert!(tab.downloads.is_empty());
        assert!(remember(&mut sys, SAVED, "/home/user/x").is_err());
    }

    #[cfg(feature = "system")]
    #[test]
    fn v2_upgrades_without_losing_search_and_media_flags_roundtrip() {
        let mut sys = DemoSystem::boxed();
        sys.write_file(PREFS, &[2, 150, 0, 2, 0, 1]).unwrap();
        let mut p = Preferences::read(sys.as_mut());
        assert_eq!(
            (p.zoom, p.css, p.engine, p.record, p.shortcuts),
            (150, false, 2, false, true)
        );
        assert!(p.scripts && p.images && !p.external);
        sys.write_file(PREFS, &[3, 100, 1, 0, 1, 1, 3]).unwrap();
        assert!(!Preferences::read(sys.as_mut()).external);
        sys.write_file(PREFS, &[4, 80, 1, 0, 0, 1, 7]).unwrap();
        let v4 = Preferences::read(sys.as_mut());
        assert!(v4.external && !v4.regional && v4.hints);
        for bits in 0..32 {
            p.regional = bits & 8 != 0;
            p.palette = bits % 5;
            p.hints = bits & 16 != 0;
            p.external = bits & 4 != 0;
            p.scripts = bits & 1 != 0;
            p.images = bits & 2 != 0;
            p.save(sys.as_mut()).unwrap();
            assert_eq!(Preferences::read(sys.as_mut()), p);
        }
        for broken in [
            &[5, 80, 1, 0, 0, 1, 32][..],
            &[6, 80, 1, 0, 0, 1, 160][..],
            &[4, 80, 1, 0, 0, 1, 8][..],
            &[3, 80, 1, 0, 0, 1, 4][..],
            &[3, 80, 1, 0, 0, 1],
            &[2, 80, 1, 0, 0, 1, 1],
        ] {
            sys.write_file(PREFS, broken).unwrap();
            assert_eq!(Preferences::read(sys.as_mut()), Preferences::default());
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn settings_migrate_and_visit_index_survives_restart_clear_and_opt_out() {
        let mut sys = DemoSystem::boxed();
        sys.write_file(PREFS, &[1, 125, 0]).unwrap();
        let mut a = Tab::new(Some("/home/user/readme.md"), sys.as_mut());
        assert_eq!(a.prefs.zoom, 125);
        assert!(!a.prefs.css);
        let saved = a.save(sys.as_mut()).unwrap();
        let mut b = Tab::new(None, sys.as_mut());
        assert_eq!(b.visited, ["/home/user/readme.md"]);
        assert_eq!(b.downloads, [saved.clone()]);
        b.remove_item(sys.as_mut(), SAVED, &saved).unwrap();
        assert!(sys.read_file(&saved).is_ok());
        b.clear_visits(sys.as_mut()).unwrap();
        b.save_preferences(
            sys.as_mut(),
            Preferences {
                record: false,
                engine: 1,
                ..b.prefs
            },
        )
        .unwrap();
        let reopened = Tab::new(Some("/home/user/readme.md"), sys.as_mut());
        assert_eq!(reopened.prefs, b.prefs);
        assert!(reopened.visited.is_empty());
        assert!(reopened.downloads.is_empty());
    }

    #[test]
    fn stale_or_tampered_entry_does_not_escape_the_downloads_directory() {
        let raw =
            format!("{DOWNLOADS}/a.txt\n{DOWNLOADS}/../x\nhttps://a.example/\n{DOWNLOADS}/a.txt");
        assert_eq!(
            parse_entries(raw.as_bytes(), SAVED),
            [format!("{DOWNLOADS}/a.txt")]
        );
    }
}

//! Per-profile Android and portable shortcuts. Only the reviewer can run code.
//! No manifest can assign a native action, a command, or a file path.
mod portable;
use super::*;
use crate::apps::icon_pack;
use orbita_apk::{MAX_INSTALLED, installed_path};

pub(super) const CAPACITY: usize =
    chrome::LAUNCH.len() + MAX_INSTALLED + orbita_compat::MAX_PORTABLE;
type Stamp = (u64, u64);

struct AppTile {
    title: String,
    search: String,
    icon: Option<icon_pack::Tile>,
    platform: Option<orbita_compat::Platform>,
    loading: Option<alloc::boxed::Box<portable::IconJob>>,
}

struct Slot {
    package: Option<String>,
    stamp: Stamp,
    path: String,
    resolved: bool,
    tile: Option<AppTile>,
}

impl Slot {
    fn key(&self, prefix: u64) -> u64 {
        id2(id2(id2(prefix, id(&self.path)), self.stamp.0), self.stamp.1)
    }

    fn read(&mut self, sys: &mut dyn SystemPort, language: &str) {
        self.resolved = true;
        let Some(package) = &self.package else {
            self.tile = portable::read(sys, &self.path, self.stamp);
            return;
        };
        let Ok(shortcut) = sys.android_shortcut(package, language) else {
            return;
        };
        if shortcut.text_receiver || sys.file_stamp(&self.path) != Some(self.stamp) {
            return;
        }
        let title = shortcut.label;
        let search = format!(
            "{} {} android apk",
            title.to_lowercase(),
            package.to_lowercase()
        );
        let icon = icon_pack::android_artwork(
            shortcut.png.as_deref(),
            shortcut.vector_icon.as_deref(),
            shortcut.icon_background,
        );
        self.tile = Some(AppTile {
            title,
            search,
            icon,
            platform: None,
            loading: None,
        });
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    revision: Option<u64>,
    visible: [bool; 2],
    language: String,
    slots: Vec<Slot>,
}

impl Catalog {
    /// A revision change rescans names, not every archive. Compare file
    /// versions so an unrelated edit does not decode all the icons again.
    fn refresh(&mut self, sys: &mut dyn SystemPort, language: &str, visible: [bool; 2]) -> bool {
        let Some(rev) = sys.fs_revision() else {
            self.slots.clear();
            self.revision = None;
            return false;
        };
        if self.revision != Some(rev) || self.language != language || self.visible != visible {
            self.visible = visible;
            self.revision = Some(rev);
            let mut old = core::mem::take(&mut self.slots);
            if self.language != language {
                old.clear();
                self.language = String::from(language);
            }
            let mut add = |sys: &mut dyn SystemPort, package, path: String| {
                let Some(stamp) = sys.file_stamp(&path) else {
                    return;
                };
                let slot =
                    if let Some(i) = old.iter().position(|s| s.path == path && s.stamp == stamp) {
                        old.swap_remove(i)
                    } else {
                        Slot {
                            package,
                            stamp,
                            path,
                            resolved: false,
                            tile: None,
                        }
                    };
                self.slots.push(slot);
            };
            // Keep the existing APK order and spare phone cells stable.
            // Failure of either catalog cannot hide the other platform.
            let [apks, programs] = visible;
            let mut apps = if apks {
                sys.android_catalog().unwrap_or_default()
            } else {
                Vec::new()
            };
            apps.sort_unstable();
            apps.dedup();
            for package in apps.into_iter().take(MAX_INSTALLED) {
                if let Some(path) = installed_path(&package) {
                    add(sys, Some(package), path);
                }
            }
            if programs && let Ok(mut files) = sys.compat_catalog() {
                files.sort_unstable();
                files.dedup();
                for name in files.into_iter().take(orbita_compat::MAX_PORTABLE) {
                    if let Some(path) = orbita_compat::Portable::installed_path(&name) {
                        add(sys, None, path);
                    }
                }
            }
        }
        // Decode at most one new shortcut per frame. No program runs.
        if let Some(slot) = self.slots.iter_mut().find(|s| !s.resolved) {
            slot.read(sys, language);
        }
        // Newly installed programs keep a system glyph while a worker
        // resolves the PE icon. Other shortcuts need not wait for it.
        if let Some(slot) = self
            .slots
            .iter_mut()
            .find(|s| s.tile.as_ref().is_some_and(|t| t.loading.is_some()))
        {
            portable::poll_icon(sys, slot);
        }
        self.slots
            .iter()
            .any(|s| !s.resolved || s.tile.as_ref().is_some_and(|t| t.loading.is_some()))
    }

    pub(super) fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.tile.is_some()).count()
    }

    fn slot(&self, item: usize) -> Option<&Slot> {
        let slot = self.slots.get(item.checked_sub(chrome::LAUNCH.len())?)?;
        slot.tile.as_ref().map(|_| slot)
    }

    pub(super) fn key(&self, prefix: u64, index: usize) -> u64 {
        self.slot(index)
            .map_or_else(|| id2(prefix, index as u64), |slot| slot.key(prefix))
    }

    pub(super) fn append(&self, entries: &mut [usize; CAPACITY], count: &mut usize, query: &str) {
        for (i, slot) in self.slots.iter().enumerate() {
            let Some(tile) = &slot.tile else {
                continue;
            };
            let matches = if tile.platform.is_some() {
                query
                    .split_whitespace()
                    .all(|term| tile.search.contains(term))
            } else {
                tile.search.contains(query)
            };
            if matches && *count < entries.len() {
                entries[*count] = chrome::LAUNCH.len() + i;
                *count += 1;
            }
        }
    }

    pub(super) fn title<'a>(
        &'a self,
        item: usize,
        language: Language,
        locale: &'a locale::Locale,
    ) -> &'a str {
        if let Some(entry) = chrome::LAUNCH.get(item) {
            return entry.localized(language, locale);
        }
        self.slot(item)
            .and_then(|s| s.tile.as_ref())
            .map_or("", |t| &t.title)
    }
}

pub(super) fn artwork(
    ui: &mut Ui,
    title: &str,
    icon: Option<&icon_pack::Tile>,
    r: Rect,
    corners: f32,
) {
    let t = ui.theme;
    if let Some(tile) = icon {
        icon_pack::custom(ui, r, tile.clone());
    } else {
        // Use the same radius, glass depth and contrast as imported tiles.
        let base = t.accent.mix(t.surface_raised, 0.74);
        let radius = r.w * corners;
        ui.lens(r, radius, base.with_alpha(0.95));
        if let Some(first) = title.chars().find(|ch| ch.is_alphanumeric()) {
            let font = tokens::TextStyle {
                size: r.h * 0.51,
                line: r.h * 0.65,
                ..text::TITLE_MD
            };
            let mut buf = [0u8; 4];
            ui.p.text_in(
                r.translate(Vec2::new(0., -r.h * 0.04)),
                &font,
                first.encode_utf8(&mut buf),
                tokens::on_surface(t.ink, base),
                0.5,
            );
        } else {
            ui.icon(Icon::IArchive, r.inset(r.w * 0.22), t.ink);
        }
    }
    // The fixed badge identifies an APK even if a manifest mimics a
    // built-in name or includes the same artwork as a system application.
    badge(ui, r, "APK");
}

fn badge(ui: &mut Ui, r: Rect, source: &str) {
    let t = ui.theme;
    let w = (r.w * 0.53).clamp(22., 36.);
    let h = w * 0.51;
    let tab = Rect::new(r.right() - w + 1., r.bottom() - h + 1., w, h);
    ui.p.rect_ex(
        tab,
        (h * 0.42).into(),
        Paint::Solid(if source == "APK" {
            t.surface_raised
        } else {
            t.surface_raised.with_alpha(0.94)
        }),
        1.,
        t.stroke_strong,
    );
    let label = tokens::TextStyle {
        size: w * 0.31,
        line: h,
        tracking: 0.,
        ..text::LABEL_SM
    };
    ui.p.text_in(tab, &label, source, t.accent_text, 0.5);
}

impl Desktop {
    pub(super) fn prepare_android_menu(&mut self) {
        let visible = [
            self.skin.style.launcher_apks,
            self.skin.style.launcher_portable,
        ];
        if !visible.iter().any(|&on| on)
            || !self.skin.launcher.iter().any(|&i| {
                chrome::LAUNCH
                    .get(i)
                    .is_some_and(|entry| entry.kind == AppKind::Packages)
            })
        {
            self.android_menu = Catalog::default();
            return;
        }
        let language = self
            .ui
            .locale
            .active_tag()
            .unwrap_or(self.settings.language.key());
        if self
            .android_menu
            .refresh(self.sys.as_mut(), language, visible)
        {
            self.ui.anims.mark_active();
        }
    }

    pub(super) fn draw_menu_icon(&mut self, item: usize, r: Rect, rest: f32) {
        if let Some(native) = chrome::LAUNCH.get(item) {
            chrome::launch_icon(self, native, r, rest);
        } else if let Some(entry) = self.android_menu.slot(item).and_then(|s| s.tile.as_ref()) {
            if let Some(platform) = entry.platform {
                portable::artwork(&mut self.ui, r, platform, entry.icon.as_ref());
                return;
            }
            artwork(
                &mut self.ui,
                &entry.title,
                entry.icon.as_ref(),
                r,
                self.skin.style.icon_radius,
            );
        }
    }

    pub(super) fn open_android_review(&mut self, item: usize) -> Option<u64> {
        let slot = self.android_menu.slot(item)?;
        if self.sys.file_stamp(&slot.path) != Some(slot.stamp) {
            self.android_menu.revision = None;
            return None;
        }
        let path = slot.path.clone();
        Some(self.open(AppKind::Packages, Some(&path)))
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::DemoSystem;
    use orbita_apk::{Operation, Package};

    const WORDS: &[u8] = include_bytes!("../../../orbita-apk/tests/words/Words.apk");
    const ID: &str = "dev.orbita.words";
    const FIRST: usize = chrome::LAUNCH.len();

    fn installed() -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.sys
            .android_apply(
                Operation::Install,
                &Package::inspect(WORDS.to_vec()).unwrap(),
            )
            .unwrap();
        d
    }

    #[test]
    fn android_menu_desktop_query_and_enter_open_only_the_installed_file_review() {
        let mut d = installed();
        let mut f = FrameInput {
            width: 1024,
            height: 700,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        d.frame(&f);
        d.toggle_launcher();
        f.time += 0.3;
        d.frame(&f);
        f.text = ID.into();
        f.time += 0.3;
        d.frame(&f);
        assert!(d.windows.is_empty());
        f.text.clear();
        f.time += 0.3;
        f.keys.push(crate::input::KeyEvent {
            key: Key::Enter,
            down: true,
            mods: Default::default(),
        });
        d.frame(&f);
        assert!(!d.launcher.open);
        assert_eq!(d.windows.len(), 1);
        assert!(matches!(d.windows[0].app, App::Packages(_)));
        assert_eq!(d.sys.android_catalog().unwrap(), [ID]);
    }

    #[test]
    fn android_menu_badged_shortcuts_update_on_language_change_and_open_the_reviewer() {
        let mut d = installed();
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "de", [true, true]));
        let mut results = [0; CAPACITY];
        for term in ["wort", "android", ID, "apk"] {
            let mut count = 0;
            d.android_menu.append(&mut results, &mut count, term);
            assert_eq!(&results[..count], [FIRST]);
        }
        let path = installed_path(ID).unwrap();
        let key = d.android_menu.key(id("launch"), FIRST);
        d.sys.write_file("/home/user/file.txt", b"edit").unwrap();
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        assert_eq!(key, d.android_menu.key(id("launch"), FIRST));
        assert_eq!(
            d.android_menu
                .slot(FIRST)
                .unwrap()
                .tile
                .as_ref()
                .unwrap()
                .title,
            "Word count"
        );
        assert!(d.windows.is_empty());
        let review = d.open_android_review(FIRST).unwrap();
        assert_eq!(d.windows.len(), 1);
        assert!(matches!(d.windows[0].app, App::Packages(_)));
        assert_eq!(d.open_android_review(FIRST), Some(review));
        d.sys.write_file(&path, b"changed").unwrap();
        assert_eq!(d.open_android_review(FIRST), None);
        d.prepare_android_menu();
        assert_eq!(d.android_menu.len(), 0);
        d.sys.write_file(&path, WORDS).unwrap();
        d.prepare_android_menu();
        assert_ne!(key, d.android_menu.key(id("launch"), FIRST));
        assert_eq!(d.android_menu.len(), 1);
        d.skin.style.launcher_apks = false;
        d.prepare_android_menu();
        assert_eq!(d.android_menu.len(), 0);
    }
}

//! Explicit file and Android download flow. Web content can supply bytes, never a
//! path, package-manager operation, preselected confirmation or launch.
mod controls;
mod names;
pub(super) use names::ArchiveName;
mod queue;
use super::{DOWNLOADS, Tab};
use crate::{
    anim::Ease,
    apps::{AppCx, AppKind, Request},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{ButtonKind, ButtonSize, id2},
};
use alloc::{format, string::String};
pub(super) use queue::{Queue, candidate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Android {
    Incoming,
    Saved(u32),
}

impl Android {
    /// The catalog independently checks the archive, manifest, DEX profile
    /// and snapshot when the saved file is explicitly opened.
    pub(super) fn detect(mime: &str, path: &str, bytes: &[u8]) -> Option<Self> {
        let extension = path.split('#').next().is_some_and(|p| p.ends_with(".apk"));
        let candidate = matches!(
            mime,
            "application/vnd.android.package-archive" | "application/octet-stream"
        ) || extension
            && matches!(
                mime,
                "" | "application/zip" | "application/x-zip-compressed"
            );
        (candidate && orbita_apk::download_candidate(bytes)).then_some(Self::Incoming)
    }

    /// Reconstruct a generated name from digits instead of forwarding
    /// arbitrary strings from the user's editable download index.
    pub(super) fn saved(path: &str) -> Option<Self> {
        let raw = path
            .strip_prefix(DOWNLOADS)?
            .strip_prefix("/Orbita-")?
            .strip_suffix(".apk")?;
        if raw.starts_with('0') || raw.len() > 10 || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self::Saved(raw.parse().ok()?))
    }

    pub(super) fn request(self) -> Option<Request> {
        match self {
            Self::Incoming => None,
            Self::Saved(index) => Some(Request::Open(
                AppKind::Packages,
                Some(format!("{DOWNLOADS}/Orbita-{index}.apk")),
            )),
        }
    }
}

// This label is for display. Do not show queries, directory names,
// bidi overrides or misleading path separators in the download card.
fn remote_label(url: &str) -> Option<&str> {
    let label = url.split(['?', '#']).next()?.rsplit('/').next()?;
    (!label.is_empty()
        && label != "."
        && label != ".."
        && label.len() <= 255
        && label
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.+() ".contains(c)))
    .then_some(label)
}

impl super::Source {
    /// Release servers often redirect a readable file URL to a signed CDN
    /// path with an opaque ID. Prefer a name that agrees with the actual
    /// download kind. Never retain the signed query or use it as a name.
    pub(super) fn set_download_name(&mut self, final_url: &str, requested: Option<&str>) {
        // Prefer a readable package name over a redirect's opaque CDN id.
        // Treat binary archives as passive data, never as install requests.
        if matches!(self.kind, super::Media::Binary)
            && let Some(label) = [Some(final_url), requested]
                .into_iter()
                .flatten()
                .filter_map(remote_label)
                .find(|s| ArchiveName::parse(s, &self.bytes).is_some())
        {
            self.display_name = Some(label.into());
            return;
        }
        let ext = match self.kind {
            super::Media::Android(_) => Some("apk"),
            super::Media::Binary if self.archive => Some("zip"),
            super::Media::Binary => None,
            _ => return,
        };
        self.display_name = [Some(final_url), requested]
            .into_iter()
            .flatten()
            .filter_map(remote_label)
            .find(|label| {
                ext.is_none_or(|expected| {
                    label.rsplit_once('.').is_some_and(|(stem, suffix)| {
                        !stem.is_empty() && suffix.eq_ignore_ascii_case(expected)
                    })
                })
            })
            .map(Into::into);
    }
}

impl Tab {
    pub(super) fn download_card(&mut self, cx: &mut AppCx, pane: Rect, key: u64) {
        let Some(source) = self.source.as_ref() else {
            return;
        };
        let apk = match source.kind {
            super::Media::Android(state) => Some(state),
            _ => None,
        };
        let saved = source.saved.is_some();
        let size = source.bytes.len();
        let ui = &mut *cx.ui;
        let style = ui.views.browser;
        let l = self.language;
        let t = ui.theme;
        let transition = ui.anim(
            id2(key, 0x71),
            if saved { 1. } else { 0. },
            style.motion,
            Ease::Soft,
        );
        let bounds = pane.center_box(
            (pane.w - 24.).clamp(1., style.download_width),
            pane.h.min(254.),
        );
        let theme = style.address.color(t);
        ui.p.rect(bounds, style.home_radius, Paint::Solid(theme));
        ui.push_clip(bounds, style.home_radius);
        let body = bounds.inset_xy(14., 12.);
        let (rest, button) = body.split_bottom(48.);
        let (symbol, labels) = rest.split_top((rest.h - 94.).clamp(0., 74.));
        if symbol.h >= 32. {
            let d = symbol.h.min(54.);
            let surface = symbol.center_box(d, d);
            let ink = t.accent.mix(t.success, transition);
            ui.p.rect(surface, d * 0.34, Paint::Solid(ink.fade(0.13)));
            ui.icon_w(
                if saved {
                    Icon::ICheck
                } else if apk.is_some() || source.archive {
                    Icon::IArchive
                } else {
                    Icon::IDownload
                },
                surface.inset(d * 0.23),
                t.accent_text.mix(t.success, transition),
                1.15,
            );
        }
        let (title, mut info) = labels.split_top(36.);
        let caption = if apk.is_some() {
            l.text("Приложение Android", "Android application")
        } else if saved {
            l.text("Файл сохранён", "File saved")
        } else {
            l.text("Готово к сохранению", "Ready to save")
        };
        let title_text = ui.p.ellipsize(&text::TITLE_MD, caption, title.w.max(1.));
        ui.p.text_in(title, &text::TITLE_MD, &title_text, t.ink, 0.5);
        let label = source
            .saved
            .as_deref()
            .and_then(|path| path.rsplit('/').next())
            .or(source.display_name.as_deref())
            .unwrap_or_else(|| {
                if apk.is_some() {
                    l.text("Файл APK", "APK file")
                } else {
                    l.text("Файл", "File")
                }
            });
        let info_source: String = if apk.is_some() {
            l.text("Подпись не проверена", "Signature not verified")
                .into()
        } else if saved {
            l.text("Загрузки", "Downloads").into()
        } else if let Some(origin) = orbita_web::Address::parse(self.url()) {
            origin.host().into()
        } else {
            l.text("На устройстве", "On this device").into()
        };
        let status = format!(
            "{} {} · {}",
            size.div_ceil(1024),
            l.text("КиБ", "KiB"),
            info_source
        );
        for part in style.download.iter() {
            let (line, tail) = info.split_top(23.);
            info = tail;
            let caption = if part == 0 { label } else { &status };
            let clipped = ui.p.ellipsize(&text::BODY_SM, caption, line.w.max(1.));
            ui.p.text_in(line, &text::BODY_SM, &clipped, t.ink_muted, 0.5);
        }
        let (action, icon) = match (apk.is_some(), saved) {
            (true, true) => (l.text("Открыть карточку", "Review package"), Icon::IShield),
            (true, false) => (l.text("Сохранить APK", "Save APK"), Icon::IDownload),
            (false, true) => (l.text("Открыть папку", "Open folder"), Icon::IFolder),
            (false, false) => (l.text("Сохранить файл", "Save file"), Icon::IDownload),
        };
        let clicked = button.h >= 40.
            && ui
                .button(
                    id2(key, if saved { 0x73 } else { 0x72 }),
                    button.center_box(button.w.min(242.), 44.),
                    action,
                    ButtonKind::Primary,
                    ButtonSize::Lg,
                    Some(icon),
                )
                .clicked;
        ui.pop_clip();
        if clicked {
            if let Some(request) = apk.and_then(Android::request) {
                cx.requests.push(request);
            } else if saved && apk.is_none() {
                cx.requests
                    .push(Request::Open(AppKind::Files, Some(DOWNLOADS.into())));
            } else {
                self.save_notice(cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::design::Design;
    #[test]
    fn only_a_safe_display_name_survives_from_the_remote_url() {
        assert_eq!(
            remote_label("https://files.example.org/a/a-25.3.whl?token=bad#tail"),
            Some("a-25.3.whl")
        );
        assert_eq!(
            remote_label("https://example.org/a/доклад.pdf#part"),
            Some("доклад.pdf")
        );
        for path in [
            "https://example.org/",
            "../..",
            "a\\file",
            "%2fsecret",
            "file\u{202e}txt",
            "local\nname",
        ] {
            assert_eq!(remote_label(path), None);
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn direct_package_save_omits_search_and_keeps_mixed_case_collisions_intact() {
        use crate::apps::browser::Problem;
        use crate::system::DemoSystem;
        let mut sys = DemoSystem::boxed();
        let port = sys.as_mut();
        let mut tab = Tab::new(None, port);
        tab.history[0] = "https://files.example.org/b/pip-25.3-py3-none-any.whl?private=1#tail".into();
        let body = b"PK\x03\x04sample";
        assert_eq!(
            tab.accept(body.to_vec(), "application/octet-stream"),
            Err(Problem::Binary)
        );
        let first = format!("{DOWNLOADS}/Pip-25.3-py3-none-any.WHL");
        port.mkdir(DOWNLOADS).unwrap();
        port.write_file(&first, b"existing").unwrap();
        let next = tab.save(port).unwrap();
        assert_eq!(next, format!("{DOWNLOADS}/pip-25.3-py3-none-any (1).whl"));
        assert_eq!(port.read_file(&first).unwrap(), b"existing");
        assert_eq!(port.read_file(&next).unwrap(), body);
        let another = tab.save(port).unwrap();
        assert!(another.ends_with(" (2).whl"));
        assert_eq!(tab.downloads, [next, another]);
    }

    #[cfg(feature = "system")]
    #[test]
    fn a_saved_download_tracks_only_the_current_response() {
        use crate::apps::browser::Problem;
        use crate::system::DemoSystem;
        use alloc::vec;
        let mut sys = DemoSystem::boxed();
        let mut tab = Tab::new(None, sys.as_mut());
        tab.history[0] = "https://files.example.org/not-a-program.exe".into();
        assert_eq!(
            tab.accept(vec![5, 0, 2], "application/octet-stream"),
            Err(Problem::Binary)
        );
        assert!(tab.source.as_ref().unwrap().saved.is_none());
        let path = tab.save(sys.as_mut()).unwrap();
        assert_eq!(path, format!("{DOWNLOADS}/Orbita-1.bin"));
        assert_eq!(tab.source.as_ref().unwrap().saved.as_ref(), Some(&path));
        assert_eq!(sys.read_file(&path).unwrap(), [5, 0, 2]);
        assert_eq!(
            tab.accept(vec![8, 1, 2], "application/octet-stream"),
            Err(Problem::Binary)
        );
        assert!(tab.source.as_ref().unwrap().saved.is_none());
    }

    const SAMPLE: &[u8] = include_bytes!("../../../../orbita-apk/tests/transit/Transit.apk");
    const HTML: &str = include_str!("../../../../../assets/apps/browser/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/browser/v1/style.css");

    #[test]
    fn android_download_requires_the_directory_entry() {
        assert_eq!(
            Android::detect("application/octet-stream", "/a", SAMPLE),
            Some(Android::Incoming)
        );
        assert_eq!(
            Android::detect("", "/a.apk", SAMPLE),
            Some(Android::Incoming)
        );
        assert_eq!(Android::detect("application/zip", "/a.zip", SAMPLE), None);
        assert_eq!(Android::detect("text/html", "/a.apk", SAMPLE), None);
        assert_eq!(
            Android::detect("application/octet-stream", "/a.apk", &SAMPLE[..512]),
            None
        );
        let mut fake = SAMPLE.to_vec();
        for i in 0..fake.len() - 19 {
            if fake[i..].starts_with(b"AndroidManifest.xml") {
                fake[i] = b'B';
            }
        }
        assert_eq!(
            Android::detect("application/vnd.android.package-archive", "/a.apk", &fake),
            None
        );
    }

    #[cfg(feature = "system")]
    #[test]
    fn larger_archives_are_only_offered_after_a_complete_directory_check() {
        use crate::apps::browser::{MAX_DOCUMENT, Media, Problem};
        use crate::system::DemoSystem;
        use alloc::vec;

        // Insert an unreferenced block before the ZIP directory. Directory
        // validation is not a signature check or authority to install.
        let pos = SAMPLE.len() - 22;
        assert_eq!(&SAMPLE[pos..pos + 4], b"PK\x05\x06");
        let offset = u32::from_le_bytes(SAMPLE[pos + 16..pos + 20].try_into().unwrap()) as usize;
        let pad = orbita_apk::MAX_APK - SAMPLE.len();
        let mut bytes = SAMPLE[..offset].to_vec();
        bytes.resize(offset + pad, 0);
        bytes.extend_from_slice(&SAMPLE[offset..]);
        bytes[pos + pad + 16..pos + pad + 20]
            .copy_from_slice(&((offset + pad) as u32).to_le_bytes());
        let mut sys = DemoSystem::boxed();
        let mut tab = Tab::new(None, sys.as_mut());
        let mime = "application/vnd.android.package-archive";
        tab.history[0] = "https://example.org/package.apk?latest".into();
        assert_eq!(
            tab.accept(vec![1; MAX_DOCUMENT + 1], mime),
            Err(Problem::Limit)
        );
        assert_eq!(
            tab.accept(bytes[..bytes.len() - 1].to_vec(), mime),
            Err(Problem::Limit)
        );
        assert_eq!(tab.accept(bytes.clone(), "text/plain"), Err(Problem::Limit));
        assert_eq!(
            tab.accept(vec![0; bytes.len() + 1], mime),
            Err(Problem::Limit)
        );
        assert!(tab.source.is_none());
        assert_eq!(tab.accept(bytes, mime), Err(Problem::Binary));
        assert_eq!(
            tab.source.as_ref().unwrap().kind,
            Media::Android(Android::Incoming)
        );
        assert!(tab.downloads.is_empty());
        assert!(sys.android_catalog().unwrap().is_empty());
    }

    #[cfg(feature = "system")]
    #[test]
    fn apk_redirect_retains_only_a_matching_display_name() {
        use crate::apps::browser::{Media, Problem};
        let mut tab = Tab::blank(0);
        for (landing, requested, expected) in [
            (
                "d289b5-abad-4404?filename=ignore.apk",
                "HelloWorldSelfAware-1.1.0-android.apk?key=secret",
                Some("HelloWorldSelfAware-1.1.0-android.apk"),
            ),
            ("current.APK#v", "first.apk", Some("current.APK")),
            ("index.zip", "first.exe", None),
            ("d230", "fake\u{202e}.apk", None),
            ("d230", "%2fsecret.apk", None),
            ("d230", ".apk", None),
        ] {
            let end = format!("https://assets.example.org/id/{landing}");
            let start = format!("https://example.org/download/{requested}");
            tab.history[0] = end.clone();
            assert_eq!(
                tab.accept_from(SAMPLE.to_vec(), "application/octet-stream", Some(&start)),
                Err(Problem::Binary)
            );
            let source = tab.source.as_ref().unwrap();
            assert_eq!(tab.url(), end);
            assert_eq!(source.kind, Media::Android(Android::Incoming));
            assert_eq!(source.display_name.as_deref(), expected);
            assert_eq!(source.saved, None);
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn android_download_keeps_untrusted_urls_out_of_paths() {
        use crate::apps::browser::{Media, Problem};
        use crate::system::DemoSystem;
        use alloc::vec;
        let mut sys = DemoSystem::boxed();
        let mut tab = Tab::new(None, sys.as_mut());
        tab.history[0] = "https://example.org/a/../../mine.APK?name=../.orbita".into();
        assert_eq!(
            tab.accept(
                SAMPLE.to_vec(),
                "Application/Vnd.Android.Package-Archive; name=../.x"
            ),
            Err(Problem::Binary)
        );
        assert_eq!(
            tab.source.as_ref().unwrap().kind,
            Media::Android(Android::Incoming)
        );
        assert!(tab.downloads.is_empty());
        let saved = tab.save(sys.as_mut()).unwrap();
        assert_eq!(saved, format!("{DOWNLOADS}/Orbita-1.apk"));
        assert_eq!(sys.read_file(&saved).unwrap(), SAMPLE);
        assert_eq!(
            tab.source.as_ref().unwrap().kind,
            Media::Android(Android::Saved(1))
        );
        assert_eq!(
            tab.save(sys.as_mut()).unwrap(),
            format!("{DOWNLOADS}/Orbita-2.apk")
        );
        assert_eq!(
            tab.accept(vec![0, 1, 2], "application/vnd.android.package-archive"),
            Err(Problem::Binary)
        );
        assert!(tab.save(sys.as_mut()).unwrap().ends_with(".bin"));
        assert!(
            sys.read_file("/home/user/Android/dev.orbita.transit.apk")
                .is_err()
        );
    }

    #[test]
    fn android_only_canonical_downloads_reach_the_review() {
        assert!(Android::Incoming.request().is_none());
        for name in [
            "+1",
            "-1",
            "0001",
            "0",
            "../1",
            "1/../2",
            "3?x",
            "4%2e",
            "5.apk#x",
            "4294967296",
            "3\n",
        ] {
            assert!(Android::saved(&format!("{DOWNLOADS}/Orbita-{name}.apk")).is_none());
        }
        assert!(Android::saved("/home/user/Orbita-2.apk").is_none());
        let path = format!("{DOWNLOADS}/Orbita-7.apk");
        assert!(matches!(Android::saved(&path).and_then(Android::request),
            Some(Request::Open(AppKind::Packages,Some(p))) if p==path));
        assert_eq!(AppKind::document(&path), AppKind::Packages);
    }

    #[test]
    fn android_download_v1_requires_a_status_and_never_offers_a_launch_action() {
        let legacy = format!(
            "{}</main>",
            HTML.split_once("<nav id=\"browser-download\">").unwrap().0
        );
        let d = Design::parse(&legacy, &CSS.replace("--download-width: 392px;", "")).unwrap();
        assert_eq!(d.download_width, 392.);
        assert!(d.download.iter().eq([0, 1]));
        let missing = HTML.replace("<button data-action=\"status\"></button>", "");
        assert!(Design::parse(&missing, CSS).is_err());
        assert!(
            Design::parse(&HTML.replace("action=\"status\"", "action=\"launch\""), CSS).is_err()
        );
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--download-width: 392px;", "--download-width: 50px;")
            )
            .is_err()
        );
    }
}

//! Explicit Android download flow. Web content can supply bytes, never a
//! path, package-manager operation, preselected confirmation or launch.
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
use alloc::format;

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

impl Tab {
    pub(super) fn apk_card(
        &mut self,
        cx: &mut AppCx,
        pane: Rect,
        key: u64,
        state: Android,
        size: usize,
    ) {
        let ui = &mut *cx.ui;
        let style = ui.views.browser;
        let l = self.language;
        let t = ui.theme;
        let saved = matches!(state, Android::Saved(_));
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
                if saved { Icon::ICheck } else { Icon::IArchive },
                surface.inset(d * 0.23),
                t.accent_text.mix(t.success, transition),
                1.15,
            );
        }
        let (title, mut info) = labels.split_top(36.);
        let caption = l.text("Приложение Android", "Android application");
        let title_text = ui.p.ellipsize(&text::TITLE_MD, caption, title.w.max(1.));
        ui.p.text_in(title, &text::TITLE_MD, &title_text, t.ink, 0.5);
        let label = match state {
            Android::Incoming => self.url().split(['?', '#']).next().unwrap_or("").into(),
            Android::Saved(index) => format!("Orbita-{index}.apk"),
        };
        let status = format!(
            "{} {} · {}",
            size.div_ceil(1024),
            l.text("КиБ", "KiB"),
            l.text("Подпись не проверена", "Signature not verified")
        );
        for part in style.download.iter() {
            let (line, tail) = info.split_top(23.);
            info = tail;
            let caption = if part == 0 { &label } else { &status };
            let clipped = ui.p.ellipsize(&text::BODY_SM, caption, line.w.max(1.));
            ui.p.text_in(line, &text::BODY_SM, &clipped, t.ink_muted, 0.5);
        }
        let (action, icon) = if saved {
            (l.text("Открыть карточку", "Review package"), Icon::IShield)
        } else {
            (l.text("Сохранить APK", "Save APK"), Icon::IDownload)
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
            if let Some(request) = state.request() {
                cx.requests.push(request);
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

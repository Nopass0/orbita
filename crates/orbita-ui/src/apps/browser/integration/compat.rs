//! Offline static replay for scripts/web-compat.py. Only the entry page
//! and stylesheets prevalidated by the collector are visible. There is no
//! live network, JavaScript realm, image, video or audio request.
use super::*;
use orbita_web::{Address, BrowserRequest, CorsOrigin};

pub(super) struct StaticSite {
    pub styles: BTreeMap<String, Vec<u8>>,
    pub denied: usize,
}

impl StaticSite {
    pub fn allowed(&self, url: &str, request: BrowserRequest<'_>) -> bool {
        let Some(dest) = Address::parse(url) else {
            return false;
        };
        let origin_ok = match request {
            BrowserRequest::Asset(page, id) if id != 0 => {
                Address::parse(page).is_some_and(|owner| owner.same_origin(&dest))
            }
            BrowserRequest::Anonymous(page) => Address::parse(page)
                .and_then(|owner| CorsOrigin::between(&owner, &dest))
                .is_some(),
            _ => false,
        };
        origin_ok && self.styles.contains_key(url)
    }
}

#[test]
#[ignore = "scripts/web-compat.py supplies a temporary bounded text-only fixture"]
fn static_replay() {
    use alloc::string::ToString;
    use std::{env, fs, path::PathBuf, time::Instant};
    let root = PathBuf::from(env::var_os("ORBITA_STATIC_SITE").expect("run scripts/web-compat.py"));
    let urls: Vec<String> =
        serde_json::from_slice(&fs::read(root.join("urls.json")).unwrap()).unwrap();
    assert!((1..=5).contains(&urls.len()));
    let mut site = StaticSite {
        styles: BTreeMap::new(),
        denied: 0,
    };
    let page = Address::parse(&urls[0]).unwrap();
    assert!(page.secure());
    let html = fs::read(root.join("0")).unwrap();
    assert!((1..=2 * 1024 * 1024).contains(&html.len()));
    for (i, url) in urls.iter().enumerate().skip(1) {
        let css = fs::read(root.join(i.to_string())).unwrap();
        assert!((1..=256 * 1024).contains(&css.len()));
        site.styles
            .insert(Address::parse(url).unwrap().into_string(), css);
    }
    let mut sys = Broker {
        site: Some(site),
        ..Default::default()
    };
    let mut tab = Tab::blank(1);
    tab.history[0] = page.into_string();
    tab.prefs.record = false;
    tab.prefs.images = false;
    tab.prefs.scripts = false;
    let bytes = html.len();
    let started = Instant::now();
    tab.accept(html, "text/html")
        .expect("HTML rejected by native parser");
    drain(&mut tab, &mut sys);
    assert!(tab.problem.is_none());
    assert!(sys.routes.is_empty() && sys.posts.is_empty() && sys.ranges.is_empty());
    let doc = &mut tab.document;
    let scripts = doc.tree.nodes.iter().filter(|n| n.tag == "script").count();
    std::println!(
        "HTML {} bytes, {} DOM nodes, {} applied stylesheets, {} requests omitted, {} inert scripts, parse/collect {:.2} ms",
        bytes,
        doc.tree.nodes.len(),
        doc.styles.len(),
        sys.site.as_ref().unwrap().denied,
        scripts,
        started.elapsed().as_secs_f64() * 1e3
    );
    if urls[0] == "https://source.example/" {
        assert_eq!(doc.styles.len(), 1);
    }
    let mut ui = Ui::new();
    let mut blank = true;
    for (w, h, coarse) in [(1100, 700, false), (390, 810, true), (930, 390, true)] {
        let started = Instant::now();
        let view = css::Viewport {
            width: w as f32,
            height: h as f32,
            coarse,
            ratio: 1.,
            dark: coarse,
            ..Default::default()
        };
        doc.prepare(view).expect("native CSS rejected");
        let mut layout = Layout::default();
        layout
            .reflow(doc, &mut ui.p.fonts, view.width, 100)
            .expect("native layout rejected");
        assert!(layout.height.is_finite());
        std::println!(
            "{} x {}: {} boxes, {} text fragments, {:.0}px document, CSS/layout {:.2} ms",
            w,
            h,
            layout.boxes.len(),
            layout.fragments.len(),
            layout.height,
            started.elapsed().as_secs_f64() * 1e3
        );
        blank &= layout.fragments.is_empty();
    }
    tab.cancel(&mut sys);
    assert!(
        !blank,
        "no static body text was visible, site may require JS, consent or an application shell"
    );
}

//! The trusted phone strip follows the current layout, including CSS and
//! preference changes. A site can tint it but cannot paint a control in it.
use super::*;
use crate::{Color, tokens::ThemeMode};

fn close(color: Color, wanted: u32) {
    let expected = Color::rgb_hex(wanted);
    for (a, b) in color.to_array().into_iter().zip(expected.to_array()) {
        assert!((a - b).abs() <= 1.5 / 255., "{color:?} vs {expected:?}");
    }
}

#[test]
fn phone_status_matches_scrolling_css_clipping_gradients_and_active_library() {
    let mut t = start(
        r##"<style>
    html,body{margin:0;padding:0;background:#efefef}
    header{height:110px;background:#083e52} section{height:1300px;background:#ffd1a4}
    span{display:block;width:90px;height:18px;background:blue}
    </style><header><span>A</span></header><section>B</section>"##,
    );
    let mut ui = Ui::new();
    let mut sys = Broker::default();
    ui.touch = true;
    ui.look.animations = false;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    let (top, bottom) = t.phone_colors(&ui);
    close(top, 0x083e52);
    close(bottom, 0xffd1a4);
    t.inspect_toggle(&mut ui, 1, None);
    assert_eq!(t.phone_colors(&ui), (top, ui.views.browser.inspect_fill.color(ui.theme)));
    t.inspect_toggle(&mut ui, 1, None);
    assert_eq!(t.phone_colors(&ui), (top, bottom));
    t.scroll = 230.;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    close(t.phone_colors(&ui).0, 0xffd1a4);
    t.panel = Panel::History;
    let d = ui.views.browser;
    assert_eq!(
        t.phone_colors(&ui),
        (d.bar.color(ui.theme), d.paper.color(ui.theme))
    );
    t.panel = Panel::Page;
    t.navigate(location::HOME, &mut sys);
    assert!(t.colors.is_none());
    let mut gradient = start(
        r##"<style>body{margin:0;background:linear-gradient(180deg,#0481aa,#112244)}</style><p>Short page</p>"##,
    );
    frame(&mut gradient, &mut sys, &mut ui, 390, None, false);
    let (top, bottom) = gradient.phone_colors(&ui);
    close(top, 0x0481aa);
    close(bottom, 0x112244);
}

#[test]
fn first_valid_phone_hint_tracks_media_and_live_changes() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r##"<head><meta name="theme-color" content="bad-value">
    <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#091115">
    <meta name="THEME-COLOR" id="current" content="#f5dd00">
    <style>body{margin:0;background:#d5e8fe}button{width:200px;height:62px}</style></head>
    <button type="button" id="update">Set</button><script>
    document.getElementById("update").addEventListener("click",()=>{
        document.getElementById("current").setAttribute("content","#a25296");
    });</script>"##,
    );
    let mut ui = Ui::new();
    let mut sys = Broker::default();
    ui.touch = true;
    ui.look.animations = false;
    ui.theme.mode = ThemeMode::Dark;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    drain(&mut t, &mut sys);
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    close(t.phone_colors(&ui).0, 0x091115);
    ui.theme.mode = ThemeMode::Light;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    close(t.phone_colors(&ui).0, 0xf5dd00);
    close(t.phone_colors(&ui).1, 0xd5e8fe);
    let p = button(&t, &ui, "update").center();
    click(&mut t, &mut sys, &mut ui, 390, p);
    drain(&mut t, &mut sys);
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    close(t.phone_colors(&ui).0, 0xa25296);
    t.prefs.css = false;
    assert_eq!(
        t.phone_colors(&ui).0,
        ui.views.browser.paper.color(ui.theme)
    );
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0);
}

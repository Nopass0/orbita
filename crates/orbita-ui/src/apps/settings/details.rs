//! Data and actions for Settings pages whose content depends on the host.
#[cfg(feature = "test-kit")]
mod bluetooth;
use super::*;
use crate::{
    apps::{AppKind, draw_app_icon},
    shell::sound::Source,
    system::EthernetInfo,
};

fn heading(cx: &mut AppCx, a: Rect, page: Section) {
    let lang = cx.settings.language;
    let title = cx.ui.locale.section(page.key(), page.title(lang));
    cx.ui.p.text_in(
        Rect { h: 34., ..a },
        &text::TITLE_LG,
        title,
        cx.ui.theme.ink,
        0.,
    );
}

fn device_icon(ui: &mut Ui, rect: Rect, icon: Icon, color: Color) {
    ui.p.rect(
        rect,
        rect.w * 0.28,
        Paint::linear(145., color.mix(Color::WHITE, 0.18), color),
    );
    ui.icon(icon, rect.inset(rect.w * 0.17), Color::WHITE);
}

fn properties(eth: &EthernetInfo, lang: Language) -> [(&'static str, &str); 6] {
    let missing = lang.text("Нет", "None");
    [
        (lang.text("Интерфейс", "Interface"), eth.device.as_str()),
        ("MAC", eth.mac.as_str()),
        (
            if eth.dhcp { "IPv4 · DHCP" } else { "IPv4" },
            eth.address.as_deref().unwrap_or(missing),
        ),
        (
            lang.text("Шлюз", "Gateway"),
            eth.gateway.as_deref().unwrap_or(missing),
        ),
        ("DNS", eth.dns.as_deref().unwrap_or(missing)),
        ("IPv6", eth.ipv6.as_deref().unwrap_or(missing)),
    ]
}

impl SettingsApp {
    pub(super) fn network(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        heading(cx,a,Section::Network);
        let mut y=a.y+46.;
        let spacing=cx.ui.settings_design.spacing;
        for section in cx.ui.settings_design.network.iter() {
            let g=Rect::new(a.x,y,a.w,78.);
            match section {
                "vpn" if cx.sys.vpn(crate::system::vpn::Access(())).is_some()=>{
                    if vpn::Panel::shortcut(cx,g) { self.change(cx,Some(Section::Security)); }
                    y+=g.h+spacing;
                }
                "ethernet"=>{y=Self::ethernet(cx,g);continue;}
                "nearby"=>{
                    if let Some(status)=cx.sys.nearby().map(|link|link.status()).filter(|s|s.online) {
                        Self::nearby(cx,g,&status);
                        y+=g.h+spacing;
                    }
                }
                "wireless"=>{y+=Self::wireless(cx,g)+spacing;continue;}
                "airplane"|"cellular"=>{
                    let Some(r)=cx.stats.devices.radio else {continue};
                    group(cx.ui,g);
                    if section=="airplane" {
                        let mut on=r.airplane;
                        let (label, control)=g.split_right(76.);
                        let detail=if r.busy {Some(lang.text("Обновление…","Updating…"))}
                            else if r.call.is_some(){Some(lang.text("Завершите вызов","End the call first"))}
                            else{Some(lang.text("Сотовая связь","Cellular radio"))};
                        row_label(cx.ui,label,g.y+7.,lang.text("Режим полёта","Airplane mode"),detail);
                        if r.busy||r.call.is_some(){
                            cx.ui.icon(Icon::IPlane,control.center_box(24.,24.),t.ink_muted);
                        } else if cx.ui.toggle(cx.id("radio-off"),control.center_box(46.,26.),&mut on).clicked{
                            cx.requests.push(Request::Mobile(orbita_mobile::Action::Airplane(on)));
                        }
                    } else {
                        let label=crate::shell::indicators::radio_text(r,lang);
                        device_icon(cx.ui,Rect::new(g.x+14.,y+17.,44.,44.),Icon::ISignal,t.accent);
                        let (_,row)=g.split_left(48.);
                        let title=if r.simulated{lang.text("SIM в виртуальной машине","Virtual SIM")}else{lang.text("Мобильная сеть","Mobile network")};
                        row_label(cx.ui,row,g.y+7.,title,Some(&label));
                    }
                    y+=g.h+spacing;
                }
                _=>{}
            }
        }
    }

    pub(super) fn network_height(cx:&mut AppCx)->f32{
        let spacing=cx.ui.settings_design.spacing;
        let mut total=46.;
        for section in cx.ui.settings_design.network.iter() {
            total+=match section{
                "vpn" if cx.sys.vpn(crate::system::vpn::Access(())).is_some()=>78.+spacing,
                "ethernet"=>84.+spacing+if cx.sys.ethernet().is_some(){308.+spacing}else{0.},
                "nearby" if cx.sys.nearby().is_some_and(|link|link.status().online)=>78.+spacing,
                "wireless"=>Self::wireless_height(cx)+spacing,
                "airplane"|"cellular" if cx.stats.devices.radio.is_some()=>78.+spacing,
                _=>0.,
            };
        }
        total
    }

    fn ethernet(cx:&mut AppCx,a:Rect)->f32{
        let t=cx.ui.theme;
        let lang=cx.settings.language;
        let eth = cx.sys.ethernet();
        let top = Rect::new(a.x, a.y, a.w, 84.);
        group(cx.ui, top);
        let icon = Rect::new(top.x + 16., top.y + 20., 44., 44.);
        device_icon(cx.ui, icon, Icon::IGlobe, t.accent);
        let mut text = Rect::new(icon.right(), top.y, top.w - 60., 64.);
        let mut y = top.bottom() + cx.ui.settings_design.spacing;
        if let Some(eth) = eth.as_ref() {
            let label = if eth.up {
                lang.text("Канал активен", "Link up")
            } else {
                lang.text("Нет соединения", "Link down")
            };
            text.w -= 48.;
            row_label(cx.ui, text, top.y + 10., "Ethernet", Some(label));
            let rows = properties(eth, lang);
            if cx
                .ui
                .icon_button(
                    cx.id("copy-link-info"),
                    Rect::new(top.right() - 56., top.y + 20., 44., 44.),
                    Icon::ICopy,
                    false,
                )
                .clicked
            {
                use core::fmt::Write;
                let mut info = alloc::string::String::new();
                for (key, value) in rows {
                    let _ = writeln!(info, "{key}  {value}");
                }
                if cx.ui.clipboard.set_text(&info).is_ok() {
                    cx.notify(Notice::new(
                        "Ethernet",
                        lang.text("Параметры скопированы", "Details copied"),
                        Status::Success,
                    ));
                }
            }
            let details = Rect::new(a.x, y, a.w, 308.);
            group(cx.ui, details);
            for (i, (key, value)) in rows.into_iter().enumerate() {
                let sy = details.y + 4. + 50. * i as f32;
                if i > 0 {
                    divider(cx.ui, details, sy);
                }
                let k = Rect::new(a.x + 16., sy, 100., 50.);
                let v = Rect::new(k.right() + 6., sy, a.w - 138., 50.);
                cx.ui.p.text_in(k, &text::BODY_SM, key, t.ink_muted, 0.);
                cx.ui.p.text_in(v, &text::MONO_SM, value, t.ink, 1.);
                if cx.ui.hovering(v) && cx.ui.p.measure(&text::MONO_SM, value) > v.w {
                    cx.ui.show_tooltip(value, v);
                }
            }
            y = details.bottom() + cx.ui.settings_design.spacing;
        } else {
            let state = cx.sys.network();
            let state = if state == "нет сети" {
                lang.text("Нет подключения", "Not connected")
            } else {
                &state
            };
            row_label(
                cx.ui,
                text,
                top.y + 10.,
                lang.text("Сетевой интерфейс", "Network interface"),
                Some(state),
            );
        }
        y
    }

    fn nearby(cx:&mut AppCx,g:Rect,status:&orbita_mobile::nearby::Status) {
        use orbita_mobile::nearby::Mode;
        let l=cx.settings.language;
        let t=cx.ui.theme;
        group(cx.ui,g);
        let key=cx.id("nearby-share");
        let response=cx.ui.interact(key,g);
        let hover=cx.ui.hover_t(key,response.hovered || response.down);
        let (art,body)=g.split_left(52.);
        let (label,end)=body.split_right(36.);
        let detail=match status.mode {
            None=>l.text("Bluetooth или USB", "Bluetooth or USB"),
            Some(Mode::Usb) if !status.cable=>l.text("USB · подключите кабель", "USB · connect cable"),
            Some(Mode::Usb)=>l.text("USB · виртуальный кабель", "USB · virtual cable"),
            Some(Mode::Bluetooth)=>l.text("Bluetooth · виртуальная сеть", "Bluetooth · virtual link"),
        };
        device_icon(cx.ui,art.center_box(40.,40.),Icon::IShare,t.accent);
        row_label(cx.ui,label,g.y+7.,l.text("Передача рядом","Share nearby"),Some(detail));
        cx.ui.icon(Icon::IChevR,end.center_box(18.,18.),t.ink_muted.mix(t.accent,hover));
        if response.clicked{cx.requests.push(Request::Nearby(None));}
    }

    fn wireless_height(_cx:&AppCx)->f32{
        #[cfg(feature = "test-kit")]
        if _cx.sys.bluetooth().both() {return 208.;}
        144.
    }

    fn wireless(cx:&mut AppCx,a:Rect)->f32{
        let lang=cx.settings.language;
        let group_rect = Rect::new(a.x, a.y, a.w, Self::wireless_height(cx));
        group(cx.ui, group_rect);
        for (index, title) in [WIFI_LABEL, "Bluetooth"].into_iter().enumerate() {
            let top = group_rect.y + 8. + 64. * index as f32;
            if index > 0 {
                divider(cx.ui, group_rect, top);
            }
            #[cfg(feature = "test-kit")]
            if index==1 && bluetooth::rows(cx,group_rect,top) {continue;}
            if index==1 && cx.sys.nearby().is_some_and(|link|link.status().online) {
                let row=Rect::new(group_rect.x,top,group_rect.w,64.);
                row_label(cx.ui,row,top,title,Some(lang.text("Передача рядом · в ВМ","Nearby sharing · VM")));
                cx.ui.icon(Icon::IChevR,row.split_right(40.).1.center_box(18.,18.),cx.ui.theme.ink_muted);
                if cx.ui.interact(cx.id("bt-share"),row).clicked{cx.requests.push(Request::Nearby(None));}
                continue;
            }
            row_label(
                cx.ui,
                group_rect,
                top,
                title,
                Some(lang.text("Драйвер не подключён", "No driver attached")),
            );
        }
        group_rect.h
    }

    pub(super) fn notifications(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        heading(cx, a, Section::Notifications);
        let g = Rect::new(a.x, a.y + 46., a.w, 136.);
        group(cx.ui, g);
        let mut y = g.y + 4.;
        let note = if g.w < 424. {
            lang.text("Сохранять в истории", "Keep in history")
        } else {
            lang.text("Уведомления остаются в истории", "Keep messages in history")
        };
        row_label(
            cx.ui,
            Rect { w: g.w - 68., ..g },
            y,
            lang.text("Не беспокоить", "Do not disturb"),
            Some(note),
        );
        cx.ui.toggle(
            cx.id("dnd"),
            Rect::new(g.right() - 60., y + 19., 44., 26.),
            &mut cx.settings.dnd,
        );
        y += 64.;
        divider(cx.ui, g, y);
        let label = if g.w < 410. {
            lang.text("Пробный баннер", "Test banner")
        } else {
            lang.text("Проверить уведомления", "Test notifications")
        };
        row_label(cx.ui, Rect { w: g.w - 130., ..g }, y, label, None);
        let button = Rect::new(g.right() - 130., y + 12., 114., 40.);
        if cx
            .ui
            .button(
                cx.id("notify"),
                button,
                lang.text("Показать", "Preview"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                None,
            )
            .clicked
        {
            cx.notify(Notice::new(
                lang.text("Тест уведомлений", "Notification test"),
                lang.text(
                    "Сообщение появилось в центре управления",
                    "Message added to control center",
                ),
                Status::Info,
            ));
        }
        let title = lang.text("Баннеры и звуки приложений", "App banners and sounds");
        cx.ui.p.text_in(
            Rect::new(a.x + 4., g.bottom() + 14., a.w - 8., 36.),
            &text::TITLE_SM,
            title,
            t.ink,
            0.,
        );
        let list = Rect::new(a.x, g.bottom() + 58., a.w, 328.);
        group(cx.ui, list);
        for (i, source) in Source::ALL.into_iter().skip(1).enumerate() {
            let kind = match source {
                Source::Files => AppKind::Files,
                Source::Terminal => AppKind::Terminal,
                Source::Editor => AppKind::Editor,
                Source::Browser => AppKind::Browser,
                Source::Video => AppKind::Video,
                Source::System => continue,
            };
            let y = list.y + 4. + i as f32 * 64.;
            if i > 0 {
                divider(cx.ui, list, y);
            }
            let tile = Rect::new(list.x + 16., y + 16., 32., 32.);
            draw_app_icon(cx.ui, kind, tile, false);
            let locale = cx.ui.locale.clone();
            let tx = tile.right() + 14.;
            cx.ui.p.text_in(
                Rect::new(tx, y, list.right() - tx - 74., 64.),
                &text::LABEL_MD,
                locale.app(kind, lang),
                t.ink,
                0.,
            );
            let mask = 1u8 << i;
            let mut on = cx.settings.quiet_apps & mask == 0;
            cx.ui.toggle(
                id2(cx.id("alert"), i as u64),
                Rect::new(list.right() - 60., y + 19., 44., 26.),
                &mut on,
            );
            if on {
                cx.settings.quiet_apps &= !mask;
            } else {
                cx.settings.quiet_apps |= mask;
            }
        }

        use crate::shell::native_notices::Channel;
        let notices = Rect::new(a.x, list.bottom() + 55., a.w, 264.);
        cx.ui.p.text_in(Rect::new(a.x + 8., list.bottom() + 17., a.w - 16., 26.),
            &text::LABEL_MD, lang.text("Разрешить уведомления", "Allow notifications"), t.ink_muted, 0.);
        group(cx.ui, notices);
        for (i, (source, label)) in [
            (Some(Channel::Telegram), "Telegram · Linux"),
            (Some(Channel::Linux), lang.text("Другие приложения Linux", "Other Linux apps")),
            (Some(Channel::Orbita), lang.text("Пакеты Orbita", "Orbita packages")),
            (None, lang.text("Приложения Android", "Android apps")),
        ].into_iter().enumerate() {
            let y = notices.y + 4. + i as f32 * 64.;
            if i > 0 { divider(cx.ui, notices, y); }
            let tile = Rect::new(notices.x + 16., y + 16., 32., 32.);
            let bit = if let Some(source) = source {
                source.draw(cx.ui, tile);
                source.bit()
            } else {
                draw_app_icon(cx.ui, AppKind::Packages, tile, false);
                crate::shell::APK_NOTICES
            };
            let w = (notices.w - 138.).max(1.);
            let label = cx.ui.p.ellipsize(&text::LABEL_MD, label, w);
            cx.ui.p.text_in(Rect::new(notices.x + 62., y, w, 64.), &text::LABEL_MD, &label, t.ink, 0.);
            let mut on = cx.settings.blocked_notices & bit == 0;
            cx.ui.toggle(id2(cx.id("native-alert"), i as u64),
                Rect::new(notices.right() - 60., y + 19., 44., 26.), &mut on);
            if on { cx.settings.blocked_notices &= !bit; }
            else { cx.settings.blocked_notices |= bit; }
        }
    }

    pub(super) fn security(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        heading(cx, a, Section::Security);
        let mut top = a.y + 46.;
        if cx.sys.vpn(crate::system::vpn::Access(())).is_some() {
            let r = Rect::new(a.x, top, a.w, self.vpn.height());
            self.vpn.draw(cx,r);
            top = r.bottom() + cx.ui.settings_design.spacing;
        }
        let first = Rect::new(a.x, top, a.w, 88.);
        group(cx.ui, first);
        let tile = Rect::new(first.x + 16., first.y + 22., 44., 44.);
        device_icon(cx.ui, tile, Icon::ILock, t.accent);
        let message = if a.w < 400. {
            l.text("Проверяйте источник", "Verify the source")
        } else {
            l.text(
                "Проверяйте источник пакета до установки",
                "Verify the source before installation",
            )
        };
        row_label(
            cx.ui,
            Rect {
                x: tile.right(),
                w: first.w - 60.,
                ..first
            },
            first.y + 12.,
            l.text("Приложения", "Applications"),
            Some(message),
        );
        let g = Rect::new(
            a.x,
            first.bottom() + cx.ui.settings_design.spacing,
            a.w,
            212.,
        );
        group(cx.ui, g);
        let rows = [
            (
                l.text("Изоляция", "Isolation"),
                l.text("Для пользовательских процессов", "User-mode processes"),
                "Ring 3",
                Status::Info,
            ),
            (
                l.text("Обновления", "Updates"),
                l.text("Из папки /pkg", "From /pkg"),
                l.text("Вручную", "Manual"),
                Status::Info,
            ),
            (
                l.text("Издатель", "Publisher"),
                l.text("Подпись не проверяется", "Signature not checked"),
                l.text("Неизвестен", "Unknown"),
                Status::Warning,
            ),
        ];
        for (i, (title, sub, value, st)) in rows.into_iter().enumerate() {
            let y = g.y + 4. + 68. * i as f32;
            if i > 0 {
                divider(cx.ui, g, y);
            }
            let line = Rect::new(g.x + 16., y + 8., g.w - 32., 26.);
            cx.ui.p.text_in(
                Rect {
                    w: line.w - 134.,
                    ..line
                },
                &text::LABEL_MD,
                title,
                t.ink,
                0.,
            );
            status_word(cx.ui, line, st, value);
            cx.ui.p.text_in(
                Rect { y: y + 33., ..line },
                &text::BODY_SM,
                sub,
                t.ink_muted,
                0.,
            );
        }
        let target = Rect::new(g.x, g.bottom() + 14., g.w, 44.);
        if cx
            .ui
            .button(
                cx.id("manage-apps"),
                target,
                l.text("Управление приложениями", "Manage apps"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                Some(Icon::IArchive),
            )
            .clicked
        {
            cx.requests.push(Request::Open(AppKind::Packages, None));
        }
    }


}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_rows_only_publish_the_lease_and_addresses_received() {
        let mut device = EthernetInfo {
            device: "eth".into(),
            up: true,
            dhcp: false,
            mac: "00:11:22:33:44:55".into(),
            address: None,
            gateway: None,
            dns: None,
            ipv6: None,
        };
        assert_eq!(properties(&device, Language::English)[2], ("IPv4", "None"));
        device.dhcp = true;
        device.address = Some("192.0.2.40/24".into());
        device.dns = Some("192.0.2.1".into());
        let rows = properties(&device, Language::Russian);
        assert_eq!(rows[2], ("IPv4 · DHCP", "192.0.2.40/24"));
        assert_eq!(rows[4], ("DNS", "192.0.2.1"));
        assert_eq!(rows[5], ("IPv6", "Нет"));
    }
}

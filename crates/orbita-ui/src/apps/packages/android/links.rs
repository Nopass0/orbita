//! ACTION_VIEW and DownloadManager from DEX are requests to the user.
//! Display only canonical web addresses, and submit the very same string to
//! the normal browser after a separate tap on the trusted sheet.
use super::*;
use orbita_web::Address;
mod returning;

pub(super) struct Prompt {
    destination: Address,
    embedded: Option<(bool, bool)>,
    download: Option<orbita_apk::Download>,
    returned: Option<(orbita_apk::BrowserReply, f64)>,
    opened: Option<f64>,
    offset: f32,
    layout: Option<Layout>,
}

struct Layout {
    width: f32,
    gap: f32,
    lang: Language,
    rows: Vec<Row>,
    height: f32,
}

struct Row {
    style: TextStyle,
    content: String,
    y: f32,
    kind: Ink,
}

#[derive(Clone, Copy)]
enum Ink {
    Body,
    Destination,
    Secondary,
    Warning,
}

impl Layout {
    // Cache paragraph breaks across frames, including the longest allowed
    // path. Unlike a title bar, this sheet must show every URL character.
    fn build(
        cx: &mut AppCx,
        width: f32,
        package: &str,
        url: &Address,
        embedded: Option<(bool, bool)>,
        download: Option<&orbita_apk::Download>,
        returned: Option<&orbita_apk::BrowserReply>,
    ) -> Self {
        let lang = cx.settings.language;
        let mut height = 0.;
        let mut rows = Vec::new();
        let mut add = |value: &str, style: TextStyle, kind: Ink, before: f32| {
            height += before;
            for (l, r) in cx.ui.p.fonts.wrap(&style, value, width) {
                rows.push(Row {
                    style,
                    content: value[l..r].into(),
                    y: height,
                    kind,
                });
                height += style.line;
            }
        };
        let gap = cx.ui.views.packages.gap;
        add(url.authority(), text::TITLE_LG, Ink::Destination, 0.);
        let where_to = returned.map_or(url.as_str(), orbita_apk::BrowserReply::endpoint);
        add(where_to, text::MONO_MD, Ink::Body, gap);
        add(
            if returned.is_some() {
                lang.text("Получатель ответа", "Reply recipient")
            } else {
                lang.text("Запрос от приложения Android", "Requested by Android app")
            },
            text::LABEL_13,
            Ink::Secondary,
            gap * 2.,
        );
        add(package, text::BODY_MD, Ink::Body, 2.);
        if let Some((javascript, storage)) = embedded {
            let scripting = if javascript {
                lang.text("JavaScript включён", "JavaScript enabled")
            } else {
                lang.text("JavaScript выключен", "JavaScript disabled")
            };
            let data = if storage {
                lang.text("Хранилище до закрытия", "Temporary storage")
            } else {
                lang.text("Хранилище выключено", "Storage disabled")
            };
            add(
                &format!("{scripting} · {data}"),
                text::BODY_SM,
                Ink::Body,
                gap,
            );
        }
        if let Some(request) = download
            && (request.title.is_some() || request.description.is_some())
        {
            add(
                lang.text("Описание от приложения", "App description"),
                text::LABEL_13,
                Ink::Secondary,
                gap * 2.,
            );
            for label in [request.title.as_deref(), request.description.as_deref()]
                .into_iter()
                .flatten()
            {
                add(label, text::BODY_SM, Ink::Secondary, 2.);
            }
        }
        let (note, ink) = if returned.is_some() {
            (lang.text(
                "Сайт передаст ответ этому приложению один раз. Продолжайте, если сами начали переход.",
                "This site will send its reply to the app once. Continue only if you started this request.",
            ), Ink::Secondary)
        } else if download.is_some() {
            (lang.text(
                "Сайт может перенаправить на другой сервер HTTPS. Сохранение и установку APK нужно подтвердить отдельно.",
                "The site may redirect to another HTTPS server. Saving and installing the APK each need your confirmation.",
            ), Ink::Secondary)
        } else if embedded.is_some() && url.secure() {
            (lang.text("Разрешение только для этого сайта и только до закрытия. Файлы, загрузки и история браузера недоступны.",
                       "Allow this site only until the view closes. No file access, downloads or browser history."), Ink::Secondary)
        } else if url.secure() {
            (lang.text(
                "Сайт получит адрес ссылки. Сохранение файла потребует отдельного подтверждения.",
                "The site will receive the link address. Saving a file requires separate confirmation.",
            ), Ink::Secondary)
        } else {
            (
                lang.text(
                    "Соединение HTTP не защищено. Открывайте ссылку только на знакомом сайте.",
                    "This HTTP connection is not secure. Only open links to sites you trust.",
                ),
                Ink::Warning,
            )
        };
        add(note, text::BODY_SM, ink, gap * 2.);
        Self {
            width,
            gap,
            lang,
            rows,
            height,
        }
    }
}

fn destination(raw: &str) -> Option<Address> {
    // The browser removes fragments for network requests. Do not silently
    // lose an anchor or include it in the contact information we display.
    if raw.contains('#') || raw.contains(char::is_whitespace) {
        return None;
    }
    Address::parse(raw)
}

fn transition(elapsed: f64, duration: f32, animations: bool) -> f32 {
    if !animations {
        return 1.;
    }
    let remaining = 1. - (elapsed as f32 / duration.max(0.01)).clamp(0., 1.);
    1. - remaining * remaining * remaining
}

impl Packages {
    pub(crate) fn take_android_download(
        &mut self,
        sys: &dyn SystemPort,
        sequence: u64,
    ) -> Option<ConfirmedDownload> {
        let app = &mut self.android;
        let grant = app.approved_download.take()?;
        if app.sequence != sequence || !matches!(app.page, Page::Running { .. }) {
            return None;
        }
        app.receiver.as_ref()?.current_id(sys)?;
        Some(grant)
    }
}

impl Android {
    pub(super) fn request_link(&mut self, cx: &mut AppCx, raw: &str) {
        self.request_destination(cx, raw, None);
    }

    pub(super) fn request_destination(
        &mut self,
        cx: &mut AppCx,
        raw: &str,
        download: Option<&orbita_apk::Download>,
    ) {
        if !cx.focused || self.link.is_some() || self.offer.is_some() {
            return;
        }
        let lang = cx.settings.language;
        let address = destination(raw).filter(|url| {
            download.is_none_or(|request| url.secure() && request.url.as_ref() == raw)
        });
        let reason = if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .is_none()
        {
            lang.text(
                "Приложение изменилось. Откройте его заново.",
                "The app changed. Open it again.",
            )
        } else if let Some(destination) = address {
            self.link = Some(Prompt {
                destination,
                embedded: None,
                download: download.cloned(),
                returned: None,
                opened: None,
                offset: 0.,
                layout: None,
            });
            self.link_transition(cx);
            return;
        } else if download.is_some() {
            lang.text(
                "Нужна ссылка на APK по HTTPS.",
                "Enter a direct HTTPS link to an APK.",
            )
        } else {
            lang.text(
                "Нужна полная ссылка HTTP или HTTPS без логина, пароля и фрагмента.",
                "Enter a full HTTP or HTTPS link without a login, password or fragment.",
            )
        };
        cx.notify(
            Notice::new(
                lang.text("Ссылка не открыта", "Link not opened"),
                reason,
                Status::Warning,
            )
            .from_app(AppKind::Packages),
        );
    }

    fn link_transition(&mut self, cx: &mut AppCx) {
        self.sequence = self.sequence.wrapping_add(1);
        self.entered = None;
        self.armed_at = cx.ui.now + 0.32;
        if cx.focused {
            cx.ui.focus = None;
            cx.ui.active = None;
            cx.ui.hide_keyboard = true;
        }
        cx.ui.anims.mark_active();
    }

    pub(super) fn link_ui(&mut self, cx: &mut AppCx, body: Rect) {
        let Some(mut prompt) = self.link.take() else {
            return;
        };
        let package = self.receiver.as_ref().and_then(|r| r.current_id(cx.sys));
        if !cx.focused
            || cx.ui.input.pressed(Key::Escape)
            || prompt
                .returned
                .as_ref()
                .is_some_and(|(_, end)| cx.ui.now > *end)
        {
            self.link_transition(cx);
            return;
        }
        let Some(package) = package else {
            self.link_transition(cx);
            let lang = cx.settings.language;
            cx.notify(
                Notice::new(
                    lang.text("Переход отменён", "Navigation cancelled"),
                    lang.text("Приложение изменилось", "The app changed"),
                    Status::Warning,
                )
                .from_app(AppKind::Packages),
            );
            return;
        };
        match prompt.render(cx, body, package, self.sequence) {
            Some(allow) => {
                self.link_transition(cx);
                if !allow {
                    return;
                }
                if let Some((reply, _)) = prompt.returned {
                    if let Err(error) = self.resolve_return(cx, reply) {
                        self.set(Page::Failed(error));
                    }
                } else if prompt.download.is_some() {
                    self.approved_download = Some(ConfirmedDownload(prompt.destination));
                    cx.requests
                        .push(Request::AndroidDownload(cx.wid, self.sequence));
                } else if let Page::Running { activity, .. } = &self.page
                    && prompt.destination.secure()
                    && let Some(route) = activity.browser_route(prompt.destination.as_str())
                {
                    self.approved_visit = Some((prompt.destination, route));
                    cx.requests
                        .push(Request::AndroidVisit(cx.wid, self.sequence));
                } else {
                    cx.requests.push(Request::Open(
                        AppKind::Browser,
                        Some(prompt.destination.into_string()),
                    ));
                }
            }
            None => self.link = Some(prompt),
        }
    }
}

impl Prompt {
    pub(super) fn embedded(request: &orbita_apk::WebRequest) -> Option<Self> {
        Some(Self {
            destination: destination(&request.url)?,
            embedded: Some((request.javascript, request.dom_storage)),
            download: None,
            returned: None,
            opened: None,
            offset: 0.,
            layout: None,
        })
    }

    pub(super) fn url(&self) -> &Address {
        &self.destination
    }

    pub(super) fn render(
        &mut self,
        cx: &mut AppCx,
        body: Rect,
        package: &str,
        sequence: u64,
    ) -> Option<bool> {
        let now = cx.ui.now;
        let born = *self.opened.get_or_insert(now);
        let age = now - born;
        let t = cx.ui.theme;
        let style = cx.ui.views.packages;
        let lang = cx.settings.language;
        let gap = style.gap;
        let pad = style.inset;
        let button = style.button;
        let progress = transition(age, style.duration, cx.ui.look.animations);
        if age < 0.45 || progress < 1. {
            cx.ui.anims.mark_active();
        }
        cx.ui.p.rect(body, 0., Paint::Solid(style.surface(t)));
        let w = (body.w - gap * 2.).clamp(1., 500.);
        let line_width = (w - 2. * pad - 14.).max(1.);
        if self
            .layout
            .as_ref()
            .is_none_or(|l| l.width != line_width || l.lang != lang || l.gap != gap)
        {
            self.layout = Some(Layout::build(
                cx,
                line_width,
                package,
                &self.destination,
                self.embedded,
                self.download.as_ref(),
                self.returned.as_ref().map(|(reply, _)| reply),
            ));
            self.offset = 0.;
        }
        let layout = self.layout.as_ref()?;
        // Never carry a pressed button or an old scroll animation through
        // text reflow, a rotation or a change of the installed language.
        let geometry = (u64::from(body.w.to_bits()) << 32) | u64::from(body.h.to_bits());
        let sequence = id2(id2(sequence, geometry), lang as u64);
        let fixed = pad * 2. + style.control + gap * 3. + button;
        let h = (body.h - 2. * gap).clamp(1., fixed + layout.height);
        let card = body
            .center_box(w, h)
            .translate(Vec2::new(0., style.distance * (1. - progress)));
        let inner = card.inset(pad);
        cx.ui.push_clip(body, 0.);
        cx.ui.p.push_opacity(0.42 + 0.58 * progress);
        cx.ui
            .p
            .rect(card, style.radius, Paint::Solid(style.sheet(t)));
        let (head, rest) = inner.split_top(style.control);
        let (space, buttons) = rest.split_bottom(button);
        let room = inner.w >= 190. && space.h >= 60. + gap * 3.;
        let end = if room {
            let (emblem, heading) = head.split_left(style.control);
            cx.ui.p.rect(
                emblem,
                style.control * 0.5,
                Paint::Solid(t.accent.fade(0.14)),
            );
            cx.ui.icon(
                if self.download.is_some() {
                    Icon::IDownload
                } else {
                    Icon::IGlobe
                },
                emblem.inset(style.control * 0.24),
                t.accent_text,
            );
            let heading = heading.split_left(gap).1;
            let title = if self.returned.is_some() {
                lang.text("Вернуться в приложение?", "Return to app?")
            } else if self.download.is_some() {
                lang.text("Загрузить APK?", "Download APK?")
            } else if self.embedded.is_some() {
                lang.text("Открыть в приложении?", "Open inside the app?")
            } else if heading.w < 200. {
                lang.text("Открыть ссылку?", "Open link?")
            } else {
                lang.text("Открыть в браузере?", "Open in browser?")
            };
            view::text_line(cx.ui, heading, &text::TITLE_MD, title, t.ink, 0.);
            let area = Rect {
                y: space.y + gap * 1.5,
                h: space.h - gap * 3.,
                ..space
            };
            let key = id2(cx.id("android-link-text"), sequence);
            let y = cx.ui.scroll(key, area, layout.height, &mut self.offset);
            cx.ui.push_clip(area, 0.);
            for line in &layout.rows {
                let top = line.y - y;
                if top + line.style.line <= 0. || top >= area.h {
                    continue;
                }
                let ink = match line.kind {
                    Ink::Body => t.ink,
                    Ink::Destination => t.accent_text,
                    Ink::Secondary => t.ink_muted,
                    Ink::Warning => t.danger,
                };
                cx.ui.p.text_in(
                    Rect::new(area.x, area.y + top, line_width, line.style.line),
                    &line.style,
                    &line.content,
                    ink,
                    0.,
                );
            }
            cx.ui.pop_clip();
            y.min(self.offset) + area.h + 0.5 >= layout.height
        } else {
            view::text_line(
                cx.ui,
                head,
                &text::BODY_SM,
                lang.text("Увеличьте окно", "Enlarge the window"),
                t.ink,
                0.,
            );
            false
        };
        let ready = end && progress >= 1. && age >= 0.45;
        let width = if room {
            (buttons.w - gap) * 0.5
        } else {
            buttons.w.max(1.)
        };
        let confirm = if self.returned.is_some() {
            lang.text("Передать", "Send reply")
        } else if self.download.is_some() {
            lang.text("Скачать", "Download")
        } else {
            lang.text("Открыть", "Open")
        };
        let mut action = None;
        let mut x = buttons.x;
        // Use the installed packages layout. No HTML action may skip consent.
        for choice in style.review.iter() {
            let (id, label, kind) = match choice {
                0 => (
                    "android-link-cancel",
                    lang.text("Отмена", "Cancel"),
                    ButtonKind::Neutral,
                ),
                2 if ready => ("android-link-open", confirm, ButtonKind::Primary),
                2 if room => (
                    "android-link-wait",
                    if end {
                        confirm
                    } else {
                        lang.text("Прокрутите", "Scroll down")
                    },
                    ButtonKind::Neutral,
                ),
                _ => continue,
            };
            if cx
                .ui
                .button(
                    id2(cx.id(id), sequence),
                    Rect {
                        x,
                        w: width,
                        ..buttons
                    },
                    label,
                    kind,
                    ButtonSize::Md,
                    None,
                )
                .clicked
                && (choice == 0 || ready)
            {
                action = Some(choice == 2);
            }
            x += width + gap;
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_http_addresses_can_reach_the_prompt() {
        for url in [
            "/home/user/app.apk",
            "file:///a.apk",
            "javascript:alert(1)",
            "apk://install",
            "intent://example",
            "https://alice:secret@example.com/a.apk",
            "https://example.com/a.apk#anchor",
            " https://example.com/",
            "https://example.com/two words",
            "https://example.com\r\n/next",
        ] {
            assert!(destination(url).is_none(), "{url}");
        }
        let address = destination("https://EXAMPLE.com:443/file.apk?p=%20").unwrap();
        assert!(address.secure());
        assert_eq!(address.as_str(), "https://example.com/file.apk?p=%20");
        assert!(
            !destination("http://10.0.2.2:8312/test.apk")
                .unwrap()
                .secure()
        );
    }

    #[cfg(feature = "system")]
    #[test]
    fn apk_download_labels_follow_the_actual_origin_and_owner() {
        use crate::{shell::Desktop, system::DemoSystem};
        let mut desktop = Desktop::new(DemoSystem::boxed());
        let mut requests = Vec::new();
        let mut cx = AppCx {
            ui: &mut desktop.ui,
            sys: desktop.sys.as_mut(),
            settings: &mut desktop.settings,
            stats: &desktop.stats,
            requests: &mut requests,
            focused: true,
            wid: 88,
        };
        let url = destination("https://real.example/pkg.apk").unwrap();
        let message = orbita_apk::Download {
            url: Arc::from(url.as_str()),
            title: Some(Arc::from("system.example")),
            description: Some(Arc::from("other.apk")),
        };
        let layout = Layout::build(
            &mut cx,
            440.,
            "dev.orbita.details",
            &url,
            None,
            Some(&message),
            None,
        );
        assert_eq!(layout.rows[0].content, "real.example");
        assert!(matches!(layout.rows[0].kind, Ink::Destination));
        assert_eq!(layout.rows[1].content, url.as_str());
        let position = |name: &str| layout.rows.iter().position(|r| r.content == name).unwrap();
        for label in ["system.example", "other.apk"] {
            let index = position(label);
            assert!(position("dev.orbita.details") < index);
            assert!(matches!(layout.rows[index].kind, Ink::Secondary));
        }
        assert!(cx.requests.is_empty());
    }

    #[test]
    fn entrance_has_a_finite_steady_state_and_can_be_disabled() {
        assert_eq!(transition(0., 0.24, true), 0.);
        assert_eq!(transition(0.12, 0.24, true), 0.875);
        assert_eq!(transition(0.24, 0.24, true), 1.);
        assert_eq!(transition(3., 0.24, true), 1.);
        assert_eq!(transition(0., 0.24, false), 1.);
    }
}

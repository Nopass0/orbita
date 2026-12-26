//! Metadata for the failed top-level request. Details refer to the public
//! authority and a stable transport code only, never a query or raw error.
use super::{ButtonKind, ButtonSize, Icon, Paint, Problem, Rect, Ui, id2, network::Details, text};
use crate::{anim::Ease, apps::browser::transport};
use alloc::{format, string::String};
use orbita_abi::appearance::Language;
use orbita_web::Address;

pub(super) struct Failure {
    site: Address,
    code: String,
    info: Details,
    language: Language,
}

impl Failure {
    pub(super) fn from(error: &Problem, url: &str, language: Language) -> Option<Self> {
        let site = Address::parse(url)?;
        let l = language;
        let (code, info) = match error {
            Problem::Status(status) => {
                let (title, hint) = match status {
                    403 => (
                        l.text("Сайт отказал в доступе", "Site denied access"),
                        l.text("Сервер ответил HTTP 403", "Server returned HTTP 403"),
                    ),
                    404 => (
                        l.text("Страница не найдена", "Page not found"),
                        l.text("Проверьте адрес страницы", "Check the page address"),
                    ),
                    429 => (
                        l.text("Слишком много запросов", "Too many requests"),
                        l.text("Подождите и повторите", "Wait before trying again"),
                    ),
                    _ => (
                        l.text("Ошибка ответа сайта", "Site response error"),
                        l.text("Проверьте адрес и повторите", "Check the address and retry"),
                    ),
                };
                (
                    format!("HTTP {status}"),
                    Details {
                        title,
                        hint,
                        icon: Icon::IGlobe,
                    },
                )
            }
            Problem::Transport(reason) => (
                String::from(transport::category(reason)),
                super::network::explain(reason, l).unwrap_or(Details {
                    title: l.text("Сайт не открылся", "Unable to open site"),
                    hint: l.text("Проверьте сеть и повторите", "Check the network and retry"),
                    icon: Icon::IWifi,
                }),
            ),
            _ => return None,
        };
        Some(Self {
            site,
            code,
            info,
            language,
        })
    }

    pub(super) fn draw(
        &self,
        ui: &mut Ui,
        area: Rect,
        scope: u64,
        open: &mut bool,
        elapsed: Option<u32>,
    ) -> bool {
        let t = ui.theme;
        let l = self.language;
        let key = id2(scope, 0x4e6574);
        let compact = area.h < 222.;
        let edge = if ui.touch { 42. } else { 36. };
        let height = if compact { 58. + edge } else { 114. + edge };
        let extra = (area.h - height).clamp(0., 78.);
        let reveal = ui.anim(id2(key, 1), if *open { 1. } else { 0. }, 0.15, Ease::Soft);
        let panel = area.center_box(area.w.min(410.), (height + extra * reveal).min(area.h));
        let part = if compact {
            panel
        } else {
            let (top, rest) = panel.split_top(56.);
            ui.p.rect(
                top.center_box(48., 48.),
                20.,
                Paint::Solid(t.accent.fade(0.105)),
            );
            ui.icon(self.info.icon, top.center_box(25., 25.), t.accent_text);
            rest
        };
        let (title, rest) = part.split_top(30.);
        ui.p.text_in(title, &text::TITLE_MD, self.info.title, t.ink, 0.5);
        let (hint, rest) = rest.split_top(28.);
        let show_inline = *open && extra < 58.;
        ui.p.text_in(
            hint,
            &text::BODY_SM,
            if show_inline {
                &self.code
            } else {
                self.info.hint
            },
            t.ink_muted,
            0.5,
        );
        if rest.h < 26. {
            return false;
        }
        let (buttons, extra_rect) = rest.split_top(edge);
        let pair = buttons.center_box(buttons.w.min(286.), buttons.h);
        let (retry, more) = pair.split_left(pair.w * 0.5);
        let icons = pair.w >= 248.;
        let reload = ui
            .button(
                id2(scope, 8),
                retry.inset_xy(3., 0.),
                l.text("Повторить", "Retry"),
                ButtonKind::Primary,
                ButtonSize::Sm,
                icons.then_some(Icon::IRefresh),
            )
            .clicked;
        let label = if *open {
            l.text("Скрыть", "Hide")
        } else {
            l.text("Сведения", "Details")
        };
        if ui
            .button(
                key,
                more.inset_xy(3., 0.),
                label,
                ButtonKind::Neutral,
                ButtonSize::Sm,
                icons.then_some(Icon::IInfo),
            )
            .clicked
        {
            *open = !*open;
            ui.anims.mark_active();
        }
        if reveal > 0. && extra >= 58. {
            let card = extra_rect.split_top(8. * reveal).1.inset_xy(5., 0.);
            ui.push_clip(card, 12.);
            ui.p.push_opacity(reveal);
            ui.p.rect(card, 12., Paint::Solid(t.ink.fade(0.045)));
            let body = card.inset_xy(8., 0.);
            let (domain, code) = body.split_top(body.h * 0.5);
            ui.p.text_in(domain, &text::LABEL_MD, self.site.authority(), t.ink, 0.5);
            let detail;
            let diagnostic = if let Some(ms) = elapsed {
                detail = format!("{}  ·  {ms} {}", self.code, l.text("мс", "ms"));
                detail.as_str()
            } else {
                self.code.as_str()
            };
            ui.p.text_in(code, &text::MONO_SM, diagnostic, t.ink_muted, 0.5);
            ui.p.pop_opacity();
            ui.pop_clip();
        }
        reload
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_web::network::DNS_TIMEOUT;

    #[test]
    fn site_http_proxy_dns_and_tls_keep_distinct_codes_and_omit_url_secrets() {
        for l in [Language::English, Language::Russian] {
            let status = |err: Problem| {
                Failure::from(&err, "https://api.example:456/page?private=token#abc", l).unwrap()
            };
            let blocked = status(Problem::Transport(
                "Прокси запретил соединение с сайтом".into(),
            ));
            let refused = status(Problem::Status(403));
            assert_eq!(blocked.site.authority(), "api.example:456");
            assert_ne!(blocked.info.title, refused.info.title);
            assert_eq!(blocked.code, "PROXY_CONNECT_403");
            assert_eq!(refused.code, "HTTP 403");
            assert_eq!(
                status(Problem::Transport(DNS_TIMEOUT.into())).code,
                "DNS_TIMEOUT"
            );
            assert_eq!(
                status(Problem::Transport("Некорректное сообщение TLS".into())).code,
                "TLS"
            );
            assert_eq!(
                status(Problem::Transport("Истёк срок действия сертификата".into())).code,
                "TLS_CERTIFICATE"
            );
            let opaque = status(Problem::Transport("private response".into()));
            assert_eq!(opaque.code, "NETWORK");
            assert!(!opaque.info.hint.contains("private"));
            assert!(
                Failure::from(&Problem::Transport("missing".into()), "/home/user/file", l)
                    .is_none()
            );
        }
    }

    #[test]
    fn details_reveal_and_hide_without_triggering_retry_on_phone_and_desktop() {
        use crate::{FrameInput, Vec2, input::MouseButtons};
        for (width, touch) in [(320, true), (480, true), (896, false)] {
            let issue = Failure::from(
                &Problem::Transport("Прокси запретил соединение с сайтом".into()),
                "https://example.test/?filter=private",
                Language::Russian,
            )
            .unwrap();
            let mut ui = Ui::new();
            ui.touch = touch;
            ui.look.animations = false;
            let mut open = false;
            let paint = |ui: &mut Ui, open: &mut bool, cursor: Option<Vec2>, down: bool| {
                let input = FrameInput {
                    time: ui.now + 0.25,
                    width,
                    height: 436,
                    scale: 1.,
                    mouse: cursor,
                    buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                    ..Default::default()
                };
                ui.begin(&input);
                let retry = issue.draw(
                    ui,
                    Rect::new(0., 0., width as f32, 436.),
                    73,
                    open,
                    Some(194),
                );
                ui.end();
                ui.p.end_frame();
                let (frame, atlas) = ui.p.frame_and_atlas();
                let mut renderer = crate::gfx::soft::SoftRenderer::new(width, 436);
                let mut pixels = alloc::vec![0u32;(width*436)as usize];
                renderer.render(frame, atlas, &mut pixels, width as usize);
                (retry, pixels)
            };
            let fresh = paint(&mut ui, &mut open, None, false).1;
            for target in [true, false] {
                let y = 218. + 43. - if open { 39. } else { 0. };
                let at = Some(Vec2::new(width as f32 / 2. + 71., y));
                assert!(!paint(&mut ui, &mut open, at, true).0);
                assert!(!paint(&mut ui, &mut open, at, false).0);
                let current = paint(&mut ui, &mut open, None, false).1;
                assert_eq!(open, target);
                let changed = fresh
                    .iter()
                    .zip(current.iter())
                    .filter(|(a, b)| a != b)
                    .count();
                if open {
                    assert!(changed > 2500);
                } else {
                    assert!(changed < 500);
                }
            }
            let retry = Some(Vec2::new(width as f32 / 2. - 71., 261.));
            assert!(!paint(&mut ui, &mut open, retry, true).0);
            assert!(paint(&mut ui, &mut open, retry, false).0);
            assert!(!open);
        }
    }
}

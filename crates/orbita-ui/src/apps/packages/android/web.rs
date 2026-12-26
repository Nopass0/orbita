//! A granted WebView belongs to exactly one foreground Activity and installed
//! APK snapshot. Neither the DEX side nor the fetched page owns this header.
use super::*;
use crate::apps::browser::WebView;

pub(super) struct Surface {
    page: WebView,
    origin: String,
}

impl Surface {
    pub(super) fn draw(
        &mut self,
        cx: &mut AppCx,
        area: Rect,
        app: &mut Activity,
        editors: &mut runner::Editors,
    ) {
        let t = cx.ui.theme;
        let style = cx.ui.views.packages;
        let (header, body) = area.split_top(style.control);
        cx.ui
            .p
            .rect(header, style.radius, Paint::Solid(style.sheet(t)));
        let (icon, label) = header.split_left(style.control);
        cx.ui.icon(
            Icon::IGlobe,
            icon.inset(style.control * 0.24),
            t.accent_text,
        );
        let ink = if self.origin.starts_with("https://") {
            t.ink
        } else {
            t.danger
        };
        view::text_line(cx.ui, label, &text::MONO_MD, &self.origin, ink, 0.);
        editors.embedded(cx, body.split_top(style.gap).1, app, &mut self.page);
    }
}

impl Android {
    pub(in crate::apps::packages) fn cancel_web(&mut self, sys: &mut dyn SystemPort) {
        self.web_prompt = None;
        if let Some(mut view) = self.web.take() {
            view.page.cancel(sys);
        }
    }

    pub(in crate::apps::packages) fn poll_web(&mut self, sys: &mut dyn SystemPort) -> bool {
        let Some(surface) = self.web.as_mut() else {
            return false;
        };
        if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(sys))
            .is_none()
        {
            self.cancel_web(sys);
            self.set(Page::Failed(Error::Storage));
            return true;
        }
        surface.page.poll(sys)
    }

    pub(super) fn web_consent(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        let Page::Running { activity, .. } = &self.page else {
            return false;
        };
        let Some(request) = activity.web_request() else {
            return false;
        };
        if self.web.is_some() {
            return false;
        }
        if !cx.focused {
            self.web_prompt = None;
            cx.ui.p.rect(
                body,
                0.,
                Paint::Solid(cx.ui.views.packages.surface(cx.ui.theme)),
            );
            return true;
        }
        let Some(package) = self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)) else {
            self.set(Page::Failed(Error::Storage));
            return true;
        };
        if self.web_prompt.is_none() {
            self.web_prompt = links::Prompt::embedded(request);
            self.sequence = self.sequence.wrapping_add(1);
            cx.ui.focus = None;
            cx.ui.active = None;
            cx.ui.hide_keyboard = true;
        }
        let Some(prompt) = self.web_prompt.as_mut() else {
            self.set(Page::Failed(Error::Framework));
            return true;
        };
        let consent = if cx.ui.input.pressed(Key::Escape) {
            Some(false)
        } else {
            prompt.render(cx, body, package, self.sequence)
        };
        if let Some(allow) = consent {
            cx.ui.active = None;
            cx.ui.focus = None;
            self.sequence = self.sequence.wrapping_add(1);
            cx.ui.anims.mark_active();
            if !allow {
                self.event(cx, Event::Back);
                return true;
            }
            let url = prompt.url();
            let scheme = if url.secure() { "https" } else { "http" };
            let origin = format!("{scheme}://{}", url.authority());
            let Some(page) = WebView::open(
                url.as_str(),
                cx.sys,
                cx.settings,
                cx.ui.touch,
                request.javascript,
                request.dom_storage,
            ) else {
                self.set(Page::Failed(Error::Framework));
                return true;
            };
            self.web = Some(Surface { page, origin });
            self.web_prompt = None;
            self.entered = None;
        }
        true
    }
}

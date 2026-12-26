//! The caller remains the original running APK. No app is selected by
//! a page-provided ID, editable path or a public scheme lookup.
use super::*;
use crate::apps::browser::AndroidAnswer;
use orbita_apk::{BrowserReply, BrowserRoute};

impl Packages {
    pub(crate) fn take_android_visit(
        &mut self,
        sys: &dyn SystemPort,
        generation: u64,
    ) -> Option<(Address, BrowserRoute)> {
        let app = &mut self.android;
        let grant = app.approved_visit.take()?;
        if generation != app.sequence || !matches!(app.page, Page::Running { .. }) {
            return None;
        }
        app.receiver.as_ref()?.current_id(sys)?;
        Some(grant)
    }

    pub(crate) fn offer_android_answer(
        &mut self,
        sys: &dyn SystemPort,
        answer: AndroidAnswer,
        now: f64,
    ) -> bool {
        let app = &mut self.android;
        if app.sequence != answer.generation
            || !answer.origin.secure()
            || now > answer.deadline
            || app
                .receiver
                .as_ref()
                .and_then(|r| r.current_id(sys))
                .is_none()
            || !matches!(&app.page, Page::Running { activity, .. }
                if activity.depth() == 1 && activity.camera_request().is_none() && activity.media_request().is_none())
            || app.link.is_some()
            || app.offer.is_some()
            || app.archive.is_some()
            || app.web.is_some()
            || app.web_prompt.is_some()
            || app.visibility.is_some()
        {
            return false;
        }
        app.sequence = app.sequence.wrapping_add(1);
        app.entered = None;
        app.armed_at = now + 0.45;
        app.link = Some(Prompt {
            destination: answer.origin,
            embedded: None,
            download: None,
            returned: Some((answer.reply, answer.deadline)),
            opened: None,
            offset: 0.,
            layout: None,
        });
        true
    }
}

impl Android {
    pub(super) fn resolve_return(
        &mut self,
        cx: &mut AppCx,
        reply: BrowserReply,
    ) -> Result<(), Error> {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return Err(Error::Changed);
        };
        activity.browser_reply(reply)?;
        if activity.needs_save() {
            cx.sys.android_save(activity)?;
        }
        *editors = runner::Editors::default();
        self.offsets.push(self.scroll);
        self.scroll = 0.;
        Ok(())
    }
}

#[cfg(all(test, feature = "system"))]
mod tests;

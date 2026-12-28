//! One immutable APK, one foreground recipient, one optional handoff.
//! Bytecode cannot name a local path or call the system's install operation.
use super::*;
use crate::system::FileSnapshot;

pub(super) struct Selection {
    source: String,
    stamp: FileSnapshot,
    owner: drops::Recipient,
    target: Option<FileSnapshot>,
    // None while the exact same snapshot is shown in Page::Review.
    file: Option<Box<Package>>,
}

impl Selection {
    pub(super) fn new(
        source: String,
        stamp: FileSnapshot,
        owner: drops::Recipient,
        file: Package,
        target: Option<FileSnapshot>,
    ) -> Self {
        Self {
            source,
            stamp,
            owner,
            target,
            file: Some(Box::new(file)),
        }
    }

    fn current(&self, sys: &dyn SystemPort) -> bool {
        self.owner.current_id(sys).is_some() && sys.share_snapshot(&self.source) == Some(self.stamp)
    }
}

impl Android {
    pub(super) fn revoke_archive(&mut self) {
        if self.archive.take().is_none() {
            return;
        }
        if let Page::Running { activity, .. } = &mut self.page {
            activity.revoke_media();
        } else {
            // Never detach the invalidated guard from an actionable review.
            self.set(Page::Failed(Error::Changed));
        }
    }

    pub(super) fn check_archive(&mut self, cx: &AppCx) {
        let Some(bound) = &self.archive else {
            return;
        };
        let current = match &self.page {
            Page::Running { activity, .. } => bound.file.is_some() && activity.retains_archive(),
            Page::Review {
                source,
                installed: false,
                deleting: false,
                ..
            } => bound.file.is_none() && *source == bound.source,
            _ => false,
        };
        if !cx.focused || !current || !bound.current(cx.sys) {
            self.revoke_archive();
        }
    }

    pub(super) fn handoff_archive(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let mut bound = self.archive.take().ok_or(Error::Changed)?;
        if !cx.focused
            || !bound.current(cx.sys)
            || self.offer.is_some()
            || self.picker.is_some()
            || self.link.is_some()
            || self.visibility.is_some()
            || self.web_prompt.is_some()
            || self.web.is_some()
        {
            return Err(Error::Changed);
        }
        let package = bound.file.take().ok_or(Error::Changed)?;
        package.installable()?;
        let tag = cx
            .ui
            .locale
            .active_tag()
            .unwrap_or(cx.settings.language.key());
        let package = package.with_language(tag);
        let logo = package
            .icon()
            .and_then(|png| icon_pack::android(png, package.icon_background()));
        self.set(Page::Review {
            package,
            source: bound.source.clone(),
            logo,
            installed: false,
            deleting: false,
            target: bound.target,
        });
        self.archive = Some(bound);
        self.armed_at = cx.ui.now + 0.55;
        cx.ui.focus = None;
        cx.ui.active = None;
        cx.ui.hide_keyboard = true;
        Ok(())
    }
}

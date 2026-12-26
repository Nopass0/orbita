//! QUERY_ALL_PACKAGES is a one-launch disclosure of the current profile's
//! APK names and versions. No DEX runs while this system sheet is open.
use super::*;
use crate::system::FileSnapshot;
use orbita_apk::{MAX_INSTALLED, VisiblePackage};

pub(super) struct Consent {
    owner_path: String,
    owner: FileSnapshot,
    opened: f64,
    reading: Option<Vec<String>>,
    visible: Vec<VisiblePackage>,
    checked: Vec<(String, FileSnapshot)>,
}

enum Decision {
    Allow,
    OwnerOnly,
    Close,
}

impl Consent {
    pub(super) fn begin(path: String, cx: &mut AppCx) -> Result<Self, Error> {
        let owner = cx.sys.share_snapshot(&path).ok_or(Error::Changed)?;
        cx.ui.active = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
        cx.ui.anims.mark_active();
        Ok(Self {
            owner_path: path,
            owner,
            opened: cx.ui.now,
            reading: None,
            visible: Vec::new(),
            checked: Vec::new(),
        })
    }

    // Read one bounded manifest on each frame. Never launch, load the
    // other packages' preferences, or expose their archive bytes to DEX.
    fn advance(&mut self, sys: &mut dyn SystemPort) -> Result<bool, Error> {
        let Some(names) = self.reading.as_mut() else {
            return Ok(false);
        };
        if let Some(id) = names.pop() {
            let path = installed_path(&id).ok_or(Error::Changed)?;
            if path != self.owner_path {
                let stamp = sys.share_snapshot(&path).ok_or(Error::Changed)?;
                let (info, _) = sys.android_metadata(&path)?;
                if info.id != id || sys.share_snapshot(&path) != Some(stamp) {
                    return Err(Error::Changed);
                }
                self.visible.push(VisiblePackage::from_info(&info)?);
                self.checked.push((path, stamp));
            }
            return Ok(false);
        }
        if !self
            .checked
            .iter()
            .all(|(path, stamp)| sys.share_snapshot(path) == Some(*stamp))
        {
            return Err(Error::Changed);
        }
        Ok(true)
    }

    fn render(&self, cx: &mut AppCx, body: Rect, id: &str, sequence: u64) -> Option<Decision> {
        let t = cx.ui.theme;
        let design = cx.ui.views.packages;
        let lang = cx.settings.language;
        let age = (cx.ui.now - self.opened).max(0.);
        let progress = if cx.ui.look.animations {
            (age as f32 / design.duration.max(0.01)).min(1.)
        } else {
            1.
        };
        let ready = age >= 0.5 && progress >= 1.;
        if !ready || self.reading.is_some() {
            cx.ui.anims.mark_active();
        }
        cx.ui.p.rect(body, 0., Paint::Solid(design.surface(t)));
        let card = body
            .center_box(
                (body.w - 20.).clamp(1., 475.),
                (body.h - 20.).clamp(1., 315.),
            )
            .translate(Vec2::new(
                0.,
                design.distance * (1. - progress) * (1. - progress),
            ));
        let width = (card.w - 26.).max(1.);
        let fits =
            width >= 290. && card.h >= 300. && cx.ui.p.ellipsize(&text::BODY_MD, id, width) == id;
        let line = |y, h| Rect::new(card.x + 13., card.y + y, width, h);
        cx.ui.push_clip(body, 0.);
        cx.ui.p.push_opacity(progress);
        cx.ui
            .p
            .rect(card, design.radius, Paint::Solid(design.sheet(t)));
        if fits {
            cx.ui.icon(
                Icon::IShield,
                card.center_box(32., 32.).translate(Vec2::new(0., -121.)),
                t.accent_text,
            );
            view::text_line(
                cx.ui,
                line(67., 28.),
                &text::TITLE_MD,
                lang.text("Список приложений", "App list"),
                t.ink,
                0.5,
            );
            view::text_line(
                cx.ui,
                line(101., 25.),
                &text::BODY_MD,
                id,
                t.accent_text,
                0.5,
            );
            let lines = [
                lang.text(
                    "Показать названия, версии и ID",
                    "Share the names, versions and IDs",
                ),
                lang.text(
                    "установленных APK этого профиля?",
                    "of installed APKs in this profile?",
                ),
                lang.text("Только для этого запуска.", "Only for this launch."),
            ];
            for (i, text) in lines.iter().enumerate() {
                view::text_line(
                    cx.ui,
                    line(142. + i as f32 * 23., 23.),
                    &text::BODY_SM,
                    text,
                    t.ink_muted,
                    0.5,
                );
            }
        } else {
            view::text_line(
                cx.ui,
                line(42., 24.),
                &text::BODY_SM,
                lang.text("Увеличьте окно", "Enlarge this window"),
                t.ink,
                0.5,
            );
        }
        let row = line(card.h - 63., 48.);
        let (left, right) = row.split_left((width - 9.) * 0.5);
        let base = id2(cx.id("apk-catalog-visibility"), sequence);
        let mut choice = None;
        if let Some(rows) = &self.reading {
            let state = format!("{} · {}", lang.text("Осталось", "Remaining"), rows.len());
            view::text_line(cx.ui, right, &text::BODY_SM, &state, t.ink_muted, 0.5);
        } else if fits
            && ready
            && cx
                .ui
                .button(
                    id2(base, 2),
                    right.split_left(9.).1,
                    lang.text("Разрешить", "Allow"),
                    ButtonKind::Primary,
                    ButtonSize::Md,
                    None,
                )
                .clicked
        {
            choice = Some(Decision::Allow);
        }
        let cancel = self.reading.is_some() || !fits;
        let deny = if cancel {
            lang.text("Отмена", "Cancel")
        } else {
            lang.text("Не разрешать", "Don't allow")
        };
        if cx
            .ui
            .button(
                id2(base, 1),
                if fits { left } else { row },
                deny,
                ButtonKind::Neutral,
                ButtonSize::Md,
                None,
            )
            .clicked
            && ready
        {
            choice = Some(if cancel {
                Decision::Close
            } else {
                Decision::OwnerOnly
            });
        }
        if cx.ui.input.pressed(Key::Escape) {
            choice = Some(Decision::Close);
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        choice
    }
}

impl Android {
    pub(super) fn visibility_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        if self.visibility.is_none() {
            return false;
        }
        let result = self.poll_visibility(cx, body);
        if let Err(e) = result {
            self.set(Page::Failed(e));
        }
        true
    }

    fn poll_visibility(&mut self, cx: &mut AppCx, body: Rect) -> Result<(), Error> {
        let mut prompt = self.visibility.take().ok_or(Error::State)?;
        let Page::Review {
            package,
            installed: true,
            deleting: false,
            ..
        } = &self.page
        else {
            return Err(Error::State);
        };
        if !cx.focused {
            self.armed_at = cx.ui.now + 0.5;
            return Ok(());
        }
        if cx.sys.share_snapshot(&prompt.owner_path) != Some(prompt.owner) {
            return Err(Error::Changed);
        }
        let action = prompt.render(cx, body, &package.info().id, self.sequence);
        match action {
            Some(Decision::Close) => {
                cx.ui.active = None;
                self.armed_at = cx.ui.now + 0.5;
                return Ok(());
            }
            Some(Decision::OwnerOnly) => return self.confirm_with_visibility(cx, Some(Vec::new())),
            Some(Decision::Allow) => {
                let names = cx.sys.android_catalog()?;
                if names.len() > MAX_INSTALLED {
                    return Err(Error::Limit);
                }
                prompt.reading = Some(names);
                cx.ui.anims.mark_active();
            }
            None => {}
        }
        if prompt.advance(cx.sys)? {
            return self.confirm_with_visibility(cx, Some(prompt.visible));
        }
        self.visibility = Some(prompt);
        Ok(())
    }
}

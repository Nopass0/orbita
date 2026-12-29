//! No application gets a file descriptor from a drag. On release, stage
//! a single file in either an Android offer or a Windows program review.
//! Folder moves never share this branch, even for canceled media drags.
use super::*;
use crate::apps::packages::Packages;

#[derive(Clone, Copy)]
enum Recipient {
    Android,
    WindowDocument(u64),
}

pub(super) struct Receiver {
    pub(super) layer: u32,
    recipient: Recipient,
    owner: u64,
    rect: Rect,
}

impl Ui {
    /// Called only by a running Android screen with a registered listener.
    pub(crate) fn drop_android(&mut self, rect: Rect, owner: u64) {
        self.drop_recipient(rect, owner, Recipient::Android);
    }

    pub(crate) fn drop_window_document(&mut self, rect: Rect, owner: u64, sequence: u64) {
        self.drop_recipient(rect, owner, Recipient::WindowDocument(sequence));
    }

    fn drop_recipient(&mut self, rect: Rect, owner: u64, recipient: Recipient) {
        if self.drag_hover(rect) {
            self.files.receiver = Some(Receiver {
                recipient,
                layer: self.current_layer(),
                owner,
                rect,
            });
        }
    }

    /// Capture a desktop pointer which left the source library while held.
    /// A library can offer a single copy, never relocate its backing file.
    pub(crate) fn arm_media_share(
        &mut self,
        origin: Vec2,
        owner: u64,
        path: &str,
        icon: Icon,
    ) -> bool {
        if self.touch
            || self.files.active()
            || !self.input.buttons.has(MouseButtons::LEFT)
            || self.input.buttons.has(MouseButtons::RIGHT)
            || self.input.pressed(Key::Escape)
            || self.mouse.sub(origin).length() < 6.
            || !Packages::can_offer_path(path)
        {
            return false;
        }
        let Some((dir, name)) = path.rsplit_once('/') else {
            return false;
        };
        self.files.arm(
            origin,
            Some(owner),
            dir,
            alloc::vec![name.into()],
            (name, icon, None),
        );
        self.files.media = true;
        self.files.dragging = true;
        self.files.started = self.now;
        // No recipient widget can own this press or inherit its release.
        self.active = Some(crate::ui::id("desktop-library-share-capture"));
        self.anims.mark_active();
        true
    }
}

impl Selection {
    fn offered_path(&self) -> Option<String> {
        let [name] = self.names.as_slice() else {
            return None;
        };
        if name.contains('/') {
            return None;
        }
        let path = join_path(&self.from, name);
        Packages::can_offer_path(&path).then_some(path)
    }
}

impl Desktop {
    pub(super) fn visible_library(&self, id: u64) -> bool {
        self.windows.iter().any(|w| {
            win_key(w.id, 0) == id
                && !w.closing
                && !w.minimized
                && w.app.photos().is_some_and(|p| p.in_library())
        })
    }

    pub(super) fn finish_android_drag(&mut self, drag: DragState, released: bool) {
        let Some(selection) = &drag.selection else {
            return;
        };
        let target = drag.receiver.as_ref().and_then(|r| {
            self.windows
                .iter()
                .position(|w| {
                    win_key(w.id, 0) == r.owner
                        && !w.closing
                        && !w.minimized
                        && matches!(&w.app, App::Packages(app) if match r.recipient {
                            Recipient::Android => app.accepts_drop(),
                            Recipient::WindowDocument(seq) => app.accepts_window_document(seq),
                        })
                })
                .map(|index| (index, r.rect, r.recipient))
        });
        let path = selection.offered_path();
        let lang = self.settings.language;
        if !released {
            let valid = target.is_some() && path.is_some();
            self.ui.cursor = if valid {
                CursorKind::Hand
            } else {
                CursorKind::Forbidden
            };
            let label = if let Some((_, rect, _)) = target {
                let t = self.ui.theme;
                let color = if valid { t.accent } else { t.danger };
                self.ui.p.rect_ex(
                    rect,
                    Radii::all(radius::LG),
                    Paint::Solid(color.percent(0.09)),
                    2.,
                    color,
                );
                if valid {
                    preview::Destination::Offer
                } else {
                    preview::Destination::Ineligible
                }
            } else {
                preview::Destination::Media
            };
            preview::paint(
                &mut self.ui,
                &self.design,
                selection,
                lang,
                label,
                drag.started,
            );
            self.ui.files = drag;
            return;
        }
        let Some((index, _, recipient)) = target else {
            return;
        };
        let window = &mut self.windows[index];
        let id = window.id;
        let App::Packages(app) = &mut window.app else {
            return;
        };
        let result = match path {
            Some(path) => match recipient {
                Recipient::Android => app.offer_drop(&[path], self.sys.as_mut()),
                Recipient::WindowDocument(seq) => {
                    if app.offer_window_document(seq, &path, self.sys.as_ref(), self.ui.now) {
                        Ok(())
                    } else {
                        Err(lang
                            .text("Выберите файл заново", "Choose your file again")
                            .into())
                    }
                }
            },
            None => Err(lang
                .text(
                    "Выберите один TXT, MD, CSV, PNG, JPEG или PDF из личной папки",
                    "Choose one TXT, MD, CSV, PNG, JPEG or PDF in your home folder",
                )
                .into()),
        };
        match result {
            Ok(()) => {
                self.ui.focus = None;
                self.ui.active = None;
                self.focus(id);
                self.ui.anims.mark_active();
            }
            Err(error) => {
                self.notify(Notice::new(
                    lang.text("Передача в приложение", "Share with app"),
                    &error,
                    Status::Warning,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_capture_never_exposes_hidden_or_noncanonical_files() {
        let mut ui = Ui::new();
        let from = Vec2::new(33., 53.);
        let to = Vec2::new(97., 62.);
        let mut input = FrameInput {
            width: 640,
            height: 480,
            scale: 1.,
            time: 1.,
            mouse: Some(to),
            buttons: MouseButtons(MouseButtons::LEFT),
            ..Default::default()
        };
        ui.begin(&input);
        for path in [
            "/tmp/name.jpg",
            "/home/user/.hidden/a.png",
            "/home/user/a/../b.png",
            "/home/user/Android/media.png",
            "/home/user/file.exe",
        ] {
            assert!(!ui.arm_media_share(from, 99, path, Icon::IUser));
        }
        let path = "/home/user/Photos/portrait.png";
        assert!(!ui.arm_media_share(to, 99, path, Icon::IUser));
        assert!(ui.arm_media_share(from, 99, path, Icon::IUser));
        assert!(ui.files.active() && ui.files.media);
        assert_eq!(
            ui.files
                .selection
                .as_ref()
                .unwrap()
                .offered_path()
                .as_deref(),
            Some(path)
        );
        assert!(!ui.arm_media_share(from, 99, path, Icon::IUser));
        ui.end();
        input.time += 0.1;
        input.buttons = MouseButtons(MouseButtons::RIGHT);
        ui.begin(&input);
        assert!(!ui.files.active());
        assert!(ui.files.selection.is_none());
        ui.end();
    }
}

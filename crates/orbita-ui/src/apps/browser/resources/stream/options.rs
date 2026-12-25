//! One user-selected rendition at a time. An explicit choice may arrive
//! while the automatic prefix is still downloading. The old transport
//! and its audio remain usable until the entire new index is accepted.
use super::super::{MAX_VIDEO, REQUESTS, TOTAL};
use super::{Manifest, Playlist, Resources, Role, String, VecDeque};
use crate::{
    geom::{Rect, Vec2},
    ui::{MenuItem, Ui, id, id2},
};
use alloc::{format, vec::Vec};
use orbita_abi::appearance::Language;

#[derive(Default)]
pub(super) struct Selection {
    pending: Option<usize>,
    replacement: Option<Swap>,
    complete: bool,
    manual: bool,
    failed: bool,
}

struct Swap {
    variant: usize,
    manual: bool,
    matched: bool,
}

#[derive(Clone, Copy)]
pub(in crate::apps::browser) struct Quality {
    pub(in crate::apps::browser) owner: u64,
    pub(in crate::apps::browser) height: Option<u32>,
    pub(in crate::apps::browser) automatic: bool,
    pub(in crate::apps::browser) busy: bool,
    pub(in crate::apps::browser) failed: bool,
}

impl Playlist {
    pub(super) fn matching(&self) -> bool {
        self.selection
            .replacement
            .as_ref()
            .is_some_and(|s| !s.matched)
    }

    pub(super) fn queued(&self) -> bool {
        self.selection.pending.is_some()
    }

    pub(super) fn replacing(&self) -> bool {
        self.selection.replacement.is_some()
    }

    pub(super) fn replacement(&mut self, next: Manifest, urls: VecDeque<String>) -> bool {
        if !self.matching()
            || !self
                .quality
                .timeline
                .as_ref()
                .is_some_and(|m| m.aligned(&next))
        {
            return false;
        }
        self.urls = urls;
        if let Some(swap) = &mut self.selection.replacement {
            swap.matched = true;
        }
        true
    }

    pub(in crate::apps::browser::resources) fn abandon(&mut self) -> bool {
        if self.selection.replacement.take().is_none() {
            return false;
        }
        self.selection.failed = true;
        self.chunks.clear();
        self.urls.clear();
        true
    }

    fn allowed(&self, index: usize, attempts: usize, room: usize) -> bool {
        let Some(menu) = &self.variants else {
            return false;
        };
        let Some((rate, _, _)) = menu.describe(index) else {
            return false;
        };
        if menu.index() == index && !self.quality.mixed() {
            return true;
        }
        let Some(m) = &self.quality.timeline else {
            return false;
        };
        attempts + 1 + m.parts.len() <= REQUESTS
            && f64::from(rate) * self.seconds <= (room * 8) as f64
    }

    fn choose(&mut self, choice: usize, attempts: usize, room: usize) -> Option<usize> {
        if self.replacing() || self.selection.pending.is_some() {
            return None;
        }
        let menu = self.variants.as_ref()?;
        let count = menu.count();
        let automatic = choice == 0;
        if choice > count || count < 2 {
            return None;
        }
        self.selection.failed = false;
        if !self.selection.complete {
            self.selection.pending = Some(choice);
            return None;
        }
        let index = if automatic {
            if !self.selection.manual {
                return None;
            }
            let best = (0..count).filter(|&i| self.allowed(i, attempts, room));
            // A complete VOD has no further body from which to take a
            // sample. Use the latest estimate or the initial viewport fit.
            let speed = self.quality.speed();
            best.clone()
                .find(|&i| {
                    menu.describe(i)
                        .is_some_and(|(rate, _, _)| speed.is_none_or(|bps| u64::from(rate) <= bps))
                })
                .unwrap_or(menu.index())
        } else {
            choice - 1
        };
        if !self.allowed(index, attempts, room) {
            self.selection.failed = true;
            return None;
        }
        if index == menu.index() && !self.quality.mixed() {
            self.selection.manual = !automatic;
            return None;
        }
        let (_, _, url) = menu.describe(index)?;
        let charge = 1 + self.quality.timeline.as_ref()?.parts.len();
        self.selection.replacement = Some(Swap {
            variant: index,
            manual: !automatic,
            matched: false,
        });
        self.urls.push_back(String::from(url));
        Some(charge)
    }

    fn done(&mut self) -> Option<usize> {
        self.commit_trial();
        if let Some(swap) = self.selection.replacement.take()
            && let Some(menu) = &mut self.variants
        {
            menu.select(swap.variant);
            self.quality.single();
            self.selection.manual = swap.manual;
        }
        self.chunks.clear();
        self.selection.complete = true;
        self.selection.pending.take()
    }

    fn quality_menu(&self) -> bool {
        self.quality.timeline.is_some() && self.variants.as_ref().is_some_and(|m| m.count() > 1)
    }
}

impl Resources {
    fn room_for(&self, stream: &Playlist) -> usize {
        MAX_VIDEO
            .saturating_sub(stream.bytes)
            .min(TOTAL.saturating_sub(self.used))
    }

    pub(super) fn finished(&mut self, key: u32) {
        self.seen.remove(&(Role::Part, key));
        let Some(stream) = self.playlist.as_mut() else {
            return;
        };
        if stream.quality_menu() {
            if let Some(choice) = stream.done() {
                self.select_quality(key, choice);
            }
        } else {
            self.playlist = None;
        }
    }

    pub(in crate::apps::browser) fn quality(&self, key: u32, owner: u64) -> Option<Quality> {
        let stream = self
            .playlist
            .as_ref()
            .filter(|p| p.key == key && p.quality_menu())?;
        let menu = stream.variants.as_ref()?;
        let (_, size, _) = menu.describe(menu.index())?;
        let source = self.seen.get(&(Role::Movie, key))?;
        Some(Quality {
            owner: id2(id2(owner, 0x7175616c), id(source)),
            height: size.map(|s| s.1),
            automatic: !stream.selection.manual,
            failed: stream.selection.failed,
            busy: stream.queued() || stream.replacing(),
        })
    }

    pub(in crate::apps::browser) fn select_quality(&mut self, key: u32, choice: usize) {
        let Some(stream) = self
            .playlist
            .as_ref()
            .filter(|p| p.key == key && p.quality_menu())
        else {
            return;
        };
        let room = self.room_for(stream);
        if let Some(stream) = &mut self.playlist
            && let Some(charge) = stream.choose(choice, self.attempts, room)
        {
            self.attempts += charge;
            self.next_part();
        }
    }

    pub(in crate::apps::browser) fn quality_menu(
        &self,
        ui: &mut Ui,
        key: u32,
        quality: Quality,
        rect: Rect,
        lang: Language,
    ) {
        let Some(stream) = self.playlist.as_ref().filter(|p| p.key == key) else {
            return;
        };
        let Some(menu) = stream.variants.as_ref() else {
            return;
        };
        let current = menu.index();
        let mut items = Vec::new();
        let mut auto = MenuItem::new(lang.text("Автоматически", "Automatic"), None);
        auto.checked = quality.automatic;
        items.push(auto);
        for i in 0..menu.count() {
            let Some((rate, size, _)) = menu.describe(i) else {
                continue;
            };
            let unit = lang.text("кбит/с", "kbit/s");
            let rate = rate.div_ceil(1000);
            let label = match size {
                Some((w, h)) => format!("{w} × {h}    ·    {rate} {unit}"),
                None => format!("{rate} {unit}"),
            };
            let mut item = MenuItem::new(&label, None);
            item.checked = !quality.automatic && current == i;
            item.disabled = !stream.allowed(i, self.attempts, self.room_for(stream));
            items.push(item);
        }
        let width = if ui.touch { 250. } else { 235. };
        let origin = Vec2::new((rect.right() - width).max(7.), rect.bottom() + 5.);
        ui.open_keyboard_popup(quality.owner, origin, width, items);
    }
}

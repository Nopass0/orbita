//! UTF-8 text tracks stay on the document origin. Rows are reconciled
//! by owner, element key and URL before any background result is used.
use super::{Document, Preferences, Request, Resources, Role, SystemPort, Tree, Work, same_origin};
use crate::{
    apps::video::{CaptionChoice, CaptionTrack, SubtitleStyle, caption_menu, language_label},
    geom::Rect,
    ui::{Ui, id2},
};
use alloc::collections::BTreeMap;
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use core::task::Poll;
use orbita_abi::appearance::Language;

const TRACKS: usize = 8;
const TOTAL: usize = 256 * 1024;

pub(in crate::apps::browser) struct CaptionReply {
    pub media: u32,
    pub track: u32,
    pub selected: bool,
    pub selection_only: bool,
    pub cues: Option<Arc<CaptionTrack>>,
}

struct Text {
    owner: u32,
    key: u32,
    language: String,
    label: String,
    menu_key: u64,
    default: bool,
    url: Option<String>,
    bytes: usize,
    worker: Option<Work<Option<Arc<CaptionTrack>>>>,
    cues: Option<Arc<CaptionTrack>>,
}

#[derive(Default)]
pub(in crate::apps::browser) struct Captions {
    files: Vec<Text>,
    replies: VecDeque<CaptionReply>,
    manual: BTreeMap<u32, Option<u32>>,
    style: SubtitleStyle,
}

impl Captions {
    pub(super) fn busy(&self) -> bool {
        self.files.iter().any(|file| file.worker.is_some())
    }

    fn selected(&self, media: u32) -> Option<u32> {
        if let Some(key) = self.manual.get(&media) {
            return *key;
        }
        self.files
            .iter()
            .find(|f| f.owner == media && f.default)
            .map(|f| f.key)
    }

    fn prepared(&self, media: u32) -> impl Iterator<Item = &Text> {
        self.files
            .iter()
            .filter(move |row| row.owner == media && row.cues.is_some())
    }

    pub(in crate::apps::browser) fn enabled(&self, media: u32) -> Option<bool> {
        let mut files = self.prepared(media).peekable();
        files.peek()?;
        Some(files.any(|file| Some(file.key) == self.selected(media)))
    }

    // A late HTTP reply can change the number of languages in a menu.
    // Bind the popup to the exact list when it opens to avoid remapping
    // an accept event to another language or presentation.
    fn menu_id(&self, media: u32, id: u64) -> u64 {
        self.prepared(media)
            .fold(id2(id, 0xcaf7), |hash, file| id2(hash, file.menu_key))
    }

    pub(in crate::apps::browser) fn menu(
        &self,
        ui: &mut Ui,
        media: u32,
        id: u64,
        slot: Rect,
        lang: Language,
    ) {
        let owner = self.menu_id(media, id);
        let selected = self
            .prepared(media)
            .position(|row| Some(row.key) == self.selected(media));
        let labels = self
            .prepared(media)
            .map(|row| {
                if row.label.is_empty() {
                    language_label(&row.language, lang)
                } else {
                    row.label.clone()
                }
            })
            .collect();
        caption_menu(ui, owner, slot, labels, selected, self.style, lang);
    }

    pub(in crate::apps::browser) fn apply(&mut self, ui: &mut Ui, media: u32, id: u64) {
        if self.files.is_empty() {
            return;
        }
        let Some(row) = ui.take_popup_result(self.menu_id(media, id)) else {
            return;
        };
        let count = self.prepared(media).count();
        match CaptionChoice::from_index(row, count) {
            Some(CaptionChoice::Language(index)) => {
                let key = self.prepared(media).nth(index).map(|row| row.key);
                if key.is_some() {
                    self.select(media, key, true);
                }
            }
            Some(CaptionChoice::Off) => {
                self.select(media, None, true);
            }
            Some(CaptionChoice::Style(style)) => self.style = style,
            None => return,
        }
        ui.anims.mark_active();
    }

    pub(in crate::apps::browser) fn paint(&self, ui: &mut Ui, media: u32, area: Rect, time: f64) {
        let Some(key) = self.selected(media) else {
            return;
        };
        if let Some(track) = self
            .prepared(media)
            .find(|file| file.key == key)
            .and_then(|row| row.cues.as_deref())
        {
            ui.p.fresh_lenses();
            track.paint(ui, area.inset_xy(4., 5.), time, self.style);
        }
    }

    fn reply(&mut self, index: usize) {
        let file = &self.files[index];
        let selected = file.cues.is_some() && self.selected(file.owner) == Some(file.key);
        self.replies
            .retain(|r| r.selection_only || r.track != file.key);
        self.replies.push_back(CaptionReply {
            media: file.owner,
            track: file.key,
            selected,
            selection_only: false,
            cues: file.cues.clone(),
        });
    }

    pub(super) fn failed(&mut self, key: u32) {
        if let Some(index) = self.files.iter().position(|f| f.key == key) {
            self.reply(index);
        }
    }

    pub(super) fn accept(&mut self, key: u32, bytes: Vec<u8>) -> bool {
        let used: usize = self.files.iter().map(|f| f.bytes).sum();
        if bytes.is_empty() || bytes.len() > TOTAL.saturating_sub(used) {
            return false;
        }
        let Some(file) = self.files.iter_mut().find(|f| f.key == key) else {
            return false;
        };
        file.bytes = bytes.len();
        file.worker = Some(Work::new(move |_| CaptionTrack::web(&bytes).map(Arc::new)));
        true
    }

    /// At most one active caption parser per document. Cancellation is
    /// implicit when a row or the entire resource set is discarded.
    pub(super) fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        let Some(index) = self.files.iter().position(|f| f.worker.is_some()) else {
            return true;
        };
        let row = &mut self.files[index];
        let Some(work) = row.worker.as_mut() else {
            return true;
        };
        let Poll::Ready(result) = work.poll(sys) else {
            return true;
        };
        row.worker = None;
        row.cues = result.ok().flatten();
        let valid = row.cues.is_some();
        if !valid {
            row.bytes = 0;
        }
        self.reply(index);
        valid
    }

    fn select(&mut self, media: u32, track: Option<u32>, native: bool) -> bool {
        if !self
            .files
            .iter()
            .any(|f| f.owner == media && track.is_none_or(|key| key == f.key))
        {
            return false;
        }
        self.manual.insert(media, track);
        self.replies
            .retain(|r| r.media != media || !r.selection_only);
        for waiting in self.replies.iter_mut().filter(|r| r.media == media) {
            waiting.selected = waiting.cues.is_some() && Some(waiting.track) == track;
        }
        if native {
            self.replies.push_back(CaptionReply {
                media,
                track: track.unwrap_or_default(),
                selected: track.is_some(),
                selection_only: true,
                cues: None,
            });
        }
        true
    }
}

fn owner(tree: &Tree, index: usize) -> Option<u32> {
    let node = tree.nodes.get(index)?;
    let parent = tree.nodes.get(node.parent)?;
    if node.tag != "track"
        || parent.tag != "video"
        || !matches!(
            node.get("kind").trim().to_ascii_lowercase().as_str(),
            "" | "captions" | "subtitles"
        )
    {
        return None;
    }
    Some(parent.key)
}

fn safe(value: &str, count: usize) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(count)
        .collect()
}

impl Resources {
    pub(in crate::apps::browser) fn has_captions(&self) -> bool {
        !self.captions.replies.is_empty()
    }

    pub(in crate::apps::browser) fn take_caption(&mut self) -> Option<CaptionReply> {
        self.captions.replies.pop_front()
    }

    pub(in crate::apps::browser) fn select_caption(
        &mut self,
        media: u32,
        track: Option<u32>,
    ) -> bool {
        self.captions.select(media, track, false)
    }

    pub(super) fn scan_captions(&mut self, doc: &Document, page: &str, prefs: Preferences) {
        let tracks = &mut self.captions;
        let mut old = core::mem::take(&mut tracks.files);
        if prefs.images {
            for (index, node) in doc.tree.nodes.iter().enumerate() {
                if tracks.files.len() >= TRACKS {
                    break;
                }
                if node.tag != "track" {
                    continue;
                }
                let Some(media) = owner(&doc.tree, index) else {
                    continue;
                };
                let key = node.key;
                let raw = node.get("src").trim();
                if raw.is_empty() {
                    continue;
                }
                let url = same_origin(page, raw);
                let mut fresh = false;
                let mut file = if let Some(i) = old
                    .iter()
                    .position(|f| f.owner == media && f.key == key && f.url == url)
                {
                    old.swap_remove(i)
                } else {
                    if self.attempts >= super::REQUESTS {
                        continue;
                    }
                    self.attempts += 1;
                    fresh = true;
                    tracks.replies.retain(|r| r.track != key);
                    if let Some(address) = &url {
                        self.seen.insert((Role::Caption, key), address.clone());
                        self.queue
                            .push_back(Request::local(key, Role::Caption, address.clone()));
                    }
                    Text {
                        owner: media,
                        key,
                        url,
                        language: String::new(),
                        label: String::new(),
                        menu_key: 0,
                        default: false,
                        bytes: 0,
                        worker: None,
                        cues: None,
                    }
                };
                file.language = safe(node.get("srclang").trim(), 24).to_ascii_lowercase();
                file.label = safe(node.get("label").trim(), 48);
                // A DOM mutation can replace src, label or srclang without
                // changing the node id. A menu opened for the previous
                // list must never commit a selection for the replacement.
                use crate::ui::id;
                let source = id2(key as u64, id(file.url.as_deref().unwrap_or_default()));
                file.menu_key = id2(id2(source, id(&file.language)), id(&file.label));
                file.default = node.has("default");
                let denied = fresh && file.url.is_none();
                let index = tracks.files.len();
                tracks.files.push(file);
                if denied {
                    tracks.reply(index);
                    self.failures += 1;
                }
            }
        }
        tracks.replies.retain(|reply| {
            tracks
                .files
                .iter()
                .any(|f| f.owner == reply.media && (reply.track == 0 || f.key == reply.track))
        });
        tracks.manual.retain(|&owner, id| {
            tracks
                .files
                .iter()
                .any(|f| f.owner == owner && id.is_none_or(|key| key == f.key))
        });
        self.seen.retain(|&(role, key), url| {
            role != Role::Caption
                || tracks
                    .files
                    .iter()
                    .any(|f| f.key == key && f.url.as_ref() == Some(url))
        });
    }
}

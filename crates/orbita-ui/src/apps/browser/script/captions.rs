//! Bound each JS handoff independently of the native WebVTT decoder.
//! Delivery is lower priority than input, fetch results and media ACKs.
//! A changed src or owner invalidates the rest of the old transcript.
use super::super::resources::CaptionReply;
use super::{Document, Fault, Resources};
use alloc::{string::String, vec::Vec};

const CHUNK_ROWS: usize = 64;
const CHUNK_BYTES: usize = 16 * 1024;
const TOTAL_ROWS: usize = 2048;
const TOTAL_BYTES: usize = 256 * 1024;

struct Pending {
    packet: CaptionReply,
    src: String,
    offset: usize,
}
#[derive(Default)]
pub(super) struct Transfer {
    pending: Option<Pending>,
    delivered: usize,
    bytes: usize,
}

fn url(doc: &Document, packet: &CaptionReply) -> Option<String> {
    let media = doc.tree.index(packet.media)?;
    if !matches!(doc.tree.nodes[media].tag.as_str(), "video" | "audio") {
        return None;
    }
    if packet.track == 0 {
        return packet.selection_only.then(String::new);
    }
    let node = &doc.tree.nodes[doc.tree.index(packet.track)?];
    (node.tag == "track" && node.parent == media).then(|| String::from(node.get("src")))
}

impl Transfer {
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn select(&mut self, media: u32, track: Option<u32>) {
        if let Some(cursor) = &mut self.pending
            && cursor.packet.media == media
        {
            cursor.packet.selected = Some(cursor.packet.track) == track;
        }
    }
    fn start(&mut self, doc: &Document, mut packet: CaptionReply) {
        let Some(src) = url(doc, &packet) else {
            return;
        };
        if let Some(cues) = &packet.cues {
            let count = cues.iter().len();
            let bytes = cues.iter().map(|(_, _, text)| text.len()).sum::<usize>();
            if count > TOTAL_ROWS - self.delivered || bytes > TOTAL_BYTES - self.bytes {
                packet.cues = None;
            } else {
                self.delivered += count;
                self.bytes += bytes;
            }
        }
        self.pending = Some(Pending {
            packet,
            src,
            offset: 0,
        });
    }

    fn step(&mut self, doc: &Document, stamp: u64) -> Result<Option<String>, Fault> {
        let Some(mut cursor) = self.pending.take() else {
            return Ok(None);
        };
        let p = &cursor.packet;
        if url(doc, p).as_ref() != Some(&cursor.src) {
            return Ok(None);
        }
        let mut data = Vec::new();
        let state = if p.selection_only {
            0
        } else if let Some(cues) = &p.cues {
            let mut bytes = 0;
            for row in cues.iter().skip(cursor.offset).take(CHUNK_ROWS) {
                if row.2.len() + bytes > CHUNK_BYTES {
                    break;
                }
                bytes += row.2.len();
                data.push(row);
            }
            if cursor.offset + data.len() == cues.iter().len() {
                2
            } else {
                1
            }
        } else {
            3
        };
        let encoded = serde_json::to_string(&(
            4,
            stamp,
            p.media,
            p.track,
            p.selected,
            state,
            &cursor.src,
            cursor.offset,
            &data,
        ))
        .map_err(|_| Fault::Capacity)?;
        if encoded.len() > orbita_js::MESSAGE_BYTES {
            return Err(Fault::Capacity);
        }
        if state == 1 {
            if data.is_empty() {
                return Err(Fault::Capacity);
            }
            cursor.offset += data.len();
            self.pending = Some(cursor);
        }
        Ok(Some(encoded))
    }
    pub fn next(
        &mut self,
        r: &mut Resources,
        doc: &Document,
        stamp: u64,
    ) -> Result<Option<String>, Fault> {
        if self.pending.is_none() && !r.has_captions() {
            return Ok(None);
        }
        loop {
            if let Some(encoded) = self.step(doc, stamp)? {
                return Ok(Some(encoded));
            }
            let Some(packet) = r.take_caption() else {
                return Ok(None);
            };
            self.start(doc, packet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::video::CaptionTrack;
    use alloc::{format, sync::Arc};
    #[cfg(feature = "quickjs")]
    use core::task::Poll;
    #[cfg(feature = "quickjs")]
    use orbita_js::{Mode, Realm};

    fn page() -> Document {
        Document::html("<video id=film src=/film.mp4><track id=ru src=/ru.vtt label=Russian srclang=ru default></video>",true).unwrap()
    }
    fn example(doc: &Document, raw: &str) -> CaptionReply {
        let key = |tag: &str| doc.tree.nodes.iter().find(|n| n.tag == tag).unwrap().key;
        CaptionReply {
            media: key("video"),
            track: key("track"),
            selected: true,
            selection_only: false,
            cues: Some(Arc::new(CaptionTrack::web(raw.as_bytes()).unwrap())),
        }
    }
    #[cfg(feature = "quickjs")]
    fn send(q: &mut Realm, mode: Mode, code: &str) -> String {
        let mut next = q.start(code, mode, 123000);
        loop {
            match next {
                Poll::Ready(answer) => return answer.unwrap(),
                Poll::Pending => next = q.resume(123000),
            }
        }
    }

    #[cfg(feature = "quickjs")]
    #[test]
    fn selected_track_exposes_overlaps_selection_and_dynamic_track_events() {
        let doc = page();
        let mut transfer = Transfer::default();
        let mut q = Realm::new([83; 64]).unwrap();
        let packet = example(
            &doc,
            "WEBVTT\n\n00:00.000 --> 00:01.500\nПривет\n\n00:01.000 --> 00:02.000\nБерег\n",
        );
        let owner = packet.media;
        let track = packet.track;
        transfer.start(&doc, packet);
        let snapshot = doc.tree.snapshot().unwrap();
        send(&mut q, Mode::Browser, "");
        send(
            &mut q,
            Mode::Message,
            &format!(
                r#"[0,{snapshot},"https://example.org/",[480,800,true,false,true,"en"],[],0]"#
            ),
        );
        send(
            &mut q,
            Mode::Script,
            r#"
            const v=document.querySelector("video"), el=document.querySelector("track"), events=[];
            const tr=v.textTracks.getTrackById("ru");
            el.onload=()=>events.push("load");
            el.oncuechange=()=>events.push(tr.activeCues.map(c=>c.text).join("+"));
            v.textTracks.onchange=()=>events.push(tr.mode);
        "#,
        );
        assert_eq!(
            send(
                &mut q,
                Mode::Value,
                r#"[tr===el.track,tr.language,el.readyState,el.default].join("/" )"#
            ),
            "true/ru/1/true"
        );
        send(
            &mut q,
            Mode::Message,
            &transfer.step(&doc, 100).unwrap().unwrap(),
        );
        assert_eq!(
            send(
                &mut q,
                Mode::Value,
                r#"[el.readyState,tr.mode,tr.cues.length,tr.activeCues[0].text].join("/" )"#
            ),
            "2/showing/2/Привет"
        );
        send(
            &mut q,
            Mode::Message,
            &format!(
                r#"[3,250,null,null,null,null,[[{owner},"https://example.org/film.mp4",90,60,1250,2000,2000,8,100,100]]]"#
            ),
        );
        assert_eq!(
            send(&mut q, Mode::Value, r#"events.join("/" )"#),
            "Привет/load/showing/Привет+Берег"
        );
        send(&mut q, Mode::Script, "tr.mode='hidden'");
        let output = send(&mut q, Mode::Value, "__orbita.flush()");
        let change = super::super::Change::decode(&output).unwrap();
        assert_eq!(change.media[0].caption, Some(None));
        send(&mut q, Mode::Script, "tr.mode='showing'");
        let output = send(&mut q, Mode::Value, "__orbita.flush()");
        let change = super::super::Change::decode(&output).unwrap();
        assert_eq!(change.media[0].caption, Some(Some(track)));
        send(
            &mut q,
            Mode::Message,
            &format!(r#"[4,260,{owner},0,false,0,"",0,[]]"#),
        );
        assert_eq!(
            send(
                &mut q,
                Mode::Value,
                r#"[tr.mode,tr.activeCues.length].join('/')"#
            ),
            "disabled/0"
        );
        let output = send(&mut q, Mode::Value, "__orbita.flush()");
        assert!(
            super::super::Change::decode(&output)
                .unwrap()
                .media
                .is_empty()
        );
        send(
            &mut q,
            Mode::Script,
            r#"
            let added=0;
            v.textTracks.onaddtrack=e=>{if(e.track.language==="fr")added++};
            v.textTracks.onremovetrack=e=>{if(e.track.language==="fr")added++};
            const t=document.createElement("track");t.srclang="fr";
            v.append(t);t.remove();
        "#,
        );
        assert_eq!(send(&mut q, Mode::Value, "String(added)"), "2");
    }

    #[test]
    fn captions_batch_under_budget_and_ignore_stale_src() {
        let mut doc = page();
        let body = format!(
            "WEBVTT\n\n{}",
            format!("00:00.000 --> 00:01.000\n{}\n\n", "x".repeat(480)).repeat(110)
        );
        let mut transfer = Transfer::default();
        transfer.start(&doc, example(&doc, &body));
        let first = transfer.step(&doc, 0).unwrap().unwrap();
        let a: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(a[5], 1);
        assert!(a[8].as_array().unwrap().len() < CHUNK_ROWS);
        assert!(first.len() < 20 * 1024);
        let mut n = 1;
        while transfer.step(&doc, 1).unwrap().is_some() {
            n += 1;
        }
        assert_eq!(n, 4);
        transfer.start(&doc, example(&doc, &body));
        transfer.step(&doc, 1).unwrap().unwrap();
        let node = doc
            .tree
            .nodes
            .iter_mut()
            .find(|n| n.tag == "track")
            .unwrap();
        node.attrs.iter_mut().find(|(k, _)| k == "src").unwrap().1 = "/other.vtt".into();
        assert!(transfer.step(&doc, 2).unwrap().is_none());
        transfer.delivered = TOTAL_ROWS;
        transfer.start(&doc, example(&doc, &body));
        let refusal = transfer.step(&doc, 3).unwrap().unwrap();
        let a: serde_json::Value = serde_json::from_str(&refusal).unwrap();
        assert_eq!(a[5], 3);
        assert!(a[8].as_array().unwrap().is_empty());
    }
}

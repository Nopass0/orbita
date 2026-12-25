//! A frozen queue owns short labels and weak artwork references only.
//! Album eviction and logout can release images even with this panel open.
use super::Queue;
use crate::{
    gfx::bitmap::{BitmapWallpaper, photos::Signal},
    system::Thumbnail,
};
use alloc::{
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};

#[derive(Default)]
pub(crate) struct LibraryQueue {
    pub(crate) paths: Vec<String>,
    pub(crate) labels: Vec<Row>,
}

#[derive(Default)]
pub(crate) struct Row {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) duration: Option<f64>,
    pub(super) signal: Option<Signal>,
    art: Option<(usize, Weak<BitmapWallpaper>)>,
}

impl Row {
    pub(in crate::apps) fn library(
        description: Option<&(String, String)>,
        seconds: Option<f64>,
        signal: Option<Signal>,
        picture: Option<&Thumbnail>,
    ) -> Self {
        let mut row = Self {
            duration: seconds,
            signal,
            art: picture.map(|(hash, bitmap)| (*hash, Arc::downgrade(bitmap))),
            ..Self::default()
        };
        if let Some((title, artist)) = description {
            row.title = title.chars().take(96).collect();
            row.artist = artist.chars().take(72).collect();
        }
        row
    }

    pub(super) fn picture(&self) -> Option<Thumbnail> {
        let (hash, weak) = self.art.as_ref()?;
        Some((*hash, weak.upgrade()?))
    }
}

fn moved(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

impl Queue {
    /// Move both the playing and in-flight indices with their tracks.
    /// Neither action touches a decoder, modifies its clock or writes files.
    pub(super) fn relocate(&mut self, from: usize, to: usize) -> bool {
        let count = self.paths.len();
        if from >= count || to >= count || from == to {
            return false;
        }
        let path = self.paths.remove(from);
        self.paths.insert(to, path);
        if self.rows.len() == count {
            let row = self.rows.remove(from);
            self.rows.insert(to, row);
        }
        self.index = moved(self.index, from, to);
        if let Some(t) = self.pending.as_mut() {
            t.target = moved(t.target, from, to);
        }
        true
    }

    /// Removing a queue row never deletes the file. Preserve the active
    /// recording and any in-flight handoff, including when IDs shift.
    pub(super) fn can_remove(&self, at: usize) -> bool {
        self.paths.len() > 1 && at < self.paths.len() && at != self.index && at != self.cursor()
    }

    pub(super) fn remove(&mut self, at: usize) -> bool {
        if !self.can_remove(at) {
            return false;
        }
        if self.rows.len() == self.paths.len() {
            self.rows.remove(at);
        }
        self.paths.remove(at);
        if self.index > at {
            self.index -= 1;
        }
        if let Some(t) = self.pending.as_mut()
            && t.target > at
        {
            t.target -= 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::video::queue::Transfer;
    use alloc::{boxed::Box, vec};

    #[test]
    fn complete_position_matrix_keeps_audio_and_in_flight_source_on_the_same_path() {
        let paths = vec![
            "/a.wav".into(),
            "/b.wav".into(),
            "/c.wav".into(),
            "/d.wav".into(),
        ];
        for from in 0..4 {
            for to in 0..4 {
                let mut queue = Queue::from_paths(paths.clone(), "/b.wav");
                queue.rows = (0..4)
                    .map(|i| Row {
                        duration: Some(i as f64),
                        ..Default::default()
                    })
                    .collect();
                queue.pending = Some(Box::new(Transfer {
                    target: 3,
                    source: Default::default(),
                }));
                assert_eq!(queue.relocate(from, to), from != to);
                assert_eq!(queue.paths[queue.index], "/b.wav");
                assert_eq!(queue.paths[queue.cursor()], "/d.wav");
                assert_eq!(queue.rows[queue.cursor()].duration, Some(3.));
                assert!(!queue.remove(queue.index));
                assert!(!queue.remove(queue.cursor()));
                assert!(!queue.remove(usize::MAX));
                let at = queue
                    .paths
                    .iter()
                    .position(|path| path == "/c.wav")
                    .unwrap();
                assert!(queue.remove(at));
                assert_eq!(queue.paths[queue.index], "/b.wav");
                assert_eq!(queue.paths[queue.cursor()], "/d.wav");
                assert_eq!(queue.rows[queue.index].duration, Some(1.));
            }
        }
    }
}

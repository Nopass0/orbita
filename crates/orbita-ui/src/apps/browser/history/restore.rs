//! History between documents contains addresses and CSS scroll offsets.
//! Form bodies, field values, script state and credentials do not enter
//! the closed-tab list. Reopening always performs an ordinary navigation.
use super::{MAX_ITEMS, SystemPort, Tab, location};
use alloc::{string::String, vec::Vec};
use core::mem;

#[derive(Default, Clone, Copy)]
struct Position {
    css: Option<f32>,
    private: bool,
}

#[derive(Default)]
pub(super) struct Positions {
    list: Vec<Position>,
    pub(super) restore: Option<f32>,
}

pub(in crate::apps::browser) struct Closed {
    addresses: Vec<String>,
    current: usize,
    positions: Positions,
}

impl Tab {
    pub(super) fn save_position(&mut self) {
        let list = &mut self.routes.positions.list;
        list.resize(self.history.len(), Position::default());
        let pos = &mut list[self.current];
        pos.private |= !self.prefs.record;
        if self.pending.is_none() && self.problem.is_none() && self.source.is_some() {
            pos.css = Some(self.scroll * 100. / f32::from(self.prefs.zoom.max(1)));
        }
    }

    pub(in crate::apps::browser) fn branch(&mut self) {
        self.save_position();
        let positions = &mut self.routes.positions;
        positions.restore = None;
        positions.list.truncate(self.current + 1);
        if positions.list.len() == MAX_ITEMS {
            positions.list.remove(0);
        }
        positions.list.push(Position {
            private: !self.prefs.record,
            css: None,
        });
    }

    pub(in crate::apps::browser) fn close_history(&mut self) -> Option<Closed> {
        if self.private
            || self.panel != super::super::Panel::Page
            || !self.prefs.record
            || self.url() == location::HOME
            || location::display(self.url()).is_err()
        {
            return None;
        }
        self.save_position();
        // The user might have switched history recording off, then on
        // again. Restore only the contiguous public part around this URL.
        let list = &mut self.routes.positions.list;
        if list[self.current].private {
            return None;
        }
        let first = list[..self.current]
            .iter()
            .rposition(|x| x.private)
            .map_or(0, |i| i + 1);
        let end = list[self.current..]
            .iter()
            .position(|x| x.private)
            .map_or(list.len(), |i| self.current + i);
        list.truncate(end);
        list.drain(..first);
        self.history.truncate(end);
        self.history.drain(..first);
        Some(Closed {
            addresses: mem::take(&mut self.history),
            current: self.current - first,
            positions: mem::take(&mut self.routes.positions),
        })
    }

    pub(in crate::apps::browser) fn reopen(&mut self, closed: Closed, sys: &mut dyn SystemPort) {
        self.history = closed.addresses;
        self.current = closed.current;
        self.routes.positions = closed.positions;
        self.reload_entry(sys);
    }

    fn reload_entry(&mut self, sys: &mut dyn SystemPort) {
        let css = self
            .routes
            .positions
            .list
            .get(self.current)
            .and_then(|p| p.css);
        self.load(sys);
        self.routes.positions.restore = css;
    }

    pub(super) fn across_documents(&mut self, index: usize, sys: &mut dyn SystemPort) {
        self.save_position();
        self.current = index;
        self.reload_entry(sys);
    }

    pub(super) fn restore_offset(&mut self) -> bool {
        let Some(css) = self.routes.positions.restore else {
            return false;
        };
        self.routes.anchor = false;
        // A late stylesheet or the first script may still extend the page.
        // A newer user/script scroll must take precedence over restoration.
        if self.scroll == 0. && self.find.is_none() {
            if self.session.starting() || self.resources.blocking() {
                return true;
            }
            self.scroll = css * f32::from(self.prefs.zoom) / 100.;
        }
        self.routes.positions.restore = None;
        true
    }
}

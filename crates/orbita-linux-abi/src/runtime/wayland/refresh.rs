//! The desktop's output clock paces animation requests independently of
//! buffer releases, display synchronisation and input on the same socket.
use super::{Client, REFRESH_HZ, Result, Word, event};
use alloc::vec::Vec;

#[derive(Default)]
pub(super) struct Refresh {
    tick: u64,
    // Every entry still owns a live callback object in this connection.
    // MAX_OBJECTS therefore also bounds this queue. Keep commit order.
    committed: Vec<(u32, u32)>,
}

impl Refresh {
    pub(super) fn pending(&self) -> bool {
        !self.committed.is_empty()
    }

    pub(super) fn commit(&mut self, surface: u32, callbacks: &mut Vec<u32>) {
        self.committed
            .extend(callbacks.drain(..).map(|id| (surface, id)));
    }
}

impl Client {
    pub(super) fn refresh_frames(&mut self, ms: u64) -> Result<()> {
        // Anchor to the display's monotonic clock. Rounding each period
        // to 17 ms would drift. Only the on-wire timestamp wraps at 32 bits.
        let hz = u64::from(REFRESH_HZ);
        let tick = ms / 1_000 * hz + ms % 1_000 * hz / 1_000;
        if tick > self.refresh.tick {
            self.refresh.tick = tick;
            if self.refresh.pending() {
                self.finish_frames(None, ms as u32)?;
            }
        }
        Ok(())
    }

    // A detach completes this surface's previous callbacks before the
    // detach commit's own callbacks. Other surfaces keep their deadlines.
    pub(super) fn finish_frames(&mut self, surface: Option<u32>, ms: u32) -> Result<()> {
        let mut pending = core::mem::take(&mut self.refresh.committed);
        for (_, id) in pending.extract_if(.., |(s, _)| surface.is_none_or(|id| id == *s)) {
            self.callback(id, ms)?;
        }
        self.refresh.committed = pending;
        Ok(())
    }

    // A deleted surface cannot leave a callback for a future user of its ID.
    pub(super) fn cancel_frames(&mut self, surface: u32) -> Result<()> {
        for (_, id) in self
            .refresh
            .committed
            .extract_if(.., |(s, _)| *s == surface)
        {
            self.objects.remove(&id);
            event(&mut self.output, 1, 1, &[Word(id)])?;
        }
        Ok(())
    }
}

//! Unscaled IPv4 TCP windows, slow start and additive increase.
use alloc::vec::Vec;

pub(crate) const MSS: usize = 512;
const MAX_WINDOW: usize = u16::MAX as usize;

#[derive(Clone, Debug)]
pub(crate) struct Flow {
    pub receive_limit: u16,
    /// Last queued acknowledgment and its unscaled receive window.
    pub advertised: Option<(u32, u16)>,
    pub peer_window: u16,
    pub nodelay: bool,
    pub reset: bool,
    pub closing: bool,
    pub pending: Vec<u8>,
    pub persist: Option<u64>,
    cwnd: usize,
    threshold: usize,
    credit: usize,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            // Advertise the full unscaled receive window. Storage remains
            // empty until in-order payload arrives; see prepare_receive().
            receive_limit: u16::MAX,
            advertised: None,
            peer_window: 0,
            nodelay: false,
            reset: false,
            closing: false,
            pending: Vec::new(),
            persist: None,
            cwnd: 4 * MSS,
            threshold: MAX_WINDOW,
            credit: 0,
        }
    }
}

impl Flow {
    pub fn allowance(&self, limit: usize) -> usize {
        limit.min(self.cwnd).min(self.peer_window as usize)
    }

    pub fn update_window(&mut self, value: u16, now: u64) {
        self.peer_window = value;
        if value == 0 {
            self.persist.get_or_insert(now.saturating_add(1000));
        } else {
            self.persist = None;
        }
    }

    pub fn acknowledged(&mut self, bytes: usize) {
        if self.cwnd < self.threshold {
            self.cwnd += bytes.min(MSS);
        } else {
            self.credit += bytes;
            if self.credit >= self.cwnd {
                self.credit -= self.cwnd;
                self.cwnd += MSS;
            }
        }
        self.cwnd = self.cwnd.min(MAX_WINDOW);
    }

    pub fn loss(&mut self, flight: usize) {
        self.threshold = (flight / 2).max(2 * MSS);
        self.cwnd = MSS;
        self.credit = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_start_loss_and_additive_increase_obey_the_peer_limit() {
        let mut flow = Flow::default();
        flow.update_window(8000, 0);
        flow.acknowledged(2048);
        assert_eq!(flow.allowance(8000), 5 * MSS);
        flow.loss(4 * MSS);
        assert_eq!(flow.allowance(8000), MSS);
        flow.acknowledged(MSS);
        flow.acknowledged(MSS);
        assert_eq!(flow.allowance(8000), 2 * MSS);
        flow.acknowledged(MSS);
        assert_eq!(flow.allowance(8000), 3 * MSS);
        flow.update_window(0, 5);
        flow.update_window(0, 10);
        assert_eq!(flow.persist, Some(1005));
        assert_eq!(flow.allowance(8000), 0);
        flow.update_window(10, 15);
        assert_eq!(flow.persist, None);
        assert_eq!(flow.allowance(8000), 10);
    }
}

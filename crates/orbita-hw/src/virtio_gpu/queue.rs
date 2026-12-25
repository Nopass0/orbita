//! Retire only complete descriptor batches. A used entry can arrive
//! before an earlier fenced command, so no DMA buffer is borrowed back
//! from the device until the entire control queue is idle.

use super::alloc::vec::Vec;
use super::{CMD_SUBMIT_3D, FLAG_FENCE, GpuError, VirtioGpu, Virtqueue, hdr, put};

const SMALL: usize = 128;
const LARGE: usize = 512 * 1024;
const CONTROL_SLOTS: usize = 12;

#[derive(Default)]
pub(super) struct Buffers {
    pending: Vec<(Vec<u8>, Vec<u8>)>,
    small: [Vec<u8>; CONTROL_SLOTS],
    large: [Vec<u8>; 3],
    pub(super) reused: u64,
}

impl Buffers {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn take(&mut self, len: usize) -> Vec<u8> {
        if len > LARGE {
            return Vec::with_capacity(len);
        }
        let slots: &mut [_] = if len <= SMALL {
            &mut self.small
        } else {
            &mut self.large
        };
        if let Some(slot) = slots
            .iter_mut()
            .filter(|s| s.capacity() >= len)
            .min_by_key(|s| s.capacity())
        {
            self.reused = self.reused.saturating_add(1);
            return core::mem::take(slot);
        }
        Vec::with_capacity(len.next_power_of_two().max(SMALL))
    }

    fn recycle(&mut self, mut buffer: Vec<u8>) {
        let n = buffer.capacity();
        if n == 0 || n > LARGE {
            return;
        }
        let slots: &mut [_] = if n <= SMALL {
            &mut self.small
        } else {
            &mut self.large
        };
        if let Some(slot) = slots
            .iter_mut()
            .filter(|s| s.capacity() < n)
            .min_by_key(|s| s.capacity())
        {
            buffer.clear();
            *slot = buffer;
        }
    }

    pub(super) fn submit_3d(
        &mut self,
        ctx: u32,
        fence: u64,
        words: &[u32],
    ) -> Result<Vec<u8>, GpuError> {
        let bytes = core::mem::size_of_val(words);
        if bytes > u32::MAX as usize - 32 {
            return Err(GpuError::SubmissionTooLarge);
        }
        let mut req = self.take(32 + bytes);
        hdr(&mut req, CMD_SUBMIT_3D, FLAG_FENCE, fence, ctx);
        put(&mut req, &[bytes as u32, 0]);
        #[cfg(target_endian = "little")]
        {
            // SAFETY: u32 has no padding. Read exactly the initialized
            // input slice, whose native byte order is the wire order.
            let payload =
                unsafe { core::slice::from_raw_parts(words.as_ptr().cast::<u8>(), bytes) };
            req.extend_from_slice(payload);
        }
        #[cfg(not(target_endian = "little"))]
        put(&mut req, words);
        Ok(req)
    }

    pub(super) fn push(&mut self, ctrl: &mut Virtqueue, req: Vec<u8>) -> Result<(), GpuError> {
        let mut reply = self.take(24);
        reply.resize(24, 0);
        ctrl.push(
            &[(req.as_ptr() as u64, req.len() as u32)],
            &[(reply.as_mut_ptr() as u64, 24)],
        )?;
        self.pending.push((req, reply));
        Ok(())
    }

    // The control queue can still DMA into a timed-out synchronous reply.
    pub(super) fn keep_in_flight(&mut self, req: Vec<u8>, reply: Vec<u8>) {
        self.pending.push((req, reply));
    }

    pub(super) fn poll(
        &mut self,
        ctrl: &mut Virtqueue,
        error: &mut Option<u32>,
    ) -> Result<bool, GpuError> {
        ctrl.collect();
        if ctrl.free_count() != usize::from(ctrl.size()) {
            return Ok(false);
        }
        self.retire(error)?;
        Ok(true)
    }

    // Called after wait_all() or a successful nonblocking idle check.
    // On timeout the caller retains ownership of every pending pair.
    pub(super) fn retire(&mut self, error: &mut Option<u32>) -> Result<(), GpuError> {
        let mut pending = core::mem::take(&mut self.pending);
        for (request, reply) in pending.drain(..) {
            let status = VirtioGpu::resp_type(&reply);
            if status >= 0x1200 {
                *error = Some(status);
            }
            self.recycle(request);
            self.recycle(reply);
        }
        self.pending = pending;
        match error.take() {
            Some(status) => Err(GpuError::Device(status)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::virtio::VirtioError;

    #[test]
    fn incomplete_fence_keeps_buffers_until_every_out_of_order_reply_arrives() {
        let mut queue = Virtqueue::test_ring(4);
        let mut buffers = Buffers::default();
        let mut error = None;
        let words = [0x8070_6021; 700];
        let request = buffers.submit_3d(35, 44, &words).unwrap();
        let pointer = request.as_ptr();
        let first = queue.next_free().unwrap();
        buffers.push(&mut queue, request).unwrap();
        let second = queue.next_free().unwrap();
        buffers
            .push(&mut queue, super::super::alloc::vec![0; 48])
            .unwrap();
        assert_eq!(
            buffers.push(&mut queue, super::super::alloc::vec![0; 48]),
            Err(GpuError::Transport(VirtioError::QueueFull))
        );
        assert!(!buffers.poll(&mut queue, &mut error).unwrap());
        queue.test_complete(u32::from(second), 24);
        for _ in 0..10 {
            assert!(!buffers.poll(&mut queue, &mut error).unwrap());
        }
        assert_eq!(buffers.pending.len(), 2);
        assert_eq!(buffers.pending[0].0.as_ptr(), pointer);
        assert!(buffers.large.iter().all(|s| s.capacity() == 0));
        queue.test_complete(u32::from(first), 24);
        assert!(buffers.poll(&mut queue, &mut error).unwrap());
        assert!(buffers.is_empty());
        let next = buffers.submit_3d(2, 45, &[0x1122_3344; 32]).unwrap();
        assert_eq!(next.as_ptr(), pointer);
        assert_eq!(next.len(), 32 + 32 * 4);
        assert_eq!(&next[8..16], &45u64.to_le_bytes());
        assert_eq!(&next[16..20], &2u32.to_le_bytes());
        assert_eq!(&next[24..28], &128u32.to_le_bytes());
        assert_eq!(&next[32..36], &[0x44, 0x33, 0x22, 0x11]);
    }

    #[test]
    fn device_error_survives_partial_completion_and_responses_are_reinitialized() {
        let mut queue = Virtqueue::test_ring(4);
        let mut buffers = Buffers::default();
        let mut error = None;
        for i in 0..2 {
            let first = queue.next_free().unwrap();
            let request = buffers.submit_3d(1, i, &[]).unwrap();
            buffers.push(&mut queue, request).unwrap();
            let reply = &mut buffers.pending[0].1;
            assert_eq!(reply, &[0; 24]);
            if i == 0 {
                reply[..4].copy_from_slice(&0x1204u32.to_le_bytes());
            }
            queue.test_complete(u32::from(first), 24);
            let expected = if i == 0 {
                Err(GpuError::Device(0x1204))
            } else {
                Ok(true)
            };
            assert_eq!(buffers.poll(&mut queue, &mut error), expected);
        }
        assert_eq!(buffers.reused, 2);
        assert_eq!(buffers.poll(&mut queue, &mut error), Ok(true));
    }

    #[test]
    fn large_submissions_do_not_pin_peak_storage() {
        let mut buffers = Buffers::default();
        for len in [24, 48, 72, LARGE + 1, 180, 4000, 17000, LARGE, LARGE, LARGE] {
            let request = buffers.take(len);
            assert!(request.capacity() >= len);
            buffers.recycle(request);
        }
        assert!(buffers.large.iter().all(|s| s.capacity() <= LARGE));
        assert!(buffers.small.iter().all(|s| s.capacity() <= SMALL));
    }
}

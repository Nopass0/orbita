//! HTTP Brotli (RFC 7932), with no shared dictionary or large-window extension.
//! The caller limits message bytes. Decoder tables and history are separate
//! and stay charged until the stream finishes, fails or is cancelled.
use super::{BAD, LARGE};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use brotli_decompressor::{
    Allocator, BrotliDecoderErrorCode, BrotliDecompressStream, BrotliResult, BrotliState,
    SliceWrapper, SliceWrapperMut,
};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const PER_RESPONSE: usize = 8 * 1024 * 1024;
// A classic script may use 8 MiB of history. During growth both the new
// and previous (at most 4 MiB) buffers coexist. Bound their slack and all
// other decoder allocations to the same account. Nothing is preallocated.
const WIDE_SCRIPT: usize = 13 * 1024 * 1024;
// WBITS 24 can grow its ring from 8 to 16 MiB. Allow exactly one
// such allocation plus slack in a separate account. Small responses,
// prior rings, tables and other decoder state still share the old limit.
const LARGE_SCRIPT: usize = 25 << 20;
const LARGE_HISTORY: usize = 17 << 20;
static HISTORY: AtomicUsize = AtomicUsize::new(0);
const ALL_RESPONSES: usize = 16 * 1024 * 1024;
static CHARGED: AtomicUsize = AtomicUsize::new(0);
const MEMORY: &str = "Недостаточно памяти для распаковки Brotli";

fn charge(counter: &AtomicUsize, n: usize, limit: usize) -> bool {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(n).filter(|&sum| sum <= limit)
        })
        .is_ok()
}
struct Account {
    bytes: AtomicUsize,
    denied: AtomicBool,
    limit: usize,
}
impl Account {
    fn pool(&self, bytes: usize) -> (&'static AtomicUsize, usize) {
        if self.limit == LARGE_SCRIPT && bytes > WIDE_SCRIPT {
            (&HISTORY, LARGE_HISTORY)
        } else {
            (&CHARGED, ALL_RESPONSES)
        }
    }
    fn reserve(&self, bytes: usize) -> bool {
        if charge(&self.bytes, bytes, self.limit) {
            let (pool, limit) = self.pool(bytes);
            if charge(pool, bytes, limit) {
                return true;
            }
            self.bytes.fetch_sub(bytes, Ordering::Relaxed);
        }
        self.denied.store(true, Ordering::Relaxed);
        false
    }
    fn release(&self, bytes: usize) {
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
        self.pool(bytes).0.fetch_sub(bytes, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct Pool(Arc<Account>);
#[derive(Default)]
struct Block<T> {
    data: Vec<T>,
    owner: Option<Arc<Account>>,
}
impl<T> SliceWrapper<T> for Block<T> {
    fn slice(&self) -> &[T] {
        &self.data
    }
}
impl<T> SliceWrapperMut<T> for Block<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.data
    }
}
impl<T> Drop for Block<T> {
    fn drop(&mut self) {
        if let Some(a) = &self.owner {
            let bytes = core::mem::size_of_val(&self.data[..]);
            drop(core::mem::take(&mut self.data));
            a.release(bytes);
        }
    }
}
impl<T: Clone + Default> Allocator<T> for Pool {
    type AllocatedMemory = Block<T>;
    fn alloc_cell(&mut self, len: usize) -> Block<T> {
        let Some(bytes) = len.checked_mul(size_of::<T>()) else {
            self.0.denied.store(true, Ordering::Relaxed);
            return Block::default();
        };
        if bytes == 0 || !self.0.reserve(bytes) {
            return Block::default();
        }
        let mut data = Vec::new();
        if data.try_reserve_exact(len).is_err() {
            self.0.release(bytes);
            self.0.denied.store(true, Ordering::Relaxed);
            return Block::default();
        }
        data.resize(len, T::default());
        Block {
            data,
            owner: Some(self.0.clone()),
        }
    }
    fn free_cell(&mut self, block: Block<T>) {
        drop(block);
    }
}

pub(super) struct Decoder {
    state: BrotliState<Pool, Pool, Pool>,
    account: Arc<Account>,
    total: usize,
}
impl Decoder {
    fn wide_window(first: u8) -> bool {
        first & 1 != 0 && (first >> 1) & 7 >= 6
    }

    pub(super) fn new(bytes: &[u8], script: Option<usize>) -> Result<Box<Self>, &'static str> {
        // The HTTP decoder has already checked the final status, framing,
        // script MIME type and any required CORS grant. A WBITS header by
        // itself never selects the larger allowance.
        let wide = script.is_some_and(|n| n > orbita_web::CLASSIC_SCRIPT_BYTES)
            && bytes.first().copied().is_some_and(Self::wide_window);
        let large = script.is_some_and(|n| n > orbita_web::WIDE_CLASSIC_SCRIPT_BYTES)
            && bytes.first().is_some_and(|&first| first & 15 == 15);
        let limit = if large { LARGE_SCRIPT } else if wide { WIDE_SCRIPT } else { PER_RESPONSE };
        Self::with_limit(bytes, limit)
    }
    fn with_limit(bytes: &[u8], limit: usize) -> Result<Box<Self>, &'static str> {
        // WBITS is the first 1, 4 or 7 bits, least significant first.
        // 0b001_000_1 is reserved. Larger than 17 is coded in four bits.
        let first = *bytes.first().ok_or(BAD)?;
        if first & 0x7f == 0x11 {
            return Err(BAD);
        }
        let pool = Pool(Arc::new(Account {
            bytes: AtomicUsize::new(0),
            denied: AtomicBool::new(false),
            limit,
        }));
        // RFC 7932 permits WBITS 23 and 24. They bound the distance of
        // backward references, not the number of bytes this response needs.
        // Keep strict decoding (no large-window extension). For wide streams,
        // an explicit initial hint also prevents 6.4.2 from jumping to the
        // full window on regrowth. Charge every allocation, including both
        // buffers during a resize, against both the response and global quotas.
        let mut state = BrotliState::new_strict(pool.clone(), pool.clone(), pool.clone());
        if Self::wide_window(first) && !state.set_initial_ring_buffer_size(1024) {
            return Err(BAD);
        }
        Ok(Box::new(Self {
            state,
            account: pool.0,
            total: 0,
        }))
    }
    pub(super) fn advance(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        output_limit: usize,
    ) -> Result<(usize, usize, bool), &'static str> {
        let mut available_in = input.len();
        let mut available_out = output.len();
        let (mut read, mut written) = (0, 0);
        let status = BrotliDecompressStream(
            &mut available_in,
            &mut read,
            input,
            &mut available_out,
            &mut written,
            output,
            &mut self.total,
            &mut self.state,
        );
        let limit = output_limit.min(orbita_web::LARGE_CLASSIC_SCRIPT_BYTES);
        if self.account.denied.load(Ordering::Relaxed) {
            // A final block past 8 MiB can request a 16 MiB ring before
            // any bytes are returned. Only diagnose size if the decoder
            // actually read the data-block length and ran out of room
            // growing an unwrapped ring. Otherwise retain the memory error.
            if matches!(self.account.limit, WIDE_SCRIPT | LARGE_SCRIPT)
                && matches!(
                    self.state.error_code,
                    BrotliDecoderErrorCode::BROTLI_DECODER_ERROR_ALLOC_RING_BUFFER_1
                        | BrotliDecoderErrorCode::BROTLI_DECODER_ERROR_ALLOC_RING_BUFFER_2
                )
                && self.state.is_metadata == 0
                && self.state.rb_roundtrips == 0
                && self.state.pos >= 0
                && self.state.meta_block_remaining_len > 0
                && self.state.pos as u64 + self.state.meta_block_remaining_len as u64 > limit as u64
            {
                return Err(LARGE);
            }
            return Err(MEMORY);
        }
        if self.total > limit {
            return Err(LARGE);
        }
        let done = match status {
            BrotliResult::ResultSuccess => true,
            BrotliResult::NeedsMoreInput | BrotliResult::NeedsMoreOutput if read + written > 0 => {
                false
            }
            _ => return Err(BAD),
        };
        Ok((read, written, done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_responses_with_standard_wide_windows_only_pay_for_actual_storage() {
        for header in [0x0d, 0x0f] {
            let input = [header, 2, 128, 115, 109, 97, 108, 108, 3];
            let mut small = Decoder::with_limit(&input, 128 * 1024).unwrap();
            let account = small.account.clone();
            let mut bytes = [0; 5];
            assert_eq!(small.advance(&input, &mut bytes, 5), Ok((input.len(), 5, true)));
            assert_eq!(&bytes, b"small");
            assert!(account.bytes.load(Ordering::Relaxed) < 128 * 1024);
            drop(small);
            assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn oversized_window_demand_is_still_limited_and_released() {
        // 4 MiB + 1 repeated bytes encoded with WBITS 24. The first
        // metablock would require an 8 MiB ring plus decoder overhead.
        let input = [159, 0, 0, 64, 0, 36, 194, 226, 177, 64, 116, 239, 127, 0];
        let mut decoder = Decoder::new(&input, None).unwrap();
        let account = decoder.account.clone();
        assert_eq!(decoder.advance(&input, &mut [0; 32], usize::MAX), Err(MEMORY));
        assert!(account.bytes.load(Ordering::Relaxed) <= PER_RESPONSE);
        drop(decoder);
        assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_large_classic_script_and_a_regular_response_share_the_same_pool() {
        let _budget = super::super::tests::large_brotli_case();
        let wide = Some(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES);
        // A single final block of 4 MiB + 1 bytes (WBITS 24) needs an
        // 8 MiB history. Neither a small script budget nor a small window
        // can select the extra allowance.
        let big = [159, 0, 0, 64, 0, 36, 194, 226, 177, 64, 116, 239, 127, 0];
        let normal = [155, 255, 255, 63, 0, 36, 194, 226, 177, 64, 114, 239, 127, 0];
        let baseline = Some(orbita_web::CLASSIC_SCRIPT_BYTES);
        for (input, budget) in [(&big, None), (&big, baseline), (&normal, wide)] {
            let d = Decoder::new(input, budget).unwrap();
            assert_eq!(d.account.limit, PER_RESPONSE);
        }
        let mut script = Decoder::new(&big, wide).unwrap();
        let owner = script.account.clone();
        assert_eq!(owner.limit, WIDE_SCRIPT);
        assert!(owner.bytes.load(Ordering::Relaxed) < 128 * 1024);
        let mut block = [0; 32];
        let (_, n, done) = script.advance(&big, &mut block, usize::MAX).unwrap();
        assert_eq!((n, done, block), (32, false, [b'a'; 32]));
        assert!(owner.bytes.load(Ordering::Relaxed) > PER_RESPONSE);

        // One normal 4 MiB history still fits. Another would breach the
        // aggregate cap because both decoders also hold tables and slack.
        let mut page = Decoder::new(&normal, None).unwrap();
        let (pos, n, _) = page.advance(&normal, &mut block, usize::MAX).unwrap();
        assert_eq!(n, 32);
        let mut other = Decoder::new(&normal, None).unwrap();
        let failed = other.account.clone();
        assert_eq!(other.advance(&normal, &mut block, usize::MAX), Err(MEMORY));
        assert!(CHARGED.load(Ordering::Relaxed) <= ALL_RESPONSES);
        drop(other);
        assert_eq!(failed.bytes.load(Ordering::Relaxed), 0);
        drop(script);
        assert_eq!(owner.bytes.load(Ordering::Relaxed), 0);
        // Cancelling the script permits a fresh attempt and never invalidates
        // the unrelated response which was already being decoded.
        let mut retry = Decoder::new(&normal, None).unwrap();
        retry.advance(&normal, &mut block, usize::MAX).unwrap();
        block.fill(0);
        page.advance(&normal[pos..], &mut block, usize::MAX).unwrap();
        assert_eq!(block, [b'a'; 32]);
    }

    #[test]
    fn extra_wbits24_ring_is_exclusive_and_released_on_cancellation() {
        let _budget = super::super::tests::large_brotli_case();
        let large = Some(orbita_web::LARGE_CLASSIC_SCRIPT_BYTES);
        // Quality 7, WBITS 24, one final block of twelve MiB of 'a'.
        let data = [159, 255, 255, 191, 0, 36, 194, 226, 177, 64, 114, 239, 127, 1];
        let mut older = Decoder::new(&data, Some(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES)).unwrap();
        let mut block = [0; 16];
        assert_eq!(older.advance(&data, &mut block, 8 << 20), Err(LARGE));
        assert_eq!(HISTORY.load(Ordering::Relaxed), 0);
        drop(older);
        let mut first = Decoder::new(&data, large).unwrap();
        let owner = first.account.clone();
        assert_eq!(HISTORY.load(Ordering::Relaxed), 0);
        assert_eq!(first.advance(&data, &mut block, 12 << 20).unwrap().1, block.len());
        assert_eq!(block, [b'a'; 16]);
        assert!((16 << 20..=LARGE_HISTORY).contains(&HISTORY.load(Ordering::Relaxed)));
        let mut other = Decoder::new(&data, large).unwrap();
        assert_eq!(other.advance(&data, &mut block, 12 << 20), Err(MEMORY));
        drop(other);
        assert!(CHARGED.load(Ordering::Relaxed) <= ALL_RESPONSES);
        drop(first);
        assert_eq!(owner.bytes.load(Ordering::Relaxed), 0);
        assert_eq!(HISTORY.load(Ordering::Relaxed), 0);
        let mut next = Decoder::new(&data, large).unwrap();
        assert!(next.advance(&data, &mut block, 12 << 20).is_ok());
    }

    #[test]
    fn window_and_pool_limits_fail_before_publishing_data() {
        for reserved in [0x11, 0x91] {
            assert!(matches!(Decoder::new(&[reserved], None), Err(BAD)));
        }
        let input = [91, 255, 127, 1, 64, 34, 44, 30, 11, 36, 247, 46, 0];
        let mut small = Decoder::with_limit(&input, 1024).unwrap();
        let account = small.account.clone();
        assert_eq!(small.advance(&input, &mut [0; 32], 32), Err(MEMORY));
        drop(small);
        assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
        let mut valid = Decoder::new(&input, None).unwrap();
        let account = valid.account.clone();
        let (_, n, finished) = valid.advance(&input, &mut [0; 32], 32).unwrap();
        assert_eq!((n, finished), (32, false));
        assert!(account.bytes.load(Ordering::Relaxed) > 0);
        drop(valid);
        assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
    }
}
